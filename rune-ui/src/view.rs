use crate::backend::Cmd;
use crate::bookmark_view;
use crate::model::{PlaylistView, TrackView};
use crate::motion;
use crate::row_actions as actions;
use crate::sleep_timer_view;
use crate::signal_deck;
use crate::playback_rate_view;
use crate::state::{Page, State};
use crate::transport::{Action as Playback, TransportInfo};
use rune::{
    Anim, Color, Cx, El, Family, LineCap, ScrollSpec, Shape, TextStyle,
    Transition, col, el, row, text, text_input,
};

pub(crate) const BG: u32 = 0x0c1922;
pub(crate) const SIDE: u32 = 0x0f2029;
pub(crate) const CARD: u32 = 0x142731;
const ROW: u32 = 0x11242e;
pub(crate) const HOVER: u32 = 0x243f4b;
pub(crate) const PRIMARY: u32 = 0xf1f6f4;
pub(crate) const MUTED: u32 = 0xb6c7cd;
pub(crate) const ACCENT: u32 = 0xb3f5dc;
const ON_ACCENT: u32 = 0x15362f;
const ERROR: u32 = 0xffc0b8;

// Streaming has one additional status row beyond the compact local Orbit.
const STREAM_PLAYER_WIDTH: f32 = 700.;
const STREAM_PLAYER_HEIGHT: f32 = 144.;
const STREAM_BOTTOM_GAP: f32 = 8.;
const DESKTOP_PLAYER_BOTTOM: f32 = 17.;

pub(crate) fn c(value: u32) -> Color {
    Color::srgb(value)
}
pub(crate) fn label(s: impl Into<String>, size: f32, weight: f32, color: u32) -> El {
    text(s.into())
        .font(TextStyle::new(size, weight))
        .color(c(color))
}
pub(crate) const LINE: u32 = 0x314b59;
const PALETTES: [(u32, u32, u32); 5] = [
    (0x532436, 0xd45e57, 0xffc082),
    (0x28232e, 0x565069, 0xd9c1ed),
    (0x653d27, 0xd88b53, 0xffdf9c),
    (0x193a3e, 0x59817a, 0xb2ded1),
    (0x313652, 0x6c7daa, 0xd6dff6),
];

pub(crate) fn ink(name: &str) -> usize {
    let hash = name.bytes().fold(0x811c9dc5_u32, |v, b| {
        (v ^ u32::from(b)).wrapping_mul(0x01000193)
    });
    ((hash ^ (hash >> 16)) as usize) % PALETTES.len()
}

pub(crate) fn display(title: impl Into<String>, size: f32) -> El {
    text(title.into())
        .font(
            TextStyle::new(size, 620.)
                .family(Family::Named("Georgia, Noto Serif, Liberation Serif"))
                .lh(size * 1.09)
                .tracking(-0.55),
        )
        .color(c(PRIMARY))
}

pub(crate) fn kicker(title: &str, color: u32) -> El {
    text(title.to_owned())
        .font(TextStyle::new(10., 740.).tracking(1.2))
        .color(c(color))
}

fn mix_rgb(a: u32, b: u32) -> u32 {
    ((a & 0xfefefe) >> 1) + ((b & 0xfefefe) >> 1)
}

pub(crate) fn reveal(el: El, offset: f32, seconds: f32) -> El {
    motion::reveal(el, 0., offset, seconds)
}

pub(crate) fn feedback(el: El) -> El {
    motion::feedback(el).focus_ring(2., 2., c(ACCENT))
}

// Presence owns the paint transform: neither the cover nor its neighbours reflow.
fn sleeve_enter(el: El, delay: f32) -> El {
    el.transition(Transition::offset(0., 9.).combined(Transition::scale(0.965)))
        .transition_motion(motion::SOFT, Anim::INSTANT)
        .enter_delay(delay)
        .enter_in_instant()
}

pub(crate) fn badge(title: &str, color: u32) -> El {
    el().h(23.)
        .px(9.)
        .radius(12.)
        .center()
        .fill(c(color).alpha(0.12))
        .border(1., c(color).alpha(0.30))
        .child(label(title, 10., 730., color))
}

// Distinct, deterministic record sleeves. These are illustrations, not Spotify covers.
pub(crate) fn artwork(size: f32, palette: usize) -> El {
    use std::f32::consts::TAU;
    let palette = palette % PALETTES.len();
    let (ground, wash, accent) = PALETTES[palette];
    let mut art = Shape::new();
    let segments = if size <= 48. { 24 } else { 60 };
    let path = |f: &dyn Fn(f32) -> [f32; 2]| {
        (0..=segments)
            .map(|i| {
                let [x, y] = f(i as f32 / segments as f32);
                [x * size, y * size]
            })
            .collect::<Vec<_>>()
    };
    for band in 0..if size <= 48. { 7 } else { 25 } {
        let k = band as f32 / if size <= 48. { 7. } else { 25. };
        let points = path(&|u| {
            let t = u * TAU;
            match palette {
                // An unfurling ribbon.
                0 => [
                    0.07 + u * 0.86,
                    0.51 + 0.27 * (t - k * 2.).sin() + (k - 0.5) * (0.16 + 0.19 * t.cos()),
                ],
                // Orbiting ellipses.
                1 => {
                    let a = (k - 0.5) * 2.6;
                    let x = 0.40 * t.cos();
                    let y = (0.06 + 0.18 * k) * t.sin();
                    [
                        0.50 + x * a.cos() - y * a.sin(),
                        0.49 + x * a.sin() + y * a.cos(),
                    ]
                }
                // The sleeve's record grooves.
                2 => {
                    let r = 0.065 + 0.325 * k;
                    [0.51 + r * t.cos(), 0.50 + r * t.sin()]
                }
                // A network of fluid contours.
                3 => {
                    let r = (0.05 + 0.30 * k) * (1. + 0.21 * (3. * t + k * 3.).sin());
                    [0.50 + r * t.cos(), 0.49 + r * t.sin()]
                }
                // Two crossing stacks of sound waves.
                _ => [
                    0.08 + 0.84 * u,
                    0.30 + 0.38 * k + 0.17 * (t * 1.25 + k * 3.4).sin(),
                ],
            }
        });
        art = art.stroke(
            points,
            (size * 0.0047).max(0.65),
            c(accent).alpha(0.31 + k * 0.54),
        );
    }
    if size > 54. {
        // Registration marks add a tactile, printed-sleeve detail.
        for (x, y) in [(0.08, 0.085), (0.92, 0.085), (0.08, 0.915), (0.92, 0.915)] {
            art = art
                .line(
                    [(x - 0.016) * size, y * size],
                    [(x + 0.016) * size, y * size],
                    1.,
                    LineCap::Round,
                    c(accent),
                )
                .line(
                    [x * size, (y - 0.016) * size],
                    [x * size, (y + 0.016) * size],
                    1.,
                    LineCap::Round,
                    c(accent),
                );
        }
    }
    el().size(size, size)
        .radius((size * 0.055).clamp(4., 12.))
        .fill(c(ground))
        .linear_gradient(2.34, [(0., c(wash)), (0.82, c(ground))])
        .border(1., c(accent).alpha(0.27))
        .shape(art)
}

pub(crate) fn local_sleeve(s: &State, path: &std::path::Path, size: f32, palette: usize) -> El {
    if let Some(pixels) = s.local_covers.get(path) {
        el().size(size, size)
            .radius((size * 0.055).clamp(4., 12.))
            .fill(c(CARD))
            .pixels_fit(pixels, rune::SurfaceFit::Fill)
    } else {
        artwork(size, palette)
    }
}

pub(crate) fn button(
    key: impl Into<String>,
    title: impl Into<String>,
    emphasized: bool,
    f: impl Fn(&mut State) + 'static,
) -> El {
    let title = title.into();
    feedback(
        el().key(key.into())
            .role("button")
            .label(title.clone())
            .focusable(true)
            .h(36.)
            .px(13.)
            .center()
            .radius(18.)
            .border(1., c(if emphasized { ACCENT } else { LINE }))
            .fill(c(if emphasized { ACCENT } else { CARD }))
            .hover(c(if emphasized { 0xffd5b5 } else { HOVER }))
            .child(label(
                title,
                12.,
                650.,
                if emphasized { ON_ACCENT } else { PRIMARY },
            ))
            .on_press(f),
    )
}
fn logo() -> El {
    row()
        .gap(9.)
        .center_y()
        .child(artwork(32., 1))
        .child(col().gap(1.).child(label("Sillypee", 22., 760., PRIMARY)))
}

