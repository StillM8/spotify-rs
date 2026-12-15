//! Bounded raw FLAC HTTP, decoder worker, and streaming session handoff.
use std::io::{self, Read};
use tokio::sync::{mpsc, oneshot};

const BLOCK: usize = 8192;
const QUEUE: usize = 8;
const MAX_ENCODED: u64 = 128 * 1024 * 1024;

enum Message {
    Bytes(Vec<u8>),
    End,
    Failure(io::ErrorKind),
}

pub struct Encoded {
    rx: mpsc::Receiver<Message>,
    current: io::Cursor<Vec<u8>>,
    done: bool,
}

pub struct Cancel(Option<oneshot::Sender<()>>);

impl Drop for Cancel {
    fn drop(&mut self) {
        if let Some(cancel) = self.0.take() {
            let _ = cancel.send(());
        }
    }
}

impl Read for Encoded {
    /// Runs only on the decoder worker, never in a device audio callback.
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() || self.done {
            return Ok(0);
        }
        let count = self.current.read(output)?;
        if count != 0 {
            return Ok(count);
        }
        match self.rx.blocking_recv() {
            Some(Message::Bytes(bytes)) => {
                self.current = io::Cursor::new(bytes);
                self.current.read(output)
            }
            Some(Message::End) => {
                self.done = true;
                Ok(0)
            }
            Some(Message::Failure(kind)) => {
                self.done = true;
                Err(kind.into())
            }
            None => {
                self.done = true;
                Err(io::ErrorKind::ConnectionAborted.into())
            }
        }
    }
}

/// Use a direct OpenSubsonic request with redirects off and an HTTP read timeout.
/// The caller owns `Cancel` for the whole session, not just until primed.
pub fn start(request: reqwest::RequestBuilder) -> (Encoded, Cancel) {
    let (tx, rx) = mpsc::channel(QUEUE);
    let (cancel, mut stopped) = oneshot::channel();
    tokio::spawn(async move {
        tokio::select! {
            biased;
            _ = &mut stopped => {}
            _ = tx.closed() => {}
            _ = async {
                let result = pump(request, &tx).await;
                let _ = tx.send(match result {
                    Ok(()) => Message::End,
                    Err(kind) => Message::Failure(kind),
                }).await;
            } => {}
        }
    });
    (
        Encoded {
            rx,
            current: io::Cursor::new(Vec::new()),
            done: false,
        },
        Cancel(Some(cancel)),
    )
}

fn from_http(error: reqwest::Error) -> io::ErrorKind {
    if error.is_timeout() {
        io::ErrorKind::TimedOut
    } else {
        io::ErrorKind::ConnectionReset
    }
}

async fn pump(
    request: reqwest::RequestBuilder,
    queue: &mpsc::Sender<Message>,
) -> Result<(), io::ErrorKind> {
    let mut response = request.send().await.map_err(from_http)?;
    // An unsolicited partial response is never a complete raw FLAC representation.
    if matches!(
        response.status(),
        reqwest::StatusCode::UNAUTHORIZED | reqwest::StatusCode::FORBIDDEN
    ) {
        return Err(io::ErrorKind::PermissionDenied);
    }
    if response.status() != reqwest::StatusCode::OK {
        return Err(io::ErrorKind::InvalidData);
    }
    let length = response.content_length();
    if length.is_some_and(|value| !(4..=MAX_ENCODED).contains(&value)) {
        return Err(io::ErrorKind::InvalidData);
    }
    let mut received = 0u64;
    let mut prefix = Vec::with_capacity(4);
    while let Some(body) = response.chunk().await.map_err(from_http)? {
        received = received
            .checked_add(body.len() as u64)
            .ok_or(io::ErrorKind::InvalidData)?;
        if received > MAX_ENCODED || length.is_some_and(|n| received > n) {
            return Err(io::ErrorKind::InvalidData);
        }
        let mut rest = body.as_ref();
        if prefix.len() < 4 {
            let n = (4 - prefix.len()).min(rest.len());
            prefix.extend_from_slice(&rest[..n]);
            rest = &rest[n..];
            if prefix.len() < 4 {
                continue;
            }
            if prefix != b"fLaC" {
                return Err(io::ErrorKind::Unsupported);
            }
            queue
                .send(Message::Bytes(prefix.clone()))
                .await
                .map_err(|_| io::ErrorKind::BrokenPipe)?;
        }
        for block in rest.chunks(BLOCK) {
            queue
                .send(Message::Bytes(block.to_vec()))
                .await
                .map_err(|_| io::ErrorKind::BrokenPipe)?;
        }
    }
    if prefix.len() < 4 || length.is_some_and(|n| received != n) {
        return Err(io::ErrorKind::UnexpectedEof);
    }
    Ok(())
}

