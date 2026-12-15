//! Bounded raw FLAC decoding. Run on a decoder thread, never in the audio callback.

use std::{
    io::{self, Cursor, Read},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, AtomicUsize, Ordering::Relaxed},
    },
};
use symphonia_bundle_flac::{FlacDecoder, FlacReader};
use symphonia_core::{
    audio::SampleBuffer,
    codecs::{Decoder, DecoderOptions},
    errors::Error as CodecError,
    formats::{FormatOptions, FormatReader},
    io::{MediaSourceStream, MediaSourceStreamOptions, ReadOnlySource},
};

const MAX_META: usize = 2 * 1024 * 1024;
const MAX_METADATA_BLOCKS: usize = 128;
// 65,535 frames of 32-bit stereo PCM fit in <512 KiB. Allow demux lookahead,
// but don't let resync consume an entire malformed response or grow unchecked.
const MAX_PACKET_READ: usize = 2 * 1024 * 1024;
const MAX_EMIT_FRAMES: usize = 4096;
const EOF: u8 = 1;
const ABORTED: u8 = 2;
const FAILED: u8 = 3;
const LIMITED: u8 = 4;
const SEEK_LIMITED: u8 = 5;
const MAX_SEEK_BYTES: usize = 32 * 1024 * 1024;
const MAX_SEEK_MS: u32 = 15 * 60 * 1_000;

/// Full STREAMINFO identity: format, declared sample span, block sizes and
/// standard FLAC whole-stream PCM digest. Never looks at title or track ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FlacIdentity {
    streaminfo: [u8; 34],
    rate: u32,
    frames: u64,
}

impl FlacIdentity {
    pub(crate) fn max_seek_ms(self) -> u32 {
        (((self.frames - 1) * 1_000 / u64::from(self.rate)).min(u64::from(MAX_SEEK_MS))) as u32
    }

    pub(crate) fn seek(self, ms: u32) -> Result<StreamSeek, DecodeError> {
        if ms > self.max_seek_ms() {
            return Err(DecodeError::SeekOutside);
        }
        Ok(StreamSeek {
            identity: self,
            frame: u64::from(ms) * u64::from(self.rate) / 1_000,
        })
    }
}

#[derive(Clone, Copy)]
pub(crate) struct StreamSeek {
    identity: FlacIdentity,
    frame: u64,
}

fn identity(prefix: &[u8; 42], info: FlacInfo) -> Option<FlacIdentity> {
    let frames = info.total_frames?;
    if prefix[26..42].iter().all(|byte| *byte == 0) {
        return None;
    }
    Some(FlacIdentity {
        streaminfo: prefix[8..42].try_into().expect("STREAMINFO layout"),
        rate: info.sample_rate,
        frames,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FlacInfo {
    pub sample_rate: u32,
    pub channels: u16,
    pub total_frames: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DecodeError {
    Cancelled,
    Input,
    AccessDenied,
    NotFlac,
    Unsupported,
    InputLimit,
    InvalidFrame,
    Truncated,
    UnverifiedEnd,
    SeekChanged,
    SeekOutside,
    SeekBudget,
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Cancelled => "Playback was cancelled.",
            Self::Input => "The server audio transfer failed.",
            Self::AccessDenied => {
                "The server denied streaming. Check your server connection and permissions."
            }
            Self::NotFlac => "The server did not return native FLAC audio.",
            Self::Unsupported => "Progressive FLAC supports mono or stereo up to 192 kHz.",
            Self::InputLimit => "The FLAC header or frame exceeds the streaming safety limit.",
            Self::InvalidFrame => "The FLAC frame is incomplete, corrupt, or out of order.",
            Self::Truncated => "The FLAC transfer ended before all frames arrived.",
            Self::SeekChanged => "The server returned a different FLAC version. Start the track again before seeking.",
            Self::SeekOutside => "That position is outside the supported server seek range.",
            Self::SeekBudget => "Seeking to that position would require reading more than 32 MiB from the server.",
            Self::UnverifiedEnd => {
                "The FLAC stream ended without a verifiable frame count or checksum."
            }
        })
    }
}

impl std::error::Error for DecodeError {}

fn read_header(reader: &mut impl Read, bytes: &mut [u8]) -> Result<(), DecodeError> {
    reader.read_exact(bytes).map_err(|e| match e.kind() {
        io::ErrorKind::ConnectionAborted => DecodeError::Cancelled,
        io::ErrorKind::UnexpectedEof => DecodeError::Truncated,
        io::ErrorKind::Unsupported => DecodeError::NotFlac,
        io::ErrorKind::PermissionDenied => DecodeError::AccessDenied,
        io::ErrorKind::FileTooLarge => DecodeError::SeekBudget,
        _ => DecodeError::Input,
    })
}

/// Keep STREAMINFO and skip unrelated metadata without allocating it. This
/// prevents cover art, tags and seek tables from competing with PCM memory.
fn header(reader: &mut impl Read) -> Result<([u8; 42], FlacInfo), DecodeError> {
    let mut bytes = [0; 42];
    read_header(reader, &mut bytes[..4])?;
    if &bytes[..4] != b"fLaC" {
        return Err(DecodeError::NotFlac);
    }
    read_header(reader, &mut bytes[4..8])?;
    if bytes[4] & 0x7f != 0 || bytes[5..8] != [0, 0, 34] {
        return Err(DecodeError::NotFlac);
    }
    read_header(reader, &mut bytes[8..])?;
    let packed = u64::from_be_bytes(bytes[18..26].try_into().expect("STREAMINFO layout"));
    let sample_rate = (packed >> 44) as u32;
    let channels = (((packed >> 41) & 7) + 1) as u16;
    let total = packed & ((1 << 36) - 1);
    if !(1..=192_000).contains(&sample_rate) || channels > 2 {
        return Err(DecodeError::Unsupported);
    }
    let mut last = bytes[4] & 0x80 != 0;
    let mut budget = MAX_META - 38;
    let mut buf = [0; 8192];
    for _ in 1..MAX_METADATA_BLOCKS {
        if last {
            break;
        }
        let mut meta = [0; 4];
        read_header(reader, &mut meta)?;
        if matches!(meta[0] & 0x7f, 0 | 127) {
            return Err(DecodeError::NotFlac);
        }
        last = meta[0] & 0x80 != 0;
        let mut remaining = u32::from_be_bytes([0, meta[1], meta[2], meta[3]]) as usize;
        budget = budget
            .checked_sub(4 + remaining)
            .ok_or(DecodeError::InputLimit)?;
        while remaining > 0 {
            let take = remaining.min(buf.len());
            read_header(reader, &mut buf[..take])?;
            remaining -= take;
        }
    }
    if !last {
        return Err(DecodeError::InputLimit);
    }
    bytes[4] |= 0x80;
    Ok((
        bytes,
        FlacInfo {
            sample_rate,
            channels,
            total_frames: (total != 0).then_some(total),
        },
    ))
}

/// Shared with the decoder so the absolute seek scan limit (including
/// metadata) is removed only once the target frame is successfully decoded.
struct ScanBudget<R> {
    inner: R,
    seek_remaining: Option<Arc<AtomicUsize>>,
}

impl<R: Read> Read for ScanBudget<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let Some(remaining) = &self.seek_remaining else {
            return self.inner.read(out);
        };
        let budget = remaining.load(Relaxed);
        if out.is_empty() || budget == usize::MAX {
            return self.inner.read(out);
        }
        if budget == 0 {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        let cap = out.len().min(budget);
        let got = self.inner.read(&mut out[..cap])?;
        remaining.store(budget - got, Relaxed);
        Ok(got)
    }
}