pub fn render(s: &State, cx: &mut Cx<State>) -> El {
    cx.zoom(s.preferences.zoom_factor());
    if !s.preferences.animated_art {
        cx.reduced_motion(true);
    }
    let (width, height) = cx.window_size();
    #[cfg(target_os = "android")]
    let [top, right, bottom, left] = cx.safe_area();
    #[cfg(not(target_os = "android"))]
    let [top, right, bottom, left] = [0.; 4];
    #[cfg(target_os = "android")]
    let bottom = bottom.max(cx.keyboard_inset());
    let (width, height) = ((width - left - right).max(1.), (height - top - bottom).max(1.));
    use crate::navigation as nav;
    let phone = width < nav::PHONE_MAX_WIDTH;
    #[cfg(target_os = "android")]
    let keyboard_visible = cx.keyboard_inset() > 0.;
    #[cfg(not(target_os = "android"))]
    let keyboard_visible = false;
    let phone_tabs = phone && !keyboard_visible;
    let docked = width >= nav::LIBRARY_DOCK_MIN_WIDTH;
    let show_sidebar = docked && s.preferences.library_sidebar_open;
    let inset = if width < 880. { 13. } else { 22. };
    let sidebar_width = if show_sidebar {
        nav::dock_width(s) + nav::LIBRARY_DOCK_GAP
    } else {
        0.
    };
    let rail_width = if phone { 0. } else { nav::SIGNAL_RAIL_WIDTH };
    let center_width = (width - 2. * inset - rail_width - sidebar_width).max(1.);
    let signal_queue = s.queue_panel_open
        && s.queue_focus_return == Some(crate::queue_view::PLAYER_TRIGGER)
        && s.is_on_device_route() && s.local_audio.queue_session().is_some();
    let queue_docked = !phone
        && !signal_queue
        && s.queue_panel_open
        && s.local_audio.queue_session().is_some()
        && crate::queue_view::can_dock(center_width, nav::LIBRARY_DOCK_GAP);
    let content_width = center_width
        - if queue_docked { crate::queue_view::DOCK_WIDTH + nav::LIBRARY_DOCK_GAP } else { 0. };
    let compact = content_width < 880.;
    let reduce_glass = cx.system_reduced_transparency();
    let info = s.transport_info();
    let show_player = (!phone || !keyboard_visible) && info.source != "idle";
    let bookmark_space = if show_player && s.bookmark_available() {
        bookmark_view::QUICK_HEIGHT
    } else {
        0.
    };
    let offline_page = matches!(
        s.page,
        Page::Home | Page::Explore | Page::SpotifyLibrary | Page::Search | Page::Local | Page::Sources |
        Page::Catalog | Page::Profile | Page::Settings
    );
    let mut main = col()
        .key("main-column")
        .grow(1.)
        .min_w(0.)
        .min_h(0.)
        .h_full()
        .gap(10.);
    if s.page == Page::SpotifyConnect || (s.account.is_none() && !offline_page) {
        main = main.child(login(s, content_width, height - 66.).grow(1.).min_h(0.));
    } else {
        let selected = if s.page == Page::Playlist {
            s.selected
                .as_ref()
                .map(|p| p.id.as_str())
                .unwrap_or_default()
        } else {
            ""
        };
        main = main.child(
            col()
                .key(format!("scroll-{:?}-{selected}", s.page))
                .grow(1.)
                .min_h(0.)
                .w_full()
                .scroll(ScrollSpec::default())
                .transition_motion(Anim::INSTANT, Anim::INSTANT)
                .child(
                    reveal(
                        content(s, compact, phone, content_width, height, !phone && !cx.hover_none())
                            .key(format!("page-{:?}-{selected}", s.page)),
                        8.,
                        0.23,
                    )
                    .transition_motion(motion::fade(0.23), Anim::INSTANT),
                ),
        );
    }
    if !phone && s.account.is_some() && !offline_page && info.source == "idle" {
        main = main.child(web_footer(s, compact));
    }
    let mut body = row()
        .key("layout-body")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .gap(nav::LIBRARY_DOCK_GAP);
    if show_sidebar {
        body = body.child(nav::dock(s));
    }
    let mut body = body.child(main);
    if queue_docked && let Some(queue) = crate::queue_view::panel(s, width, height, false) {
        body = body.child(queue);
    }
    let mut page = col()
        .key("page-shell")
        .grow(1.)
        .min_w(0.)
        .h_full()
        .gap(if compact { 10. } else { 15. })
        .padding(inset)
        .fill(c(BG))
        .child(if phone { nav::phone_bar(s) } else { nav::bar(s, width, docked) })
        .child(body);
    if s.premium && s.devices_open {
        page = page.child(device_picker(s));
    }
    if phone_tabs {
        if show_player {
            page = page.child(el().h(if info.source == "server" {
                STREAM_PLAYER_HEIGHT + STREAM_BOTTOM_GAP
            } else if info.source == "local" {
                signal_deck::player_reserve(s, true)
            } else {
                64. + bookmark_space
            }).shrink_by(0.));
        }
        page = page.child(nav::phone_tabs(s));
    } else if show_player {
        page = page.pb(if info.source == "server" {
            STREAM_PLAYER_HEIGHT + DESKTOP_PLAYER_BOTTOM + STREAM_BOTTOM_GAP
        } else if info.source == "local" {
            signal_deck::player_reserve(s, false) + DESKTOP_PLAYER_BOTTOM
        } else {
            (if compact { 96. } else { 102. }) + bookmark_space
        });
    }
    let page = if phone {
        page.w_full()
    } else {
        row().key("signal-shell").w_full().h_full()
            .child(nav::signal_rail(s, docked)).child(page)
    };
    let page = overlays(s, &info, page, width, height, inset, reduce_glass, docked,
        show_player, phone, phone_tabs, queue_docked, signal_queue);
    #[cfg(target_os = "android")]
    return col().w_full().h_full().pt(top).pr(right).pb(bottom).pl(left).fill(c(BG)).child(page);
    #[cfg(not(target_os = "android"))]
    page
}

#[cfg(target_os = "android")]
fn login(_: &State, width: f32, _: f32) -> El {
    col().w_full().gap(16.).scroll(ScrollSpec::default()).child(
        col().w((width - 8.).clamp(220., 420.)).padding(20.).gap(14.).radius(20.)
            .fill(c(SIDE)).border(1., c(LINE))
            .child(logo()).child(display("Make it a listening room.", 32.).max_lines(3))
            .child(label("Play MP3 and FLAC from your phone or bring your own music server.", 14., 500., MUTED).wrap())
            .child(button("login-web", "Local audio", true, |s| s.navigate(Page::Local)).h(48.))
            .child(button("login-sources", "Music server", false, |s| s.navigate(Page::Sources)).h(48.))
            .child(button("login-catalog", "Catalog", false, |s| s.navigate(Page::Catalog)).h(48.))
            .child(button("guest", "Open Spotify", false, |_| {}).h(48.).on_press(|s: &mut State, tx: &mut rune::Tx| {
                let opened = tx.open_url_then("https://open.spotify.com/", |s: &mut State, result, _| {
                    if result.is_err() { s.status = "Couldn’t open Spotify.".into(); }
                });
                if opened.is_err() { s.status = "Couldn’t open Spotify.".into(); }
            }))
    )
}

#[cfg(not(target_os = "android"))]
fn login(s: &State, width: f32, height: f32) -> El {
    let mut panel = col()
        .w(if width < 820. { 390. } else { 420. })
        .padding(if height < 630. { 20. } else { 28. })
        .gap(12.)
        .radius(20.)
        .fill(c(SIDE))
        .border_gradient(1., c(0x494039), c(LINE))
        .shadow(14., 36., c(0x0c0806).alpha(0.55))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(logo())
                .child(keys_trigger("welcome-keys")),
        )
        .child(display("Make it a listening room.", 41.).max_lines(2))
        .child(
            label(
                "Spotify, your own files, and your music server. One place to listen.",
                13.,
                480.,
                MUTED,
            )
            .wrap(),
        )
        .child(if s.logging_in {
            reveal(
                badge("WAITING FOR BROWSER", ACCENT).key("auth-badge"),
                4.,
                0.17,
            )
        } else {
            el()
        })
        .child(button(
            "sign-in",
            if s.logging_in {
                "Waiting for Spotify…"
            } else {
                "Sign in with Spotify"
            },
            true,
            State::login,
        ))
        .child(
            row()
                .gap(8.)
                .child(button("guest", "Open Spotify Web Player", false, |s| {
                    s.open("spotify:".into())
                }))
                .child(button(
                    "advanced",
                    if s.advanced {
                        "Hide settings"
                    } else {
                        "Settings"
                    },
                    false,
                    |s| {
                        s.advanced = !s.advanced;
                    },
                )),
        )
        .child(el().h(1.).w_full().fill(c(LINE)))
        .child(kicker("LISTEN WITHOUT SPOTIFY", MUTED))
        .child(
            row()
                .gap(8.)
                .child(button("login-web", "Local audio", false, |s| {
                    s.navigate(Page::Local)
                }))
                .child(button("login-sources", "Music server", false, |s| {
                    s.navigate(Page::Sources)
                }))
                .child(button("login-catalog", "Catalog", false, |s| {
                    s.navigate(Page::Catalog)
                })),
        );
    if let Some(url) = &s.login_url {
        let url = url.clone();
        panel = panel.child(button(
            "reopen-auth",
            "Reopen Spotify sign-in",
            false,
            move |s| {
                let trusted = url::Url::parse(&url).is_ok_and(|u| {
                    u.scheme() == "https" && u.host_str() == Some("accounts.spotify.com")
                });
                if trusted {
                    let url = url.clone();
                    std::thread::spawn(move || {
                        let _ = webbrowser::open(&url);
                    });
                } else {
                    s.status = "Spotify’s sign-in link was not recognized.".into();
                }
            },
        ));
    }
    if s.advanced {
        let settings = col()
            .key("connection-panel")
            .w_full()
            .gap(6.)
            .child(label("Spotify app client ID", 12., 650., MUTED))
            .child(
                text_input(&s.client_id, TextStyle::new(13., 500.))
                    .key("client-id")
                    .label("Spotify app client ID")
                    .single_line()
                    .h(34.)
                    .px(8.)
                    .fill(c(CARD))
                    .color(c(PRIMARY))
                    .on_edit(|s: &mut State| &mut s.client_id),
            )
            .child(label("Registered loopback redirect URI", 12., 650., MUTED))
            .child(
                text_input(&s.redirect, TextStyle::new(13., 500.))
                    .key("redirect")
                    .label("Loopback redirect URI")
                    .single_line()
                    .h(34.)
                    .px(8.)
                    .fill(c(CARD))
                    .color(c(PRIMARY))
                    .on_edit(|s: &mut State| &mut s.redirect),
            );
        panel = panel.child(reveal(settings, 6., 0.20));
    }
    if !s.status.is_empty() {
        panel = panel.child(label(s.status.clone(), 12., 510., MUTED));
    }
    let mut composition = row().gap(30.).center_y();
    if width >= 820. {
        let side = (width * 0.32)
            .clamp(275., 400.)
            .min((height - 90.).max(250.));
        composition = composition.child(
            col().gap(10.).child(artwork(side, 2)).child(
                row()
                    .w_full()
                    .justify_between()
                    .child(kicker("THE LISTENING ROOM", ACCENT))
                    .child(label("VOL. 01", 10., 650., MUTED)),
            ),
        );
    }
    col()
        .h_full()
        .w_full()
        .fill(c(BG))
        .radial_gradient([0.20, 0.38], 650., [(0., c(0x38251c)), (1., c(BG))])
        .scroll(ScrollSpec::default())
        .center()
        .padding(16.)
        .child(composition.child(panel))
}

fn content(s: &State, compact: bool, phone: bool, width: f32, height: f32, hover_reveal: bool) -> El {
    let mut section = col().w_full().gap(15.).pb(12.);
    if !s.status.is_empty() {
        section = section.child(
            col()
                .padding(9.)
                .radius(8.)
                .fill(c(CARD))
                .w_full()
                .child(label(
                    s.status.clone(),
                    12.,
                    520.,
                    if s.status.starts_with("Couldn't") {
                        ERROR
                    } else {
                        MUTED
                    },
                )),
        );
    }
    match s.page {
        Page::Home => {
            let section = section.child(crate::explore_view::stats(s, width, phone));
            // Keep an already-connected desktop account's shelf separate from local stats.
            if !phone && s.account.is_some() {
                section.child(home(s, compact, width, height))
            } else {
                section
            }
        }
        Page::Explore => section.child(crate::explore_view::render(s, hover_reveal, phone)),
        Page::SpotifyConnect => section.child(login(s, width, height)),
        Page::SpotifyLibrary => section.child(crate::spotify_shelf_view::render(s)),
        Page::Search => {
            let section = if phone {
                section.child(crate::navigation::search_box(s).grow(0.).w_full())
            } else { section };
            section.child(crate::search_view::render(s, compact, hover_reveal))
        }
        Page::Profile => section.child(crate::profile_view::render(s, compact, phone)),
        Page::Settings => section.child(crate::settings_view::render(s, width)),
        Page::Playlist => section.child(playlist(s, compact, hover_reveal)),
        Page::Local => section.child(local_view(s, hover_reveal)),
        Page::Sources => section.child(sources_view(s, compact, hover_reveal)),
        Page::Catalog => {
            let section = if phone {
                section.child(crate::explore_view::phone_meta_tabs(s, true))
            } else { section };
            section.child(crate::catalog_view::catalog(s, compact, phone))
        }
        Page::Liked => {
            let section = section.child(hero(
                "COLLECTION",
                "Liked Songs",
                &format!("{} saved tracks", s.liked_total),
                "♥",
                button(
                    "liked-open",
                    if s.premium {
                        "Play liked songs"
                    } else {
                        "Open on web"
                    },
                    true,
                    |s| {
                        if s.premium && !s.liked.is_empty() {
                            s.local_audio.stop();
                            s.cancel_server_playback();
                            s.transport.use_spotify();
                            s.send(Cmd::PlayUris {
                                uris: s.liked.iter().map(|t| t.uri.clone()).collect(),
                                offset_uri: None,
                            });
                        } else {
                            s.open("spotify:collection:tracks".into());
                        }
                    },
                ),
            ));
            section
                .child(track_list(s, &s.liked, compact, hover_reveal))
                .child(pagination(s, s.liked.len(), s.liked_total))
        }
        Page::Queue => {
            let mut section =
                section.child(heading("Queue", "See what’s playing and what’s next."));
            if let Some(track) = &s.current {
                let uri = track.uri.clone();
                section = section.child(hero(
                    "NOW PLAYING",
                    &track.name,
                    &track.artists,
                    &initial(&track.name),
                    button("queue-current", "Open on web", true, move |s| {
                        s.open(uri.clone())
                    }),
                ));
            }
            section
                .child(label("Up next", 19., 700., PRIMARY))
                .child(track_list(s, &s.queue, compact, hover_reveal))
        }
    }
}

