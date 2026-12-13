use crate::backend::{Cmd, RepeatMode};
use crate::model::{PlaylistView, TrackView};
use crate::state::{Page, State};
use rune::{
    Anim, Color, Curve, Cx, Easing, El, LineCap, ScrollSpec, Shape, TextStyle, Transition, col, el,
    row, text, text_input,
};

const BG: u32 = 0x101218;
const SIDE: u32 = 0x181b22;
const CARD: u32 = 0x242932;
const ROW: u32 = 0x1a1e26;
const HOVER: u32 = 0x313a46;
const HERO: u32 = 0x233d39;
const PRIMARY: u32 = 0xf4f6fb;
const MUTED: u32 = 0xa9b4c3;
const GREEN: u32 = 0x8cf4ba;
const DARK_GREEN: u32 = 0x0d2118;
const ERROR: u32 = 0xffb7a6;

fn c(value: u32) -> Color {
    Color::srgb(value)
}
fn label(s: impl Into<String>, size: f32, weight: f32, color: u32) -> El {
    text(s.into())
        .font(TextStyle::new(size, weight))
        .color(c(color))
}
const LINE: u32 = 0x343d49;
const PALETTES: [(u32, u32, u32); 5] = [
    (0x253767, 0x553f76, 0xc4acff),
    (0x123f43, 0x24655d, 0x8af3c8),
    (0x47313b, 0x805146, 0xffba9b),
    (0x26334c, 0x3a557c, 0xaddbff),
    (0x43402d, 0x76644c, 0xf3de9c),
];

fn ink(name: &str) -> usize {
    name.bytes()
        .fold(0usize, |v, b| v.wrapping_mul(31).wrapping_add(b as usize))
        % PALETTES.len()
}

fn timed(seconds: f32) -> Curve {
    Curve::tween(seconds, Easing::EASE_OUT)
}

fn reveal(el: El, offset: f32, seconds: f32) -> El {
    el.transition(Transition::offset(0., offset).combined(Transition::opacity()))
        .transition_motion(timed(seconds), timed(0.11))
        .enter_in_instant()
}

fn feedback(el: El) -> El {
    el.hover_motion(timed(0.14), timed(0.17))
        .press_motion(timed(0.07), timed(0.17))
        .press_scale(0.97)
        .focus_ring(2., 2., c(GREEN))
}

fn badge(title: &str, color: u32) -> El {
    el().h(23.)
        .px(9.)
        .radius(12.)
        .center()
        .fill(c(color).alpha(0.12))
        .border(1., c(color).alpha(0.30))
        .child(label(title, 10., 730., color))
}

// Drawn locally in Rune. The artwork is decorative, not a network image or real album cover.
fn artwork(size: f32, palette: usize) -> El {
    let (a, b, accent) = PALETTES[palette % PALETTES.len()];
    let mut art = Shape::new();
    let mid = [size * 0.51, size * 0.47];
    for ring in 0..10 {
        let radius = size * (0.070 + ring as f32 * 0.041);
        let points = (0..=64)
            .map(|i| {
                let t = i as f32 * std::f32::consts::TAU / 64.;
                let bend = 1. + 0.12 * (t * 3. + palette as f32).sin();
                let x = radius * bend * t.cos();
                let y = radius * 0.76 * bend * t.sin();
                [mid[0] + x * 0.88 - y * 0.48, mid[1] + x * 0.48 + y * 0.88]
            })
            .collect::<Vec<_>>();
        art = art.stroke(
            points,
            (size * 0.007).max(0.8),
            c(accent).alpha(0.29 + ring as f32 * 0.033),
        );
    }
    let y = size * 0.825;
    for i in 0..7 {
        let x = size * (0.14 + i as f32 * 0.042);
        let h = size * [0.035, 0.07, 0.055, 0.105, 0.072, 0.048, 0.023][i];
        art = art.line(
            [x, y - h],
            [x, y],
            (size * 0.012).max(1.),
            LineCap::Round,
            c(accent),
        );
    }
    el().size(size, size)
        .radius((size * 0.11).max(7.))
        .fill(c(a))
        .linear_gradient(2.2, [(0., c(b)), (0.55, c(a)), (1., c(0x171e32))])
        .border_gradient(1., c(accent).alpha(0.55), c(accent).alpha(0.15))
        .shape(art)
}