#[derive(Default)]
struct Evidence {
    state: AtomicU8,
    remaining: AtomicUsize,
}

struct Metered<R> {
    // MediaSource requires Sync, even though only the decoder worker reads
    // here. get_mut under exclusive ownership never acquires the mutex.
    reader: Mutex<R>,
    evidence: Arc<Evidence>,
}

impl<R: Read> Read for Metered<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        let budget = self.evidence.remaining.load(Relaxed);
        if budget == 0 {
            self.evidence.state.store(LIMITED, Relaxed);
            return Err(io::Error::other("FLAC packet read limit"));
        }
        let cap = out.len().min(budget);
        let read = self
            .reader
            .get_mut()
            .expect("exclusive decoder reader")
            .read(&mut out[..cap]);
        match &read {
            Ok(0) => self.evidence.state.store(EOF, Relaxed),
            Ok(n) => self.evidence.remaining.store(budget - n, Relaxed),
            Err(e) if e.kind() == io::ErrorKind::ConnectionAborted => {
                self.evidence.state.store(ABORTED, Relaxed);
            }
            Err(e) if e.kind() == io::ErrorKind::FileTooLarge => {
                self.evidence.state.store(SEEK_LIMITED, Relaxed);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => self.evidence.state.store(FAILED, Relaxed),
        }
        read
    }
}

fn terminal_input(evidence: &Evidence) -> Option<DecodeError> {
    match evidence.state.load(Relaxed) {
        ABORTED => Some(DecodeError::Cancelled),
        FAILED => Some(DecodeError::Input),
        LIMITED => Some(DecodeError::InputLimit),
        SEEK_LIMITED => Some(DecodeError::SeekBudget),
        _ => None,
    }
}

/// Prime with a real decoded frame before calling ready, then pass slices
/// of whole interleaved frames to emit. Callbacks run only on this worker.
/// An encoded reader must return zero only on genuine transport completion;
/// signal cancellation with ConnectionAborted and failure with another error.
#[cfg(test)]
pub(crate) fn decode_flac<R: Read + Send + 'static>(
    input: R,
    ready: impl FnOnce(FlacInfo) -> Result<(), DecodeError>,
    emit: impl FnMut(&[f32]) -> Result<(), DecodeError>,
) -> Result<(), DecodeError> {
    decode_flac_at(input, None, |info, _, _| ready(info), emit)
}

