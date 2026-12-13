#[path = "../../src/backend.rs"]
mod backend;
#[path = "../../src/config.rs"]
mod config;
#[path = "../../src/model.rs"]
mod model;
#[path = "../../src/spotify_link.rs"]
mod spotify_link;
mod state;
mod view;

use rune::{AppSpec, Tx};
use state::State;
use std::time::Duration;

fn main() {
    rune::run(AppSpec::<State> {
        min_size: Some((820., 560.)),
        setup: Some(|s, wake| {
            if !s.demo {
                s.backend = Some(backend::Backend::spawn(move || wake()));
            }
        }),
        poll: Some(|s, now, tx: &mut Tx| {
            let changed = s.receive();
            if s.premium {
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
    if std::env::args_os().any(|arg| arg == "--demo") {
        state.seed();
    }
    state
}

#[cfg(test)]
mod navigation_tests {
    use super::*;
    use rune::{Env, Runtime};
    use state::Page;

    fn click(rt: &mut Runtime<State>, key: &str) {
        rt.frame(1.0 / 60.0);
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
        click(&mut rt, "login-web");
        assert!(rt.state.status.contains("Web Player"));
    }
}