fn button(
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
            .radius(10.)
            .border(1., c(if emphasized { GREEN } else { LINE }))
            .fill(c(if emphasized { GREEN } else { CARD }))
            .hover(c(if emphasized { 0x91f1b4 } else { HOVER }))
            .child(label(
                title,
                12.,
                650.,
                if emphasized { DARK_GREEN } else { PRIMARY },
            ))
            .on_press(f),
    )
}
fn nav(key: &str, title: &str, page: Page, active: bool) -> El {
    let title = title.to_owned();
    let symbol = match page {
        Page::Home => "⌂",
        Page::Search => "⌕",
        Page::Liked => "♥",
        Page::Queue => "≡",
        Page::Local => "♪",
        Page::Sources => "⚙",
        _ => "·",
    };
    feedback(
        row()
            .key(key.to_owned())
            .role("button")
            .label(title.clone())
            .focusable(true)
            .w_full()
            .h(36.)
            .px(10.)
            .center_y()
            .radius(8.)
            .fill(c(if active { HERO } else { SIDE }))
            .hover(c(HOVER))
            .gap(8.)
            .child(
                el().w(3.)
                    .h(13.)
                    .radius(2.)
                    .fill(c(GREEN).alpha(if active { 1. } else { 0. })),
            )
            .child(label(symbol, 16., 680., if active { GREEN } else { MUTED }).w(18.))
            .child(label(
                title,
                13.,
                if active { 680. } else { 510. },
                if active { GREEN } else { PRIMARY },
            ))
            .on_press(move |s: &mut State| s.navigate(page)),
    )
}
fn glyph(mark: &str, back: u32, size: f32) -> El {
    el().size(size, size)
        .radius(size * 0.19)
        .fill(c(back))
        .center()
        .child(label(mark.to_owned(), size * 0.43, 740., PRIMARY))
}
fn logo() -> El {
    row().gap(9.).center_y().child(artwork(32., 1)).child(
        col()
            .gap(1.)
            .child(label("Spotify-rs", 16., 760., PRIMARY))
            .child(label("RUNE EDITION", 9., 690., MUTED)),
    )
}

pub fn render(s: &State, cx: &mut Cx<State>) -> El {
    let (width, height) = cx.window_size();
    let compact = width < 1000.;
    let offline_page = matches!(s.page, Page::Local | Page::Sources);
    if s.account.is_none() && !offline_page {
        return login(s, width, height);
    }
    let main = col()
        .grow(1.)
        .min_w(0.)
        .h_full()
        .gap(12.)
        .padding(if compact { 13. } else { 19. })
        .fill(c(BG))
        .child(if offline_page { el() } else { searchbar(s) })
        .child(
            col()
                .key(format!(
                    "scroll-{:?}-{}",
                    s.page,
                    if s.page == Page::Playlist {
                        s.selected
                            .as_ref()
                            .map(|p| p.id.as_str())
                            .unwrap_or_default()
                    } else {
                        ""
                    }
                ))
                .grow(1.)
                .min_h(0.)
                .w_full()
                .scroll(ScrollSpec::default())
                // Snap the old scroll surface away; two full pages of text should not overlap.
                .transition_motion(Anim::INSTANT, Anim::INSTANT)
                .child(
                    reveal(
                        content(s, compact).key(match s.page {
                            Page::Playlist => format!(
                                "page-playlist-{}",
                                s.selected
                                    .as_ref()
                                    .map(|p| p.id.as_str())
                                    .unwrap_or_default()
                            ),
                            _ => format!("page-{:?}", s.page),
                        }),
                        12.,
                        0.24,
                    )
                    .transition_motion(timed(0.24), Anim::INSTANT),
                ),
        )
        .child(device_picker(s))
        .child(if s.page == Page::Local {
            el()
        } else if s.page == Page::Sources && !s.local_audio.snapshot().playing {
            el()
        } else {
            footer(s, compact)
        });
    row()
        .w_full()
        .h_full()
        .fill(c(BG))
        .child(sidebar(s, compact))
        .child(main)
}