fn hero(kicker: &str, title: &str, sub: &str, icon: &str, action: El) -> El {
    let palette = if icon == "♪" {
        1
    } else if icon == "♥" {
        0
    } else {
        ink(title)
    };
    let (a, b, accent) = PALETTES[palette];
    row()
        .w_full()
        .padding(22.)
        .gap(20.)
        .radius(17.)
        .fill(c(a))
        .linear_gradient(2.22, [(0., c(b)), (0.64, c(a)), (1., c(0x241915))])
        .border_gradient(1., c(accent).alpha(0.48), c(accent).alpha(0.17))
        .center_y()
        .child(sleeve_enter(
            artwork(110., palette).key("hero-sleeve"),
            0.025,
        ))
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(7.)
                .child(row().child(badge(kicker, accent)))
                .child(display(title, 35.).max_lines(2))
                .child(label(sub, 13., 500., 0xe7cfc1).wrap())
                .child(row().child(action)),
        )
}
fn heading(title: &str, subtitle: &str) -> El {
    col()
        .gap(4.)
        .child(display(title, 32.).max_lines(2))
        .child(label(subtitle, 13., 510., MUTED))
}

fn home(s: &State, compact: bool, width: f32, height: f32) -> El {
    let mut base = col().w_full().gap(18.);
    if let Some(featured) = s.playlists.first().cloned() {
        let palette = ink(&featured.name);
        let (ground, wash, accent) = PALETTES[palette];
        let title = featured.name.clone();
        base = base.child(
            row()
                .w_full()
                .center_y()
                .gap(if compact { 18. } else { 32. })
                .padding(if compact { 18. } else { 26. })
                .radius(16.)
                .fill(c(ground))
                .linear_gradient(
                    2.2,
                    [
                        (0., c(0x251b17)),
                        (0.56, c(ground)),
                        (1., c(mix_rgb(wash, ground))),
                    ],
                )
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(10.)
                        .child(kicker("FROM YOUR LIBRARY", accent))
                        .child(display(title, if compact { 34. } else { 53. }).max_lines(2))
                        .child(label(
                            format!("{} tracks", featured.track_count),
                            13.,
                            530.,
                            0xf4ddd0,
                        ))
                        .child(row().gap(8.).child(button(
                            "home-card-0",
                            "View playlist",
                            true,
                            move |s| s.select_playlist(featured.clone()),
                        ))),
                )
                .child(sleeve_enter(
                    artwork(if compact { 120. } else { 178. }, palette).key("featured-sleeve"),
                    0.025,
                )),
        );
    } else {
        base = base.child(heading(
            "Your library",
            "Use Reload to fetch your Spotify playlists.",
        ));
    }
    base = base.child(
        row()
            .w_full()
            .center_y()
            .justify_between()
            .child(display("Your playlists", 28.))
            .child(label(
                format!("{} in library", s.playlists.len()),
                11.,
                570.,
                MUTED,
            )),
    );
    // Use fewer, larger covers at narrow widths, without shrinking text.
    if s.preferences.library_display == crate::preferences::LibraryDisplay::List {
        for (i, playlist) in s.playlists.iter().enumerate() {
            let open = playlist.clone();
            base = base.child(feedback(
                row()
                    .key(format!("shelf-playlist-{i}"))
                    .role("button")
                    .label(playlist.name.clone())
                    .focusable(true)
                    .w_full()
                    .center_y()
                    .gap(9.)
                    .padding(8.)
                    .radius(8.)
                    .fill(c(SIDE))
                    .hover(c(HOVER))
                    .child(artwork(39., ink(&playlist.name)))
                    .child(
                        label(&playlist.name, 14., 660., PRIMARY)
                            .grow(1.)
                            .min_w(0.)
                            .truncate_fade(),
                    )
                    .child(label(
                        format!("{} tracks", playlist.track_count),
                        11.,
                        540.,
                        MUTED,
                    ))
                    .on_press(move |s: &mut State| s.select_playlist(open.clone())),
            ));
        }
        return base;
    }
    let columns = if width >= 685. {
        4
    } else if width >= 520. {
        3
    } else {
        2
    };
    let tile = (width - 10. * (columns as f32 - 1.)) / columns as f32;
    let size_limit = if height < 650. {
        (height - 430.).clamp(96., 170.)
    } else if compact {
        184.
    } else {
        226.
    };
    let size = (tile - 26.).clamp(84., size_limit);
    for (group, batch) in s.playlists.chunks(columns).enumerate() {
        let mut grid = row().w_full().gap(10.);
        for (i, p) in batch.iter().enumerate() {
            grid = grid.child(card(group * columns + i, p, size));
        }
        for _ in batch.len()..columns {
            grid = grid.child(el().grow(1.).min_w(0.));
        }
        base = base.child(grid);
    }
    base
}
fn card(i: usize, p: &PlaylistView, size: f32) -> El {
    let p = p.clone();
    // A visible cover with a quiet hit surface; focus and hover do not reflow the shelf.
    let card = feedback(
        col()
            .key(format!("shelf-playlist-{i}"))
            .role("button")
            .label(p.name.clone())
            .focusable(true)
            .grow(1.)
            .min_w(0.)
            .padding(8.)
            .gap(6.)
            .radius(12.)
            .fill(c(BG))
            .hover(c(HOVER))
            .hover_group()
            .child(
                artwork(size, ink(&p.name))
                    .group_scale(1.035)
                    .group_motion(motion::LEAD, motion::SETTLE)
                    .group_border(c(ACCENT).alpha(0.67)),
            )
            .child(label(p.name.clone(), 14., 680., PRIMARY).truncate_fade())
            .child(label(format!("{} tracks", p.track_count), 11., 500., MUTED))
            .on_press(move |s: &mut State| s.select_playlist(p.clone())),
    );
    if i < 8 {
        sleeve_enter(card, 0.038 + (i % 4) as f32 * 0.025)
    } else {
        card
    }
}
fn playlist(s: &State, compact: bool, hover_reveal: bool) -> El {
    let Some(p) = &s.selected else {
        return heading("Playlist", "Choose one from the sidebar.");
    };
    let uri = p.uri.clone();
    let play = move |s: &mut State| s.play_context(uri.clone());
    let palette = ink(&p.name);
    let (ground, wash, accent) = PALETTES[palette];
    let size = if compact { 76. } else { 108. };
    let glyph = if s.premium { "play" } else { "open" };
    let verb = if s.premium {
        "Play playlist"
    } else {
        "Open playlist in Spotify Web Player"
    };
    let header = row()
        .key("playlist-hero")
        .w_full()
        .center_y()
        .gap(if compact { 10. } else { 18. })
        .padding(if compact { 10. } else { 18. })
        .radius(16.)
        .fill(c(ground))
        .linear_gradient(2.22, [(0., c(wash)), (0.63, c(ground)), (1., c(0x241915))])
        .border(1., c(accent).alpha(0.28))
        .child(actions::sleeve(
            artwork(size, palette),
            size,
            "playlist-open",
            format!("{verb}: {}", p.name),
            glyph,
            true,
            true,
            false, // Whole-playlist playback is a primary action.
            play.clone(),
        ))
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(5.)
                .child(kicker("PLAYLIST", 0xf8e4d8))
                .child(display(&p.name, if compact { 25. } else { 35. }).max_lines(2))
                .child(
                    label(
                        format!("{} · {} tracks", p.owner, s.tracks_total),
                        12.,
                        570.,
                        0xf2dacc,
                    )
                    .truncate_fade(),
                ),
        );
    let mut items = vec![actions::item("playlist-menu-play", verb, glyph, true, play)];
    if s.premium {
        let uri = p.uri.clone();
        items.push(actions::item(
            "playlist-menu-web",
            "Open playlist in Spotify Web Player",
            "open",
            true,
            move |s| s.open(uri.clone()),
        ));
    }
    col()
        .w_full()
        .gap(12.)
        .child(actions::attach(
            s,
            format!("playlist-{}", p.id),
            "playlist-actions".into(),
            &p.name,
            header,
            items,
        ))
        .child(track_list(s, &s.tracks, compact, hover_reveal))
        .child(pagination(s, s.tracks.len(), s.tracks_total))
}

fn track_list(s: &State, tracks: &[TrackView], compact: bool, hover_reveal: bool) -> El {
    let mut list = col().w_full().gap(5.);
    if tracks.is_empty() {
        return list.child(label(
            if s.pending {
                "Loading…"
            } else {
                "Nothing to show yet."
            },
            13.,
            490.,
            MUTED,
        ));
    }
    let verb = if s.premium { "Play" } else { "Open in Spotify" };
    let glyph = if s.premium { "play" } else { "open" };
    list = list.child(
        row()
            .h(25.)
            .w_full()
            .px(8.)
            .gap(7.)
            .center_y()
            .child(label("#", 10., 700., MUTED).w(20.))
            .child(el().w(44.))
            .child(label("TITLE", 10., 730., MUTED).grow(1.).min_w(0.))
            .child(if compact {
                el()
            } else {
                label("ALBUM", 10., 730., MUTED).w(145.)
            })
            .child(label("TIME", 10., 730., MUTED).w(38.))
            .child(el().w(42.)),
    );
    for (i, t) in tracks.iter().enumerate() {
        let id = format!("spotify-{:?}-{i}-{}", s.page, t.uri);
        let play_title = format!("{verb}: {}", t.name);
        let base = row()
            .key(format!("track-{i}"))
            .w_full()
            .h(56.)
            .px(8.)
            .gap(7.)
            .center_y()
            .radius(10.)
            .fill(c(if i % 2 == 0 { ROW } else { BG }))
            .hover(c(HOVER))
            .hover_motion(motion::fade(0.14), motion::fade(0.15))
            .child(label(format!("{:02}", i + 1), 11., 520., MUTED).w(20.))
            .child(actions::sleeve(
                artwork(44., ink(&t.album)),
                44.,
                format!("open-track-{i}"),
                play_title.clone(),
                glyph,
                true,
                false,
                hover_reveal,
                move |s| s.play_selection(i),
            ))
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(2.)
                    .child(label(&t.name, 13., 650., PRIMARY).truncate_fade())
                    .child(label(&t.artists, 11., 500., MUTED).truncate_fade()),
            )
            .child(if compact {
                el()
            } else {
                label(&t.album, 11., 490., MUTED).w(145.).truncate_fade()
            })
            .child(label(duration(t.duration_ms), 11., 520., MUTED).w(38.));
        let mut items = vec![actions::item(
            format!("track-menu-play-{i}"),
            play_title,
            glyph,
            true,
            move |s| s.play_selection(i),
        )];
        if s.premium {
            let uri = t.uri.clone();
            items.push(actions::item(
                format!("track-menu-open-{i}"),
                "Open in Spotify Web Player",
                "open",
                true,
                move |s| s.open(uri.clone()),
            ));
        }
        list = list.child(actions::attach(
            s,
            id,
            format!("track-actions-{i}"),
            &t.name,
            base,
            items,
        ));
    }

    list
}
fn pagination(s: &State, shown: usize, total: u32) -> El {
    if !s.pending && (shown as u32) < total {
        row().child(button(
            "more",
            format!("Load more ({shown} of {total})"),
            false,
            State::more,
        ))
    } else {
        el()
    }
}