#[cfg(not(target_os = "android"))]
use crate::{
    progressive_decode::{DecodeError, FlacIdentity, FlacInfo, StreamSeek, decode_flac_at},
    progressive_pcm::{Consumer, Producer, bridge},
};

/// The playback generation owns this PCM ring and associated transport lifetime.
/// Dropping the lifetime guard aborts even if the network is stalled.
#[cfg(not(target_os = "android"))]
pub(crate) struct StreamSource {
    pub info: FlacInfo,
    pub identity: Option<FlacIdentity>,
    pub start_frame: u64,
    pub pcm: Consumer,
    pub completion: oneshot::Receiver<Result<(), DecodeError>>,
    pub lifetime: StreamLifetime,
}

#[cfg(not(target_os = "android"))]
pub(crate) struct StreamLifetime {
    _cancel: Cancel,
    stopped: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(not(target_os = "android"))]
impl Drop for StreamLifetime {
    fn drop(&mut self) {
        self.stopped
            .store(true, std::sync::atomic::Ordering::Release);
    }
}

#[cfg(not(target_os = "android"))]
const START_DEADLINE: std::time::Duration = std::time::Duration::from_secs(20);

/// Retain this network runtime until the decoder terminates. The caller's pending
/// guard controls startup; a new guard delivered with the first real PCM controls
/// the rest of the session. Polling the ready reply must not cancel that session.
#[cfg(not(target_os = "android"))]
pub(crate) async fn run(
    request: reqwest::RequestBuilder,
    mut pending_cancel: oneshot::Receiver<()>,
    seek: Option<StreamSeek>,
    deliver: impl FnOnce(Result<StreamSource, String>),
) {
    use std::{
        cell::RefCell,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::Duration,
    };
    let (encoded, cancel) = start(request);
    let stopped = Arc::new(AtomicBool::new(false));
    let lifetime = StreamLifetime {
        _cancel: cancel,
        stopped: Arc::clone(&stopped),
    };
    let (ready_tx, mut ready_rx) = oneshot::channel();
    let (completion_tx, completion) = oneshot::channel();
    let (done_tx, mut done) = oneshot::channel();
    if std::thread::Builder::new()
        .name("server-flac-decode".into())
        .spawn(move || {
            let stage = RefCell::new(
                None::<(
                    FlacInfo,
                    Option<FlacIdentity>,
                    u64,
                    Producer,
                    Option<Consumer>,
                )>,
            );
            let mut ready = Some(ready_tx);
            let result = decode_flac_at(
                encoded,
                seek,
                |info, proof, frame| {
                    let (producer, consumer) =
                        bridge(info.channels.into(), 16_384).ok_or(DecodeError::Unsupported)?;
                    *stage.borrow_mut() = Some((info, proof, frame, producer, Some(consumer)));
                    Ok(())
                },
                |samples| {
                    let mut stage = stage.borrow_mut();
                    let (info, proof, frame, producer, consumer) =
                        stage.as_mut().ok_or(DecodeError::InvalidFrame)?;
                    let channels = usize::from(info.channels);
                    let mut offset = 0;
                    while offset < samples.len() {
                        if stopped.load(Ordering::Acquire) || producer.cancelled() {
                            return Err(DecodeError::Cancelled);
                        }
                        let written = producer.push(&samples[offset..]);
                        offset += written * channels;
                        if written != 0 {
                            if let Some(first) = ready.take() {
                                let consumer = consumer.take().ok_or(DecodeError::InvalidFrame)?;
                                first
                                    .send((*info, *proof, *frame, consumer))
                                    .map_err(|_| DecodeError::Cancelled)?;
                            }
                        } else {
                            // Only the decoder worker waits on backpressure. The callback never
                            // blocks, and paused streams retain a fixed-size memory budget.
                            std::thread::sleep(Duration::from_millis(12));
                        }
                    }
                    Ok(())
                },
            );
            // Publish terminal status before the ring can be observed drained.
            let _ = completion_tx.send(result);
            if let Some((_, _, _, producer, _)) = stage.into_inner() {
                producer.finish();
            }
            drop(ready);
            let _ = done_tx.send(());
        })
        .is_err()
    {
        deliver(Err("Couldn’t start the FLAC decoder.".into()));
        return;
    }

    let first = tokio::select! {
        biased;
        _ = &mut pending_cancel => return,
        _ = tokio::time::sleep(START_DEADLINE) => {
            deliver(Err("The server didn’t send enough FLAC audio to start. Try again.".into()));
            return;
        }
        first = &mut ready_rx => first,
    };
    match first {
        Ok((info, identity, start_frame, pcm)) => {
            deliver(Ok(StreamSource {
                info,
                identity,
                start_frame,
                pcm,
                completion,
                lifetime,
            }));
            let _ = (&mut done).await;
        }
        Err(_) => {
            let error = match completion.await {
                Ok(Err(error)) => error.to_string(),
                _ => "The FLAC stream stopped before playback could start.".into(),
            };
            deliver(Err(error));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, net::TcpListener, time::Duration};

    fn tcp_fixture(
        response: impl AsRef<[u8]> + Send + 'static,
        tail: impl FnOnce(std::net::TcpStream) + Send + 'static,
    ) -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let peer = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(4)))
                .unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                assert!(request.len() < 8192);
                let mut byte = [0];
                socket.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            socket.write_all(response.as_ref()).unwrap();
            tail(socket);
        });
        (format!("http://{addr}/"), peer)
    }

    fn client() -> reqwest::Client {
        reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .read_timeout(Duration::from_secs(2))
            .build()
            .unwrap()
    }

    #[tokio::test]
    #[ignore = "requires local TCP"]
    async fn prefix_arrives_before_eof_and_cancel_closes_connection() {
        let (url, peer) = tcp_fixture(
            b"HTTP/1.1 200 OK\r\nContent-Length: 65536\r\n\r\nfL",
            |mut socket| {
                std::thread::sleep(Duration::from_millis(25));
                socket.write_all(b"aCmarker").unwrap();
                assert_eq!(socket.read(&mut [0]).unwrap(), 0, "still connected");
            },
        );
        let (mut input, cancel) = start(client().get(url));
        tokio::task::spawn_blocking(move || {
            let mut head = [0; 10];
            input.read_exact(&mut head).unwrap();
            assert_eq!(&head, b"fLaCmarker");
            drop(cancel);
            assert_eq!(
                input.read(&mut [0]).unwrap_err().kind(),
                io::ErrorKind::ConnectionAborted
            );
        })
        .await
        .unwrap();
        peer.join().unwrap();
    }

    #[tokio::test]
    #[ignore = "requires the isolated 135-second throttled FLAC fixture"]
    async fn decoder_receives_late_marker_without_a_total_request_deadline() {
        use crate::progressive_decode::{DecodeError, decode_flac};
        let url = std::env::var("RUNE_PROGRESSIVE_SLOW_URL").unwrap();
        let (reader, _cancel) = start(client().get(url));
        let begun = std::time::Instant::now();
        tokio::task::spawn_blocking(move || {
            let mut early = false;
            let mut late = false;
            let result = decode_flac(
                reader,
                |info| {
                    assert_eq!((info.sample_rate, info.channels), (44100, 1));
                    Ok(())
                },
                |samples| {
                    if samples.len() < 1024 {
                        return Ok(());
                    }
                    let at = begun.elapsed().as_secs_f32();
                    let tone = |hz: f32| {
                        let (mut x, mut y) = (0., 0.);
                        for (i, value) in samples[..1024].iter().enumerate() {
                            let phase = std::f32::consts::TAU * hz * i as f32 / 44100.;
                            x += phase.cos() * value;
                            y += phase.sin() * value;
                        }
                        x.hypot(y)
                    };
                    if !early && at < 12. && tone(440.) > 10. && tone(440.) > 5. * tone(880.) {
                        early = true;
                        println!("Rust FLAC marker 440 Hz at {at:.3}s");
                    }
                    if at >= 92. && tone(1320.) > 10. && tone(1320.) > 5. * tone(880.) {
                        late = true;
                        println!("Rust FLAC marker 1320 Hz at {at:.3}s");
                        return Err(DecodeError::Cancelled);
                    }
                    Ok(())
                },
            );
            assert_eq!(result, Err(DecodeError::Cancelled));
            assert!(early && late);
        })
        .await
        .unwrap();
    }

    #[cfg(not(target_os = "android"))]
    #[tokio::test]
    #[ignore = "requires local TCP and a generated multi-marker FLAC fixture"]
    async fn seek_http_handoff_first_pcm_is_the_target_marker() {
        let path = std::env::var_os("RUNE_SEEK_FLAC").expect("set RUNE_SEEK_FLAC");
        let file = std::fs::read(path).unwrap();
        let headers = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", file.len());
        let wire = [headers.as_bytes(), &file].concat();
        let (first_url, first_peer) = tcp_fixture(wire.clone(), drop);
        let (first_initial, first_cancel) = oneshot::channel();
        let (first_ready, first_source) = oneshot::channel();
        let first_run = tokio::spawn(run(
            client().get(first_url),
            first_cancel,
            None,
            move |outcome| {
                let _ = first_ready.send(outcome);
            },
        ));
        let first = first_source.await.unwrap().unwrap();
        assert_eq!(first.start_frame, 0);
        let proof = first.identity.unwrap();
        drop(first_initial);
        drop(first);
        first_run.await.unwrap();
        first_peer.join().unwrap();

        let (next_url, next_peer) = tcp_fixture(wire, drop);
        let (next_initial, next_cancel) = oneshot::channel();
        let (next_ready, next_source) = oneshot::channel();
        let seek = Some(proof.seek(4_000).unwrap());
        let next_run = tokio::spawn(run(
            client().get(next_url),
            next_cancel,
            seek,
            move |outcome| {
                let _ = next_ready.send(outcome);
            },
        ));
        let mut next = next_source.await.unwrap().unwrap();
        assert_eq!(next.start_frame, 176_400);
        assert_eq!(next.identity, Some(proof));
        let mut pcm = [0.; 1024];
        assert_eq!(next.pcm.pop(&mut pcm), 1024);
        let hz = |frequency: f32| {
            let (mut cos, mut sin) = (0.0f32, 0.0f32);
            for (i, sample) in pcm.iter().enumerate() {
                let angle = std::f32::consts::TAU * frequency * i as f32 / 44_100.;
                cos += sample * angle.cos();
                sin += sample * angle.sin();
            }
            cos.hypot(sin)
        };
        assert!(hz(880.) > 10.);
        assert!(hz(880.) > 10. * hz(440.));
        drop(next_initial);
        drop(next);
        next_run.await.unwrap();
        next_peer.join().unwrap();
    }

    #[cfg(not(target_os = "android"))]
    #[tokio::test]
    #[ignore = "requires local TCP and a generated FLAC fixture"]
    async fn session_transfers_cancel_authority_after_first_pcm() {
        let path = std::env::var_os("RUNE_PROGRESSIVE_FLAC").expect("set RUNE_PROGRESSIVE_FLAC");
        let file = std::fs::read(path).unwrap();
        let head = 64 * 1024;
        assert!(file.len() > head);
        let headers = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", file.len());
        let reply = [headers.as_bytes(), &file[..head]].concat();
        let (url, peer) = tcp_fixture(reply, |mut conn| {
            assert_eq!(conn.read(&mut [0]).unwrap(), 0, "session left TCP open");
        });
        let (initial_guard, pending_cancel) = oneshot::channel();
        let (ready, source) = oneshot::channel();
        let run = tokio::spawn(run(
            client().get(url),
            pending_cancel,
            None,
            move |outcome| {
                let _ = ready.send(outcome);
            },
        ));
        let StreamSource {
            mut pcm,
            mut completion,
            lifetime,
            info,
            ..
        } = tokio::time::timeout(Duration::from_secs(3), source)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        drop(initial_guard);
        let mut actual = vec![0.; usize::from(info.channels) * 1024];
        let count = pcm.pop(&mut actual);
        assert!(count > 0, "ready session had no PCM");
        assert!(actual.iter().any(|value| value.abs() > 0.01));
        // Ready/polling drops the old pending token. Network lifetime now belongs
        // to playback, and closing it must stop the decoder even with the ring held.
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(matches!(
            completion.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        drop(lifetime);
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(3), completion)
                .await
                .unwrap()
                .unwrap(),
            Err(DecodeError::Cancelled)
        );
        tokio::time::timeout(Duration::from_secs(3), run)
            .await
            .unwrap()
            .unwrap();
        peer.join().unwrap();
    }

    #[tokio::test]
    #[ignore = "requires local TCP and a generated FLAC fixture"]
    async fn real_flac_reaches_pcm_bridge_before_response_completes() {
        use crate::progressive_decode::{DecodeError, decode_flac};
        use crate::progressive_pcm;
        use std::sync::mpsc::sync_channel;

        let path = std::env::var_os("RUNE_PROGRESSIVE_FLAC").expect("set RUNE_PROGRESSIVE_FLAC");
        let file = std::fs::read(path).unwrap();
        let head = 64 * 1024;
        assert!(file.len() > head);
        let http = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", file.len());
        let reply = [http.as_bytes(), &file[..head]].concat();
        let (url, peer) = tcp_fixture(reply, |mut conn| {
            assert_eq!(
                conn.read(&mut [0]).unwrap(),
                0,
                "the encoded transfer did not close"
            );
        });
        let (reader, cancel) = start(client().get(url));
        let (mut produce, mut consume) = progressive_pcm::bridge(1, 4096).unwrap();
        let (observed, evidence) = sync_channel(1);
        let worker = tokio::task::spawn_blocking(move || {
            decode_flac(
                reader,
                |info| {
                    assert_eq!((info.sample_rate, info.channels), (44100, 1));
                    Ok(())
                },
                |samples| {
                    assert!(samples.len() >= 1024);
                    assert!(produce.push(samples) >= 1024);
                    observed.send(()).unwrap();
                    Err(DecodeError::Cancelled)
                },
            )
        });
        tokio::task::spawn_blocking(move || {
            evidence.recv_timeout(Duration::from_secs(3)).unwrap();
            let mut samples = [0.; 1024];
            assert_eq!(consume.pop(&mut samples), 1024);
            let magnitude = |frequency: f32| {
                let mut cos = 0.0f32;
                let mut sin = 0.0f32;
                for (index, sample) in samples.iter().enumerate() {
                    let phase = std::f32::consts::TAU * frequency * index as f32 / 44100.;
                    cos += sample * phase.cos();
                    sin += sample * phase.sin();
                }
                cos.hypot(sin)
            };
            assert!(magnitude(440.) > 10. && magnitude(440.) > magnitude(880.) * 5.);
            drop(cancel);
        })
        .await
        .unwrap();
        assert_eq!(worker.await.unwrap(), Err(DecodeError::Cancelled));
        peer.join().unwrap();
    }

    #[tokio::test]
    #[ignore = "requires local TCP"]
    async fn clean_eof_and_network_stall_have_distinct_outcomes() {
        let (url, peer) = tcp_fixture(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nfLaC", drop);
        let (mut input, _cancel) = start(client().get(url));
        let bytes = tokio::task::spawn_blocking(move || {
            let mut bytes = Vec::new();
            input.read_to_end(&mut bytes).unwrap();
            bytes
        })
        .await
        .unwrap();
        assert_eq!(bytes, b"fLaC");
        peer.join().unwrap();

        let (url, peer) = tcp_fixture(
            b"HTTP/1.1 200 OK\r\nContent-Length: 65536\r\n\r\nfLaC",
            |mut socket| {
                assert_eq!(socket.read(&mut [0]).unwrap(), 0);
            },
        );
        let (mut input, _cancel) = start(client().get(url));
        let error = tokio::task::spawn_blocking(move || {
            let mut bytes = Vec::new();
            let error = input.read_to_end(&mut bytes).unwrap_err();
            assert_eq!(bytes, b"fLaC");
            error.kind()
        })
        .await
        .unwrap();
        assert_eq!(error, io::ErrorKind::TimedOut);
        peer.join().unwrap();
    }

    #[tokio::test]
    #[ignore = "requires local TCP"]
    async fn rejects_non_flac_partial_and_truncated_http() {
        let cases: [(&[u8], io::ErrorKind); 3] = [
            (
                b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\n<html",
                io::ErrorKind::Unsupported,
            ),
            (
                b"HTTP/1.1 206 Partial Content\r\nContent-Length: 4\r\n\r\nfLaC",
                io::ErrorKind::InvalidData,
            ),
            (
                b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nfLaC",
                io::ErrorKind::ConnectionReset,
            ),
        ];
        for (reply, kind) in cases {
            let (url, peer) = tcp_fixture(reply, drop);
            let (mut reader, _cancel) = start(client().get(url));
            let err = tokio::task::spawn_blocking(move || {
                reader.read_to_end(&mut Vec::new()).unwrap_err()
            })
            .await
            .unwrap();
            assert_eq!(err.kind(), kind);
            peer.join().unwrap();
        }
    }
}