fn login(s: &State, width: f32, height: f32) -> El {
    let mut panel = col()
        .w(if width < 820. { 390. } else { 420. })
        .padding(if height < 630. { 20. } else { 28. })
        .gap(12.)
        .radius(20.)
        .fill(c(SIDE))
        .border_gradient(1., c(0x465065), c(LINE))
        .shadow(14., 36., c(0x05070c).alpha(0.55))
        .child(logo())
        .child(label("Find your next listen.", 31., 790., PRIMARY))
        .child(
            label(
                "Your Spotify library and local audio in one native app.",
                13.,
                480.,
                MUTED,
            )
            .wrap(),
        )
        .child(if s.logging_in {
            reveal(
                badge("WAITING FOR BROWSER", GREEN).key("auth-badge"),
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
        .child(button("guest", "Open Spotify Web Player", false, |s| {
            s.open("spotify:".into())
        }))
        .child(button("login-web", "Play a local file", false, |s| {
            s.navigate(Page::Local)
        }))
        .child(button(
            "login-sources",
            "Connect a music server",
            false,
            |s| s.navigate(Page::Sources),
        ))
        .child(button(
            "advanced",
            if s.advanced {
                "Hide connection settings"
            } else {
                "Connection settings"
            },
            false,
            |s| s.advanced = !s.advanced,
        ));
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
            col().gap(10.).child(artwork(side, 1)).child(
                row()
                    .w_full()
                    .justify_between()
                    .child(label("THE LISTENING ROOM", 10., 760., GREEN))
                    .child(label("01  /  RUNE", 10., 650., MUTED)),
            ),
        );
    }
    col()
        .h_full()
        .w_full()
        .fill(c(BG))
        .radial_gradient([0.20, 0.38], 650., [(0., c(0x243d44)), (1., c(BG))])
        .scroll(ScrollSpec::default())
        .center()
        .padding(16.)
        .child(composition.child(panel))
}

fn searchbar(s: &State) -> El {
    row()
        .w_full()
        .gap(9.)
        .center_y()
        .child(
            text_input(&s.query, TextStyle::new(14., 500.))
                .key("query")
                .label("Search Spotify")
                .placeholder("Search songs, albums, and artists", c(MUTED))
                .py(10.)
                .single_line()
                .h(40.)
                .border(1., c(LINE))
                .focus_ring(2., 1., c(GREEN))
                .grow(1.)
                .min_w(100.)
                .px(13.)
                .radius(10.)
                .fill(c(CARD))
                .color(c(PRIMARY))
                .on_edit(|s: &mut State| &mut s.query)
                .on_submit(|s: &mut State, _| s.search()),
        )
        .child(button("search-submit", "Search", true, State::search))
}

fn sidebar(s: &State, compact: bool) -> El {
    let mut links = col().w_full().gap(4.);
    for (i, p) in s.playlists.iter().enumerate() {
        let playlist = p.clone();
        let active = s.page == Page::Playlist && s.selected.as_ref().is_some_and(|q| p.id == q.id);
        links = links.child(
            row()
                .key(format!("library-{i}"))
                .role("button")
                .label(p.name.clone())
                .focusable(true)
                .h(35.)
                .w_full()
                .px(7.)
                .gap(7.)
                .center_y()
                .radius(7.)
                .fill(c(if active { HERO } else { SIDE }))
                .hover(c(HOVER))
                .child(glyph(&initial(&p.name), 0x31563f, 23.))
                .child(
                    label(
                        p.name.clone(),
                        12.,
                        520.,
                        if active { GREEN } else { PRIMARY },
                    )
                    .truncate_fade(),
                )
                .on_press(move |s: &mut State| s.select_playlist(playlist.clone())),
        );
    }
    let mut base = col()
        .w(if compact { 165. } else { 211. })
        .h_full()
        .padding(15.)
        .gap(6.)
        .fill(c(SIDE))
        .border_sides([0., 1., 0., 0.], c(LINE))
        .child(logo())
        .child(el().h(9.));
    if s.account.is_none() {
        return base
            .child(nav("back-login", "Back to sign in", Page::Home, false))
            .child(nav(
                "local",
                "Local audio",
                Page::Local,
                s.page == Page::Local,
            ))
            .child(nav(
                "sources",
                "Music sources",
                Page::Sources,
                s.page == Page::Sources,
            ));
    }
    base = base
        .child(nav("home", "Home", Page::Home, s.page == Page::Home))
        .child(nav(
            "search",
            "Search",
            Page::Search,
            s.page == Page::Search,
        ))
        .child(nav(
            "liked",
            "Liked Songs",
            Page::Liked,
            s.page == Page::Liked,
        ))
        .child(nav("queue", "Queue", Page::Queue, s.page == Page::Queue))
        .child(nav(
            "local",
            "Local audio",
            Page::Local,
            s.page == Page::Local,
        ))
        .child(nav(
            "sources",
            "Music sources",
            Page::Sources,
            s.page == Page::Sources,
        ))
        .child(el().h(8.))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(label("YOUR PLAYLISTS", 10., 690., MUTED))
                .child(
                    label("Reload", 11., 600., GREEN)
                        .key("reload")
                        .role("button")
                        .focusable(true)
                        .on_press(|s: &mut State| s.send(Cmd::LoadPlaylists)),
                ),
        )
        .child(
            col()
                .w_full()
                .grow(1.)
                .min_h(0.)
                .scroll(ScrollSpec::default())
                .child(links),
        )
        .child(label(s.account.clone().unwrap_or_default(), 12., 650., PRIMARY).truncate_fade())
        .child(button("logout", "Sign out", false, |s| s.send(Cmd::Logout)));
    base
}

