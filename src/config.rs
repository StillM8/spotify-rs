//! Persisted settings: Spotify client ID and OAuth redirect URI.
//!
//! The access token itself is cached separately by rspotify in the cache dir.

use std::path::PathBuf;

use anyhow::Result;
use serde::{Deserialize, Serialize};

pub const DEFAULT_REDIRECT_URI: &str = "http://127.0.0.1:5588/login";

/// Public OAuth client used by librespot (Spotify's "Keymaster" app).
///
/// Reusing it means users only have to click "Log in with Spotify" - no
/// developer dashboard, no Client ID to paste. It is a public identifier, not
/// a secret. Set `SPOTIFY_CLIENT_ID` at build time to use your own app instead.
pub const PUBLIC_CLIENT_ID: &str = "65b708073fc0480ea92a077233ca87bd";

/// Client ID baked in at build time so users only have to click "Log in".
///
/// Set it when building: `SPOTIFY_CLIENT_ID=... cargo build --release`.
/// Without it the public librespot client is used.
pub const BUILTIN_CLIENT_ID: &str = match option_env!("SPOTIFY_CLIENT_ID") {
    Some(id) => id,
    None => PUBLIC_CLIENT_ID,
};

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

    pub fn path() -> PathBuf {
        Self::config_dir().join("config.json")
    }

    pub fn token_cache_path() -> PathBuf {
        dirs::cache_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("spotify-rs")
            .join("token.json")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }
}