fn web_footer(_s: &State, compact: bool) -> El {
    row()
        .w_full()
        .min_h(64.)
        .padding(if compact { 8. } else { 12. })
        .gap(10.)
        .border_sides([1., 0., 0., 0.], c(LINE))
        .center_y()
        .child(artwork(34., 1))
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(2.)
                .child(label("Spotify", 13., 680., PRIMARY))
                .child(label("Free plays in your browser.", 11., 500., MUTED).truncate_fade()),
        )
        .child(button(
            "footer-web",
            "Open Web Player",
            false,
            State::open_web,
        ))
        .child(button("premium", "Play in Sillypee · Premium", true, |s| {
            s.send(Cmd::EnablePlayer)
        }))
}

fn keys_trigger(key: &str) -> El {
    button(key, "Shortcuts", false, |s| {
        s.shortcuts_open = !s.shortcuts_open
    })
    .help("Keyboard shortcuts")
}

pub(crate) fn smoky_glass(panel: El, radius: f32, solid: bool) -> El {
    let panel = panel
        .radius(radius)
        .fill(c(0x221a1d).alpha(if solid { 1. } else { 0.92 }))
        .linear_gradient(
            2.1,
            [
                (0., c(0x42313c).alpha(if solid { 1. } else { 0.85 })),
                (0.58, c(0x261e24).alpha(if solid { 1. } else { 0.90 })),
                (1., c(0x1c171a).alpha(if solid { 1. } else { 0.95 })),
            ],
        )
        .border_gradient(1., c(0xf6d8c5).alpha(0.57), c(0x912d61).alpha(0.25))
        .shadow(15., 34., c(0x08040a).alpha(0.66));
    if solid {
        panel
    } else {
        panel.backdrop_blur(16.)
    }
}

fn overlays(
    s: &State,
    info: &TransportInfo,
    content: El,
    width: f32,
    height: f32,
    inset: f32,
    solid: bool,
    docked: bool,
    show_player: bool,
    phone: bool,
    phone_tabs: bool,
    queue_docked: bool,
    signal_queue: bool,
) -> El {
    let mut root =
        el().w_full()
            .h_full()
            .child(content)
            .key_layer(move |s: &mut State, event, tx| {
                if queue_docked && s.queue_panel_open && event.key == rune::Key::Escape {
                    crate::queue_view::close(s, tx);
                    return true;
                }
                if event.mods.shift && event.is_command('l') {
                    crate::navigation::toggle_library(s, tx, docked);
                    return true;
                }
                if !docked
                    && event.key == rune::Key::Escape
                    && s.library_drawer_open
                    && s.row_menu.is_none()
                    && !s.shortcuts_open
                {
                    crate::navigation::close_library(s, tx, false);
                    return true;
                }
                false
            });
    let mut orbit_anchor = None;
    let mut attached_queue = false;
    if show_player && info.source == "local" {
        let rect = signal_deck::placement(s, width, height, inset, phone, phone_tabs,
            s.island_open || signal_queue);
        orbit_anchor = Some((rect.w, rect.y));
        if signal_queue
            && let Some(queue) = crate::queue_view::signal_panel(s, rect.w, rect.h, rect.x, rect.y)
        {
            root = root.child(signal_deck::dim(width, height, "signal-queue-backdrop")).child(queue);
            attached_queue = true;
        } else {
            if s.island_open {
                root = root.child(signal_deck::dim(width, height, "signal-deck-backdrop"));
            }
            root = root.child(signal_deck::render(s, info, rect, height, phone, solid));
        }
    } else if show_player {
        let base = if phone_tabs {
            inset + crate::navigation::PHONE_TABS_HEIGHT + 7.
        } else {
            DESKTOP_PLAYER_BOTTOM
        };
        let stream = s.server_stream_ui();
        let progressive = stream.is_some();
        let (w, h, player) = if let Some(stream) = stream {
            let rail = if phone { 0. } else { crate::navigation::SIGNAL_RAIL_WIDTH };
            let w = (width - rail - 2. * inset).clamp(1., STREAM_PLAYER_WIDTH);
            (w, STREAM_PLAYER_HEIGHT, streaming_player(s, info, stream, w, solid))
        } else {
            let w = (if s.island_open { 536_f32 } else { 464. })
                .min(width - if phone_tabs { inset * 2. } else { 32. });
            let mut h = if s.island_open {
                if info.source == "spotify" { 216. } else { 176. }
            } else { 68. };
            if s.bookmark_available() {
                h += bookmark_view::QUICK_HEIGHT;
            }
            if s.island_open && w < 320.
                && (s.sleep_timer_available() || playback_rate_view::available(s))
            {
                h += 50.;
            }
            orbit_anchor = Some((w, (height - h - base).max(0.)));
            (w, h, orbit_island(s, info, w, h, solid))
        };
        let x = if progressive { width - inset - w } else { (width - w) * 0.5 };
        root = root.child(player.absolute(x, (height - h - base).max(0.)).raise());
    }
    if !docked {
        root = crate::navigation::drawer(root, s, width, height, inset);
    }
    if s.shortcuts_open {
        let w = (width - 2. * inset).clamp(1., 338.);
        let h = (height - 2. * inset).clamp(1., 389.);
        root = root.child(signal_deck::dim(width, height, "shortcut-backdrop"))
            .child(shortcuts_sheet(s, solid, w, h)
                .absolute(width - inset - w, inset).raise());

    }
    if !queue_docked && !attached_queue && let Some(panel) = crate::queue_view::panel(s, width, height, true) {
        root = root.child(el().key("local-queue-backdrop").w_full().h_full()
            .absolute(0., 0.).fill(c(BG).alpha(0.52)).raise()).child(panel);
    }
    if let Some((backdrop, panel)) = bookmark_view::overlay(
        s, info, width, height, inset, solid, orbit_anchor,
    ) {
        if let Some(backdrop) = backdrop {
            root = root.child(backdrop);
        }
        root = root.child(panel);
    }
    if let Some((backdrop, panel)) = sleep_timer_view::overlay(
        s, width, height, inset, solid, orbit_anchor,
    ) {
        if let Some(backdrop) = backdrop {
            root = root.child(backdrop);
        }
        root = root.child(panel);
    }
    if let Some((backdrop, panel)) =
        playback_rate_view::overlay(s, width, height, inset, solid, orbit_anchor)
    {
        if let Some(backdrop) = backdrop {
            root = root.child(backdrop);
        }
        root = root.child(panel);
    }
    root
}

fn streaming_player(s: &State, info: &TransportInfo, ui: crate::server_session::StreamUi<'_>, width: f32, solid: bool) -> El {
    use crate::server_session::Phase;
    let l = s.preferences.language;
    let origin = l.tr("Home server", "Servidor local");
    let identity = if width < 320. || ui.artist.is_empty() {
        origin.to_owned()
    } else {
        format!("{} · {origin}", ui.artist)
    };
    let mut top = row().w_full().gap(7.).center_y()
        .child(artwork(36., ink(ui.id)))
        .child(col().grow(1.).min_w(0.).gap(2.)
            .child(label(&info.title, 14., 730., PRIMARY).truncate_fade())
            .child(label(identity, 11., 530., MUTED).truncate_fade()));
    match ui.phase {
        Phase::Starting => {
            top = top.child(button("stream-cancel", "Cancel", false, |s| {
                s.apply_transport(Playback::Stop);
            }).h(44.));
        }
        Phase::Failed | Phase::SeekFailed => {
            top = top.child(button("stream-retry",
                if ui.phase == Phase::SeekFailed { "Restart track" } else { "Retry from start" },
                true, State::retry_server_stream).h(44.));
        }
        phase => {
            if matches!(phase, Phase::Playing | Phase::Paused) {
                top = top.child(orbit_action("stream-toggle",
                    if info.playing { "Pause" } else { "Play" },
                    if info.playing { "pause" } else { "play" },
                    true, true, Playback::Toggle).size(44., 44.));
            }
            top = top.child(orbit_action("stream-stop", "Stop home-server playback", "stop",
                true, false, Playback::Stop).size(44., 44.));
        }
    }
    let mut status = row().w_full().gap(6.).center_y()
        .child(orbit_icon(if info.playing { "bars" } else if ui.phase == Phase::Paused { "pause" } else { "details" }, ACCENT))
        .child(label(ui.phase.label(), 12., 670., ACCENT).key("stream-phase").grow(1.).min_w(0.).truncate_fade());
    let elapsed = duration(info.position_ms);
    let time = if let Some(total) = ui.duration_ms {
        format!("{elapsed} / {}", duration(total))
    } else {
        elapsed
    };
    status = status.child(label(
        if matches!(ui.phase, Phase::Seeking | Phase::SeekFailed) { format!("Last played {time}") } else { time },
        11., 590., MUTED
    ).key("stream-elapsed"));
    let drag_target = s.scrub.filter(|(key, _)| *key == "stream-seek")
        .and_then(|(_, ms)| ui.seek_limit_ms.map(|limit| ms.min(limit)));
    let marker = ui.seek_target_ms.or(drag_target);
    let hint = if let Some(target) = ui.seek_target_ms {
        label(format!("Target {}", duration(target)), 11., 650., ACCENT).key("stream-seek-target")
    } else if let Some(target) = drag_target {
        label(format!("Release to jump to {}", duration(target)), 11., 650., ACCENT).key("stream-seek-target")
    } else if let Some(error) = ui.error {
        label(error, 11., 520., MUTED)
    } else if ui.phase.can_toggle() && !ui.seek_available {
        label("Seeking unavailable for this stream", 11., 520., MUTED).key("stream-unavailable")
    } else {
        label(
            l.tr("Speed, bookmarks, sleep: device files only.",
                 "Herramientas de pista: solo archivos locales."),
            11., 520., MUTED,
        ).key("stream-local-tools-note")
    }.w_full().h(14.).shrink_by(0.).max_lines(1).truncate_fade();
    let timeline = stream_timeline(
        (width - 24.).max(1.), info.position_ms, ui.duration_ms.unwrap_or(0), ui.seek_limit_ms, marker
    );
    signal_deck::panel_surface(
        col().key("stream-player").w(width).h(STREAM_PLAYER_HEIGHT).padding(11.).gap(4.)
            .center_y().child(top).child(status).child(hint).child(timeline),
        15., solid,
    )
}

