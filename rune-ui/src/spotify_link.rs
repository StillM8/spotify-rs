//! Browser-only Spotify handoff. The official desktop client is never required.

use std::io;

fn address(uri: &str) -> Option<String> {
    match uri {
        "spotify:" => return Some("https://open.spotify.com/".into()),
        "spotify:collection:tracks" => {
            return Some("https://open.spotify.com/collection/tracks".into());
        }
        _ => {}
    }
    let (kind, id) = uri.strip_prefix("spotify:")?.split_once(':')?;
    if !matches!(kind, "track" | "playlist" | "album" | "artist")
        || id.len() != 22
        || !id.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return None;
    }
    Some(format!("https://open.spotify.com/{kind}/{id}"))
}

fn handoff(uri: &str, web: impl FnOnce(&str) -> io::Result<()>) -> io::Result<()> {
    let url = address(uri).ok_or_else(|| io::Error::other("Unsupported Spotify item"))?;
    web(&url)
}

pub fn open_web(uri: &str) -> io::Result<()> {
    handoff(uri, webbrowser::open)
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: &str = "4uLU6hMCjMI75M1A2tKUQC";

    #[test]
    fn opens_exact_item_without_a_desktop_client() {
        for kind in ["track", "album", "artist", "playlist"] {
            let item = format!("spotify:{kind}:{ID}");
            handoff(&item, |url| {
                assert_eq!(url, format!("https://open.spotify.com/{kind}/{ID}"));
                Ok(())
            })
            .unwrap();
        }
    }

    #[test]
    fn web_fallback_has_same_item_and_reports_launch_errors() {
        let item = format!("spotify:track:{ID}");
        let failure = handoff(&item, |url| {
            assert_eq!(url, format!("https://open.spotify.com/track/{ID}"));
            Err(io::Error::other("no browser"))
        })
        .unwrap_err();
        assert_eq!(failure.to_string(), "no browser");
    }

    #[test]
    fn opens_home_and_liked_songs_without_rust_app_login() {
        assert_eq!(
            address("spotify:").as_deref(),
            Some("https://open.spotify.com/")
        );
        assert_eq!(
            address("spotify:collection:tracks").as_deref(),
            Some("https://open.spotify.com/collection/tracks")
        );
    }

    #[test]
    fn rejects_other_schemes_and_malformed_items_before_opening() {
        for uri in [
            "https://example.org",
            "spotify:track:abc",
            "spotify:track:../../etc/passwd",
            "spotify:bogus:4uLU6hMCjMI75M1A2tKUQC",
            "spotify:track:4uLU6hMCjMI75M1A2tKUQC?x=1",
        ] {
            assert!(handoff(uri, |_| panic!("invalid URL")).is_err());
        }
    }
}
