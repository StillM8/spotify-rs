#[cfg(target_os = "android")]
mod android_import;
#[cfg(target_os = "android")]
mod android_playback;
#[cfg(target_os = "android")]
mod android_output;
mod backend;
mod bookmark_runtime;
mod bookmark_view;
mod catalog;
mod catalog_links;
mod catalog_view;
mod config;
mod control_api;
mod discovery;
mod explore_view;
mod library;
mod library_rail;
mod listening;
mod local_audio;
mod local_cover;
mod local_playlists;
mod model;
mod motion;
mod navigation;
mod open_music;
mod playback_bookmarks;
mod playback_rate_view;
mod playlist_share;
mod preferences;
mod profile_card;
mod profile_runtime;
mod profile_view;
mod profiles;
#[cfg(any(test, not(target_os = "android")))]
mod progressive_decode;
#[cfg(any(test, not(target_os = "android")))]
mod progressive_http;
#[cfg(any(test, not(target_os = "android")))]
mod progressive_pcm;
#[cfg(not(target_os = "android"))]
mod progressive_output;
mod queue_order;
mod queue_session;
mod queue_runtime;
mod queue_view;
mod replay_gain;
mod row_actions;
mod search_view;
mod server;
mod server_session;
mod settings_view;
mod signal_deck;
mod sleep_timer_runtime;
mod sleep_timer_view;
mod spotify_link;
mod spotify_shelf;
mod spotify_shelf_view;
mod state;
mod transport;
mod view;

use rune::{AppSpec, Key, KeyEvent, Tx};
use state::State;
use std::{
    io::{self, Read},
    path::Path,
    time::Duration,
};