fn stream_timeline(width: f32, actual: u32, total: u32, limit: Option<u32>, target: Option<u32>) -> El {
    const KEY: &str = "stream-seek";
    let pad = 6.;
    let rail = (width - 2. * pad).max(1.);
    let x = |ms: u32| pad + rail * ms.min(total) as f32 / total.max(1) as f32;
    let done = x(actual);
    let mut track = el().w_full().h(30.).shrink_by(0.).min_w(0.)
        .child(el().w(rail).h(1.).fill(c(LINE)).absolute(pad, 14.).inert());
    for i in 0..=12 {
        let tick = if i % 3 == 0 { 6. } else { 3. };
        track = track.child(el().size(1., tick).fill(c(0x587985)).inert()
            .absolute(pad + rail * i as f32 / 12., 14. - (tick - 1.) * 0.5));
    }
    if actual > 0 {
        track = track.child(el().w(done - pad).h(2.).radius(1.)
            .fill(c(if limit.is_some() || target.is_some() { ACCENT } else { MUTED })).absolute(pad, 14.));
    }
    if let Some(at) = target {
        let marker = x(at);
        if (marker - done).abs() > 3. {
            track = track.child(el().w((marker - done).abs()).h(2.)
                .fill(c(0xa58270)).absolute(marker.min(done), 14.));
        }
        track = track.child(el().size(12., 12.).radius(6.).fill(c(CARD))
            .border(2., c(ACCENT)).absolute(marker - 6., 9.));
    } else if limit.is_some() {
        track = track.child(el().size(10., 10.).radius(5.).fill(c(PRIMARY)).absolute(done - 5., 10.));
    }
    let Some(limit) = limit else { return track.key("stream-progress"); };
    track.key(KEY).role("slider").label("Seek within this server track")
        .range_value(f64::from(target.unwrap_or(actual).min(limit)), 0., f64::from(limit))
        .range_step(5_000.).focusable(true).focus_ring(2., 1., c(ACCENT))
        .on_step(move |s: &mut State, delta, _| {
            let to = (i64::from(actual) + i64::from(delta) * 5_000).clamp(0, i64::from(limit)) as u32;
            s.commit_stream_seek(to);
        })
        .on_drag(move |s: &mut State, drag, _| {
            let width = (drag.w - 2. * pad).max(1.);
            let relative = ((drag.x - pad) / width).clamp(0., 1.);
            let to = ((relative * total as f32) as u32).min(limit);
            match drag.phase {
                rune::Phase::Up => {
                    let active = s.scrub.take().is_some_and(|(key, _)| key == KEY);
                    if active && !drag.cancelled() { s.commit_stream_seek(to); }
                }
                rune::Phase::Down => s.scrub = Some((KEY, to)),
                _ if s.scrub.is_some_and(|(key, _)| key == KEY) => s.scrub = Some((KEY, to)),
                _ => {}
            }
        })
}

fn orbit_island(s: &State, info: &TransportInfo, width: f32, height: f32, solid: bool) -> El {
    let expanded = s.island_open;
    let playback_label = if info.playing { "Pause" } else { "Play" };
    let palette = ink(&info.title);
    let art_size = if expanded { 52. } else { 40. };
    let art = (if info.source == "local" && s.server_track_label.is_none() {
        if let Some(path) = s.local_audio.snapshot().path.as_deref() {
            local_sleeve(s, path, art_size, palette)
        } else {
            artwork(art_size, palette)
        }
    } else {
        artwork(art_size, palette)
    })
    .key("orbit-sleeve");
    let name = if info.title.is_empty() {
        "Nothing playing".to_owned()
    } else {
        info.title.clone()
    };
    let subtitle = if info.subtitle.is_empty() {
        if info.source == "local" {
            "Local audio"
        } else {
            "Spotify Premium"
        }
        .to_owned()
    } else {
        info.subtitle.clone()
    };
    let timer_available = s.sleep_timer_available();
    let timer_inline = timer_available && width >= 426.;
    let rate_available = playback_rate_view::available(s);
    let rate_inline = rate_available && (!expanded || width >= 320.);
    // At the narrowest logical width let artwork and title breathe.
    // Expanding Orbit brings the normal full transport back.
    let narrow_compact = rate_inline && !expanded && width < 320.;
    let subtitle = if timer_available && !timer_inline && !expanded {
        match s.sleep_timer_view() {
            crate::sleep_timer_runtime::TimerView::Countdown(secs) =>
                format!("Sleep {:02}:{:02}", secs / 60, secs % 60),
            crate::sleep_timer_runtime::TimerView::EndOfTrack => "Sleep at track end".into(),
            crate::sleep_timer_runtime::TimerView::Finished => "Timer ended · Paused".into(),
            crate::sleep_timer_runtime::TimerView::Off => subtitle,
        }
    } else {
        subtitle
    };
    let meta = col()
        .grow(1.)
        .min_w(0.)
        .gap(2.)
        .child(label(name, if expanded { 17. } else { 14. }, 720., PRIMARY).truncate_fade())
        .child(label(subtitle, 11., 520., MUTED).truncate_fade());
    let title_control = feedback(
        row()
            .key("island-title")
            .role("button")
            .label(if expanded {
                "Collapse Orbit player"
            } else {
                "Expand Orbit player"
            })
            .focusable(true)
            .grow(1.)
            .min_w(0.)
            .gap(10.)
            .center_y()
            .radius(10.)
            .child(art)
            .child(meta)
            .on_press(|s: &mut State| s.island_open = !s.island_open),
    );
    let mut transport = row().gap(5.).center_y();
    if !narrow_compact {
        transport = transport.child(orbit_action(
            "island-prev",
            "Previous track",
            "previous",
            info.can_skip,
            false,
            Playback::Previous,
        ));
    }
    transport = transport.child(orbit_action(
            "island-toggle",
            playback_label,
            if info.playing { "pause" } else { "play" },
            info.can_play,
            true,
            Playback::Toggle,
        ));
    if !narrow_compact {
        transport = transport.child(orbit_action(
            "island-next",
            "Next track",
            "next",
            info.can_skip,
            false,
            Playback::Next,
        ));
    }
    let other = if info.source == "local" && s.local_audio.queue_owned() {
        orbit_button(crate::queue_view::PLAYER_TRIGGER, "Open local queue", "queue", true, false, |_| {})
            .expanded(s.queue_panel_open)
            .on_press(|s: &mut State, tx: &mut rune::Tx| {
                crate::queue_view::toggle(s, tx, crate::queue_view::PLAYER_TRIGGER);
            })
    } else {
        orbit_button(
            "island-expand",
            if expanded { "Collapse player" } else { "Expand player" },
            if expanded { "down" } else { "up" }, true, false,
            |s| s.island_open = !s.island_open,
        )
    };
    if !narrow_compact || width >= 255. {
        transport = transport.child(other);
    }
    let transport = if timer_inline {
        transport.child(sleep_timer_view::control(s))
    } else {
        transport
    };
    let mut panel = col()
        .key("orbit-player")
        .size(width, height)
        .lead(motion::LEAD, motion::TRAIL)
        .motion(motion::SOFT)
        .opacity_motion(motion::fade(0.22))
        .transition(Transition::offset(0., 10.).combined(Transition::scale(0.975)))
        .transition_motion(motion::fade(0.23), motion::fade(0.14))
        .px(if expanded { 16. } else { 11. })
        .py(if expanded { 12. } else { 10. })
        .gap(8.);
    let mut head = row()
        .key("orbit-head")
        .w_full()
        .center_y()
        .gap(9.)
        .frame_motion(motion::LEAD)
        .child(title_control);
    if rate_inline {
        head = head.child(playback_rate_view::control(s));
    }
    panel = panel.child(head.child(transport));
    if expanded {
        let status = if info.source == "local" && s.local_audio.snapshot().crossfading {
            "CROSSFADING"
        } else if info.playing {
            "PLAYING NOW"
        } else {
            "ORBIT PLAYER"
        };
        let repeat = match info.repeat {
            "one" => "Repeat one",
            "all" => "Repeat all",
            _ => "Repeat off",
        };
        let mut controls = row()
            .w_full()
            .center_y()
            .gap(6.)
            .child(
                kicker(status, if info.playing { ACCENT } else { MUTED })
                    .grow(1.)
                    .truncate_fade(),
            )
            .child(mode_chip(
                "island-shuffle",
                if info.shuffle {
                    "Shuffle on"
                } else {
                    "Shuffle"
                },
                "shuffle",
                info.can_toggle_modes && info.can_skip,
                info.shuffle,
                Playback::Shuffle,
            ))
            .child(mode_chip(
                "island-repeat",
                repeat,
                "repeat",
                info.can_toggle_modes,
                info.repeat != "off",
                Playback::Repeat,
            ))
            .child(orbit_button(
                "island-stop",
                "Stop local playback",
                "stop",
                info.can_play && info.source == "local",
                false,
                |s| {
                    s.apply_transport(Playback::Stop);
                },
            ))
            .child(orbit_button(
                "island-help",
                "Keyboard shortcuts",
                "keys",
                true,
                false,
                |s| s.shortcuts_open = !s.shortcuts_open,
            ));
        if timer_available && !timer_inline && width >= 320. {
            controls = controls.child(sleep_timer_view::control(s));
        }
        let mut seek = slider(
            s,
            "orbit-seek",
            "Playback position",
            info.position_ms,
            if info.can_seek { info.duration_ms } else { 0 },
            5000,
            |s, value| { s.apply_transport(Playback::Seek(value)); },
        ).grow(1.).min_w(0.);
        if s.bookmark_available() && info.can_seek {
            seek = seek.child(bookmark_view::notches(s, info.duration_ms));
        }
        let timeline = row()
            .w_full()
            .center_y()
            .gap(7.)
            .child(label(duration(info.position_ms), 10., 640., MUTED).font_features([(*b"tnum", 1)]).w(38.))
            .child(seek)
            .child(label(duration(info.duration_ms), 10., 640., MUTED).font_features([(*b"tnum", 1)]).w(38.));
        let mut details = col()
            .key("orbit-details")
            .w_full()
            .gap(8.)
            .child(timeline)
            .child(controls);
        if width < 320. && (timer_available || rate_available) {
            let l = s.preferences.language;
            let mut extras = row().w_full().gap(7.).center_y()
                .child(label(
                    if rate_available && !timer_available {
                        l.tr("Playback speed", "Velocidad")
                    } else {
                        l.tr("Sleep timer", "Temporizador")
                    },
                    11., 610., MUTED,
                ).grow(1.).min_w(0.).truncate_fade());
            if timer_available {
                extras = extras.child(sleep_timer_view::control(s));
            }
            if rate_available {
                extras = extras.child(playback_rate_view::control(s));
            }
            details = details.child(extras);
        }
        if info.source == "spotify" {
            let vol = s.playback.as_ref().and_then(|p| p.volume).unwrap_or(70);
            details = details.child(
                row()
                    .w_full()
                    .center_y()
                    .gap(8.)
                    .child(label("Volume", 11., 600., MUTED))
                    .child(
                        slider(
                            s,
                            "spotify-volume",
                            "Volume",
                            u32::from(vol),
                            100,
                            5,
                            |s, value| s.send(Cmd::SetVolume(value as u8)),
                        )
                        .w(76.),
                    )
                    .child(el().grow(1.))
                    .child(button("devices", "Playback devices", false, |s| {
                        s.devices_open = !s.devices_open;
                        if s.devices_open {
                            s.island_open = false;
                            s.send(Cmd::LoadDevices);
                        }
                    })),
            );
        }
        panel = panel.child(
            details
                .transition(Transition::offset(0., 6.).combined(Transition::opacity()))
                .transition_motion(motion::fade(0.19), Anim::INSTANT)
                .enter_delay(0.05),
        );
    }
    if s.bookmark_available() {
        panel = panel.child(bookmark_view::quick_actions(s, width < 355.));
    }
    smoky_glass(panel, if expanded { 26. } else { 34. }, solid)
}

