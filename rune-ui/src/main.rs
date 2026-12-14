mod backend;
mod config;
mod library;
mod local_audio;
mod model;
mod server;
mod spotify_link;
mod state;
mod view;

use rune::{AppSpec, Tx};
use state::State;
use std::time::Duration;

fn main() {
    rune::run(AppSpec::<State> {
        min_size: Some((740., 550.)),
        on_key: Some(|s, event, _| {
            if event.is_command(' ') && !event.mods.shift {
                if s.page == state::Page::Local && s.local_audio.snapshot().path.is_some() {
                    s.local_audio.toggle();
                    return true;
                }
                if s.premium {
                    s.toggle_spotify();
                    return true;
                }
            }
            false
        }),
        setup: Some(|s, wake| {
            if !s.demo {
                s.load_local_library();
                s.source.load_settings();
                s.backend = Some(backend::Backend::spawn(move || wake()));
            }
        }),
        poll: Some(|s, now, tx: &mut Tx| {
            let mut changed = s.receive() | s.local_audio.poll() | s.poll_source();
            let local = s.local_audio.snapshot();
            if local.loading
                || local.playing
                || s.source.busy
                || matches!(s.page, state::Page::Local | state::Page::Sources)
            {
                tx.wake_after(Duration::from_millis(100));
            }
            if s.premium {
                if s.playback.as_ref().is_some_and(|p| p.is_playing) {
                    tx.wake_after(Duration::from_millis(100));
                    changed |= s.page != state::Page::Local;
                }
                if now >= s.refresh_at {
                    s.send(backend::Cmd::RefreshPlayback);
                    s.refresh_at = now + 3.;
                }
                tx.wake_after(Duration::from_secs_f64((s.refresh_at - now).max(0.1)));
            }
            changed
        }),
        scenes: &[
            ("login", |s| s.demo = true),
            ("home", |s| s.seed()),
            ("sources", |s| {
                s.demo = true;
                s.navigate(state::Page::Sources);
            }),
            ("local", |s| {
                s.demo = true;
                s.navigate(state::Page::Local);
            }),
            ("playlist", |s| {
                s.seed();
                s.select_playlist(s.playlists[0].clone());
            }),
            ("search", |s| {
                s.seed();
                s.query = rune::TextEdit::new("night");
                s.search();
            }),
            ("liked", |s| {
                s.seed();
                s.navigate(state::Page::Liked);
            }),
            ("queue", |s| {
                s.seed();
                s.navigate(state::Page::Queue);
            }),
        ],
        ..AppSpec::new(
            "Spotify-rs · Rune",
            (1140., 760.),
            initial_state,
            view::render,
        )
    });
}

fn initial_state() -> State {
    let mut state = State::new();
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--demo" {
            state.seed();
        } else if arg == "--local-file" {
            if let Some(path) = args.next() {
                state.demo = true; // Never load Spotify credentials for a local-only launch.
                state.navigate(state::Page::Local);
                state.local_path = rune::TextEdit::new(path.to_string_lossy());
                state.local_audio.open(std::path::PathBuf::from(path));
            }
            break;
        }
    }
    state
}

#[cfg(test)]
mod navigation_tests {
    use super::*;
    use rune::{Env, Runtime};
    use state::Page;

    fn click(rt: &mut Runtime<State>, key: &str) {
        for _ in 0..21 {
            rt.frame(1.0 / 60.0);
        }
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
    }

    #[test]
    fn moves_through_the_real_rune_views_with_sample_data() {
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut s = State::new();
        s.seed();
        let mut rt = Runtime::new(s, view::render, (1140.0, 760.0), env);
        rt.frame(0.);
        click(&mut rt, "home-card-0");
        assert_eq!(rt.state.page, Page::Playlist);
        assert!(rt.find("open-track-0").is_some());
        click(&mut rt, "open-track-0");
        assert!(
            rt.state
                .last_uri
                .as_deref()
                .unwrap()
                .starts_with("spotify:track:")
        );
        click(&mut rt, "footer-web");
        assert!(rt.state.status.contains("Web Player"));
        click(&mut rt, "liked");
        assert_eq!(rt.state.page, Page::Liked);
        assert_eq!(rt.state.liked.len(), 4);
        click(&mut rt, "queue");
        assert_eq!(rt.state.page, Page::Queue);
        assert!(rt.state.current.is_some());
        click(&mut rt, "search");
        assert_eq!(rt.state.page, Page::Search);
        rt.state.query = rune::TextEdit::new("test");
        click(&mut rt, "search-submit");
        assert!(!rt.state.results.albums.is_empty());
        click(&mut rt, "home");
        assert_eq!(rt.state.page, Page::Home);
    }

    #[test]
    fn compact_library_and_offline_navigation_remain_usable() {
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut s = State::new();
        s.seed();
        let mut rt = Runtime::new(s, view::render, (740.0, 550.0), env);
        rt.frame(0.);
        click(&mut rt, "shelf-playlist-1");
        assert_eq!(rt.state.page, Page::Playlist);
        assert_eq!(rt.state.selected.as_ref().unwrap().name, "Deep Focus");
        click(&mut rt, "local");
        assert_eq!(rt.state.page, Page::Local);
        assert!(rt.find("local-path").is_some());
        click(&mut rt, "sources");
        assert_eq!(rt.state.page, Page::Sources);
        assert!(rt.find("source-url").is_some());
    }

    #[test]
    fn welcome_has_both_guest_handoffs() {
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut s = State::new();
        s.demo = true;
        let mut rt = Runtime::new(s, view::render, (950., 690.), env);
        rt.frame(0.);
        assert!(rt.find("sign-in").is_some());
        click(&mut rt, "guest");
        assert_eq!(rt.state.last_uri.as_deref(), Some("spotify:"));
        assert!(rt.state.status.contains("Web Player"));
        click(&mut rt, "login-web");
        assert_eq!(rt.state.page, Page::Local);
        assert!(rt.find("local-path").is_some());
    }
}