pub fn start() {
    rune::App::new(AppSpec::<State> {
        min_size: if cfg!(target_os = "android") { None } else { Some((740., 550.)) },
        on_key: Some(window_key),
        setup: Some(|s, wake| {
            if !s.demo {
                s.worker_wake = Some(wake.clone());
                #[cfg(target_os = "android")]
                { s.local_audio.wake = Some(wake.clone()); }
                let api_wake = wake.clone();
                s.restart_backend();
                if let Some(path) = std::env::var_os("RUNE_CONTROL_TOKEN_FILE") {
                    let port = std::env::var("RUNE_CONTROL_PORT").ok()
                        .map_or(Some(control_api::DEFAULT_PORT), |v| v.parse::<u16>().ok().filter(|p| *p != 0));
                    if let Some(port) = port {
                        let result = read_control_token(Path::new(&path))
                            .and_then(|token| control_api::ControlApi::start(token.trim_end_matches(['\r', '\n']), port, move || api_wake()));
                        match result {
                            Ok(api) => {
                                api.update(s.control_snapshot());
                                s.control_api = Some(api);
                            }
                            Err(_) => s.status = "Playback API could not start. Check the private token file and local port.".into(),
                        }
                    } else {
                        s.status = "RUNE_CONTROL_PORT must be a valid, nonzero port.".into();
                    }
                }
            }
        }),
        poll: Some(|s, now, tx: &mut Tx| {
            let mut changed = s.restore_queued_if_ready() | s.receive() | s.local_audio.poll() | s.poll_source() | s.poll_open_music() | s.spotify_shelf.poll();
            if s.open_music_import.is_some() {
                tx.wake_after(Duration::from_millis(100));
            }
            #[cfg(target_os = "android")]
            {
                changed |= android_import::poll(s);
                if s.android_import.is_some() {
                    tx.wake_after(Duration::from_millis(80));
                }
            }
            changed |= s.poll_transport();
            changed |= s.poll_bookmarks();
            changed |= s.poll_sleep_timer_ui();
            changed |= playback_rate_view::poll(s);
            if let Some(delay) = s.bookmark_poll_after() {
                tx.wake_after(delay);
            }
            changed |= s.checkpoint_local_queue(false);
            #[cfg(not(target_os = "android"))]
            {
                changed |= s.poll_server_stream();
                if s.server_stream_needs_poll() {
                    tx.wake_after(Duration::from_millis(80));
                }
            }
            changed |= poll_control_requests(s);
            changed |= s.observe_listening();
            changed |= s.local_covers.poll();
            if s.local_covers.pending() {
                tx.wake_after(Duration::from_millis(35));
            }
            if let Some(api) = &s.control_api {
                api.update(s.control_snapshot());
            }
            let local = s.local_audio.snapshot();
            #[cfg(target_os = "android")]
            if android_playback::visible() && (local.playing || local.loading || s.source.busy) {
                tx.wake_after(Duration::from_millis(250));
            }
            #[cfg(not(target_os = "android"))]
            if local.path.is_some() || s.source.busy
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
            ("profiles", |s| {
                s.demo = true;
                let _ = s.profiles.rename_active("Alex");
                let _ = s.profiles.create("Guest");
                s.profile_panel.rename_name = rune::TextEdit::new("Alex");
                s.navigate(state::Page::Profile);
            }),
            ("settings", |s| {
                s.demo = true;
                s.navigate(state::Page::Settings);
            }),
            ("settings-crossfade", |s| {
                s.demo = true;
                s.preferences.crossfade_seconds = 5;
                s.settings_tab = settings_view::SettingsTab::Playback;
                s.navigate(state::Page::Settings);
            }),
            ("settings-gapless", |s| {
                s.demo = true;
                s.preferences.set_transition_mode(preferences::TransitionMode::Gapless);
                s.settings_tab = settings_view::SettingsTab::Playback;
                s.navigate(state::Page::Settings);
            }),
            ("settings-replaygain-track", |s| {
                s.demo = true;
                s.preferences.replay_gain = replay_gain::Mode::Track;
                s.settings_tab = settings_view::SettingsTab::Playback;
                s.navigate(state::Page::Settings);
            }),
            ("settings-replaygain-album", |s| {
                s.demo = true;
                s.preferences.replay_gain = replay_gain::Mode::Album;
                s.settings_tab = settings_view::SettingsTab::Playback;
                s.navigate(state::Page::Settings);
            }),
            ("settings-es", |s| {
                s.demo = true;
                s.preferences.language = preferences::Language::Spanish;
                s.navigate(state::Page::Settings);
            }),
            ("settings-zoom", |s| {
                s.demo = true;
                s.preferences.zoom_percent = 130;
                s.navigate(state::Page::Settings);
            }),
            ("orbit", |s| {
                s.seed();
                s.seed_transport_demo();
                s.island_open = true;
            }),
            ("orbit-mini", |s| {
                s.seed();
                s.seed_transport_demo();
            }),
            ("shortcuts", |s| {
                s.seed();
                s.seed_transport_demo();
                s.shortcuts_open = true;
            }),
            ("catalog", |s| {
                s.demo = true;
                s.navigate(state::Page::Catalog);
            }),
            ("catalog-albums", |s| {
                s.demo = true;
                s.navigate(state::Page::Catalog);
                s.discovery.tab(discovery::CatalogTab::Albums);
            }),
            ("catalog-detail", |s| {
                s.demo = true;
                s.navigate(state::Page::Catalog);
                s.discovery.choose("demo-glass-tide".into());
            }),
            ("catalog-listening", |s| {
                s.demo = true;
                s.navigate(state::Page::Catalog);
                s.discovery.tab(discovery::CatalogTab::Listening);
                s.discovery.seed_insights();
            }),
            ("catalog-sharing", |s| {
                s.demo = true;
                s.navigate(state::Page::Catalog);
                s.discovery.tab(discovery::CatalogTab::Share);
                s.discovery.add_share("demo-glass-tide");
                s.discovery.add_share("demo-faint-transmitter");
            }),
            ("login", |s| { s.demo = true; s.navigate(state::Page::SpotifyConnect); }),
            ("home", |s| s.seed()),
            ("phone-stats", |s| {
                s.demo = true;
                s.discovery.seed_insights();
                s.navigate(state::Page::Home);
            }),
            ("library-drawer", |s| {
                s.seed();
                s.library_drawer_open = true;
            }),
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
            "Sillypee",
            profile_runtime::startup_dimensions(),
            initial_state,
            view::render,
        )
    }).media_keys().run();
}

fn read_control_token(path: &Path) -> io::Result<String> {
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a private regular token file",
        )
    };
    if !std::fs::metadata(path)?.is_file() {
        return Err(invalid());
    }
    let file = std::fs::File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > 256 {
        return Err(invalid());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(invalid());
        }
    }
    let mut token = String::new();
    file.take(257).read_to_string(&mut token)?;
    if token.len() > 256 {
        return Err(invalid());
    }
    Ok(token)
}

fn initial_state() -> State {
    let mut state = State::new();
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let preview = args.iter().any(|arg| arg == "--scene" || arg == "--demo");
    if !preview {
        state.initialize_profiles();
        #[cfg(target_os = "android")]
        { state.local_only = true; }
    }
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--demo" {
            state.seed();
        } else if arg == "--local-file" {
            if let Some(path) = args.next() {
                state.local_only = true;
                state.navigate(state::Page::Local);
                state.local_path = rune::TextEdit::new(path.to_string_lossy());
                state.play_local(std::path::PathBuf::from(path));
            }
            break;
        }
    }
    state
}

pub(crate) fn close_shortcuts(s: &mut State, tx: &mut Tx) {
    s.shortcuts_open = false;
    if s.island_open && signal_deck::tools_open(s) {
        tx.focus("island-help", true);
    }
}