fn mode_chip(
    key: &'static str,
    title: &'static str,
    icon: &'static str,
    enabled: bool,
    selected: bool,
    action: Playback,
) -> El {
    feedback(
        row()
            .key(key)
            .role("button")
            .label(title)
            .focusable(enabled)
            .disabled(!enabled)
            .px(8.)
            .h(34.)
            .gap(4.)
            .center_y()
            .radius(17.)
            .fill(
                c(if selected { 0x593d4e } else { 0x382a34 }).alpha(if enabled {
                    1.
                } else {
                    0.45
                }),
            )
            .hover(c(0x634957))
            .border(1., c(ACCENT).alpha(if selected { 0.49 } else { 0.09 }))
            .child(orbit_icon(icon, if selected { ACCENT } else { MUTED }))
            .child(label(
                title,
                11.,
                620.,
                if selected { ACCENT } else { MUTED },
            ))
            .on_press(move |s: &mut State| {
                if enabled {
                    s.apply_transport(action);
                }
            }),
    )
}

fn orbit_action(
    key: &'static str,
    title: &'static str,
    icon: &'static str,
    enabled: bool,
    accent: bool,
    action: Playback,
) -> El {
    orbit_button(key, title, icon, enabled, accent, move |s| {
        s.apply_transport(action);
    })
}
fn orbit_button(
    key: &'static str,
    title: &'static str,
    icon: &'static str,
    enabled: bool,
    accent: bool,
    apply: impl Fn(&mut State) + 'static,
) -> El {
    let size = if accent { 40. } else { 34. };
    let primary = if key == "island-toggle" {
        0xf6f6f5
    } else {
        ACCENT
    };
    let fg = if accent { ON_ACCENT } else if enabled { PRIMARY } else { MUTED };
    let glyph = match icon {
        "play" | "pause" => motion::swap_glyph(orbit_icon("play", fg), orbit_icon("pause", fg), icon == "pause"),
        "up" | "down" => motion::swap_glyph(orbit_icon("up", fg), orbit_icon("down", fg), icon == "down"),
        _ => orbit_icon(icon, fg),
    };
    feedback(
        el().key(key)
            .role("button")
            .label(title)
            .help(title)
            .focusable(enabled)
            .disabled(!enabled)
            .size(size, size)
            .radius(size * 0.5)
            .center()
            .fill(c(if accent { primary } else { 0x343436 }).alpha(if enabled { 1. } else { 0.48 }))
            .hover(c(if accent { 0xdddddc } else { 0x464649 }))
            .child(glyph)
            .on_press(move |s: &mut State| {
                if enabled {
                    apply(s);
                }
            }),
    )
}

pub(crate) fn orbit_icon(icon: &str, color: u32) -> El {
    let paths: &[&[[f32; 2]]] = match icon {
        "download" => &[
            &[[9., 2.5], [9., 11.]],
            &[[5.8, 8.3], [9., 11.5], [12.2, 8.3]],
            &[[3., 12.5], [3., 15.5], [15., 15.5], [15., 12.5]],
        ],
        "more" => &[
            &[[4.5, 9.], [5.1, 9.]],
            &[[8.7, 9.], [9.3, 9.]],
            &[[12.9, 9.], [13.5, 9.]],
        ],
        "queue" => &[
            &[[4., 5.], [14., 5.]], &[[4., 9.], [14., 9.]], &[[4., 13.], [12., 13.]],
        ],
        "open" => &[&[[7., 4.], [14., 4.], [14., 11.]], &[[14., 4.], [5., 13.]]],
        "waiting" => &[
            &[[9., 3.], [13.3, 4.7], [15., 9.], [13.3, 13.3], [9., 15.], [4.7, 13.3], [3., 9.], [4.7, 4.7], [9., 3.]],
            &[[9., 5.8], [9., 9.], [11.5, 10.5]],
        ],
        "details" => &[
            &[[9., 4.5], [9., 5.]],
            &[[9., 8.], [9., 14.]],
            &[[7., 14.], [11., 14.]],
        ],
        "add" => &[&[[9., 4.], [9., 14.]], &[[4., 9.], [14., 9.]]],
        "bars" => &[
            &[[4., 10.], [4., 14.]],
            &[[9., 5.], [9., 14.]],
            &[[14., 8.], [14., 14.]],
        ],
        "play" => &[&[[6., 4.], [14., 9.], [6., 14.], [6., 4.]]],
        "pause" => &[&[[6., 4.], [6., 14.]], &[[12., 4.], [12., 14.]]],
        "previous" => &[
            &[[4., 4.], [4., 14.]],
            &[[13., 4.], [6., 9.], [13., 14.], [13., 4.]],
        ],
        "next" => &[
            &[[14., 4.], [14., 14.]],
            &[[5., 4.], [12., 9.], [5., 14.], [5., 4.]],
        ],
        "up" => &[&[[5., 11.], [9., 7.], [13., 11.]]],
        "down" => &[&[[5., 7.], [9., 11.], [13., 7.]]],
        "stop" => &[&[[5., 5.], [13., 5.], [13., 13.], [5., 13.], [5., 5.]]],
        "shuffle" => &[
            &[[3., 5.], [6., 5.], [12., 13.], [15., 13.]],
            &[[13., 11.], [15., 13.], [13., 15.]],
            &[[3., 13.], [6., 13.], [12., 5.], [15., 5.]],
            &[[13., 3.], [15., 5.], [13., 7.]],
        ],
        "repeat" => &[
            &[[4., 7.], [4., 5.], [14., 5.]],
            &[[12., 3.], [14., 5.], [12., 7.]],
            &[[14., 11.], [14., 13.], [4., 13.]],
            &[[6., 11.], [4., 13.], [6., 15.]],
        ],
        "keys" => &[
            &[[2., 5.], [16., 5.], [16., 13.], [2., 13.], [2., 5.]],
            &[[5., 8.], [6., 8.]],
            &[[8.5, 8.], [9.5, 8.]],
            &[[12., 8.], [13., 8.]],
            &[[6., 10.5], [12., 10.5]],
        ],
        "close" => &[&[[5., 5.], [13., 13.]], &[[13., 5.], [5., 13.]]],
        _ => &[],
    };
    let shape = paths.iter().fold(Shape::new(), |shape, path| {
        shape.stroke(path.to_vec(), 1.55, c(color))
    });
    el().size(18., 18.).shape(shape)
}

fn shortcuts_sheet(s: &State, solid: bool, w: f32, h: f32) -> El {
    let cmd = if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl"
    };
    let l = s.preferences.language;
    let name = l.tr("Shortcuts", "Atajos");
    let panel = col()
        .key("shortcut-sheet").role("dialog").label(name)
        .size(w, h)
        .padding(if w < 285. { 10. } else { 16. })
        .gap(8.)
        .transition(Transition::offset(0., -7.).combined(Transition::scale(0.98)))
        .transition_motion(motion::fade(0.19), motion::fade(0.12))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(display(name, if w < 285. { 22. } else { 27. }).grow(1.).min_w(0.).truncate_fade())
                .child(orbit_button(
                    "close-shortcuts",
                    "Close shortcuts",
                    "close",
                    true,
                    false,
                    |_| {},
                ).press_on_return().on_press(crate::close_shortcuts)),
        );
    let mut list = col().w_full().grow(1.).min_h(0.).gap(7.)
        .scroll(ScrollSpec::default());
    for (verb, keys) in [
        ("Play or pause", format!("{cmd} + Space")),
        ("Previous / next track", format!("{cmd} + ← / →")),
        ("Seek five seconds", format!("{cmd} + Shift + ← / →")),
        ("Shuffle", format!("{cmd} + Shift + S")),
        ("Cycle repeat", format!("{cmd} + Shift + R")),
        ("Open or fold the player", format!("{cmd} + Shift + P")),
        ("Focus global search", format!("{cmd} + K")),
        ("Open or close library", format!("{cmd} + Shift + L")),
        ("Show or hide shortcuts", format!("{cmd} + Shift + K")),
    ] {
        list = list.child(
            row().w_full().center_y().gap(4.).min_h(23.).shrink_by(0.)
                .child(label(verb, 12., 570., PRIMARY).grow(1.).min_w(0.).truncate_fade())
                .child(
                    el().h(22.)
                        .px(6.)
                        .radius(5.)
                        .center()
                        .fill(c(signal_deck::UTILITY_SURFACE)).shrink_by(0.)
                        .child(label(keys, 10., 650., ACCENT)),
                ),
        );
    }
    list = list.child(
        label(
            l.tr("Shortcuts leave text fields alone.", "Los atajos no afectan a los campos de texto."),
            11.,
            510.,
            MUTED,
        )
        .wrap(),
    );
    if s.control_api.is_some() {
        list = list.child(kicker("LOCAL CONTROL API ACTIVE", ACCENT));
    }
    signal_deck::panel_surface(panel.child(list), 17., solid)
        .modal_tx(true, crate::close_shortcuts)
}

fn slider(
    s: &State,
    key: &'static str,
    title: &'static str,
    value: u32,
    max: u32,
    step: u32,
    set: fn(&mut State, u32),
) -> El {
    let value = s
        .scrub
        .filter(|(k, _)| *k == key)
        .map(|(_, value)| value)
        .unwrap_or(value)
        .min(max);
    let done = if max == 0 {
        0.
    } else {
        value as f32 / max as f32
    };
    let dragging = s.scrub.is_some_and(|(active, _)| active == key);
    let bar = row()
        .w_full()
        .h(5.)
        .radius(3.)
        .fill(c(CARD))
        .child(
            el().grow(done)
                .min_w(0.)
                .h_full()
                .radius(3.)
                .fill(c(ACCENT)),
        )
        .child(el().grow(1. - done).min_w(0.));
    let thumb = row().key("seek-thumb-track")
        .w_full().center_y().h_full().absolute(0., 0.)
        .child(el().grow(done).min_w(0.))
        .child(el().key("seek-thumb").size(8., 8.).radius(4.)
            .fill(c(PRIMARY))
            .scale(if dragging { 1.25 } else { 1. })
            .scale_motion(motion::POP)
            )
        .child(el().grow(1. - done).min_w(0.));
    let mut view = el()
        .key(key)
        .role("slider")
        .label(title)
        .h(20.)
        .center()
        .child(bar);
    if max != 0 {
        view = view.child(thumb).range_value(f64::from(value), 0., f64::from(max))
            .range_step(f64::from(step));
    }
    if max == 0 {
        return view;
    }
    view.focusable(true)
        .focus_ring(2., 1., c(ACCENT))
        .on_step(move |s: &mut State, delta, _| {
            set(
                s,
                (i64::from(value) + i64::from(delta) * i64::from(step)).clamp(0, i64::from(max))
                    as u32,
            );
        })
        .on_drag(move |s: &mut State, drag, _| {
            let at = ((drag.x / drag.w.max(1.)).clamp(0., 1.) * max as f32) as u32;
            match drag.phase {
                rune::Phase::Up => {
                    s.scrub = None;
                    if !drag.cancelled() {
                        set(s, at);
                    }
                }
                _ => s.scrub = Some((key, at)),
            }
        })
}

