//! Profile-scoped, non-secret UI and playback preferences.

use crate::replay_gain::Mode as ReplayGainMode;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
};
use url::Url;

const VERSION: u32 = 1;
const FILE: &str = "preferences.json";
const MAX_FILE_BYTES: usize = 16 * 1024;
pub const MAX_CROSSFADE_SECONDS: u8 = 12;
pub const ZOOM_STEPS: [u8; 4] = [85, 100, 115, 130];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    English,
    Spanish,
}

impl Language {
    pub fn tr<'a>(self, english: &'a str, spanish: &'a str) -> &'a str {
        match self {
            Self::English => english,
            Self::Spanish => spanish,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bitrate {
    #[default]
    Auto,
    Normal,
    High,
    VeryHigh,
}

impl Bitrate {
    /// Auto uses the native client's default; this is not network-adaptive streaming.
    pub const fn kbps(self) -> u16 {
        match self {
            Self::Normal => 96,
            Self::Auto | Self::High => 160,
            Self::VeryHigh => 320,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EqualizerPreset {
    #[default]
    Flat,
    Warm,
    Bright,
    Vocal,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryDisplay {
    #[default]
    Covers,
    List,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartupPage {
    #[default]
    Home,
    Local,
    Catalog,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowMode {
    Compact,
    #[default]
    Standard,
    Wide,
}

impl WindowMode {
    /// Initial window size in logical points; the operating system may clamp it to the display.
    pub const fn dimensions(self) -> (f32, f32) {
        match self {
            Self::Compact => (900., 650.),
            Self::Standard => (1140., 760.),
            Self::Wide => (1440., 900.),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionMode {
    Standard,
    Gapless,
    Crossfade,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Preferences {
    pub language: Language,
    pub autoplay: bool,
    pub replay_gain: ReplayGainMode,
    pub crossfade_seconds: u8,
    // None preserves the meaning of existing profiles without migrating unrelated preferences.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transition_mode: Option<TransitionMode>,
    pub shuffle_on_library: bool,
    pub bitrate: Bitrate,
    pub equalizer: EqualizerPreset,
    pub lossless_bypass: bool,
    pub library_display: LibraryDisplay,
    pub library_sidebar_open: bool,
    pub animated_art: bool,
    pub zoom_percent: u8,
    pub startup_page: StartupPage,
    pub window_mode: WindowMode,
    pub proxy_url: Option<String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            language: Language::English,
            autoplay: true,
            replay_gain: ReplayGainMode::Off,
            crossfade_seconds: 0,
            transition_mode: None,
            shuffle_on_library: false,
            bitrate: Bitrate::Auto,
            equalizer: EqualizerPreset::Flat,
            lossless_bypass: true,
            library_display: LibraryDisplay::Covers,
            library_sidebar_open: true,
            animated_art: true,
            zoom_percent: 100,
            startup_page: StartupPage::Home,
            window_mode: WindowMode::Standard,
            proxy_url: None,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u32,
    settings: Preferences,
}

impl Preferences {
    pub fn load_in(dir: &Path) -> Result<Self, String> {
        let path = dir.join(FILE);
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(_) => return Err("Could not open the profile preferences.".into()),
            Ok(m) if !m.is_file() || m.len() > MAX_FILE_BYTES as u64 => {
                return Err("The profile preferences are not a supported file.".into());
            }
            Ok(_) => {}
        }
        let file = File::open(path).map_err(|_| "Could not open the profile preferences.")?;
        let mut bytes = Vec::new();
        file.take(MAX_FILE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "Could not read the profile preferences.")?;
        if bytes.len() > MAX_FILE_BYTES {
            return Err("The profile preferences file is too large.".into());
        }
        let mut document: Document = serde_json::from_slice(&bytes)
            .map_err(|_| "The profile preferences file is invalid.")?;
        if document.version != VERSION {
            return Err("This preferences version is not supported.".into());
        }
        document.settings.normalize()?;
        Ok(document.settings)
    }

    pub fn save_in(&self, dir: &Path) -> Result<(), String> {
        let mut settings = self.clone();
        settings.normalize()?;
        let bytes = serde_json::to_vec_pretty(&Document {
            version: VERSION,
            settings,
        })
        .map_err(|_| "Could not encode the profile preferences.")?;
        fs::create_dir_all(dir).map_err(|_| "Could not create the profile folder.")?;
        let mut draft =
            tempfile::NamedTempFile::new_in(dir).map_err(|_| "Could not stage the preferences.")?;
        draft
            .as_file_mut()
            .write_all(&bytes)
            .and_then(|_| draft.as_file().sync_all())
            .map_err(|_| "Could not write the profile preferences.")?;
        draft
            .persist(dir.join(FILE))
            .map_err(|_| "Could not save the profile preferences.")?;
        Ok(())
    }

    pub fn set_proxy(&mut self, raw: &str) -> Result<(), String> {
        self.proxy_url = proxy_address(raw)?;
        Ok(())
    }

    pub fn transition_mode(&self) -> TransitionMode {
        self.transition_mode
            .unwrap_or(if self.crossfade_seconds == 0 {
                TransitionMode::Standard
            } else {
                TransitionMode::Crossfade
            })
    }

    pub fn set_transition_mode(&mut self, mode: TransitionMode) {
        if mode == TransitionMode::Crossfade && self.crossfade_seconds == 0 {
            self.crossfade_seconds = 5;
        }
        self.transition_mode = Some(mode);
    }

    pub fn active_crossfade_seconds(&self) -> u8 {
        if self.transition_mode() == TransitionMode::Crossfade {
            // A newer document edited by hand may omit an explicit length.
            if self.crossfade_seconds == 0 {
                5
            } else {
                self.crossfade_seconds
            }
        } else {
            0
        }
    }

    pub fn zoom_factor(&self) -> f32 {
        f32::from(self.zoom_percent) / 100.0
    }

    fn normalize(&mut self) -> Result<(), String> {
        if self.crossfade_seconds > MAX_CROSSFADE_SECONDS {
            return Err("The saved crossfade length is unsupported.".into());
        }
        if !ZOOM_STEPS.contains(&self.zoom_percent) {
            return Err("The saved interface zoom is unsupported.".into());
        }
        self.proxy_url = self
            .proxy_url
            .as_deref()
            .map(proxy_address)
            .transpose()?
            .flatten();
        Ok(())
    }
}

fn proxy_address(raw: &str) -> Result<Option<String>, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let error = || {
        "Enter an HTTPS proxy host and optional port, without credentials, path, query, or fragment.".to_owned()
    };
    let authority = raw
        .strip_prefix("https://")
        .ok_or_else(error)?
        .split('/')
        .next()
        .unwrap_or_default();
    if raw.len() > 512
        || raw
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control() || ch == '\\')
        || authority.contains('@')
    {
        return Err(error());
    }
    let url = Url::parse(raw).map_err(|_| error())?;
    if url.scheme() != "https"
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port() == Some(0)
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(error());
    }
    // Do not accept obfuscated dot segments that only normalize to the root.
    if raw
        .split_once("://")
        .and_then(|(_, address)| address.split_once('/'))
        .is_some_and(|(_, path)| !path.is_empty())
    {
        return Err(error());
    }
    Ok(Some(url.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_profiles_keep_crossfade_off_and_range_is_bounded() {
        let previous: Preferences = serde_json::from_str(r#"{"autoplay":false}"#).unwrap();
        assert!(!previous.autoplay);
        assert_eq!(previous.crossfade_seconds, 0);
        let temp = tempfile::tempdir().unwrap();
        let mut preferences = previous;
        preferences.crossfade_seconds = 5;
        preferences.save_in(temp.path()).unwrap();
        assert_eq!(
            Preferences::load_in(temp.path()).unwrap().crossfade_seconds,
            5
        );
        preferences.crossfade_seconds = 13;
        assert!(preferences.save_in(temp.path()).is_err());
        assert_eq!(
            Preferences::load_in(temp.path()).unwrap().crossfade_seconds,
            5
        );
    }

    #[test]
    fn normalization_defaults_off_and_round_trips_snake_case() {
        let legacy: Preferences = serde_json::from_str(r#"{"autoplay":false}"#).unwrap();
        assert_eq!(legacy.replay_gain, ReplayGainMode::Off);
        let temp = tempfile::tempdir().unwrap();
        for (choice, value) in [
            (ReplayGainMode::Off, "off"),
            (ReplayGainMode::Track, "track"),
            (ReplayGainMode::Album, "album"),
        ] {
            let p = Preferences {
                replay_gain: choice,
                ..legacy.clone()
            };
            p.save_in(temp.path()).unwrap();
            let saved: serde_json::Value =
                serde_json::from_slice(&fs::read(temp.path().join(FILE)).unwrap()).unwrap();
            assert_eq!(saved["settings"]["replay_gain"], value);
            assert_eq!(Preferences::load_in(temp.path()).unwrap(), p);
        }
        assert!(serde_json::from_str::<Preferences>(r#"{"replay_gain":"unknown"}"#).is_err());
    }

    #[test]
    fn transitions_preserve_legacy_crossfade_and_remember_its_length() {
        use TransitionMode::*;
        let mut p: Preferences = serde_json::from_str(r#"{"crossfade_seconds":8}"#).unwrap();
        assert_eq!(p.transition_mode(), Crossfade);
        assert_eq!(p.active_crossfade_seconds(), 8);
        p.set_transition_mode(Gapless);
        assert_eq!(p.active_crossfade_seconds(), 0);
        let dir = tempfile::tempdir().unwrap();
        p.save_in(dir.path()).unwrap();
        let mut p = Preferences::load_in(dir.path()).unwrap();
        assert_eq!(p.transition_mode(), Gapless);
        p.set_transition_mode(Standard);
        assert_eq!(p.active_crossfade_seconds(), 0);
        p.set_transition_mode(Crossfade);
        assert_eq!(p.active_crossfade_seconds(), 8);
    }

    #[test]
    fn defaults_and_profile_isolation() {
        let dir = tempfile::tempdir().unwrap();
        let one = dir.path().join("one");
        let two = dir.path().join("two");
        assert_eq!(Preferences::load_in(&one).unwrap(), Preferences::default());
        let wanted = Preferences {
            language: Language::Spanish,
            autoplay: false,
            replay_gain: ReplayGainMode::Album,
            crossfade_seconds: 7,
            transition_mode: Some(TransitionMode::Gapless),
            shuffle_on_library: true,
            bitrate: Bitrate::VeryHigh,
            equalizer: EqualizerPreset::Vocal,
            lossless_bypass: false,
            library_display: LibraryDisplay::List,
            library_sidebar_open: false,
            animated_art: false,
            zoom_percent: 115,
            startup_page: StartupPage::Catalog,
            window_mode: WindowMode::Wide,
            proxy_url: Some("https://relay.example.test:8443/".into()),
        };
        wanted.save_in(&one).unwrap();
        assert_eq!(Preferences::load_in(&one).unwrap(), wanted);
        assert_eq!(Preferences::load_in(&two).unwrap(), Preferences::default());
        let mut next = wanted.clone();
        next.set_proxy("").unwrap();
        next.save_in(&one).unwrap();
        assert_eq!(Preferences::load_in(&one).unwrap(), next);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(one.join(FILE)).unwrap().permissions().mode() & 0o077,
                0
            );
        }
    }

    #[test]
    fn proxy_must_be_a_bare_https_origin() {
        let mut settings = Preferences::default();
        settings
            .set_proxy(" https://Relay.Example.Test:8443 ")
            .unwrap();
        assert_eq!(
            settings.proxy_url.as_deref(),
            Some("https://relay.example.test:8443/")
        );
        for bad in [
            "http://relay.test",
            "file:///etc/passwd",
            "socks5://relay.test",
            "https://id:secret@relay.test",
            "https://@relay.test",
            "https://relay.test?token=x",
            "https://relay.test/path",
            "https://relay.test/a/..",
            "https://relay.test/#fragment",
            "https://relay.test\\other",
            "https://relay.test:\t8443",
            "https://relay.test:0",
            "https:///",
        ] {
            assert!(settings.set_proxy(bad).is_err(), "{bad}");
        }
        assert_eq!(
            settings.proxy_url.as_deref(),
            Some("https://relay.example.test:8443/")
        );
        settings.set_proxy(" ").unwrap();
        assert_eq!(settings.proxy_url, None);
    }

    #[test]
    fn rejects_invalid_zoom_and_does_not_replace_good_file() {
        let dir = tempfile::tempdir().unwrap();
        Preferences::default().save_in(dir.path()).unwrap();
        let bad = Preferences {
            zoom_percent: 200,
            ..Default::default()
        };
        assert!(bad.save_in(dir.path()).is_err());
        assert_eq!(
            Preferences::load_in(dir.path()).unwrap(),
            Preferences::default()
        );
        std::fs::write(dir.path().join(FILE), r#"{"version":2,"settings":{}}"#).unwrap();
        assert!(Preferences::load_in(dir.path()).is_err());
    }
}