fn window_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.key == Key::Escape {
        if playback_rate_view::dismiss(s, tx) {
            return true;
        }
        if sleep_timer_view::dismiss(s, tx) {
            return true;
        }
        if bookmark_view::dismiss(s, tx) {
            return true;
        }
        if s.shortcuts_open {
            close_shortcuts(s, tx);
            return true;
        }
        if signal_deck::dismiss_tools(s, tx) { return true; }
        if s.row_menu.take().is_some() {
            return true;
        }
        if s.queue_panel_open {
            queue_view::close(s, tx);
            return true;
        }
        if s.island_open {
            if s.transport_info().source == "local" {
                signal_deck::close_deck(s, tx);
            } else {
                s.island_open = false;
            }
            return true;
        }
    }
    if tx.text_focused() {
        return false;
    }
    if !event.mods.shift && event.is_command('k') {
        s.navigate(state::Page::Search);
        tx.focus("query", true);
        return true;
    }
    if event.mods.shift && event.is_command('k') {
        if s.shortcuts_open {
            close_shortcuts(s, tx);
        } else {
            s.shortcuts_open = true;
            tx.focus("close-shortcuts", true);
        }
        return true;
    }
    if event.mods.shift && event.is_command('p') && s.transport_info().source != "idle" {
        if s.transport_info().source == "local" && s.server_stream_ui().is_none() {
            signal_deck::toggle_deck(s, tx);
        } else {
            s.island_open = !s.island_open;
        }
        return true;
    }
    s.transport_key(event)
}

fn poll_control_requests(s: &mut State) -> bool {
    use control_api::ApiCommand as C;
    use transport::Action as A;
    let mut changed = false;
    // The service queue is bounded. Cap work per poll as well.
    for _ in 0..16 {
        let Some(command) = s.control_api.as_ref().and_then(|api| api.try_recv()) else {
            break;
        };
        if s.transport_info().source == "spotify" {
            continue;
        }
        changed |= s.apply_transport(match command {
            C::Play => A::Play,
            C::Pause => A::Pause,
            C::Toggle => A::Toggle,
            C::Next => A::Next,
            C::Previous => A::Previous,
            C::Seek { position_ms } => A::Seek(position_ms),
            C::Shuffle => A::Shuffle,
            C::Repeat => A::Repeat,
            C::Stop => A::Stop,
        });
    }
    changed
}

#[cfg(test)]
mod navigation_tests {
    use super::*;
    use rune::{Env, Runtime};
    use state::Page;

    pub(super) fn click(rt: &mut Runtime<State>, key: &str) {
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
        assert!(rt.find("home-stats").is_some());
        if rt.find("library-0").is_none() { click(&mut rt, "top-library"); }
        click(&mut rt, "library-0");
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
        click(&mut rt, "search-submit");
        assert_eq!(rt.state.page, Page::Search);
        rt.state.query = rune::TextEdit::new("test");
        click(&mut rt, "search-submit");
        assert!(!rt.state.results.albums.is_empty());
        click(&mut rt, "home");
        assert_eq!(rt.state.page, Page::Home);
    }

    #[test]
    fn playlist_cover_actions_open_the_same_menu_from_right_click_hold_and_ellipsis() {
        let mut s = State::new();
        s.seed();
        s.select_playlist(s.playlists[0].clone());
        let mut rt = Runtime::new(s, view::render, (390., 844.), Env::new(true, 1.0));
        rt.frame(0.);
        for _ in 0..24 {
            rt.frame(1. / 60.);
        }
        assert!(rt.find("playlist-open").is_some());
        let (x, y) = rt.find("open-track-0").unwrap();
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(0.);
        assert!(rt.find("track-menu-play-0").is_some());
        assert!(rt.state.last_uri.is_none());
        click(&mut rt, "track-actions-0");
        assert!(rt.state.row_menu.is_none());

        let (x, y) = rt.find("open-track-0").unwrap();
        let started = rt.clock();
        rt.touch(1, rune::TouchPhase::Started, x, y, started);
        for _ in 0..37 {
            rt.frame(1. / 60.);
        }
        let ended = rt.clock();
        rt.touch(1, rune::TouchPhase::Ended, x, y, ended);
        rt.frame(0.);
        assert!(rt.find("track-menu-play-0").is_some());
        assert!(
            rt.state.last_uri.is_none(),
            "holding the cover must not start playback"
        );
        click(&mut rt, "track-menu-play-0");
        assert!(rt.state.row_menu.is_none());
        assert!(
            rt.state
                .last_uri
                .as_deref()
                .is_some_and(|uri| uri.starts_with("spotify:track:"))
        );
    }