fn local_view(s: &State, hover_reveal: bool) -> El {
    let audio = s.local_audio.snapshot();
    let name = audio
        .path
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|p| p.to_string_lossy().into_owned());
    let elapsed = audio.position.as_millis().min(u32::MAX as u128) as u32;
    let total = audio
        .duration
        .map(|d| d.as_millis().min(u32::MAX as u128) as u32)
        .unwrap_or(0);
    #[cfg(not(target_os = "android"))]
    let mut page = col()
        .w_full()
        .gap(15.)
        .child(heading(
            "Local audio",
            "MP3 and FLAC on this device, ready to play offline.",
        ))
        .child(crate::queue_view::collections(s))
        .child(
            col()
                .w_full()
                .gap(11.)
                .padding(18.)
                .radius(14.)
                .fill(c(SIDE))
                .linear_gradient(2.2, [(0., c(0x332520)), (1., c(SIDE))])
                .border(1., c(LINE))
                .on_drop_files(|s: &mut State, paths, _| {
                    s.add_local_paths(paths);
                    if let [path] = paths {
                        s.local_path = rune::TextEdit::new(path.to_string_lossy());
                        s.play_local(path.clone());
                    }
                })
                .child(kicker("IMPORT AUDIO", ACCENT))
                .child(display("Drop MP3 or FLAC files here", 26.).max_lines(2))
                .child(
                    row()
                        .w_full()
                        .gap(8.)
                        .center_y()
                        .child(
                            text_input(&s.local_path, TextStyle::new(13., 500.))
                                .key("local-path")
                                .label("Local audio file path")
                                .placeholder("Or paste the local file path", c(MUTED))
                                .single_line()
                                .h(38.)
                                .grow(1.)
                                .min_w(0.)
                                .px(9.)
                                .py(9.)
                                .radius(8.)
                                .fill(c(CARD))
                                .color(c(PRIMARY))
                                .focus_ring(2., 1., c(ACCENT))
                                .on_edit(|s: &mut State| &mut s.local_path)
                                .on_submit(|s: &mut State, _| s.open_local_path()),
                        )
                        .child(button(
                            "load-local",
                            "Play file",
                            true,
                            State::open_local_path,
                        ))
                        .child(button(
                            "save-local-path",
                            "Add to library",
                            false,
                            State::add_typed_path,
                        )),
                ),
        );
    #[cfg(target_os = "android")]
    let mut page = col().w_full().gap(15.)
        .child(heading("Local audio", "Play MP3 and FLAC offline."))
        .child(crate::queue_view::collections(s))
        .child(col().w_full().gap(12.).padding(18.).radius(14.).fill(c(SIDE)).border(1., c(LINE))
            .child(kicker("IMPORT AUDIO", ACCENT))
            .child(label("Sillypee keeps an offline copy in this profile. Your original stays where it is.", 13., 500., MUTED).wrap())
            .child(button("pick-local", "Choose an audio file", true, |_| {}).h(48.).on_press(crate::android_import::pick)));
    if let Some(err) = &audio.error {
        page = page.child(label(err.clone(), 13., 550., ERROR).wrap());
    }
    if audio.loading {
        page = page.child(reveal(
            label("Opening the audio file…", 13., 550., MUTED).key("audio-loading"),
            4.,
            0.19,
        ));
    }
    if let Some(name) = name.filter(|_| audio.sample_rate > 0) {
        let mb = audio.bytes as f64 / 1_000_000.;
        let bitrate = audio
            .duration
            .filter(|d| !d.is_zero())
            .map(|d| {
                format!(
                    "{:.0} kbps average",
                    audio.bytes as f64 * 0.008 / d.as_secs_f64()
                )
            })
            .unwrap_or_else(|| "Bitrate unavailable".into());
        page = page.child(reveal(
            col()
                .key("local-now-playing")
                .w_full()
                .padding(16.)
                .gap(12.)
                .radius(14.)
                .fill(c(SIDE))
                .border(1., c(LINE))
                .child(
                    row()
                        .w_full()
                        .gap(12.)
                        .center_y()
                        .child(audio.path.as_deref().filter(|_| s.server_track_label.is_none())
                            .map(|path| local_sleeve(s, path, 74., ink(&name)))
                            .unwrap_or_else(|| artwork(74., ink(&name))))
                        .child(
                        col()
                            .grow(1.)
                            .min_w(0.)
                            .gap(4.)
                            .child(label(name, 17., 730., PRIMARY).truncate_fade())
                            .child(
                                label(
                                    format!(
                                        "{}  ·  {:.1} kHz  ·  {} ch  ·  {mb:.2} MB  ·  {bitrate}",
                                        audio.format,
                                        audio.sample_rate as f64 / 1000.,
                                        audio.channels
                                    ),
                                    12.,
                                    520.,
                                    MUTED,
                                )
                                .wrap(),
                            ),
                    ),
                )
                .child(
                    slider(
                        s,
                        "local-seek",
                        "Local playback position",
                        elapsed,
                        total,
                        5000,
                        |s, value| {
                            s.local_audio
                                .seek(std::time::Duration::from_millis(u64::from(value)))
                        },
                    )
                    .w_full(),
                )
                .child(
                    row()
                        .w_full()
                        .gap(7.)
                        .center_y()
                        .child(
                            label(
                                format!("{} / {}", duration(elapsed), duration(total)),
                                12.,
                                640.,
                                MUTED,
                            )
                            .grow(1.),
                        )
                        .child(button(
                            "local-toggle",
                            if audio.playing { "Pause" } else { "Play" },
                            true,
                            |s| { s.apply_transport(Playback::Toggle); },
                        ))
                        .child(button("local-stop", "Stop", false, |s| {
                            s.apply_transport(Playback::Stop);
                        })),
                ),
            6.,
            0.20,
        ));
    }
    page = page.child(heading(
        "Your library",
        "Remembered files and downloads available on this device.",
    ));
    if !s.library_status.is_empty() {
        page = page.child(label(s.library_status.clone(), 12., 530., MUTED).wrap());
    }
    if s.library.entries().is_empty() {
        page = page.child(
            label(
                "No saved audio yet. Add local files or download from Music sources.",
                13.,
                510.,
                MUTED,
            )
            .wrap(),
        );
    }
    page.child(device_tracks(s, hover_reveal))
}

pub(crate) fn device_tracks(s: &State, hover_reveal: bool) -> El {
    let audio = s.local_audio.snapshot();
    let mut page = col().w_full().gap(5.);
    let can_pause = audio.error.is_none()
        && audio.duration.is_some_and(|d| audio.position < d)
        && !audio.loading;
    let transport = s.transport_info();
    for (i, entry) in s.library.entries().iter().enumerate() {
        let path = entry.path.clone();
        let sample = crate::open_music::is_sample(&path);
        let label_name = if sample {
            path.file_stem().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| entry.name())
        } else { entry.name() };
        let id = format!("local-{}", path.to_string_lossy());
        let current = can_pause
            && s.server_track_label.is_none()
            && transport.source == "local"
            && audio.path.as_ref() == Some(&path)
            && transport.can_seek;
        let playing = current && transport.playing;
        let verb = if playing {
            "Pause"
        } else if current {
            "Resume"
        } else {
            "Play"
        };
        let icon = if playing { "pause" } else { "play" };
        let l = s.preferences.language;
        let details = if sample {
            format!("{} · {}", crate::open_music::ARTIST, entry.format())
        } else {
            format!("{} · {:.2} MB", entry.format(), entry.bytes as f64 / 1_000_000.)
        };
        let details = if playing {
            format!("{} · {details}", l.tr("Playing", "En reproducción"))
        } else if current {
            format!("{} · {details}", l.tr("Paused", "En pausa"))
        } else { details };
        let selected = path.clone();
        let play = move |s: &mut State| {
            if current {
                s.apply_transport(Playback::Toggle);
            } else {
                s.play_library_occurrence(&selected);
            }
        };
        let base = row()
            .key(format!("local-row-{i}"))
            .w_full()
            .gap(9.)
            .padding(7.)
            .radius(10.)
            .fill(c(if current { HOVER } else { ROW }))
            .center_y()
            .child(actions::sleeve(
                local_sleeve(s, &path, 46., ink(&label_name)),
                46.,
                format!("library-play-{i}"),
                format!("{verb}: {label_name}"),
                icon,
                true,
                current,
                hover_reveal,
                play.clone(),
            ))
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(3.)
                    .child(
                        label(
                            &label_name,
                            13.,
                            680.,
                            if current { ACCENT } else { PRIMARY },
                        )
                        .truncate_fade(),
                    )
                    .child(
                        label(
                            details,
                            11.,
                            520.,
                            MUTED,
                        )
                        .truncate_fade(),
                    ),
            );
        let remove = path.clone();
        let mut items = vec![
            actions::item(format!("local-menu-play-{i}"), verb, icon, true, play),
            actions::item(
                format!("library-remove-{i}"), "Remove from library (keep file)",
                "close", true, move |s| s.remove_local(&remove),
            ),
        ];
        if let Some(playlist) = s.local_playlist_selected.as_deref().and_then(|id| s.local_playlists.get(id)) {
            let playlist_id = playlist.id.clone();
            let path_to_add = path.clone();
            items.insert(1, actions::item(format!("local-add-playlist-{i}"),
                format!("Add to {}", playlist.name), "add", true,
                move |s| s.add_to_local_playlist(&playlist_id, &path_to_add)));
        }
        page = page.child(actions::attach(
            s,
            id,
            format!("local-actions-{i}"),
            &label_name,
            base,
            items,
        ));
    }

    page
}

