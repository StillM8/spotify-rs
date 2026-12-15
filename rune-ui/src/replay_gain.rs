//! ReplayGain for existing tags on native, local FLAC files.
//!
//! Only metadata is inspected (RFC 9639, §§ 8.1 and 8.6). The reported peaks
//! bound this adjustment, not later EQ, fades, mixing, oversampling, or output.

use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::Path,
};

const MAX_METADATA_BYTES: u64 = 64 * 1024 * 1024;
const MAX_BLOCKS: usize = 128;
const MAX_COMMENT_BYTES: usize = 1024 * 1024;
const MAX_FIELDS: usize = 8192;
const MAX_BOOST_DB: f64 = 12.0;
const MAX_PEAK_RATIO: f64 = 16.0;

#[derive(Debug, Clone, Copy, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Mode {
    #[default]
    Off,
    Track,
    Album,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Tags {
    track_gain: Field,
    track_peak: Field,
    album_gain: Field,
    album_peak: Field,
}

#[derive(Debug, Clone, Copy, Default)]
enum Field {
    #[default]
    Absent,
    Value(f64),
    Unusable,
}

impl Field {
    fn insert(&mut self, value: Option<f64>) {
        *self = match (*self, value) {
            (Self::Absent, Some(new)) => Self::Value(new),
            (Self::Value(old), Some(new)) if old == new => Self::Value(old),
            // Neither the order of comments nor a later good duplicate should
            // decide what to trust when another value was different or invalid.
            _ => Self::Unusable,
        };
    }
}

impl Tags {
    pub(crate) fn multiplier(self, mode: Mode) -> f32 {
        let (gain, peak) = match mode {
            Mode::Off => return 1.0,
            Mode::Album if matches!(self.album_gain, Field::Value(_)) => {
                (self.album_gain, self.album_peak)
            }
            // Use the Track pair together. Never borrow one track's peak to
            // independently adjust an album gain and alter its track balance.
            Mode::Album | Mode::Track => (self.track_gain, self.track_peak),
        };
        let Field::Value(db) = gain else {
            return 1.0;
        };
        let desired = 10_f64.powf(db.min(MAX_BOOST_DB) / 20.0);
        let ceiling = match peak {
            Field::Value(peak) => 1.0 / peak,
            _ => 1.0,
        };
        let rounded = desired.min(ceiling) as f32;
        if f64::from(rounded) > ceiling {
            // The f32 conversion must not round a peak-limited gain upwards.
            return f32::from_bits(rounded.to_bits() - 1);
        }
        rounded
    }
}

/// Convenience reader for a local path. The playback worker can instead reuse
/// its already-open, verified descriptor and avoid a second file open.
#[allow(dead_code)]
pub(crate) fn read_flac(path: &Path) -> Tags {
    if fs::metadata(path).is_ok_and(|meta| meta.is_file())
        && let Ok(mut file) = File::open(path)
    {
        return read_flac_file(&mut file);
    }
    Tags::default()
}

/// Reads an already-open regular file and restores the caller's cursor.
pub(crate) fn read_flac_file(file: &mut File) -> Tags {
    let Ok(meta) = file.metadata() else {
        return Tags::default();
    };
    if !meta.is_file() {
        return Tags::default();
    }
    let Ok(original_position) = file.stream_position() else {
        return Tags::default();
    };
    let tags = file
        .seek(SeekFrom::Start(0))
        .ok()
        .and_then(|_| read_metadata(file, meta.len()));
    if file.seek(SeekFrom::Start(original_position)).is_err() {
        return Tags::default();
    }
    tags.unwrap_or_default()
}