    #[test]
    fn server_row_actions_reveal_on_hover_and_keyboard_focus_without_shifting() {
        let mut s = State::new();
        s.demo = true;
        s.preferences.animated_art = false;
        s.navigate(Page::Sources);
        s.source.connected = true;
        s.source.tracks = serde_json::from_value(serde_json::json!([
            {"id":"server-1","title":"First track","artist":"First performer","suffix":"mp3"},
            {"id":"server-2","title":"Second track","artist":"Second performer","suffix":"flac"}
        ]))
        .unwrap();
        let mut rt = Runtime::new(s, view::render, (1140., 840.), Env::new(true, 1.0));
        let node = |rt: &Runtime<State>, key: &str| {
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key) && !e.exiting)
                .unwrap_or_else(|| panic!("missing {key}"))
        };
        let settle = |rt: &mut Runtime<State>| {
            for _ in 0..24 {
                rt.frame(1. / 60.);
            }
        };
        settle(&mut rt);
        let download = node(&rt, "source-save-0");
        assert_eq!(download.opacity, 0.);
        assert_eq!(node(&rt, "source-play-0-glyph").opacity, 0.);
        assert!(
            node(&rt, "source-play-0").opacity > 0.99,
            "the cover itself stays visible"
        );
        assert!(node(&rt, "source-actions-0").opacity > 0.99);

        let (x, y) = rt.find("source-row-0").unwrap();
        rt.pointer_move(x, y);
        settle(&mut rt);
        let hovered = node(&rt, "source-save-0");
        assert!(hovered.opacity > 0.99);
        assert_eq!(
            hovered.target, download.target,
            "revealing actions must not move buttons"
        );
        assert!(node(&rt, "source-play-0-glyph").opacity > 0.99);
        assert_eq!(node(&rt, "source-save-1").opacity, 0.);

        rt.pointer_move(1., 1.);
        settle(&mut rt);
        assert_eq!(node(&rt, "source-save-0").opacity, 0.);
        for _ in 0..rt.elements().iter().filter(|e| e.focusable).count() + 1 {
            rt.key(KeyEvent::from(Key::Tab));
            rt.frame(0.);
            if node(&rt, "source-save-0").focused {
                break;
            }
        }
        settle(&mut rt);
        assert!(node(&rt, "source-save-0").focused);
        assert!(node(&rt, "source-save-0").opacity > 0.99);
    }

    #[test]
    fn home_server_icons_and_context_menu_fit_a_phone_width() {
        let mut s = State::new();
        s.demo = true;
        s.navigate(Page::Sources);
        s.source.connected = true;
        s.source.tracks = serde_json::from_value(serde_json::json!([{
            "id":"server-1","title":"A long title clipped rather than pushing icons offscreen",
            "artist":"First performer","suffix":"mp3"
        },{
            "id":"server-2","title":"The same recording title","artist":"Another performer","suffix":"flac"
        }])).unwrap();
        let mut rt = Runtime::new(s, view::render, (320., 700.), Env::new(true, 1.0));
        rt.set_touch_controls(true);
        rt.frame(0.);
        for _ in 0..24 {
            rt.frame(1. / 60.);
        }
        let (play_x, _) = rt.find("source-play-0").unwrap();
        let (save_x, _) = rt.find("source-save-0").unwrap();
        let (menu_x, _) = rt.find("source-actions-0").unwrap();
        assert!(play_x < save_x && save_x < menu_x && menu_x + 21. <= 320.);
        for key in ["source-play-0-glyph", "source-save-0", "source-actions-0"] {
            assert!(
                rt.elements()
                    .iter()
                    .any(|e| e.key.as_deref() == Some(key) && e.opacity > 0.99),
                "{key} must be visible with no hover on touch",
            );
        }
        click(&mut rt, "source-actions-0");
        assert!(rt.find("source-menu-save-0").is_some());
        click(&mut rt, "source-actions-1");
        assert!(rt.find("source-menu-save-0").is_none());
        assert!(rt.find("source-menu-save-1").is_some());
    }

    #[test]
    fn d3_settings_toggle_keeps_focus_target_and_supports_system_reduce_motion() {
        let mut state = State::new();
        state.demo = true;
        state.navigate(Page::Settings);
        state.settings_tab = crate::settings_view::SettingsTab::Playback;
        let mut rt = Runtime::new(state, view::render, (1140., 840.), Env::new(true, 1.0));
        rt.set_system_reduced_motion(true);
        rt.frame(0.);
        let thumb = |rt: &Runtime<State>| {
            rt.elements().into_iter().filter(|e| e.key.as_deref() == Some("switch-thumb") && !e.exiting)
                .map(|e| e.target).collect::<Vec<_>>()
        };
        let start = thumb(&rt);
        assert!(!start.is_empty());
        let original = rt.state.preferences.autoplay;
        let hit = rt.find("settings-autoplay").unwrap();
        click(&mut rt, "settings-autoplay");
        assert_eq!(rt.state.preferences.autoplay, !original);
        assert_eq!(rt.find("settings-autoplay"), Some(hit));
        assert_ne!(thumb(&rt), start);
        assert!(rt.reduced_motion());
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
        click(&mut rt, "top-library");
        click(&mut rt, "library-1");
        assert_eq!(rt.state.page, Page::Playlist);
        assert_eq!(rt.state.selected.as_ref().unwrap().name, "Deep Focus");
        click(&mut rt, "top-library");
        click(&mut rt, "local");
        assert_eq!(rt.state.page, Page::Local);
        assert!(rt.find("local-path").is_some());
        click(&mut rt, "top-library");
        click(&mut rt, "sources");
        assert_eq!(rt.state.page, Page::Sources);
        assert!(rt.find("source-url").is_some());
    }

    #[test]
    fn orbit_controls_the_same_transport_at_compact_size() {
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut s = State::new();
        s.seed_transport_demo();
        let mut rt = Runtime::new(s, view::render, (740.0, 550.0), env);
        rt.frame(0.);
        click(&mut rt, "island-expand");
        assert!(rt.state.island_open);
        click(&mut rt, "island-next");
        assert_eq!(rt.state.transport_info().title, "Intro");
        click(&mut rt, "island-toggle");
        assert!(!rt.state.transport_info().playing);
        click(&mut rt, "island-repeat");
        assert_eq!(rt.state.transport_info().repeat, "all");
        click(&mut rt, "island-help");
        assert!(rt.state.shortcuts_open);
        click(&mut rt, "close-shortcuts");
        assert!(!rt.state.shortcuts_open);
        click(&mut rt, "island-expand");
        assert!(!rt.state.island_open);
    }

    #[test]
    fn sample_catalog_works_without_spotify_and_builds_a_share_list() {
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut s = State::new();
        s.demo = true;
        let mut rt = Runtime::new(s, view::render, (1140.0, 760.0), env);
        rt.frame(0.);
        assert!(rt.find("home-stats").is_some());
        click(&mut rt, "catalog");
        assert_eq!(rt.state.page, Page::Catalog);
        assert!(rt.state.account.is_none());
        click(&mut rt, "catalog-albums");
        assert_eq!(rt.state.discovery.tab, discovery::CatalogTab::Albums);
        click(&mut rt, "catalog-recordings");
        click(&mut rt, "catalog-record-demo-glass-tide");
        assert_eq!(
            rt.state.discovery.selected.as_deref(),
            Some("demo-glass-tide")
        );
        click(&mut rt, "catalog-share-add");
        click(&mut rt, "catalog-sharing");
        assert_eq!(
            rt.state.discovery.playlist.entries()[0].id,
            "demo-glass-tide"
        );
        assert!(rt.find("share-export").is_some());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shared.json");
        rt.state.discovery.playlist_path = rune::TextEdit::new(path.to_str().unwrap());
        click(&mut rt, "share-export");
        let exported = crate::playlist_share::PlaylistManifest::read_file(&path).unwrap();
        assert_eq!(exported.entries()[0].id, "demo-glass-tide");
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("url"));
        assert!(!raw.contains(path.to_str().unwrap()));
        rt.state.discovery.playlist = crate::playlist_share::PlaylistManifest::default();
        click(&mut rt, "share-import");
        assert_eq!(
            rt.state.discovery.playlist.entries()[0].id,
            "demo-glass-tide"
        );
    }

    #[test]
    fn profile_switch_never_carries_live_account_or_preferences() {
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut s = State::new();
        s.seed_transport_demo();
        let other = s.profiles.create("Second listener").unwrap();
        s.preferences.zoom_percent = 115;
        s.query = rune::TextEdit::new("first listener query");
        s.navigate(Page::Profile);
        let mut rt = Runtime::new(s, view::render, (1140.0, 760.0), env);
        rt.frame(0.);
        click(&mut rt, &format!("switch-profile-{other}"));
        assert_eq!(rt.state.profiles.active().id, other);
        assert!(rt.state.account.is_none());
        assert!(rt.state.query.text.is_empty());
        assert!(rt.state.playlists.is_empty());
        assert!(rt.state.playback.is_none());
        assert_eq!(rt.state.preferences.zoom_percent, 100);
        assert!(!rt.state.profile_panel.share_counts);
        assert!(rt.find("top-settings").is_some());
    }

    #[test]
    fn signed_out_search_and_settings_are_reachable_from_top_bar() {
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut s = State::new();
        s.demo = true;
        s.query = rune::TextEdit::new("Glass Tide");
        let mut rt = Runtime::new(s, view::render, (740.0, 550.0), env);
        rt.frame(0.);
        click(&mut rt, "search-submit");
        assert_eq!(rt.state.page, Page::Search);
        assert!(rt.state.account.is_none());
        assert!(!rt.state.pending);
        click(&mut rt, "top-settings");
        assert_eq!(rt.state.page, Page::Settings);
        click(&mut rt, "settings-tab-playback");
        assert!(rt.find("settings-tab-display").is_some());
    }

    #[test]
    fn crossfade_is_adjustable_in_settings_and_can_be_turned_off() {
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut s = State::new();
        s.demo = true;
        s.navigate(Page::Settings);
        s.settings_tab = settings_view::SettingsTab::Playback;
        let mut rt = Runtime::new(s, view::render, (1140.0, 760.0), env);
        rt.frame(0.);
        use preferences::TransitionMode::*;
        rt.wheel(500., 510., -255.);
        for _ in 0..35 {
            rt.frame(1. / 60.);
        }
        assert!(rt.find("settings-crossfade").is_none());
        click(&mut rt, "settings-transition-crossfade");
        assert_eq!(rt.state.preferences.active_crossfade_seconds(), 5);
        click(&mut rt, "settings-crossfade");
        let length = rt.state.preferences.active_crossfade_seconds();
        assert!((1..=12).contains(&length));
        assert_ne!(length, 5);
        click(&mut rt, "settings-transition-gapless");
        assert_eq!(rt.state.preferences.transition_mode(), Gapless);
        assert_eq!(rt.state.preferences.active_crossfade_seconds(), 0);
        assert!(rt.find("settings-crossfade").is_none());
        click(&mut rt, "settings-transition-standard");
        assert_eq!(rt.state.preferences.transition_mode(), Standard);
        assert_eq!(rt.state.preferences.active_crossfade_seconds(), 0);
        click(&mut rt, "settings-transition-crossfade");
        assert_eq!(rt.state.preferences.active_crossfade_seconds(), length);
    }

    #[test]
    fn gapless_settings_fit_a_narrow_touch_layout() {
        let mut s = State::new();
        s.demo = true;
        s.navigate(Page::Settings);
        s.settings_tab = settings_view::SettingsTab::Playback;
        let mut rt = Runtime::new(s, view::render, (320., 700.), Env::new(true, 1.0));
        rt.set_touch_controls(true);
        rt.frame(0.);
        rt.wheel(160., 430., -280.);
        for _ in 0..35 {
            rt.frame(1. / 60.);
        }
        click(&mut rt, "settings-transition-gapless");
        assert_eq!(rt.state.preferences.transition_mode(), preferences::TransitionMode::Gapless);
        for id in ["standard", "gapless", "crossfade"] {
            let key = format!("settings-transition-{id}");
            let (x, y) = rt.find(&key).unwrap();
            assert!(x > 8. && x < 312. && y > 0. && y < 640., "{key} at {x},{y}");
        }
        click(&mut rt, "settings-transition-crossfade");
        assert!(rt.find("settings-crossfade").is_some());
    }

    #[test]
    fn replay_gain_defaults_off_and_all_modes_are_reachable_at_phone_width() {
        use replay_gain::Mode;
        let mut state = State::new();
        state.demo = true;
        state.navigate(Page::Settings);
        state.settings_tab = settings_view::SettingsTab::Playback;
        let mut rt = Runtime::new(state, view::render, (320., 700.), Env::new(true, 1.0));
        rt.set_touch_controls(true);
        rt.set_system_reduced_motion(true);
        rt.frame(0.);
        assert_eq!(rt.state.preferences.replay_gain, Mode::Off);
        for (id, mode) in [("track", Mode::Track), ("album", Mode::Album), ("off", Mode::Off)] {
            let key = format!("settings-replaygain-{id}");
            let (x, y) = rt.find(&key).unwrap();
            assert!((10. ..310.).contains(&x) && (80. ..635.).contains(&y), "{key} at {x},{y}");
            click(&mut rt, &key);
            assert_eq!(rt.state.preferences.replay_gain, mode);
        }
        assert!(rt.find("settings-transition-gapless").is_some());
        assert!(rt.reduced_motion());
    }

    #[test]
    fn replay_gain_options_activate_by_keyboard_without_starting_audio() {
        use replay_gain::Mode;
        let mut state = State::new();
        state.demo = true;
        state.navigate(Page::Settings);
        state.settings_tab = settings_view::SettingsTab::Playback;
        let mut rt = Runtime::new(state, view::render, (1120., 800.), Env::new(true, 1.0));
        rt.frame(0.);
        let focused = |rt: &Runtime<State>| {
            rt.elements()
                .iter()
                .any(|el| el.key.as_deref() == Some("settings-replaygain-track") && el.focused)
        };
        for _ in 0..rt.elements().iter().filter(|el| el.focusable).count() + 1 {
            if focused(&rt) {
                break;
            }
            rt.key(KeyEvent::from(Key::Tab));
            rt.frame(0.);
        }
        assert!(focused(&rt));
        rt.key(KeyEvent::from(Key::Text(" ".into())));
        rt.key_up(KeyEvent::from(Key::Text(" ".into())));
        rt.frame(1. / 60.);
        assert_eq!(rt.state.preferences.replay_gain, Mode::Track);
        assert!(!rt.state.local_audio.snapshot().playing);
    }

    #[test]
    fn desktop_library_stays_docked_and_respects_toggle_after_resize() {
        let mut s = State::new();
        s.seed();
        s.preferences.animated_art = false;
        let mut rt = Runtime::new(s, view::render, (1280., 800.), Env::new(true, 1.0));
        rt.frame(0.);
        assert!(rt.find("library-sidebar").is_some());
        assert!(rt.find("library-scrim").is_none());
        let left = rt.presented("library-sidebar").unwrap().0;
        let right = rt.presented("main-column").unwrap().0;
        assert!(right[0] >= left[0] + left[2]);
        assert!(left[3] > 0. && right[3] > 0.);
        click(&mut rt, "library-0");
        assert_eq!(rt.state.page, Page::Playlist);
        assert!(rt.find("library-sidebar").is_some());
        click(&mut rt, "local");
        assert_eq!(rt.state.page, Page::Local);
        assert!(rt.find("library-sidebar").is_some());
        click(&mut rt, "catalog");
        assert_eq!(rt.state.page, Page::Catalog);
        assert!(rt.find("library-sidebar").is_some());
        click(&mut rt, "top-library");
        assert!(!rt.state.preferences.library_sidebar_open);
        assert!(rt.find("library-sidebar").is_none());
        assert!(rt.presented("main-column").unwrap().0[2] > right[2]);

        let shortcut = || KeyEvent {
            key: Key::Command('l'),
            mods: rune::Mods {
                shift: true,
                cmd: true,
                ctrl: true,
                ..rune::Mods::NONE
            },
        };
        rt.key(shortcut());
        rt.frame(0.);
        assert!(rt.state.preferences.library_sidebar_open);
        assert!(rt.find("library-sidebar").is_some());

        rt.set_viewport((390., 800.), 1.);
        rt.frame(0.);
        assert!(rt.find("library-sidebar").is_none());
        assert!(rt.find("library-drawer").is_none());
        rt.key(shortcut());
        rt.frame(0.);
        assert!(rt.state.library_drawer_open);
        assert!(rt.state.preferences.library_sidebar_open);
        rt.key(KeyEvent::from(Key::Escape));
        rt.frame(0.);
        assert!(!rt.state.library_drawer_open);
        rt.set_viewport((1280., 800.), 1.);
        rt.frame(0.);
        assert!(rt.find("library-sidebar").is_some());
    }

    #[test]
    fn library_drawer_releases_width_and_closes_on_selection() {
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut s = State::new();
        s.seed();
        s.preferences.zoom_percent = 130;
        let mut rt = Runtime::new(s, view::render, (740.0, 550.0), env);
        rt.frame(0.);
        assert!(rt.find("library-drawer").is_none());
        let before = rt.find("home-stats").unwrap();
        click(&mut rt, "top-library");
        assert!(rt.state.library_drawer_open);
        assert!(rt.find("library-drawer").is_some());
        assert_eq!(before, rt.find("home-stats").unwrap());
        click(&mut rt, "library-close");
        assert!(!rt.state.library_drawer_open);
        click(&mut rt, "top-library");
        click(&mut rt, "library-0");
        assert_eq!(rt.state.page, Page::Playlist);
        assert!(!rt.state.library_drawer_open);
    }


    #[test]
    fn phone_navigation_is_thumb_reachable_and_keeps_catalog_separate() {
        let mut s = State::new();
        s.demo = true;
        let mut rt = Runtime::new(s, view::render, (320., 620.), Env::new(true, 1.0));
        rt.frame(0.);
        let (lib_x, lib_y) = rt.find("top-library").unwrap();
        let (_, search_y) = rt.find("top-search").unwrap();
        let (home_x, home_y) = rt.find("home").unwrap();
        assert!(lib_x > home_x && (lib_y - home_y).abs() < 4.);
        assert!(home_y > 530. && lib_y > search_y);
        assert!(rt.find("home-stats").is_some());
        assert!(rt.find("stats-privacy").is_some());
        assert!(rt.find("query").is_none());
        click(&mut rt, "top-library");
        assert!(rt.find("library-drawer").is_some());
        click(&mut rt, "library-close");
        click(&mut rt, "explore");
        assert_eq!(rt.state.page, Page::Explore);
        assert!(rt.find("explore-import").is_some());
        assert!(rt.find("catalog-body").is_none());
        click(&mut rt, "explore-server");
        assert!(rt.find("explore-connect").is_some());
        click(&mut rt, "explore-catalog");
        assert!(rt.find("catalog-body").is_some());
        assert!(rt.find("explore-view").is_none());
        click(&mut rt, "top-profile");
        assert!(rt.find("profile-public-alias").is_none());
        click(&mut rt, "profile-manage");
        assert!(rt.find("profile-create").is_some());
        click(&mut rt, "top-settings");
        assert!(rt.find("settings-page").is_some());
        click(&mut rt, "top-search");
        assert_eq!(rt.state.page, Page::Search);
        assert!(rt.find("query").is_some());
    }

    #[test]
    fn phone_explore_lists_device_and_server_tracks_separately() {
        let file = tempfile::Builder::new().suffix(".flac").tempfile().unwrap();
        std::fs::write(file.path(), b"fLaC").unwrap(); // indexed, never decoded in this layout test
        let mut s = State::new();
        s.demo = true;
        s.library.add(file.path()).unwrap();
        s.source.connected = true;
        s.source.finish_browse(vec![serde_json::from_value(serde_json::json!({
            "id": "fixture", "title": "A home server track", "artist": "Test Artist", "suffix": "mp3"
        })).unwrap()]);
        s.seed_transport_demo();
        let mut rt = Runtime::new(s, view::render, (390., 844.), Env::new(true, 1.0));
        rt.frame(0.);
        click(&mut rt, "explore");
        assert!(rt.find("local-row-0").is_some());
        assert!(rt.find("source-row-0").is_none());
        click(&mut rt, "explore-server");
        assert!(rt.find("source-row-0").is_some());
        assert!(rt.find("local-row-0").is_none());
        assert!(rt.find("catalog-body").is_none());
        let (_, player_y) = rt.find("island-toggle").unwrap();
        let (_, tabs_y) = rt.find("explore").unwrap();
        assert!(player_y + 42. < tabs_y);
    }

    #[test]
    fn phone_spotify_library_has_a_dedicated_sign_in_not_a_catalog_mix() {
        let mut s = State::new();
        s.local_only = true;
        let mut rt = Runtime::new(s, view::render, (390., 844.), Env::new(true, 1.0));
        rt.frame(0.);
        click(&mut rt, "home-spotify-library");
        assert_eq!(rt.state.page, Page::SpotifyLibrary);
        assert!(rt.find("spotify-shelf-client").is_some());
        assert!(rt.find("spotify-shelf-signin").is_some());
        assert!(rt.find("catalog-body").is_none());
        rt.state.spotify_shelf.client_id = rune::TextEdit::new("");
        click(&mut rt, "spotify-shelf-signin");
        assert!(rt.state.spotify_shelf.message.contains("Client ID"));
        click(&mut rt, "explore");
        click(&mut rt, "explore-catalog");
        assert!(rt.find("spotify-shelf").is_none());
        assert!(rt.find("catalog-body").is_some());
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
        assert!(rt.find("home-stats").is_some());
        click(&mut rt, "top-profile");
        click(&mut rt, "profile-spotify-login");
        assert!(rt.find("sign-in").is_some());
        click(&mut rt, "guest");
        assert_eq!(rt.state.last_uri.as_deref(), Some("spotify:"));
        assert!(rt.state.status.contains("Web Player"));
        click(&mut rt, "login-web");
        assert_eq!(rt.state.page, Page::Local);
        assert!(rt.find("local-path").is_some());
    }
}

