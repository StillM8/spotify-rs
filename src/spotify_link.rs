//! Open the official client; if the OS has no Spotify handler, use the web player.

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

fn handoff(
    uri: &str,
    native: impl FnOnce(&str) -> bool,
    web: impl FnOnce(&str) -> io::Result<()>,
) -> io::Result<()> {
    let url = address(uri).ok_or_else(|| io::Error::other("Unsupported Spotify item"))?;
    if native(uri) { Ok(()) } else { web(&url) }
}

pub fn open(uri: &str) -> io::Result<()> {
    handoff(uri, open_native, webbrowser::open)
}

/// Explicit browser action for cases where the OS accepted a native link but no client appeared.
#[allow(dead_code)]
pub fn open_web(uri: &str) -> io::Result<()> {
    handoff(uri, |_| false, webbrowser::open)
}

#[cfg(target_os = "linux")]
fn open_native(uri: &str) -> bool {
    let handler = std::process::Command::new("xdg-mime")
        .args(["query", "default", "x-scheme-handler/spotify"])
        .output()
        .is_ok_and(|out| out.status.success() && !out.stdout.trim_ascii().is_empty());
    handler && run_opener("xdg-open", uri)
}

#[cfg(target_os = "macos")]
fn open_native(uri: &str) -> bool {
    run_opener("open", uri)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn run_opener(program: &str, uri: &str) -> bool {
    std::process::Command::new(program)
        .arg(uri)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(target_os = "windows")]
fn open_native(uri: &str) -> bool {
    use std::ffi::c_void;
    use std::ptr::null;
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: *mut c_void,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: i32,
        ) -> isize;
    }
    let file: Vec<u16> = uri.encode_utf16().chain([0]).collect();
    // The validated URI is terminated and kept alive for this synchronous call.
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            null(),
            file.as_ptr(),
            null(),
            null(),
            1,
        ) > 32
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn open_native(_: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: &str = "4uLU6hMCjMI75M1A2tKUQC";

    #[test]
    fn opens_exact_item_in_native_client_first() {
        for kind in ["track", "album", "artist", "playlist"] {
            let item = format!("spotify:{kind}:{ID}");
            handoff(
                &item,
                |uri| {
                    assert_eq!(uri, item);
                    true
                },
                |_| panic!("browser must not open when native succeeds"),
            )
            .unwrap();
        }
    }

    #[test]
    fn web_fallback_has_same_item_and_reports_launch_errors() {
        let item = format!("spotify:track:{ID}");
        let failure = handoff(
            &item,
            |_| false,
            |url| {
                assert_eq!(url, format!("https://open.spotify.com/track/{ID}"));
                Err(io::Error::other("no browser"))
            },
        )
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
            assert!(
                handoff(
                    uri,
                    |_| panic!("invalid native URI"),
                    |_| panic!("invalid URL")
                )
                .is_err()
            );
        }
    }
}