fn read_metadata(file: &mut (impl Read + Seek), file_len: u64) -> Option<Tags> {
    let mut marker = [0; 4];
    file.read_exact(&mut marker).ok()?;
    if marker != *b"fLaC" {
        return None;
    }
    let mut parsed = None;
    let mut position = 4;
    for index in 0..MAX_BLOCKS {
        let mut header = [0; 4];
        file.read_exact(&mut header).ok()?;
        let block_type = header[0] & 0x7f;
        let block_len = u32::from_be_bytes([0, header[1], header[2], header[3]]) as usize;

        if (index == 0 && (block_type != 0 || block_len != 34))
            || (index != 0 && block_type == 0)
            || block_type == 127
        {
            return None;
        }
        position += 4 + block_len as u64;
        if position > file_len || position > MAX_METADATA_BYTES {
            return None;
        }

        if block_type == 4 {
            if parsed.is_some() || block_len > MAX_COMMENT_BYTES {
                return None;
            }
            let mut payload = vec![0; block_len];
            file.read_exact(&mut payload).ok()?;
            parsed = Some(read_comments(&payload)?);
        } else {
            // Skip pictures, padding, and other blocks without allocating or
            // inspecting them. Header bounds above prevent seeking past EOF.
            file.seek(SeekFrom::Start(position)).ok()?;
        }

        if header[0] & 0x80 != 0 {
            return parsed;
        }
    }
    None
}

fn read_comments(mut remaining: &[u8]) -> Option<Tags> {
    std::str::from_utf8(sized_field(&mut remaining)?).ok()?;
    let count = read_len(&mut remaining)?;
    if count > MAX_FIELDS || count > remaining.len() / 4 {
        return None;
    }
    let mut tags = Tags::default();
    for _ in 0..count {
        let bytes = sized_field(&mut remaining)?;
        // Compare the raw ASCII name first. If it's one of our fields, a
        // malformed value (including invalid UTF-8) invalidates that key only.
        let Some(eq) = bytes.iter().position(|&byte| byte == b'=') else {
            continue;
        };
        let (name, value) = (&bytes[..eq], &bytes[eq + 1..]);
        let gain = name.eq_ignore_ascii_case(b"REPLAYGAIN_TRACK_GAIN");
        let album_gain = name.eq_ignore_ascii_case(b"REPLAYGAIN_ALBUM_GAIN");
        if gain {
            tags.track_gain.insert(parse_gain(value));
        } else if album_gain {
            tags.album_gain.insert(parse_gain(value));
        } else if name.eq_ignore_ascii_case(b"REPLAYGAIN_TRACK_PEAK") {
            tags.track_peak.insert(parse_peak(value));
        } else if name.eq_ignore_ascii_case(b"REPLAYGAIN_ALBUM_PEAK") {
            tags.album_peak.insert(parse_peak(value));
        }
    }
    remaining.is_empty().then_some(tags)
}

fn read_len(remaining: &mut &[u8]) -> Option<usize> {
    let (len, rest) = remaining.split_at_checked(4)?;
    *remaining = rest;
    usize::try_from(u32::from_le_bytes(len.try_into().ok()?)).ok()
}

fn sized_field<'a>(remaining: &mut &'a [u8]) -> Option<&'a [u8]> {
    let len = read_len(remaining)?;
    let (field, rest) = remaining.split_at_checked(len)?;
    *remaining = rest;
    Some(field)
}

fn parse_gain(raw: &[u8]) -> Option<f64> {
    let raw = short_ascii(raw)?.trim_ascii();
    let suffix = raw.get(raw.len().checked_sub(2)?..)?;
    if !suffix.eq_ignore_ascii_case("dB") {
        return None;
    }
    let number = raw[..raw.len() - 2].trim_ascii_end();
    let db = parse_decimal(number)?;
    // Do not let bogus metadata mute or amplify by extreme exponents.
    (-100.0..=100.0).contains(&db).then_some(db)
}

fn parse_peak(raw: &[u8]) -> Option<f64> {
    let peak = parse_decimal(short_ascii(raw)?.trim_ascii())?;
    // Larger-than-full-scale peaks are valid. Zero (even for silence) and
    // extreme values tell us nothing useful for bounding a positive gain.
    (peak > 0.0 && peak <= MAX_PEAK_RATIO).then_some(peak)
}

fn short_ascii(raw: &[u8]) -> Option<&str> {
    if raw.len() > 48 || !raw.is_ascii() {
        return None;
    }
    std::str::from_utf8(raw).ok()
}

