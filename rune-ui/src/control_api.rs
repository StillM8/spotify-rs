//! Opt-in, loopback-only transport control. The HTTP worker never touches player state directly.
use openssl::memcmp;
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const DEFAULT_PORT: u16 = 5589;
const MAX_HEADER: usize = 4096;
const MAX_BODY: usize = 512;
const MAX_STATE: usize = 16 * 1024;
const MAX_QUEUED: usize = 16;
const IO_BUDGET: Duration = Duration::from_secs(1);
const IDLE_POLL: Duration = Duration::from_millis(12);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApiCommand {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Seek { position_ms: u32 },
    Shuffle,
    Repeat,
    Stop,
}

pub struct ControlApi {
    snapshot: Arc<Mutex<Value>>,
    actions: Receiver<ApiCommand>,
    stopping: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    #[cfg(test)]
    port: u16,
}

impl ControlApi {
    /// The caller opts in by supplying a locally generated bearer token.
    pub fn start(token: &str, port: u16, wake: impl Fn() + Send + 'static) -> io::Result<Self> {
        if !(32..=128).contains(&token.len())
            || !token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "control token must be 32–128 URL-safe ASCII characters",
            ));
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let token = token.as_bytes().to_vec();
        let snapshot = Arc::new(Mutex::new(Value::Null));
        let (sender, actions) = sync_channel(MAX_QUEUED);
        let stopping = Arc::new(AtomicBool::new(false));
        let state = Arc::clone(&snapshot);
        let signal = Arc::clone(&stopping);
        let worker = thread::Builder::new()
            .name("rune-local-control".into())
            .spawn(move || {
                while !signal.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, peer)) if peer.ip().is_loopback() => {
                            let _ = stream.set_nonblocking(false);
                            serve(&mut stream, port, &token, &state, &sender, &wake);
                        }
                        Ok(_) => {}
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            thread::park_timeout(IDLE_POLL)
                        }
                        Err(_) => break,
                    }
                }
            })?;
        Ok(Self {
            snapshot,
            actions,
            stopping,
            worker: Some(worker),
            #[cfg(test)]
            port,
        })
    }

    /// Publish only data safe for authorized clients. Never include paths, credentials or IDs.
    pub fn update(&self, state: Value) {
        if let Ok(mut snapshot) = self.snapshot.lock() {
            *snapshot = state;
        }
    }

    pub fn try_recv(&self) -> Option<ApiCommand> {
        self.actions.try_recv().ok()
    }
}