fn content(s: &State, compact: bool) -> El {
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
        Page::Home => section.child(home(s, compact)),
        Page::Search => section.child(search_results(s, compact)),
        Page::Playlist => section.child(playlist(s, compact)),
        Page::Local => section.child(local_view(s)),
        Page::Sources => section.child(sources_view(s)),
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
                .child(track_list(s, &s.liked, compact))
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
                .child(track_list(s, &s.queue, compact))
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
        .linear_gradient(2.22, [(0., c(b)), (0.64, c(a)), (1., c(0x171e30))])
        .border_gradient(1., c(accent).alpha(0.48), c(accent).alpha(0.17))
        .center_y()
        .child(artwork(110., palette))
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(7.)
                .child(row().child(badge(kicker, accent)))
                .child(label(title, 34., 770., PRIMARY).truncate_fade())
                .child(label(sub, 13., 500., 0xd1dae8).wrap())
                .child(row().child(action)),
        )
}
fn heading(title: &str, subtitle: &str) -> El {
    col()
        .gap(4.)
        .child(label(title, 28., 750., PRIMARY))
        .child(label(subtitle, 13., 510., MUTED))
}

fn home(s: &State, compact: bool) -> El {
    let mut base = col()
        .w_full()
        .gap(14.)
        .child(hero(
            "SPOTIFY LIBRARY",
            "Back to the music.",
            "Pick up with a playlist, or find something new.",
            "♪",
            button("home-search", "Browse music", true, |s| {
                s.navigate(Page::Search)
            }),
        ))
        .child(heading(
            "Your playlists",
            "Jump straight into your collection.",
        ));
    if s.playlists.is_empty() {
        base = base.child(label(
            "No playlists loaded. Use Reload to try again.",
            13.,
            500.,
            MUTED,
        ));
    }
    let columns = if compact { 2 } else { 3 };
    for (group, batch) in s.playlists.chunks(columns).enumerate() {
        let mut grid = row().w_full().gap(10.);
        for (i, p) in batch.iter().enumerate() {
            grid = grid.child(card(group * columns + i, p));
        }
        for _ in batch.len()..columns {
            grid = grid.child(el().grow(1.).min_w(0.));
        }
        base = base.child(grid);
    }
    base
}
fn card(i: usize, p: &PlaylistView) -> El {
    let p = p.clone();
    feedback(
        col()
            .key(format!("home-card-{i}"))
            .role("button")
            .label(p.name.clone())
            .focusable(true)
            .grow(1.)
            .min_w(0.)
            .padding(12.)
            .gap(9.)
            .radius(11.)
            .fill(c(CARD))
            .border(1., c(LINE))
            .hover_border(c(GREEN).alpha(0.53))
            .hover(c(HOVER))
            .hover_scale(1.018)
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(artwork(64., ink(&p.name)))
                    .child(label("↗", 16., 650., MUTED)),
            )
            .child(label(p.name.clone(), 15., 680., PRIMARY).truncate_fade())
            .child(label(format!("{} tracks", p.track_count), 11., 500., MUTED))
            .on_press(move |s: &mut State| s.select_playlist(p.clone())),
    )
    .enter_delay((i.min(5) as f32) * 0.026)
}
fn playlist(s: &State, compact: bool) -> El {
    let Some(p) = &s.selected else {
        return heading("Playlist", "Choose one from the sidebar.");
    };
    let uri = p.uri.clone();
    col()
        .w_full()
        .gap(12.)
        .child(hero(
            "PLAYLIST",
            &p.name,
            &format!("{}  ·  {} tracks", p.owner, s.tracks_total),
            &initial(&p.name),
            button(
                "playlist-open",
                if s.premium {
                    "Play playlist"
                } else {
                    "Open on web"
                },
                true,
                move |s| s.play_context(uri.clone()),
            ),
        ))
        .child(track_list(s, &s.tracks, compact))
        .child(pagination(s, s.tracks.len(), s.tracks_total))
}