fn parse_decimal(raw: &str) -> Option<f64> {
    let unsigned = raw.strip_prefix(['+', '-']).unwrap_or(raw);
    let (whole, fractional) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    if (whole.is_empty() && fractional.is_empty())
        || !whole
            .bytes()
            .chain(fractional.bytes())
            .all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    raw.parse::<f64>().ok().filter(|number| number.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn append_block(file: &mut Vec<u8>, kind: u8, body: &[u8]) {
        file.push(kind);
        file.extend(&(body.len() as u32).to_be_bytes()[1..]);
        file.extend(body);
    }

    fn flac_header() -> Vec<u8> {
        let mut file = b"fLaC".to_vec();
        append_block(&mut file, 0, &[0; 34]);
        file
    }

    fn comment(fields: &[&[u8]]) -> Vec<u8> {
        let mut block = 4_u32.to_le_bytes().to_vec();
        block.extend(b"test");
        block.extend((fields.len() as u32).to_le_bytes());
        for field in fields {
            block.extend((field.len() as u32).to_le_bytes());
            block.extend(*field);
        }
        block
    }

    fn parse(file: Vec<u8>) -> Option<Tags> {
        let len = file.len() as u64;
        read_metadata(&mut Cursor::new(file), len)
    }

    fn test_tags(fields: &[&[u8]]) -> Tags {
        let mut file = flac_header();
        append_block(&mut file, 6, &[0; 100]);
        append_block(&mut file, 0x84, &comment(fields));
        // Fake audio follows as sentry; the test must not require audio frames.
        file.extend(b"not used");
        parse(file).unwrap()
    }

    fn near(actual: f32, expected: f32) {
        assert!((actual - expected).abs() < 0.000_01, "{actual} != {expected}");
    }

    #[test]
    fn accepts_spec_names_case_insensitively_and_caps_clipping() {
        let tags = test_tags(&[
            b"TITLE=not a gain",
            b"replaygain_Track_gain= +6.00 dB",
            b"REPLAYGAIN_TRACK_PEAK=.800000",
            b"REPLAYGAIN_ALBUM_GAIN=+10.00 dB",
            b"REPLAYGAIN_ALBUM_PEAK=0.9",
        ]);
        assert_eq!(tags.multiplier(Mode::Off), 1.0);
        near(tags.multiplier(Mode::Track), 1.25);
        near(tags.multiplier(Mode::Album), 1.111_111);
        assert!(f64::from(tags.multiplier(Mode::Album)) * 0.9 <= 1.0);
    }

    #[test]
    fn album_uses_common_album_peak_and_falls_back_as_a_pair() {
        let first = test_tags(&[
            b"REPLAYGAIN_ALBUM_GAIN=+10 dB",
            b"REPLAYGAIN_ALBUM_PEAK=1.1",
            b"REPLAYGAIN_TRACK_PEAK=0.5",
        ]);
        let second = test_tags(&[
            b"REPLAYGAIN_ALBUM_GAIN=+10 dB",
            b"REPLAYGAIN_ALBUM_PEAK=1.1",
            b"REPLAYGAIN_TRACK_PEAK=0.8",
        ]);
        near(first.multiplier(Mode::Album), 1.0 / 1.1);
        assert_eq!(first.multiplier(Mode::Album), second.multiplier(Mode::Album));
        let tags = test_tags(&[
            b"REPLAYGAIN_TRACK_GAIN=+6 dB",
            b"REPLAYGAIN_TRACK_PEAK=0.8",
            b"REPLAYGAIN_ALBUM_GAIN=bad",
            b"REPLAYGAIN_ALBUM_PEAK=1.1",
        ]);
        near(tags.multiplier(Mode::Album), 1.25);
    }

    #[test]
    fn no_peak_no_boost_but_attenuation_still_works() {
        let tags = test_tags(&[
            b"REPLAYGAIN_TRACK_GAIN=-6.00 dB",
            b"REPLAYGAIN_TRACK_PEAK=0",
            b"REPLAYGAIN_ALBUM_GAIN=+10.00 dB",
        ]);
        near(tags.multiplier(Mode::Track), 0.501_187);
        assert_eq!(tags.multiplier(Mode::Album), 1.0);
        let tags = test_tags(&[
            b"REPLAYGAIN_TRACK_GAIN=+6 dB",
            b"REPLAYGAIN_TRACK_PEAK=0.8",
            b"REPLAYGAIN_ALBUM_GAIN=+10 dB",
        ]);
        assert_eq!(tags.multiplier(Mode::Album), 1.0);
        let tags = test_tags(&[b"REPLAYGAIN_TRACK_PEAK=1.3"]);
        assert_eq!(tags.multiplier(Mode::Track), 1.0);
    }

    #[test]
    fn limits_boost_even_if_a_very_low_peak_claims_headroom() {
        let tags = test_tags(&[
            b"REPLAYGAIN_TRACK_GAIN=+100 dB",
            b"REPLAYGAIN_TRACK_PEAK=0.00001",
            b"REPLAYGAIN_ALBUM_GAIN=+6 dB",
            b"REPLAYGAIN_ALBUM_PEAK=16.01",
        ]);
        near(tags.multiplier(Mode::Track), 3.981_072);
        assert_eq!(tags.multiplier(Mode::Album), 1.0);
    }

    #[test]
    fn rejects_conflicting_and_malformed_recognized_fields() {
        let tags = test_tags(&[
            b"REPLAYGAIN_TRACK_GAIN=+6 dB",
            b"replaygain_track_gain=6.00 db",
            b"REPLAYGAIN_TRACK_PEAK=0.6",
            b"replaygain_track_peak=0.8",
            b"REPLAYGAIN_ALBUM_GAIN=-6 db",
            b"REPLAYGAIN_ALBUM_GAIN=NaN dB",
            b"REPLAYGAIN_ALBUM_GAIN=-6 db",
        ]);
        assert!(matches!(tags.track_gain, Field::Value(6.0)));
        assert!(matches!(tags.track_peak, Field::Unusable));
        assert!(matches!(tags.album_gain, Field::Unusable));
        assert_eq!(tags.multiplier(Mode::Track), 1.0);
        assert_eq!(tags.multiplier(Mode::Album), 1.0);
        for invalid in [
            b"5.0".as_slice(),
            b"1e2 dB",
            b"+999 dB",
            b"\xff dB",
            b"inf dB",
            b"1.2.3 dB",
        ] {
            assert!(parse_gain(invalid).is_none());
        }
        for invalid in [b"-1".as_slice(), b"-0", b"NaN", b"1 dB", b"\xff"] {
            assert!(parse_peak(invalid).is_none());
        }
    }

    #[test]
    fn rejects_incomplete_wrong_or_duplicate_blocks() {
        for bad in [b"OggS".as_slice(), b"fLaC", b"fLaC\x84\0\0\x08"] {
            assert!(parse(bad.to_vec()).is_none());
        }
        let mut file = flac_header();
        append_block(&mut file, 4, &comment(&[b"REPLAYGAIN_TRACK_GAIN=-6 dB"]));
        let mut truncated = file.clone();
        truncated.extend([0x81, 0, 0, 255]);
        assert!(parse(truncated).is_none());
        append_block(&mut file, 0x84, &comment(&[]));
        assert!(parse(file).is_none());
    }

    #[test]
    fn limits_comment_block_fields_and_metadata_walk() {
        let mut file = flac_header();
        append_block(&mut file, 0x84, &vec![0; MAX_COMMENT_BYTES + 1]);
        assert!(parse(file).is_none());

        let mut payload = 0_u32.to_le_bytes().to_vec();
        payload.extend(((MAX_FIELDS + 1) as u32).to_le_bytes());
        payload.resize(8 + (MAX_FIELDS + 1) * 4, 0);
        assert!(read_comments(&payload).is_none());
        let mut malformed = comment(&[b"REPLAYGAIN_TRACK_GAIN=-6 dB"]);
        malformed.extend(b"extra");
        assert!(read_comments(&malformed).is_none());
        assert!(read_comments(&[0xff, 0xff, 0xff, 0xff]).is_none());

        let mut file = flac_header();
        for _ in 0..MAX_BLOCKS - 1 {
            append_block(&mut file, 1, &[]);
        }
        append_block(&mut file, 0x84, &comment(&[b"REPLAYGAIN_TRACK_GAIN=-6 dB"]));
        assert!(parse(file).is_none());
    }
}