impl Drop for ControlApi {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            // Wake the idle accept loop without making app shutdown wait on a slow client.
            worker.thread().unpark();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    State,
    Control(usize),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Failure(u16, &'static str, &'static str);

const BAD_REQUEST: Failure = Failure(400, "Bad Request", "invalid_request");
const UNAUTHORIZED: Failure = Failure(401, "Unauthorized", "unauthorized");
const FORBIDDEN: Failure = Failure(403, "Forbidden", "client_not_allowed");
const NOT_FOUND: Failure = Failure(404, "Not Found", "not_found");
const METHOD: Failure = Failure(405, "Method Not Allowed", "method_not_allowed");
const TIMEOUT: Failure = Failure(408, "Request Timeout", "request_timeout");
const TOO_LARGE: Failure = Failure(413, "Content Too Large", "request_too_large");
const MEDIA_TYPE: Failure = Failure(415, "Unsupported Media Type", "json_required");
const UNSUPPORTED: Failure = Failure(422, "Unprocessable Entity", "invalid_action");
const BUSY: Failure = Failure(503, "Service Unavailable", "unavailable");

fn serve(
    stream: &mut TcpStream,
    port: u16,
    token: &[u8],
    snapshot: &Mutex<Value>,
    sender: &SyncSender<ApiCommand>,
    wake: &dyn Fn(),
) {
    let start = Instant::now();
    let reply = read_request(stream, start, port, token).and_then(|req| match req {
        Request::State => {
            let state = snapshot.lock().map_err(|_| BUSY)?.clone();
            if state.is_null() {
                return Err(BUSY);
            }
            let body = serde_json::to_vec(&state).map_err(|_| BUSY)?;
            if body.len() > MAX_STATE {
                return Err(BUSY);
            }
            Ok((200, "OK", body))
        }
        Request::Control(action) => {
            sender.try_send(action).map_err(|err| match err {
                TrySendError::Full(_) | TrySendError::Disconnected(_) => BUSY,
            })?;
            wake();
            Ok((202, "Accepted", br#"{"queued":true}"#.to_vec()))
        }
    });
    let (status, reason, body) = reply.unwrap_or_else(|Failure(status, reason, code)| {
        (
            status,
            reason,
            json!({ "error": code }).to_string().into_bytes(),
        )
    });
    let authenticate = if status == 401 {
        "WWW-Authenticate: Bearer realm=\"Rune\"\r\n"
    } else {
        ""
    };
    let mut response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n{authenticate}\r\n",
        body.len()
    ).into_bytes();
    response.extend_from_slice(&body);
    let start = Instant::now();
    let mut remaining = response.as_slice();
    while !remaining.is_empty() {
        let Some(left) = IO_BUDGET.checked_sub(start.elapsed()) else {
            break;
        };
        if left.is_zero() || stream.set_write_timeout(Some(left)).is_err() {
            break;
        }
        match stream.write(remaining) {
            Ok(0) => break,
            Ok(sent) => remaining = &remaining[sent..],
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}

enum Request {
    State,
    Control(ApiCommand),
}

fn read_request(
    stream: &mut TcpStream,
    start: Instant,
    port: u16,
    token: &[u8],
) -> Result<Request, Failure> {
    let mut input = Vec::with_capacity(MAX_HEADER + MAX_BODY);
    let mut buf = [0; 512];
    let header_end = loop {
        if let Some(end) = input.windows(4).position(|w| w == b"\r\n\r\n") {
            break end + 4;
        }
        if input.len() >= MAX_HEADER {
            return Err(TOO_LARGE);
        }
        let n = before_deadline(stream, start, &mut buf)?;
        input.extend_from_slice(&buf[..n]);
    };
    if header_end > MAX_HEADER {
        return Err(TOO_LARGE);
    }
    let route = parse_header(&input[..header_end - 4], port, token)?;
    let body_len = match route {
        Route::State => 0,
        Route::Control(size) => size,
    };
    while input.len() < header_end + body_len {
        let remaining = header_end + body_len - input.len();
        let cap = remaining.min(buf.len());
        let n = before_deadline(stream, start, &mut buf[..cap])?;
        input.extend_from_slice(&buf[..n]);
    }
    if input.len() != header_end + body_len {
        return Err(BAD_REQUEST); // No pipeline or surplus body on this single-request connection.
    }
    match route {
        Route::State => Ok(Request::State),
        Route::Control(_) => parse_action(&input[header_end..]).map(Request::Control),
    }
}

fn before_deadline(
    stream: &mut TcpStream,
    start: Instant,
    buf: &mut [u8],
) -> Result<usize, Failure> {
    loop {
        let left = IO_BUDGET.checked_sub(start.elapsed()).ok_or(TIMEOUT)?;
        if left.is_zero() {
            return Err(TIMEOUT);
        }
        stream
            .set_read_timeout(Some(left))
            .map_err(|_| BAD_REQUEST)?;
        match stream.read(buf) {
            Ok(0) => return Err(BAD_REQUEST),
            Ok(n) => return Ok(n),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                return Err(TIMEOUT);
            }
            Err(_) => return Err(BAD_REQUEST),
        }
    }
}

fn parse_header(data: &[u8], port: u16, token: &[u8]) -> Result<Route, Failure> {
    let lines = std::str::from_utf8(data).map_err(|_| BAD_REQUEST)?;
    let mut lines = lines.split("\r\n");
    let mut request_line = lines.next().ok_or(BAD_REQUEST)?.split(' ');
    let method = request_line.next().ok_or(BAD_REQUEST)?;
    let path = request_line.next().ok_or(BAD_REQUEST)?;
    if request_line.next() != Some("HTTP/1.1") || request_line.next().is_some() {
        return Err(BAD_REQUEST);
    }
    let mut host = None;
    let mut auth = None;
    let mut content_type = None;
    let mut length: Option<usize> = None;
    for line in lines {
        let (key, value) = line.split_once(':').ok_or(BAD_REQUEST)?;
        if key.is_empty()
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^`_|~".contains(&b))
            || !value
                .bytes()
                .all(|b| b == b'\t' || (0x20..=0x7e).contains(&b))
        {
            return Err(BAD_REQUEST);
        }
        let value = value.trim_matches([' ', '\t']);
        if key.eq_ignore_ascii_case("host") {
            if host.replace(value).is_some() {
                return Err(BAD_REQUEST);
            }
        } else if key.eq_ignore_ascii_case("authorization") {
            if auth.replace(value).is_some() {
                return Err(BAD_REQUEST);
            }
        } else if key.eq_ignore_ascii_case("content-type") {
            if content_type.replace(value).is_some() {
                return Err(BAD_REQUEST);
            }
        } else if key.eq_ignore_ascii_case("content-length") {
            if length.is_some() || value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                return Err(BAD_REQUEST);
            }
            length = Some(value.parse().map_err(|_| TOO_LARGE)?);
        } else if key.eq_ignore_ascii_case("origin") {
            return Err(FORBIDDEN);
        } else if ["transfer-encoding", "upgrade", "expect"]
            .iter()
            .any(|k| key.eq_ignore_ascii_case(k))
        {
            return Err(BAD_REQUEST);
        }
    }
    if !host.is_some_and(|host| {
        host.eq_ignore_ascii_case(&format!("localhost:{port}"))
            || host == format!("127.0.0.1:{port}")
            || (port == 80 && (host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1"))
    }) {
        return Err(FORBIDDEN);
    }
    let candidate = auth
        .and_then(|header| header.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, credential)| credential.as_bytes());
    if !candidate
        .is_some_and(|candidate| candidate.len() == token.len() && memcmp::eq(candidate, token))
    {
        return Err(UNAUTHORIZED);
    }
    match (method, path) {
        ("GET", "/v1/state") if length.unwrap_or(0) == 0 => Ok(Route::State),
        ("GET", "/v1/state") => Err(BAD_REQUEST),
        ("POST", "/v1/control") => {
            let length = length.filter(|&v| v > 0).ok_or(BAD_REQUEST)?;
            if length > MAX_BODY {
                return Err(TOO_LARGE);
            }
            if !content_type.is_some_and(|v| {
                v.split(';')
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .eq_ignore_ascii_case("application/json")
            }) {
                return Err(MEDIA_TYPE);
            }
            Ok(Route::Control(length))
        }
        (_, "/v1/state" | "/v1/control") => Err(METHOD),
        _ => Err(NOT_FOUND),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlBody {
    action: String,
    position_ms: Option<u32>,
}

fn parse_action(body: &[u8]) -> Result<ApiCommand, Failure> {
    let body = serde_json::from_slice::<ControlBody>(body).map_err(|_| UNSUPPORTED)?;
    match (body.action.as_str(), body.position_ms) {
        ("play", None) => Ok(ApiCommand::Play),
        ("pause", None) => Ok(ApiCommand::Pause),
        ("toggle", None) => Ok(ApiCommand::Toggle),
        ("next", None) => Ok(ApiCommand::Next),
        ("previous", None) => Ok(ApiCommand::Previous),
        ("seek", Some(position_ms)) => Ok(ApiCommand::Seek { position_ms }),
        ("shuffle", None) => Ok(ApiCommand::Shuffle),
        ("repeat", None) => Ok(ApiCommand::Repeat),
        ("stop", None) => Ok(ApiCommand::Stop),
        _ => Err(UNSUPPORTED),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const TOKEN: &str = "7sIyUBQqOsbGoYjAXO_UhCb0rYzZ-Skv";
    fn header(request: &str, extra: &str) -> String {
        format!(
            "{request} HTTP/1.1\r\nHost: 127.0.0.1:5589\r\nAuthorization: Bearer {TOKEN}{extra}"
        )
    }

    #[test]
    fn authorizes_only_localhost_and_rejects_browser_origins() {
        let get = header("GET /v1/state", "");
        assert_eq!(
            parse_header(get.as_bytes(), 5589, TOKEN.as_bytes()),
            Ok(Route::State)
        );
        let foreign = get.replace("127.0.0.1:5589", "not-rune.example:5589");
        assert_eq!(
            parse_header(foreign.as_bytes(), 5589, TOKEN.as_bytes()),
            Err(FORBIDDEN)
        );
        let absent = "GET /v1/state HTTP/1.1\r\nHost: localhost:5589";
        assert_eq!(
            parse_header(absent.as_bytes(), 5589, TOKEN.as_bytes()),
            Err(UNAUTHORIZED)
        );
        let origin = header("GET /v1/state", "\r\nOrigin: null");
        assert_eq!(
            parse_header(origin.as_bytes(), 5589, TOKEN.as_bytes()),
            Err(FORBIDDEN)
        );
    }

    #[test]
    fn only_accepts_the_bounded_json_protocol() {
        let valid = header(
            "POST /v1/control",
            "\r\nContent-Length: 13\r\nContent-Type: application/json; charset=utf-8",
        );
        assert_eq!(
            parse_header(valid.as_bytes(), 5589, TOKEN.as_bytes()),
            Ok(Route::Control(13))
        );
        let oversized = valid.replace("Length: 13", "Length: 513");
        assert_eq!(
            parse_header(oversized.as_bytes(), 5589, TOKEN.as_bytes()),
            Err(TOO_LARGE)
        );
        let ambiguous = valid.clone() + "\r\nTransfer-Encoding: chunked";
        assert_eq!(
            parse_header(ambiguous.as_bytes(), 5589, TOKEN.as_bytes()),
            Err(BAD_REQUEST)
        );
        let duplicate = valid.clone() + "\r\nContent-Length: 13";
        assert_eq!(
            parse_header(duplicate.as_bytes(), 5589, TOKEN.as_bytes()),
            Err(BAD_REQUEST)
        );
        let media = valid.replace("application/json", "text/plain");
        assert_eq!(
            parse_header(media.as_bytes(), 5589, TOKEN.as_bytes()),
            Err(MEDIA_TYPE)
        );
        let bad_method = valid.replace("POST", "GET");
        assert_eq!(
            parse_header(bad_method.as_bytes(), 5589, TOKEN.as_bytes()),
            Err(METHOD)
        );
    }

    #[test]
    fn only_accepts_allowlisted_actions_and_parameters() {
        assert_eq!(
            parse_action(br#"{"action":"toggle"}"#),
            Ok(ApiCommand::Toggle)
        );
        assert_eq!(
            parse_action(br#"{"action":"seek","position_ms":2000}"#),
            Ok(ApiCommand::Seek { position_ms: 2000 })
        );
        assert_eq!(
            parse_action(br#"{"action":"open","url":"https://example.test"}"#),
            Err(UNSUPPORTED)
        );
        assert_eq!(
            parse_action(br#"{"action":"seek","position_ms":-1}"#),
            Err(UNSUPPORTED)
        );
        assert_eq!(
            parse_action(br#"{"action":"next","position_ms":5}"#),
            Err(UNSUPPORTED)
        );
    }

    #[test]
    fn rejects_malformed_tokens_before_opening_a_socket() {
        for token in [
            "",
            "short",
            "insecure\r\nbecause\r\nheaders\r\n",
            "1234567890123456789012345678901!",
        ] {
            let invalid = ControlApi::start(token, 0, || {})
                .err()
                .expect("invalid token");
            assert_eq!(invalid.kind(), io::ErrorKind::InvalidInput);
        }
    }
    #[test]
    #[ignore = "requires loopback TCP sockets"]
    fn serves_authenticated_http_and_hands_commands_to_the_player() {
        let wake_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = Arc::clone(&wake_count);
        let api = ControlApi::start(TOKEN, 0, move || {
            count.fetch_add(1, Ordering::Relaxed);
        })
        .expect("bind loopback");
        api.update(json!({"source":"local","title":"Fixture.flac","playing":true}));
        let request = |method: &str, suffix: &str| {
            let port = api.port;
            let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).expect("connect");
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .expect("timeout");
            write!(
                stream,
                "{method} HTTP/1.1\r\nHost: localhost:{port}\r\n{suffix}"
            )
            .unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).expect("receive");
            response
        };
        let auth = format!("Authorization: Bearer {TOKEN}\r\n");
        assert!(request("GET /v1/state", "\r\n").starts_with("HTTP/1.1 401 "));
        let result = request("GET /v1/state", &format!("{auth}\r\n"));
        assert!(result.starts_with("HTTP/1.1 200 "));
        assert!(result.contains("\"title\":\"Fixture.flac\""));
        assert!(!result.contains(TOKEN));
        assert!(
            request("GET /v1/state", &format!("{auth}Origin: null\r\n\r\n"))
                .starts_with("HTTP/1.1 403 ")
        );

        let body = r#"{"action":"seek","position_ms":9000}"#;
        let post = format!(
            "{auth}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        assert!(request("POST /v1/control", &post).starts_with("HTTP/1.1 202 "));
        assert_eq!(api.try_recv(), Some(ApiCommand::Seek { position_ms: 9000 }));
        assert_eq!(wake_count.load(Ordering::Relaxed), 1);
        assert_eq!(api.try_recv(), None);
        for _ in 0..MAX_QUEUED {
            assert!(request("POST /v1/control", &post).starts_with("HTTP/1.1 202 "));
        }
        assert!(request("POST /v1/control", &post).starts_with("HTTP/1.1 503 "));
    }
}