fn sources_view(s: &State, compact: bool, hover_reveal: bool) -> El {
    let source = &s.source;
    let field = |key: &'static str,
                 title: &'static str,
                 edit: &rune::TextEdit,
                 update: fn(&mut State) -> &mut rune::TextEdit| {
        text_input(edit, TextStyle::new(13., 500.))
            .key(key)
            .label(title)
            .placeholder(title, c(MUTED))
            .single_line()
            .h(38.)
            .w_full()
            .px(9.)
            .py(9.)
            .radius(8.)
            .fill(c(CARD))
            .color(c(PRIMARY))
            .focus_ring(2., 1., c(ACCENT))
            .on_edit(update)
    };
    let mut panel = col().key("subsonic-settings").grow(1.).min_w(0.).gap(12.).padding(20.).radius(14.)
        .fill(c(SIDE)).border(1., c(LINE))
        .child(row().gap(8.).center_y().child(badge(if source.connected { "CONNECTED" } else { "SELF-HOSTED" }, ACCENT))
            .child(label("OpenSubsonic", 20., 730., PRIMARY)))
        .child(label("Works with Navidrome and other OpenSubsonic-compatible servers. MP3 and FLAC only.", 13., 500., MUTED).wrap());
    if source.connected {
        panel = panel
            .child(label(source.address.text.clone(), 11., 520., MUTED).truncate_fade())
            .child(
                row()
                    .w_full()
                    .gap(7.)
                    .center_y()
                    .child(
                        field(
                            "source-query",
                            "Search songs on your server",
                            &source.query,
                            |s| &mut s.source.query,
                        )
                        .grow(1.)
                        .min_w(0.)
                        .on_submit(|s: &mut State, _| s.source.search()),
                    )
                    .child(button("source-search", "Search", true, |s| {
                        s.source.search()
                    }))
                    .child(button("source-disconnect", "Disconnect", false, |s| {
                        s.disconnect_server()
                    })),
            );
    } else {
        panel = panel
            .child(field(
                "source-url",
                "Server URL (https://…)",
                &source.address,
                |s| &mut s.source.address,
            ))
            .child(
                row()
                    .gap(8.)
                    .center_y()
                    .child(label("Sign-in method", 12., 620., MUTED))
                    .child(button(
                        "source-auth-mode",
                        if source.api_key_mode {
                            "API key"
                        } else {
                            "Username and password"
                        },
                        false,
                        |s| {
                            if !s.source.busy {
                                s.source.api_key_mode = !s.source.api_key_mode;
                                s.source.password = rune::SecretInput::new("");
                            }
                        },
                    )),
            )
            .child(if source.api_key_mode {
                el()
            } else {
                field("source-username", "Username", &source.username, |s| {
                    &mut s.source.username
                })
            })
            .child(
                rune::secret_input(&source.password, TextStyle::new(13., 500.))
                    .key("source-password")
                    .label(if source.api_key_mode {
                        "Server API key"
                    } else {
                        "Server password"
                    })
                    .placeholder(
                        if source.api_key_mode {
                            "Server API key"
                        } else {
                            "Server password"
                        },
                        c(MUTED),
                    )
                    .h(38.)
                    .w_full()
                    .px(9.)
                    .py(9.)
                    .radius(8.)
                    .fill(c(CARD))
                    .color(c(PRIMARY))
                    .focus_ring(2., 1., c(ACCENT))
                    .on_secret_edit(|s: &mut State| &mut s.source.password)
                    .on_submit(|s: &mut State, _| s.source.connect()),
            )
            .child(
                label(
                    "Use HTTPS. Your password or API key is not saved.",
                    11.,
                    510.,
                    MUTED,
                )
                .wrap(),
            )
            .child(row().child(button(
                "source-connect",
                if source.busy {
                    "Connecting…"
                } else {
                    "Connect"
                },
                true,
                |s| s.source.connect(),
            )));
    }
    let connection = if !source.connected && !compact {
        row().w_full().gap(16.).child(panel).child(
            col()
                .w(244.)
                .center()
                .gap(12.)
                .padding(17.)
                .radius(14.)
                .fill(c(0x2a242c))
                .child(artwork(198., 1))
                .child(kicker("THE HOME COLLECTION", 0xd9c1ed))
                .child(label("Listen from your server.", 14., 600., PRIMARY)),
        )
    } else {
        panel.w_full()
    };
    let mut page = col()
        .w_full()
        .gap(12.)
        .child(heading(
            "Music sources",
            "Bring your own collection to Sillypee.",
        ))
        .child(connection);
    if !source.status.is_empty() && !source.is_buffering() {
        page = page.child(
            label(source.status.clone(), 13., 540., MUTED)
                .wrap()
                .key("source-status"),
        );
    }
    if !source.tracks.is_empty() {
        page = page.child(kicker("SERVER RESULTS", MUTED));
    }
    page.child(server_tracks(s, &source.tracks, hover_reveal))
        .child(row().child(button("sources-local", "Open local library", false, |s| s.navigate(Page::Local))))
        .child(label("Spotify’s own offline downloads stay in the official app.", 11., 520., MUTED).wrap())
}

pub(crate) fn server_tracks(s: &State, tracks: &[crate::server::Track], hover_reveal: bool) -> El {
    let source = &s.source;
    let l = s.preferences.language;
    let mut page = col().w_full().gap(6.);
    let info = s.transport_info();
    let audio = s.local_audio.snapshot();
    let stream = s.server_stream_ui();
    if source.is_buffering() && stream.is_none() {
        page = page.child(
            row()
                .w_full()
                .gap(8.)
                .center_y()
                .child(label("Buffering from your server…", 12., 540., MUTED).grow(1.).wrap())
                .child(button("source-cancel-play", "Cancel", false, |s| {
                    s.cancel_server_playback();
                })),
        );
    }
    let from_server = info.source == "local" && s.server_track_label.is_some();
    let audible = from_server
        && (info.playing || (info.can_seek && info.position_ms < info.duration_ms))
        && audio.error.is_none();
    if audible {
        page = page.child(
            row()
                .key("source-now-playing")
                .w_full()
                .center_y()
                .gap(9.)
                .padding(9.)
                .radius(10.)
                .fill(c(signal_deck::UTILITY_SURFACE))
                .border(1., c(ACCENT).alpha(0.18))
                .child(orbit_icon(
                    if info.playing { "bars" } else { "pause" },
                    ACCENT,
                ))
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(2.)
                        .child(kicker(
                            if info.playing {
                                "PLAYING FROM YOUR SERVER"
                            } else {
                                "PAUSED · YOUR SERVER"
                            },
                            ACCENT,
                        ))
                        .child(
                            label(
                                format!("{} · {}", info.title, info.subtitle),
                                12.,
                                650.,
                                PRIMARY,
                            )
                            .truncate_fade(),
                        ),
                )
                .child(label(duration(info.position_ms), 11., 650., MUTED)),
        );
    }
    for (i, track) in tracks.iter().enumerate() {
        let id = format!("server-{}", track.id());
        use crate::server_session::Phase;
        let stream_phase = stream.as_ref().filter(|stream| stream.id == track.id()).map(|stream| stream.phase);
        let current = stream_phase.is_some() || (from_server
            && source.current_track.as_deref() == Some(track.id())
            && (audible || audio.loading));
        let playing = current && (info.playing || stream_phase == Some(Phase::Buffering));
        let pending = matches!(stream_phase, Some(Phase::Starting | Phase::Seeking));
        let symbol = if pending { "waiting" } else if playing { "pause" } else { "play" };
        let verb = if pending {
            stream_phase.expect("pending phase").label()
        } else if playing {
            "Pause"
        } else if current && !matches!(stream_phase, Some(Phase::Failed | Phase::SeekFailed)) {
            "Resume"
        } else {
            "Play"
        };
        let toggle_current = current && !matches!(stream_phase, Some(Phase::Failed | Phase::SeekFailed));
        let enabled = match stream_phase {
            Some(Phase::Starting | Phase::Seeking) => false,
            Some(Phase::Failed | Phase::SeekFailed) => !source.busy,
            _ => (toggle_current && !audio.loading) || (!current && (!source.busy || source.is_buffering())),
        };
        let downloading = source.connected && !source.busy;
        let target = track.clone();
        let download = track.clone();
        let play = move |s: &mut State| {
            if toggle_current {
                s.apply_transport(Playback::Toggle);
            } else {
                s.play_server_track(target.clone());
            }
        };
        let save = move |s: &mut State| s.source.request(download.clone(), true);
        let base = row()
            .key(format!("source-row-{i}"))
            .w_full()
            .gap(8.)
            .padding(7.)
            .radius(11.)
            .fill(c(if current { signal_deck::UTILITY_SURFACE } else { ROW }))
            .border(
                1.,
                c(if current { ACCENT } else { LINE }).alpha(if current { 0.36 } else { 0.42 }),
            )
            .hover(c(HOVER))
            .center_y()
            .child(actions::sleeve(
                artwork(48., ink(track.id())),
                48.,
                format!("source-play-{i}"),
                format!("{verb}: {} by {}", track.title, track.artist),
                symbol,
                enabled,
                current && !pending,
                hover_reveal && !pending,
                play.clone(),
            ))
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(3.)
                    .child(
                        label(
                            &track.title,
                            14.,
                            700.,
                            if current { ACCENT } else { PRIMARY },
                        )
                        .truncate_fade(),
                    )
                    .child(
                        label(
                            {
                                let state_label = match stream_phase {
                                    Some(Phase::Starting) => l.tr("Starting…", "Iniciando…"),
                                    Some(Phase::Seeking) => l.tr("Seeking…", "Buscando…"),
                                    Some(Phase::Playing) => l.tr("Streaming", "En transmisión"),
                                    Some(Phase::Buffering) => l.tr("Buffering…", "Cargando…"),
                                    Some(Phase::Paused) => l.tr("Paused", "En pausa"),
                                    Some(Phase::Failed) => l.tr("Interrupted", "Interrumpido"),
                                    Some(Phase::SeekFailed) => l.tr("Couldn’t seek", "No se pudo buscar"),
                                    None if playing => l.tr("Playing", "En reproducción"),
                                    None if current && audio.loading => l.tr("Opening", "Abriendo"),
                                    None if current => l.tr("Paused", "En pausa"),
                                    None => "",
                                };
                                let artist = if track.artist.is_empty() {
                                    l.tr("Unknown artist", "Artista desconocido")
                                } else { &track.artist };
                                let format = track.suffix.to_ascii_uppercase();
                                if state_label.is_empty() {
                                    format!("{artist} · {format}")
                                } else {
                                    format!("{state_label} · {artist} · {format}")
                                }
                            },
                            11.,
                            550.,
                            MUTED,
                        )
                        .truncate_fade(),
                    ),
            )
            .child(actions::reveal_on_hover(
                actions::icon(
                    format!("source-save-{i}"),
                    format!("Download {} by {}", track.title, track.artist),
                    "download",
                    downloading,
                    false,
                    save.clone(),
                ),
                hover_reveal,
            ));
        page = page.child(actions::attach(
            s,
            id,
            format!("source-actions-{i}"),
            &track.title,
            base,
            vec![
                actions::item(format!("source-menu-play-{i}"), verb, symbol, enabled, play),
                actions::item(
                    format!("source-menu-save-{i}"),
                    "Download to this device",
                    "download",
                    downloading,
                    save,
                ),
            ],
        ));
    }
    page
}

fn device_picker(s: &State) -> El {
    if !s.premium || !s.devices_open {
        return el();
    }
    let mut panel = col()
        .key("device-panel")
        .w_full()
        .gap(5.)
        .padding(10.)
        .radius(10.)
        .fill(c(CARD))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(label("Playback devices", 13., 700., PRIMARY))
                .child(button("devices-close", "Close", false, |s| {
                    s.devices_open = false
                })),
        );
    if s.devices.is_empty() {
        return reveal(
            panel.child(label(
                "No Spotify Connect devices detected.",
                12.,
                500.,
                MUTED,
            )),
            6.,
            0.19,
        );
    }
    for (i, d) in s.devices.iter().enumerate() {
        let id = d.id.clone();
        let title = if d.is_active {
            format!("{} (active)", d.name)
        } else {
            d.name.clone()
        };
        panel = panel.child(row().child(button(
            format!("device-{i}"),
            title,
            d.is_active,
            move |s| {
                if let Some(id) = &id {
                    s.send(Cmd::Transfer(id.clone()));
                }
            },
        )));
    }
    reveal(panel, 6., 0.19)
}

fn initial(s: &str) -> String {
    s.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "♪".into())
}
fn duration(ms: u32) -> String {
    format!("{}:{:02}", ms / 60000, (ms / 1000) % 60)
}