fn search_results(s: &State, compact: bool) -> El {
    let mut base = col()
        .w_full()
        .gap(11.)
        .child(heading("Search", "Find tracks, albums, and artists."));
    if s.pending {
        return base.child(label("Searching Spotify…", 13., 520., MUTED));
    }
    if !s.searched {
        return base.child(label(
            "Try an artist name or a song title above.",
            13.,
            500.,
            MUTED,
        ));
    }
    if s.results.tracks.is_empty() && s.results.albums.is_empty() && s.results.artists.is_empty() {
        return base.child(label("No matching results.", 13., 500., MUTED));
    }
    if !s.results.tracks.is_empty() {
        base = base
            .child(label("Tracks", 19., 690., PRIMARY))
            .child(track_list(s, &s.results.tracks, compact));
    }
    for (section, items) in [
        (
            "Albums",
            s.results
                .albums
                .iter()
                .map(|a| (&a.name, a.artists.as_str(), &a.uri))
                .collect::<Vec<_>>(),
        ),
        (
            "Artists",
            s.results
                .artists
                .iter()
                .map(|a| (&a.name, "Artist", &a.uri))
                .collect::<Vec<_>>(),
        ),
    ] {
        if items.is_empty() {
            continue;
        }
        base = base.child(label(section, 19., 690., PRIMARY));
        for (i, (name, subtitle, uri)) in items.into_iter().enumerate() {
            let uri = uri.clone();
            base = base.child(
                row()
                    .w_full()
                    .padding(9.)
                    .gap(10.)
                    .center_y()
                    .radius(9.)
                    .fill(c(ROW))
                    .child(glyph(&initial(name), 0x31563f, 32.))
                    .child(
                        col()
                            .grow(1.)
                            .min_w(0.)
                            .gap(2.)
                            .child(label(name.clone(), 13., 650., PRIMARY).truncate_fade())
                            .child(label(subtitle, 11., 500., MUTED).truncate_fade()),
                    )
                    .child(button(
                        format!("{section}-{i}"),
                        if s.premium { "Play" } else { "Open on web" },
                        false,
                        move |s| s.play_context(uri.clone()),
                    )),
            );
        }
    }
    base
}
fn track_list(s: &State, tracks: &[TrackView], compact: bool) -> El {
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
    list = list.child(
        row()
            .h(28.)
            .w_full()
            .px(11.)
            .gap(8.)
            .center_y()
            .child(label("#", 10., 700., MUTED).w(23.))
            .child(label("TITLE", 10., 730., MUTED).grow(1.).min_w(0.))
            .child(if compact {
                el()
            } else {
                label("ALBUM", 10., 730., MUTED).w(145.)
            })
            .child(label("TIME", 10., 730., MUTED).w(38.))
            .child(el().w(if s.premium { 52. } else { 110. })),
    );
    for (i, t) in tracks.iter().enumerate() {
        list = list.child(
            row()
                .key(format!("track-{i}"))
                .w_full()
                .h(49.)
                .px(10.)
                .gap(8.)
                .center_y()
                .radius(8.)
                .fill(c(if i % 2 == 0 { ROW } else { 0x171b23 }))
                .hover(c(HOVER))
                .hover_motion(timed(0.14), timed(0.15))
                .child(label(format!("{:02}", i + 1), 11., 520., MUTED).w(23.))
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(2.)
                        .child(label(t.name.clone(), 13., 650., PRIMARY).truncate_fade())
                        .child(label(t.artists.clone(), 11., 500., MUTED).truncate_fade()),
                )
                .child(if compact {
                    el()
                } else {
                    label(t.album.clone(), 11., 490., MUTED)
                        .w(145.)
                        .truncate_fade()
                })
                .child(label(duration(t.duration_ms), 11., 520., MUTED).w(38.))
                .child(button(
                    format!("open-track-{i}"),
                    if s.premium { "Play" } else { "Open on web" },
                    false,
                    move |s| s.play_selection(i),
                )),
        );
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

fn footer(s: &State, compact: bool) -> El {
    let local = s.local_audio.snapshot();
    if let Some(name) = local
        .path
        .as_ref()
        .and_then(|p| p.file_name())
        .filter(|_| local.playing)
    {
        return row()
            .key("local-mini-player")
            .w_full()
            .min_h(58.)
            .padding(10.)
            .gap(9.)
            .center_y()
            .radius(12.)
            .border(1., c(LINE))
            .fill(c(SIDE))
            .child(artwork(33., 3))
            .child(
                label(name.to_string_lossy(), 12., 680., PRIMARY)
                    .grow(1.)
                    .min_w(0.)
                    .truncate_fade(),
            )
            .child(button("local-mini-pause", "Pause local", true, |s| {
                s.local_audio.toggle()
            }))
            .child(button("local-mini-open", "Local audio", false, |s| {
                s.navigate(Page::Local)
            }));
    }
    let shell = row()
        .w_full()
        .min_h(64.)
        .padding(if compact { 8. } else { 12. })
        .gap(10.)
        .radius(14.)
        .fill(c(SIDE))
        .border_gradient(1., c(0x424c5a), c(LINE))
        .center_y();
    if !s.premium {
        return shell
            .child(artwork(34., 1))
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(2.)
                    .child(label("Spotify playback", 13., 680., PRIMARY))
                    .child(
                        label(
                            "Premium plays here. Free uses the browser.",
                            11.,
                            500.,
                            MUTED,
                        )
                        .truncate_fade(),
                    ),
            )
            .child(button(
                "footer-web",
                "Open Web Player",
                false,
                State::open_web,
            ))
            .child(button("premium", "Enable in-app playback", true, |s| {
                s.send(Cmd::EnablePlayer)
            }));
    }
    let playback = s.playback.clone().unwrap_or_default();
    let progress = if playback.is_playing {
        let since = s
            .playback_at
            .map(|t| t.elapsed().as_millis().min(u32::MAX as u128) as u32)
            .unwrap_or(0);
        playback
            .progress_ms
            .saturating_add(since)
            .min(playback.duration_ms)
    } else {
        playback.progress_ms
    };
    let total = playback.duration_ms;
    let volume = playback.volume.unwrap_or(70);
    let controls = row()
        .gap(5.)
        .center_y()
        .child(button(
            "shuffle",
            if s.shuffle { "Shuffle on" } else { "Shuffle" },
            false,
            |s| {
                s.shuffle = !s.shuffle;
                s.send(Cmd::Shuffle(s.shuffle));
            },
        ))
        .child(button("previous", "Prev", false, |s| s.send(Cmd::Prev)))
        .child(button(
            "toggle",
            if playback.is_playing { "Pause" } else { "Play" },
            true,
            State::toggle_spotify,
        ))
        .child(button("next", "Next", false, |s| s.send(Cmd::Next)))
        .child(button(
            "repeat",
            match s.repeat {
                RepeatMode::Off => "Repeat",
                RepeatMode::Context => "Repeat all",
                RepeatMode::Track => "Repeat one",
            },
            false,
            |s| {
                s.repeat = s.repeat.next();
                s.send(Cmd::Repeat(s.repeat));
            },
        ));
    let device = row()
        .gap(6.)
        .center_y()
        .child(button(
            "devices",
            if s.devices_open {
                "Hide devices"
            } else {
                "Devices"
            },
            false,
            |s| {
                s.devices_open = !s.devices_open;
                if s.devices_open {
                    s.send(Cmd::LoadDevices);
                }
            },
        ))
        .child(
            slider(
                s,
                "spotify-volume",
                "Volume",
                u32::from(volume),
                100,
                5,
                |s, value| s.send(Cmd::SetVolume(value as u8)),
            )
            .w(62.),
        );
    let title = col()
        .grow(1.)
        .min_w(0.)
        .gap(2.)
        .child(
            label(
                if playback.track_name.is_empty() {
                    "Nothing playing".into()
                } else {
                    playback.track_name
                },
                13.,
                700.,
                PRIMARY,
            )
            .truncate_fade(),
        )
        .child(label(playback.artists, 11., 500., MUTED).truncate_fade());
    let time = row()
        .w_full()
        .gap(8.)
        .center_y()
        .child(label(duration(progress), 10., 600., MUTED).w(30.))
        .child(
            slider(
                s,
                "spotify-seek",
                "Playback position",
                progress,
                total,
                5000,
                |s, value| s.send(Cmd::Seek(value)),
            )
            .grow(1.)
            .min_w(0.),
        )
        .child(label(duration(total), 10., 600., MUTED).w(30.));
    let top = if compact {
        col()
            .w_full()
            .gap(5.)
            .child(row().w_full().center_y().child(title).child(device))
            .child(row().w_full().center().child(controls))
    } else {
        row()
            .w_full()
            .center_y()
            .gap(8.)
            .child(title)
            .child(controls)
            .child(device)
    };
    col()
        .w_full()
        .gap(4.)
        .padding(9.)
        .radius(14.)
        .fill(c(SIDE))
        .border(1., c(LINE))
        .child(top)
        .child(time)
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
    let bar = row()
        .w_full()
        .h(5.)
        .radius(3.)
        .fill(c(CARD))
        .child(el().grow(done).min_w(0.).h_full().radius(3.).fill(c(GREEN)))
        .child(el().grow(1. - done).min_w(0.));
    let view = el()
        .key(key)
        .role("slider")
        .label(title)
        .h(17.)
        .center()
        .child(bar);
    if max == 0 {
        return view;
    }
    view.focusable(true)
        .focus_ring(2., 1., c(GREEN))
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

fn local_view(s: &State) -> El {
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
    let mut page = col()
        .w_full()
        .gap(15.)
        .child(heading(
            "Local audio",
            "Listen to MP3 and FLAC without Spotify or mobile data.",
        ))
        .child(
            col()
                .w_full()
                .gap(11.)
                .padding(18.)
                .radius(14.)
                .fill(c(SIDE))
                .border(1., c(LINE))
                .on_drop_files(|s: &mut State, paths, _| {
                    s.add_local_paths(paths);
                    if let [path] = paths {
                        s.local_path = rune::TextEdit::new(path.to_string_lossy());
                        s.play_local(path.clone());
                    }
                })
                .child(row().child(badge("ON THIS DEVICE", GREEN)))
                .child(label("Drop MP3 or FLAC files here", 18., 730., PRIMARY))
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
                                .focus_ring(2., 1., c(GREEN))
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
                        .child(artwork(62., 3))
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
                            |s| s.local_audio.toggle(),
                        ))
                        .child(button("local-stop", "Stop", false, |s| {
                            s.local_audio.stop()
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
    for (i, entry) in s.library.entries().iter().enumerate() {
        let play_path = entry.path.clone();
        let remove_path = entry.path.clone();
        page = page.child(
            row()
                .w_full()
                .gap(6.)
                .padding(9.)
                .radius(8.)
                .fill(c(ROW))
                .center_y()
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(2.)
                        .child(label(entry.name(), 13., 680., PRIMARY).truncate_fade())
                        .child(label(
                            format!(
                                "{} · {:.2} MB",
                                entry.format(),
                                entry.bytes as f64 / 1_000_000.
                            ),
                            11.,
                            520.,
                            MUTED,
                        )),
                )
                .child(button(
                    format!("library-play-{i}"),
                    "Play",
                    true,
                    move |s| s.play_local(play_path.clone()),
                ))
                .child(button(
                    format!("library-remove-{i}"),
                    "Remove from list",
                    false,
                    move |s| s.remove_local(&remove_path),
                )),
        );
    }
    page
}

fn sources_view(s: &State) -> El {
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
            .focus_ring(2., 1., c(GREEN))
            .on_edit(update)
    };
    let mut panel = col().key("subsonic-settings").w_full().gap(10.).padding(16.).radius(14.)
        .fill(c(SIDE)).border(1., c(LINE))
        .child(row().gap(8.).center_y().child(badge(if source.connected { "CONNECTED" } else { "SELF-HOSTED" }, GREEN))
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
                        s.source.disconnect()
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
                    .focus_ring(2., 1., c(GREEN))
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
    let mut page = col()
        .w_full()
        .gap(12.)
        .child(heading(
            "Music sources",
            "Connect your own music server or listen to files on this device.",
        ))
        .child(panel);
    if !source.status.is_empty() {
        page = page.child(
            label(source.status.clone(), 13., 540., MUTED)
                .wrap()
                .key("source-status"),
        );
    }
    for (i, track) in source.tracks.iter().enumerate() {
        let play = track.clone();
        let save = track.clone();
        page = page.child(
            row()
                .w_full()
                .gap(6.)
                .padding(9.)
                .radius(8.)
                .fill(c(ROW))
                .center_y()
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(2.)
                        .child(label(track.title.clone(), 13., 680., PRIMARY).truncate_fade())
                        .child(
                            label(
                                format!(
                                    "{}  ·  {}",
                                    track.artist,
                                    track.suffix.to_ascii_uppercase()
                                ),
                                11.,
                                510.,
                                MUTED,
                            )
                            .truncate_fade(),
                        ),
                )
                .child(button(format!("source-play-{i}"), "Play", true, move |s| {
                    s.source.request(play.clone(), false)
                }))
                .child(button(
                    format!("source-save-{i}"),
                    "Download",
                    false,
                    move |s| s.source.request(save.clone(), true),
                )),
        );
    }
    page.child(row().child(button("sources-local", "Open local library", false, |s| s.navigate(Page::Local))))
        .child(label("Spotify Premium: play in Rune. Spotify’s own offline downloads stay in the official app.", 11., 520., MUTED).wrap())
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
        .child(label("Playback devices", 13., 700., PRIMARY));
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
