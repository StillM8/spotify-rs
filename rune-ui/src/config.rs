//! Persisted settings and private, independent Spotify session caches.

use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use rspotify::Token;
use serde::{Deserialize, Serialize};

pub const DEFAULT_REDIRECT_URI: &str = "http://127.0.0.1:5588/login";

/// Embed only an app registration you control. No client secret is required for PKCE.
pub const BUILTIN_CLIENT_ID: &str = match option_env!("SPOTIFY_CLIENT_ID") {
    Some(id) => id,
    None => "",
};

// Migration: the legacy app used a shared registration which this project does not own.
pub const LEGACY_SHARED_CLIENT_ID: &str = "65b708073fc0480ea92a077233ca87bd";

pub fn usable_client_id(id: &str) -> bool {
    let id = id.trim();
    !id.is_empty() && id != LEGACY_SHARED_CLIENT_ID
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpotifyQuality {
    Low96,
    #[default]
    Standard160,
    High320,
}

impl SpotifyQuality {
    pub const fn kbps(self) -> u16 {
        match self {
            Self::Low96 => 96,
            Self::Standard160 => 160,
            Self::High320 => 320,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppConfig {
    pub client_id: String,
    pub redirect_uri: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            client_id: String::new(),
            redirect_uri: DEFAULT_REDIRECT_URI.to_string(),
        }
    }
}

impl AppConfig {
    fn config_dir() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("spotify-rs")
    }

    pub fn path_for(profile_dir: Option<&Path>) -> PathBuf {
        match profile_dir {
            Some(dir) => dir.join("spotify-config.json"),
            None => Self::config_dir().join("config.json"),
        }
    }

    pub fn token_cache_path_for(profile_dir: Option<&Path>) -> PathBuf {
        match profile_dir {
            Some(dir) => dir.join("spotify-token.json"),
            None => dirs::cache_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("spotify-rs")
                .join("token.json"),
        }
    }

    pub fn load() -> Self {
        Self::load_for(None)
    }

    pub fn load_for(profile_dir: Option<&Path>) -> Self {
        read_json(&Self::path_for(profile_dir), false)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    pub fn save_for(&self, profile_dir: Option<&Path>) -> Result<()> {
        write_private_json(&Self::path_for(profile_dir), self)
    }

    pub(crate) fn load_spotify_token(
        path: &Path,
        expected_client_id: &str,
        accept_legacy: bool,
    ) -> Result<Option<Token>> {
        let stored: Option<StoredToken> = read_json(path, true)?;
        Ok(stored.and_then(|stored| {
            let matches = stored
                .client_id
                .as_deref()
                .map_or(accept_legacy, |saved| saved == expected_client_id);
            matches.then_some(stored.token)
        }))
    }

    pub(crate) fn save_spotify_token(path: &Path, client_id: &str, token: &Token) -> Result<()> {
        write_private_json(
            path,
            &StoredToken {
                client_id: Some(client_id.to_owned()),
                token: token.clone(),
            },
        )
    }
}

#[derive(Serialize, Deserialize)]
struct StoredToken {
    #[serde(default)]
    client_id: Option<String>,
    // Legacy default profiles already use the same flat fields but omit client_id.
    #[serde(flatten)]
    token: Token,
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path, token: bool) -> Result<Option<T>> {
    let before = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    if !before.is_file() {
        bail!("Expected a regular Spotify settings file");
    }
    let file = File::open(path)?;
    let opened = file.metadata()?;
    if !opened.is_file() || opened.len() > 64 * 1024 {
        bail!("Invalid Spotify settings file");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if (before.dev(), before.ino()) != (opened.dev(), opened.ino()) {
            bail!("Spotify settings file changed while it was being opened");
        }
        // Old versions did not set modes on the default profile's cache; harden it on read.
        if token && opened.permissions().mode() & 0o777 != 0o600 {
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
    }
    #[cfg(not(unix))]
    let _ = token;
    let mut bytes = Vec::new();
    file.take(64 * 1024 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > 64 * 1024 {
        bail!("Invalid Spotify settings file");
    }
    Ok(Some(serde_json::from_slice(&bytes)?))
}

fn write_private_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Missing settings directory"))?;
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    // The profile ID and its directory are supplied only by the trusted application.
    builder.create(parent)?;
    if !fs::symlink_metadata(parent)?.is_dir() {
        bail!("Invalid Spotify settings directory");
    }
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tmp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    serde_json::to_writer(&mut tmp, value)?;
    tmp.write_all(b"\n")?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod profile_tests {
    use super::*;

    #[test]
    fn profile_settings_and_tokens_never_fall_back_to_another_profile() {
        let root = tempfile::tempdir().unwrap();
        let a = root.path().join("alpha");
        let b = root.path().join("beta");
        let cfg = AppConfig {
            client_id: "alpha-id".to_owned(),
            ..AppConfig::default()
        };
        cfg.save_for(Some(&a)).unwrap();
        let cache_a = AppConfig::token_cache_path_for(Some(&a));
        let cache_b = AppConfig::token_cache_path_for(Some(&b));
        let token = Token {
            refresh_token: Some("test-only-alpha-token".to_owned()),
            ..Token::default()
        };
        AppConfig::save_spotify_token(&cache_a, "alpha-id", &token).unwrap();
        assert_eq!(AppConfig::load_for(Some(&a)).client_id, "alpha-id");
        assert_eq!(AppConfig::load_for(Some(&b)).client_id, "");
        assert_eq!(
            AppConfig::load_spotify_token(&cache_a, "alpha-id", false)
                .unwrap()
                .unwrap()
                .refresh_token,
            token.refresh_token
        );
        assert!(
            AppConfig::load_spotify_token(&cache_b, "beta-id", false)
                .unwrap()
                .is_none()
        );
        assert_ne!(AppConfig::token_cache_path_for(None), cache_a);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&cache_a).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn client_id_binding_and_legacy_default_are_explicit() {
        let root = tempfile::tempdir().unwrap();
        let cache = root.path().join("token.json");
        let token = Token {
            refresh_token: Some("test-only-refresh".to_owned()),
            ..Token::default()
        };
        AppConfig::save_spotify_token(&cache, "one-app", &token).unwrap();
        assert!(
            AppConfig::load_spotify_token(&cache, "second-app", true)
                .unwrap()
                .is_none()
        );
        // Emulate the old unscoped token format at its one compatible/default destination.
        write_private_json(&cache, &token).unwrap();
        assert!(
            AppConfig::load_spotify_token(&cache, "one-app", false)
                .unwrap()
                .is_none()
        );
        assert!(
            AppConfig::load_spotify_token(&cache, "one-app", true)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn only_supports_the_librespot_lossy_presets() {
        for (preset, bitrate) in [
            (SpotifyQuality::Low96, 96),
            (SpotifyQuality::Standard160, 160),
            (SpotifyQuality::High320, 320),
        ] {
            assert_eq!(preset.kbps(), bitrate);
            assert_eq!(
                serde_json::from_str::<SpotifyQuality>(&serde_json::to_string(&preset).unwrap())
                    .unwrap(),
                preset
            );
        }
    }
}