pub(crate) fn decode_flac_at<R: Read + Send + 'static>(
    input: R,
    seek: Option<StreamSeek>,
    ready: impl FnOnce(FlacInfo, Option<FlacIdentity>, u64) -> Result<(), DecodeError>,
    mut emit: impl FnMut(&[f32]) -> Result<(), DecodeError>,
) -> Result<(), DecodeError> {
    let seek_remaining = seek.map(|_| Arc::new(AtomicUsize::new(MAX_SEEK_BYTES)));
    let mut input = ScanBudget {
        inner: input,
        seek_remaining: seek_remaining.clone(),
    };
    let (prefix, info) = header(&mut input)?;
    let proof = identity(&prefix, info);
    let start_frame = if let Some(seek) = seek {
        if proof != Some(seek.identity) {
            return Err(DecodeError::SeekChanged);
        }
        seek.frame
    } else {
        0
    };
    let evidence = Arc::new(Evidence::default());
    evidence.remaining.store(MAX_PACKET_READ, Relaxed);
    let input = Metered {
        reader: Mutex::new(Cursor::new(prefix).chain(input)),
        evidence: evidence.clone(),
    };
    let media = MediaSourceStream::new(
        Box::new(ReadOnlySource::new(input)),
        MediaSourceStreamOptions {
            buffer_len: 64 * 1024,
        },
    );
    let mut format = FlacReader::try_new(media, &FormatOptions::default())
        .map_err(|_| terminal_input(&evidence).unwrap_or(DecodeError::InvalidFrame))?;
    let params = &format
        .tracks()
        .first()
        .ok_or(DecodeError::InvalidFrame)?
        .codec_params;
    let mut decoder = FlacDecoder::try_new(params, &DecoderOptions { verify: true })
        .map_err(|_| DecodeError::InvalidFrame)?;
    let mut ready = Some(ready);
    let mut frames = 0u64;
    let mut samples = None::<SampleBuffer<f32>>;
    loop {
        evidence.remaining.store(MAX_PACKET_READ, Relaxed);
        let packet = format.next_packet();
        // A demuxer may turn an underlying error into a generic decode error
        // or return the remainder of its buffer first. Never call that EOF.
        if let Some(error) = terminal_input(&evidence) {
            return Err(error);
        }
        let packet = match packet {
            Ok(packet) => packet,
            Err(CodecError::IoError(e))
                if e.kind() == io::ErrorKind::UnexpectedEof
                    && evidence.state.load(Relaxed) == EOF =>
            {
                break;
            }
            Err(_) => return Err(DecodeError::InvalidFrame),
        };
        if packet.ts() != frames || packet.dur() == 0 || packet.dur() > u16::MAX as u64 {
            return Err(DecodeError::InvalidFrame);
        }
        let audio = decoder
            .decode(&packet)
            .map_err(|_| DecodeError::InvalidFrame)?;
        if audio.frames() as u64 != packet.dur()
            || audio.capacity() > u16::MAX as usize
            || audio.spec().rate != info.sample_rate
            || audio.spec().channels.count() != info.channels as usize
        {
            return Err(DecodeError::InvalidFrame);
        }
        frames += packet.dur();
        if info.total_frames.is_some_and(|total| frames > total) {
            return Err(DecodeError::InvalidFrame);
        }
        if frames <= start_frame {
            // Decode whole FLAC packets in order to retain checksum validation,
            // but withhold all PCM before the exact confirmed target frame.
            continue;
        }
        if let Some(ready) = ready.take() {
            if let Some(remaining) = &seek_remaining {
                remaining.store(usize::MAX, Relaxed);
            }
            ready(info, proof, start_frame)?;
        }
        let needed = audio.frames() * info.channels as usize;
        if samples
            .as_ref()
            .is_none_or(|samples| samples.capacity() < needed)
        {
            samples = Some(SampleBuffer::new(audio.capacity() as u64, *audio.spec()));
        }
        let samples = samples.as_mut().expect("sized for this frame");
        samples.copy_interleaved_ref(audio);
        let skip = start_frame.saturating_sub(packet.ts()) as usize * info.channels as usize;
        for chunk in samples.samples()[skip..].chunks(MAX_EMIT_FRAMES * info.channels as usize) {
            emit(chunk)?;
        }
    }
    if frames == 0 || info.total_frames.is_some_and(|total| total != frames) {
        return Err(DecodeError::Truncated);
    }
    match decoder.finalize().verify_ok {
        Some(false) => Err(DecodeError::InvalidFrame),
        None if info.total_frames.is_none() => Err(DecodeError::UnverifiedEnd),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    // ffmpeg -f lavfi -i 'sine=f=523:r=8000:d=0.25' -c:a flac
    //        -compression_level 0 -frame_size 256 -metadata_header_padding 0
    const TONE: &[u8] = &[
        102, 76, 97, 67, 0, 0, 0, 34, 1, 0, 1, 0, 0, 1, 18, 0, 1, 77, 1, 244, 0, 240, 0, 0, 7, 208,
        112, 226, 39, 69, 138, 171, 35, 149, 100, 8, 58, 86, 208, 92, 95, 232, 132, 0, 0, 44, 12,
        0, 0, 0, 76, 97, 118, 102, 54, 49, 46, 55, 46, 49, 48, 51, 1, 0, 0, 0, 20, 0, 0, 0, 101,
        110, 99, 111, 100, 101, 114, 61, 76, 97, 118, 102, 54, 49, 46, 55, 46, 49, 48, 51, 255,
        248, 132, 8, 0, 130, 22, 0, 0, 6, 99, 11, 182, 10, 28, 52, 142, 135, 148, 88, 159, 2, 84,
        66, 25, 142, 164, 23, 198, 202, 145, 82, 74, 243, 171, 56, 154, 162, 92, 228, 18, 98, 56,
        223, 34, 211, 205, 10, 218, 249, 146, 178, 2, 198, 242, 98, 158, 166, 168, 135, 18, 167,
        145, 74, 194, 88, 211, 119, 60, 146, 145, 150, 213, 11, 150, 235, 151, 66, 0, 73, 8, 50,
        253, 194, 143, 254, 90, 210, 38, 73, 97, 221, 80, 238, 54, 229, 1, 220, 36, 132, 97, 174,
        255, 74, 56, 43, 203, 250, 75, 223, 117, 231, 103, 44, 65, 155, 98, 44, 73, 157, 100, 242,
        197, 121, 81, 221, 242, 82, 68, 218, 127, 108, 111, 148, 195, 16, 98, 80, 252, 46, 90, 41,
        154, 30, 224, 145, 82, 74, 230, 165, 181, 220, 98, 168, 241, 18, 226, 28, 208, 121, 161,
        93, 22, 68, 130, 146, 183, 189, 103, 204, 197, 33, 22, 113, 137, 17, 28, 114, 146, 74, 134,
        101, 87, 123, 201, 57, 13, 100, 251, 176, 78, 243, 48, 68, 9, 67, 212, 174, 100, 42, 41,
        27, 158, 70, 73, 27, 130, 136, 209, 244, 139, 51, 228, 75, 136, 35, 29, 210, 135, 250, 217,
        210, 34, 74, 222, 21, 71, 7, 94, 77, 28, 226, 76, 70, 155, 164, 58, 101, 167, 92, 95, 146,
        86, 255, 176, 188, 56, 231, 217, 168, 130, 44, 73, 158, 37, 18, 241, 105, 78, 93, 210, 62,
        70, 218, 212, 22, 75, 184, 94, 159, 226, 84, 64, 23, 141, 228, 167, 254, 217, 145, 82, 78,
        233, 167, 246, 187, 210, 140, 238, 18, 162, 36, 215, 124, 164, 28, 86, 21, 253, 37, 111,
        218, 223, 171, 155, 33, 14, 1, 22, 36, 206, 130, 101, 98, 195, 169, 111, 57, 39, 33, 237,
        31, 166, 27, 206, 100, 8, 17, 48, 123, 128, 2, 108, 255, 248, 132, 8, 1, 133, 22, 240, 17,
        240, 212, 244, 30, 10, 17, 182, 228, 146, 145, 215, 37, 39, 169, 228, 149, 199, 160, 149,
        16, 198, 123, 181, 6, 237, 178, 100, 60, 146, 189, 234, 238, 70, 152, 145, 57, 68, 112,
        147, 56, 8, 229, 27, 54, 177, 189, 228, 172, 131, 177, 253, 88, 103, 153, 160, 33, 132,
        185, 226, 86, 176, 149, 148, 173, 205, 36, 164, 101, 187, 68, 230, 186, 101, 177, 252, 37,
        4, 9, 140, 227, 69, 227, 222, 211, 145, 50, 70, 242, 169, 55, 123, 18, 124, 232, 18, 130,
        48, 219, 32, 210, 173, 122, 246, 250, 146, 247, 253, 121, 222, 200, 16, 38, 176, 141, 18,
        39, 113, 68, 182, 92, 211, 247, 116, 146, 145, 86, 183, 239, 35, 226, 47, 196, 8, 149, 63,
        203, 134, 202, 90, 131, 183, 100, 84, 146, 186, 41, 173, 151, 4, 166, 60, 68, 168, 137, 52,
        158, 232, 183, 45, 139, 32, 112, 74, 223, 21, 191, 63, 58, 69, 27, 194, 72, 71, 29, 36,
        154, 181, 141, 85, 94, 114, 78, 68, 89, 159, 44, 15, 172, 201, 16, 194, 84, 246, 44, 217,
        106, 58, 62, 225, 145, 242, 66, 226, 163, 116, 220, 178, 204, 246, 18, 194, 12, 204, 118,
        32, 254, 22, 100, 136, 146, 87, 173, 83, 199, 214, 18, 135, 56, 144, 18, 6, 249, 22, 158,
        104, 214, 119, 228, 146, 144, 86, 46, 57, 177, 79, 131, 68, 68, 137, 67, 204, 165, 97, 44,
        105, 187, 154, 73, 200, 187, 110, 133, 203, 117, 203, 179, 240, 75, 8, 19, 1, 192, 141,
        254, 218, 178, 42, 72, 221, 245, 14, 227, 112, 78, 158, 2, 72, 69, 27, 79, 244, 139, 114,
        191, 191, 100, 164, 128, 174, 123, 57, 82, 4, 221, 17, 98, 76, 234, 39, 150, 107, 218, 142,
        238, 146, 178, 34, 211, 252, 226, 188, 128, 139, 219, 255, 248, 132, 8, 2, 140, 22, 2, 205,
        252, 72, 246, 97, 10, 31, 101, 203, 77, 53, 68, 91, 146, 58, 72, 92, 244, 182, 183, 136,
        85, 30, 66, 92, 67, 26, 47, 36, 59, 166, 199, 144, 114, 86, 246, 172, 249, 218, 82, 44,
        227, 17, 226, 64, 229, 36, 148, 236, 154, 186, 245, 146, 146, 18, 205, 245, 96, 62, 6, 88,
        137, 18, 103, 177, 92, 200, 84, 82, 55, 52, 142, 145, 183, 37, 15, 162, 232, 22, 103, 208,
        151, 65, 2, 100, 58, 81, 31, 43, 70, 67, 73, 107, 190, 169, 224, 107, 73, 179, 152, 74, 8,
        195, 120, 134, 78, 53, 171, 139, 226, 76, 223, 182, 23, 143, 30, 251, 52, 196, 96, 147, 60,
        10, 37, 242, 214, 156, 187, 100, 132, 140, 181, 232, 44, 143, 104, 189, 16, 2, 84, 254, 48,
        27, 73, 26, 2, 216, 145, 114, 74, 234, 167, 246, 155, 178, 140, 239, 18, 130, 44, 213, 125,
        34, 61, 193, 97, 95, 242, 90, 249, 174, 186, 217, 194, 20, 220, 17, 226, 68, 233, 38, 86,
        12, 10, 162, 241, 146, 146, 26, 210, 249, 226, 61, 6, 56, 130, 18, 231, 201, 102, 210, 79,
        209, 150, 252, 141, 146, 55, 37, 39, 168, 227, 149, 199, 168, 148, 17, 6, 99, 197, 0, 237,
        177, 164, 76, 146, 189, 170, 238, 86, 156, 145, 57, 4, 128, 143, 57, 8, 197, 43, 54, 179,
        195, 214, 75, 72, 43, 35, 211, 132, 122, 25, 226, 28, 75, 30, 101, 83, 17, 85, 76, 92, 146,
        78, 69, 219, 212, 78, 107, 166, 91, 31, 162, 80, 65, 152, 142, 52, 79, 226, 211, 144, 242,
        82, 240, 169, 55, 187, 50, 112, 234, 18, 130, 44, 220, 32, 147, 13, 186, 230, 252, 146,
        247, 237, 127, 222, 201, 191, 77, 145, 22, 36, 79, 2, 125, 112, 184, 167, 238, 249, 37, 34,
        96, 250, 160, 255, 248, 132, 8, 3, 139, 22, 15, 113, 15, 211, 13, 147, 10, 55, 204, 35,
        252, 75, 31, 165, 219, 97, 45, 65, 219, 146, 46, 72, 221, 52, 214, 203, 130, 83, 30, 34,
        76, 69, 154, 47, 164, 59, 138, 198, 191, 228, 197, 237, 91, 244, 115, 196, 81, 188, 36, 4,
        129, 210, 73, 171, 24, 117, 109, 227, 37, 36, 61, 155, 241, 193, 251, 12, 129, 14, 37, 15,
        130, 193, 156, 164, 163, 238, 9, 33, 35, 238, 58, 55, 77, 140, 178, 204, 245, 18, 194, 20,
        202, 118, 32, 126, 54, 100, 134, 146, 183, 149, 89, 198, 214, 18, 135, 48, 145, 17, 231, 1,
        22, 157, 103, 214, 119, 236, 145, 144, 150, 31, 155, 16, 249, 52, 68, 56, 151, 60, 10, 149,
        242, 190, 153, 186, 36, 156, 138, 183, 40, 92, 175, 84, 187, 63, 68, 177, 254, 97, 183,
        209, 191, 219, 82, 69, 201, 27, 186, 161, 220, 237, 138, 19, 173, 4, 168, 139, 54, 31, 233,
        54, 237, 125, 127, 73, 75, 250, 188, 236, 101, 72, 19, 112, 70, 9, 35, 172, 158, 89, 46,
        170, 107, 182, 73, 200, 171, 79, 241, 140, 242, 152, 66, 12, 74, 31, 133, 203, 77, 53, 68,
        91, 114, 62, 71, 221, 20, 182, 183, 136, 85, 30, 66, 84, 68, 26, 15, 68, 51, 166, 198, 144,
        146, 82, 248, 172, 121, 218, 50, 48, 226, 17, 226, 72, 227, 66, 77, 76, 198, 172, 111, 57,
        43, 33, 44, 175, 134, 17, 218, 102, 8, 113, 42, 123, 21, 204, 133, 69, 35, 114, 200, 233,
        33, 111, 209, 122, 30, 129, 102, 125, 9, 65, 12, 98, 186, 80, 223, 59, 70, 66, 201, 91,
        202, 168, 224, 107, 137, 131, 160, 74, 8, 179, 124, 134, 77, 181, 43, 139, 230, 76, 95,
        214, 31, 131, 24, 251, 53, 132, 56, 151, 59, 74, 85, 234, 214, 125, 144, 255, 248, 132, 8,
        4, 158, 22, 250, 124, 0, 241, 7, 61, 10, 8, 171, 98, 129, 202, 119, 75, 211, 240, 76, 31,
        229, 235, 117, 37, 64, 90, 242, 50, 72, 221, 148, 230, 223, 120, 81, 157, 226, 72, 70, 154,
        143, 196, 123, 142, 190, 144, 50, 86, 251, 174, 58, 217, 162, 24, 219, 18, 2, 64, 234, 38,
        86, 12, 10, 162, 241, 146, 82, 34, 210, 249, 225, 252, 198, 56, 131, 18, 231, 185, 108,
        209, 79, 209, 150, 244, 142, 193, 33, 115, 82, 26, 190, 65, 92, 122, 9, 81, 14, 102, 188,
        16, 78, 219, 34, 67, 201, 43, 222, 174, 229, 105, 201, 19, 140, 72, 136, 227, 148, 140, 82,
        179, 171, 11, 222, 74, 200, 75, 27, 213, 133, 121, 26, 2, 20, 76, 30, 101, 83, 17, 85, 76,
        92, 146, 70, 70, 219, 212, 78, 103, 162, 91, 159, 98, 92, 64, 152, 142, 84, 87, 226, 210,
        145, 18, 82, 238, 169, 241, 121, 180, 38, 78, 193, 40, 34, 141, 210, 9, 46, 216, 175, 47,
        185, 43, 127, 215, 253, 220, 139, 248, 217, 17, 2, 92, 234, 40, 214, 235, 138, 126, 238,
        146, 114, 34, 216, 253, 100, 252, 101, 240, 129, 18, 199, 225, 118, 219, 77, 80, 54, 204,
        143, 145, 247, 85, 53, 177, 223, 21, 39, 120, 147, 17, 166, 123, 233, 18, 226, 178, 47,
        217, 49, 124, 86, 157, 76, 249, 20, 134, 240, 142, 18, 103, 49, 42, 173, 98, 85, 151, 148,
        148, 144, 214, 119, 199, 5, 234, 50, 4, 64, 147, 62, 75, 6, 114, 146, 142, 184, 164, 116,
        143, 185, 40, 221, 55, 48, 176, 61, 196, 176, 132, 50, 221, 136, 47, 125, 155, 33, 36, 189,
        229, 86, 113, 181, 132, 153, 208, 35, 196, 129, 188, 70, 167, 218, 85, 157, 243, 37, 100,
        21, 137, 229, 195, 62, 141, 1, 16, 37, 128, 174, 229, 255, 248, 132, 8, 5, 153, 22, 241,
        135, 240, 3, 241, 39, 10, 43, 169, 155, 166, 73, 200, 155, 118, 132, 204, 118, 11, 163,
        244, 73, 136, 66, 253, 196, 143, 253, 90, 242, 34, 73, 221, 213, 14, 231, 108, 80, 157, 66,
        88, 69, 154, 196, 18, 73, 189, 93, 200, 9, 41, 126, 215, 157, 172, 177, 4, 108, 9, 1, 32,
        118, 19, 171, 85, 237, 75, 118, 73, 73, 19, 106, 126, 49, 126, 35, 20, 64, 137, 83, 236,
        186, 105, 34, 98, 137, 182, 228, 108, 145, 186, 41, 109, 111, 16, 170, 60, 68, 176, 135,
        52, 94, 136, 87, 61, 141, 33, 100, 165, 237, 90, 115, 116, 100, 97, 194, 36, 68, 113, 206,
        73, 41, 152, 245, 117, 235, 37, 36, 53, 145, 240, 193, 59, 76, 225, 10, 37, 143, 82, 185,
        146, 166, 165, 46, 57, 31, 35, 238, 10, 47, 65, 206, 44, 207, 177, 40, 33, 12, 135, 66, 27,
        231, 104, 96, 134, 146, 151, 165, 75, 195, 216, 18, 167, 80, 148, 17, 71, 1, 12, 155, 106,
        87, 23, 204, 150, 144, 22, 23, 139, 26, 251, 53, 68, 64, 150, 59, 138, 85, 234, 218, 154,
        186, 228, 164, 137, 182, 104, 28, 159, 108, 189, 63, 68, 193, 252, 95, 55, 18, 20, 13, 175,
        34, 164, 157, 217, 78, 109, 247, 133, 25, 220, 36, 196, 97, 170, 252, 71, 56, 44, 27, 254,
        75, 95, 56, 93, 245, 115, 68, 49, 180, 36, 68, 121, 214, 76, 172, 24, 53, 45, 231, 36, 164,
        61, 165, 245, 195, 121, 140, 97, 8, 37, 143, 146, 209, 162, 158, 162, 174, 25, 23, 36, 238,
        58, 79, 83, 198, 43, 143, 81, 42, 33, 140, 231, 122, 17, 221, 100, 72, 89, 43, 122, 213,
        220, 205, 65, 34, 113, 9, 33, 28, 113, 145, 234, 54, 101, 97, 124, 73, 89, 7, 99, 123, 48,
        192, 139, 151, 255, 248, 132, 8, 6, 144, 22, 8, 15, 1, 223, 251, 95, 10, 9, 83, 212, 169,
        99, 43, 41, 91, 154, 72, 200, 203, 130, 133, 207, 245, 75, 99, 232, 76, 8, 3, 21, 200, 136,
        252, 90, 146, 26, 74, 93, 245, 62, 239, 98, 78, 29, 66, 84, 68, 155, 196, 18, 93, 179, 92,
        223, 178, 82, 64, 215, 158, 12, 147, 248, 216, 17, 34, 88, 236, 40, 23, 75, 154, 126, 238,
        146, 18, 54, 212, 255, 99, 187, 166, 17, 254, 130, 88, 252, 47, 154, 233, 122, 6, 219, 145,
        178, 62, 235, 166, 182, 59, 242, 152, 241, 18, 130, 36, 211, 124, 162, 92, 150, 20, 131,
        146, 151, 205, 111, 208, 206, 17, 71, 0, 140, 18, 103, 57, 42, 173, 98, 85, 151, 140, 149,
        144, 182, 127, 195, 11, 237, 50, 4, 32, 151, 61, 203, 22, 106, 138, 143, 184, 100, 124,
        142, 185, 104, 221, 47, 40, 176, 62, 4, 168, 134, 50, 17, 222, 131, 247, 89, 242, 14, 74,
        222, 149, 103, 19, 80, 74, 29, 34, 60, 71, 155, 228, 106, 121, 161, 89, 223, 82, 86, 64,
        88, 254, 92, 75, 216, 211, 16, 194, 92, 240, 42, 87, 234, 234, 102, 233, 146, 18, 58, 218,
        161, 114, 253, 98, 236, 251, 18, 194, 8, 192, 113, 35, 255, 118, 164, 138, 146, 119, 109,
        67, 187, 220, 19, 199, 104, 147, 17, 134, 203, 249, 42, 222, 194, 246, 254, 146, 183, 229,
        123, 217, 202, 16, 70, 208, 142, 18, 7, 105, 58, 181, 95, 84, 87, 116, 148, 145, 22, 175,
        223, 27, 227, 49, 4, 16, 148, 63, 75, 118, 178, 114, 133, 183, 164, 92, 146, 185, 233, 109,
        119, 12, 170, 60, 132, 168, 137, 51, 222, 136, 135, 85, 141, 32, 100, 189, 239, 88, 244,
        52, 132, 97, 192, 36, 132, 105, 210, 71, 170, 24, 213, 117, 237, 37, 32, 169, 148, 255,
        248, 100, 8, 7, 207, 235, 22, 13, 15, 15, 169, 15, 169, 10, 32, 126, 38, 88, 133, 18, 167,
        193, 90, 201, 83, 82, 151, 20, 144, 145, 215, 13, 21, 163, 232, 150, 103, 184, 152, 16, 70,
        75, 157, 7, 247, 179, 36, 68, 148, 188, 170, 142, 14, 180, 151, 59, 4, 112, 144, 55, 72,
        100, 235, 86, 183, 190, 164, 172, 130, 176, 60, 88, 183, 225, 168, 130, 36, 74, 158, 5, 18,
        253, 105, 78, 221, 50, 86, 68, 91, 84, 6, 87, 184, 94, 31, 226, 84, 255, 48, 27, 137, 63,
        245, 175, 34, 228, 157, 213, 79, 237, 119, 69, 25, 222, 36, 196, 89, 172, 251, 72, 56, 108,
        9, 1, 37, 111, 186, 227, 177, 155, 33, 141, 161, 30, 36, 142, 130, 113, 92, 190, 194, 162,
        241, 146, 82, 38, 208, 251, 97, 188, 198, 48, 131, 18, 231, 185, 110, 208, 79, 81, 87, 4,
        141, 145, 247, 61, 37, 169, 227, 149, 103, 184, 149, 16, 166, 115, 201, 0, 235, 178, 36,
        52, 148, 189, 170, 238, 94, 148, 148, 56, 4, 152, 141, 57, 8, 245, 27, 50, 177, 189, 36,
        204, 128, 178, 189, 24, 131, 121, 26, 34, 20, 74, 158, 197, 75, 25, 89, 74, 93, 18, 62, 70,
        219, 212, 70, 119, 166, 91, 31, 130, 80, 66, 24, 142, 84, 95, 214, 212, 144, 242, 78, 241,
        169, 55, 219, 34, 112, 234, 18, 66, 60, 216, 33, 83, 13, 154, 238, 251, 146, 183, 253, 129,
        220, 199, 144, 6, 160, 141, 18, 135, 104, 240, 59,
    ];

    struct Cutoff {
        data: Cursor<&'static [u8]>,
        bytes_read: Arc<AtomicUsize>,
        cancellation: bool,
    }

    impl Read for Cutoff {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            let n = out.len().min(7);
            let got = self.data.read(&mut out[..n])?;
            self.bytes_read.fetch_add(got, Relaxed);
            if got == 0 && self.cancellation {
                return Err(io::ErrorKind::ConnectionAborted.into());
            }
            Ok(got)
        }
    }

    #[test]
    fn decodes_and_emits_before_input_finishes() {
        let bytes_read = Arc::new(AtomicUsize::new(0));
        let input = Cutoff {
            data: Cursor::new(TONE),
            bytes_read: bytes_read.clone(),
            cancellation: false,
        };
        let frames = Cell::new(0);
        let non_silent = Cell::new(false);
        decode_flac(
            input,
            |info| {
                assert_eq!(
                    info,
                    FlacInfo {
                        sample_rate: 8000,
                        channels: 1,
                        total_frames: Some(2000)
                    }
                );
                assert!(bytes_read.load(Relaxed) < TONE.len());
                Ok(())
            },
            |pcm| {
                if frames.get() == 0 {
                    assert!(bytes_read.load(Relaxed) < TONE.len());
                }
                assert!(pcm.len() <= MAX_EMIT_FRAMES);
                non_silent.set(non_silent.get() || pcm.iter().any(|n| n.abs() > 0.01));
                frames.set(frames.get() + pcm.len());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(frames.get(), 2000);
        assert!(non_silent.get());
    }

    #[test]
    fn distinguishes_truncation_cancellation_and_non_flac() {
        let pass = |_| Ok(());
        assert!(matches!(
            decode_flac(Cursor::new(&TONE[..TONE.len() - 30]), pass, |_| Ok(())),
            Err(DecodeError::Truncated | DecodeError::InvalidFrame)
        ));
        let input = Cutoff {
            data: Cursor::new(&TONE[..TONE.len() - 30]),
            bytes_read: Arc::default(),
            cancellation: true,
        };
        assert_eq!(
            decode_flac(input, pass, |_| Ok(())),
            Err(DecodeError::Cancelled)
        );
        assert_eq!(
            decode_flac(Cursor::new(b"mp3!"), pass, |_| Ok(())),
            Err(DecodeError::NotFlac)
        );
    }

    #[test]
    fn seek_emits_exact_suffix_at_a_non_packet_boundary() {
        let proof = Cell::new(None);
        let mut full = Vec::new();
        decode_flac_at(
            Cursor::new(TONE),
            None,
            |_, id, start| {
                assert_eq!(start, 0);
                proof.set(id);
                Ok(())
            },
            |pcm| {
                full.extend_from_slice(pcm);
                Ok(())
            },
        )
        .unwrap();
        let id = proof.get().unwrap();
        assert_eq!(id.max_seek_ms(), 249);
        assert!(matches!(id.seek(250), Err(DecodeError::SeekOutside)));
        let mut suffix = Vec::new();
        let start = 584;
        decode_flac_at(
            Cursor::new(TONE),
            Some(id.seek(73).unwrap()),
            |_, second, frame| {
                assert_eq!(second, Some(id));
                assert_eq!(frame, start);
                Ok(())
            },
            |pcm| {
                suffix.extend_from_slice(pcm);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(&full[start as usize..], suffix);
    }

    #[test]
    fn seek_rejects_changed_or_unverifiable_stream_before_pcm() {
        let (prefix, info) = header(&mut Cursor::new(TONE)).unwrap();
        let proof = identity(&prefix, info).unwrap();
        let never = |_, _, _| panic!("unexpected PCM readiness");
        let no_pcm = |_: &[f32]| panic!("seek emitted unverified PCM");
        let mut changed = TONE.to_vec();
        changed[26] ^= 0x01;
        assert_eq!(
            decode_flac_at(
                Cursor::new(changed.clone()),
                Some(proof.seek(73).unwrap()),
                never,
                no_pcm
            ),
            Err(DecodeError::SeekChanged)
        );
        changed[26..42].fill(0);
        assert_eq!(
            decode_flac_at(
                Cursor::new(changed),
                Some(proof.seek(73).unwrap()),
                never,
                no_pcm
            ),
            Err(DecodeError::SeekChanged)
        );
    }

    #[test]
    fn seek_scan_limit_rejects_more_input_until_target_is_reached() {
        let remaining = Arc::new(AtomicUsize::new(3));
        let mut input = ScanBudget {
            inner: Cursor::new(TONE),
            seek_remaining: Some(remaining.clone()),
        };
        let mut bytes = [0; 5];
        assert_eq!(input.read(&mut bytes).unwrap(), 3);
        assert_eq!(
            input.read(&mut bytes).unwrap_err().kind(),
            io::ErrorKind::FileTooLarge
        );
        remaining.store(usize::MAX, Relaxed);
        assert_eq!(input.read(&mut bytes).unwrap(), 5);
        assert_eq!(&bytes, &TONE[3..8]);
    }

    #[test]
    fn checks_digest_and_does_not_claim_unverifiable_eof() {
        let mut stream = TONE.to_vec();
        // STREAMINFO may omit the sample count. With the original digest
        // intact, the worker can still certify complete decoded content.
        stream[21] &= 0xf0;
        stream[22..26].fill(0);
        decode_flac(Cursor::new(stream.clone()), |_| Ok(()), |_| Ok(())).unwrap();
        stream[26] ^= 0x01;
        assert_eq!(
            decode_flac(Cursor::new(stream.clone()), |_| Ok(()), |_| Ok(())),
            Err(DecodeError::InvalidFrame)
        );
        stream[26..42].fill(0);
        assert_eq!(
            decode_flac(Cursor::new(stream), |_| Ok(()), |_| Ok(())),
            Err(DecodeError::UnverifiedEnd)
        );
    }

    #[test]
    fn refuses_oversize_claimed_metadata_without_allocating() {
        let mut input = TONE[..42].to_vec();
        input[4] &= 0x7f;
        input.extend_from_slice(&[0x81, 0xff, 0xff, 0xff]);
        assert_eq!(
            decode_flac(Cursor::new(input), |_| Ok(()), |_| Ok(())),
            Err(DecodeError::InputLimit)
        );
    }
}