#[cfg(target_os = "android")]
rune::android_main!(start);

// CPAL queries Android's audio capabilities via JNI, outside Rune's UI thread.
// A process-lifetime Application reference is safe across Activity rotations.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_stillm8_runemusic_preview_RuneMusicApplication_installAudioContext(
    env: jni::JNIEnv<'_>,
    _this: jni::objects::JObject<'_>,
    application: jni::objects::JObject<'_>,
) -> jni::sys::jboolean {
    static INITIALIZED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    if INITIALIZED.get().is_some() {
        return jni::sys::JNI_TRUE;
    }
    let (Ok(vm), Ok(context)) = (env.get_java_vm(), env.new_global_ref(application)) else {
        return jni::sys::JNI_FALSE;
    };
    let (Ok(service_vm), Ok(service_host)) = (env.get_java_vm(), env.new_global_ref(&context)) else {
        return jni::sys::JNI_FALSE;
    };
    INITIALIZED.get_or_init(move || {
        android_playback::install(service_vm, service_host);
        // SAFETY: live VM and global Application reference, initialized once before Rune starts.
        unsafe { ndk_context::initialize_android_context(vm.get_java_vm_pointer().cast(), context.as_obj().as_raw().cast()) };
        std::mem::forget(context);
    });
    jni::sys::JNI_TRUE
}
