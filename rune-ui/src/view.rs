use crate::backend::{Cmd, RepeatMode};
use crate::model::{PlaylistView, TrackView};
use crate::state::{Page, State};
use rune::{Color, Cx, El, ScrollSpec, TextStyle, col, el, row, text, text_input};

const BG: u32 = 0x111311;
const SIDE: u32 = 0x161916;
const CARD: u32 = 0x212821;
const ROW: u32 = 0x191e19;
const HOVER: u32 = 0x2c372e;
const HERO: u32 = 0x1b3928;
const PRIMARY: u32 = 0xf3f7f3;
const MUTED: u32 = 0xaebdaf;
const GREEN: u32 = 0x63e696;
const DARK_GREEN: u32 = 0x102418;
const ERROR: u32 = 0xffb7a6;

fn c(value: u32) -> Color {
    Color::srgb(value)
}
fn label(s: impl Into<String>, size: f32, weight: f32, color: u32) -> El {
    text(s.into())
        .font(TextStyle::new(size, weight))
        .color(c(color))
}
fn button(
    key: impl Into<String>,
    title: impl Into<String>,
    emphasized: bool,
    f: impl Fn(&mut State) + 'static,
) -> El {
    let title = title.into();
    el().key(key.into())
        .role("button")
        .label(title.clone())
        .focusable(true)
        .h(36.)
        .px(13.)
        .center()
        .radius(9.)
        .fill(c(if emphasized { GREEN } else { CARD }))
        .hover(c(if emphasized { 0x91f1b4 } else { HOVER }))
        .child(label(
            title,
            12.,
            650.,
            if emphasized { DARK_GREEN } else { PRIMARY },
        ))
        .on_press(f)
}
fn nav(key: &str, title: &str, page: Page, active: bool) -> El {
    let title = title.to_owned();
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
        .child(label(
            title,
            13.,
            if active { 680. } else { 510. },
            if active { GREEN } else { PRIMARY },
        ))
        .on_press(move |s: &mut State| s.navigate(page))
}
fn glyph(mark: &str, back: u32, size: f32) -> El {
    el().size(size, size)
        .radius(size * 0.19)
        .fill(c(back))
        .center()
        .child(label(mark.to_owned(), size * 0.43, 740., PRIMARY))
}
fn logo() -> El {
    row()
        .gap(9.)
        .center_y()
        .child(glyph("S", 0x287548, 31.))
        .child(
            col()
                .gap(1.)
                .child(label("Spotify-rs", 16., 760., PRIMARY))
                .child(label("RUNE EDITION", 9., 690., MUTED)),
        )
}

pub fn render(s: &State, _: &mut Cx<State>) -> El {
    if s.account.is_none() {
        return login(s);
    }
    let main = col()
        .grow(1.)
        .min_w(0.)
        .h_full()
        .gap(10.)
        .padding(20.)
        .fill(c(BG))
        .child(searchbar(s))
        .child(
            col()
                .key(format!("content-{:?}", s.page))
                .grow(1.)
                .min_h(0.)
                .w_full()
                .scroll(ScrollSpec::default())
                .child(content(s)),
        )
        .child(device_picker(s))
        .child(footer(s));
    row()
        .w_full()
        .h_full()
        .fill(c(BG))
        .child(sidebar(s))
        .child(main)
}

fn login(s: &State) -> El {
    let mut panel = col()
        .w(440.)
        .padding(28.)
        .gap(15.)
        .radius(18.)
        .fill(c(SIDE))
        .child(logo())
        .child(label("Your music, one click away.", 25., 760., PRIMARY))
        .child(label(
            "Browse here. Listen in the official Spotify app.",
            13.,
            480.,
            MUTED,
        ))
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
        .child(button(
            "guest",
            "Open Spotify without signing in here",
            false,
            |s| s.open("spotify:".into()),
        ))
        .child(button(
            "login-web",
            "Open Web Player",
            false,
            State::open_web,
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
        panel = panel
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
    }
    if !s.status.is_empty() {
        panel = panel.child(label(s.status.clone(), 12., 510., MUTED));
    }
    col().h_full().w_full().fill(c(BG)).center().child(panel)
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
                .placeholder("Search tracks, albums or artists", c(MUTED))
                .single_line()
                .h(42.)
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

fn sidebar(s: &State) -> El {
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
    col()
        .w(220.)
        .h_full()
        .padding(15.)
        .gap(8.)
        .fill(c(SIDE))
        .child(logo())
        .child(el().h(7.))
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
        .child(button("logout", "Sign out", false, |s| s.send(Cmd::Logout)))
}

fn content(s: &State) -> El {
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
        Page::Home => section.child(home(s)),
        Page::Search => section.child(search_results(s)),
        Page::Playlist => section.child(playlist(s)),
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
                        "Open in Spotify"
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
            section.child(track_list(s, &s.liked)).child(pagination(
                s,
                s.liked.len(),
                s.liked_total,
            ))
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
                    button("queue-current", "Open in Spotify", true, move |s| {
                        s.open(uri.clone())
                    }),
                ));
            }
            section
                .child(label("Up next", 19., 700., PRIMARY))
                .child(track_list(s, &s.queue))
        }
    }
}

fn hero(kicker: &str, title: &str, sub: &str, icon: &str, action: El) -> El {
    row()
        .w_full()
        .padding(22.)
        .gap(21.)
        .radius(15.)
        .fill(c(HERO))
        .center_y()
        .child(glyph(icon, 0x2d6947, 106.))
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(7.)
                .child(label(kicker, 10., 720., GREEN))
                .child(label(title, 34., 770., PRIMARY).truncate_fade())
                .child(label(sub, 13., 500., MUTED).truncate_fade())
                .child(row().child(action)),
        )
}
fn heading(title: &str, subtitle: &str) -> El {
    col()
        .gap(4.)
        .child(label(title, 28., 750., PRIMARY))
        .child(label(subtitle, 13., 510., MUTED))
}

fn home(s: &State) -> El {
    let mut base = col()
        .w_full()
        .gap(14.)
        .child(hero(
            "YOUR LISTENING SPACE",
            "Find something to play",
            "Search the catalog or jump back into a playlist.",
            "♪",
            button("home-search", "Browse music", true, |s| {
                s.navigate(Page::Search)
            }),
        ))
        .child(label("Your playlists", 20., 730., PRIMARY));
    if s.playlists.is_empty() {
        base = base.child(label(
            "No playlists loaded. Use Reload to try again.",
            13.,
            500.,
            MUTED,
        ));
    }
    for (group, batch) in s.playlists.chunks(3).enumerate() {
        let mut grid = row().w_full().gap(10.);
        for (i, p) in batch.iter().enumerate() {
            grid = grid.child(card(group * 3 + i, p));
        }
        base = base.child(grid);
    }
    base
}
fn card(i: usize, p: &PlaylistView) -> El {
    let p = p.clone();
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
        .hover(c(HOVER))
        .child(glyph(
            &initial(&p.name),
            [0x2b6244, 0x35576b, 0x663c68, 0x735741][i % 4],
            52.,
        ))
        .child(label(p.name.clone(), 15., 680., PRIMARY).truncate_fade())
        .child(label(format!("{} tracks", p.track_count), 11., 500., MUTED))
        .on_press(move |s: &mut State| s.select_playlist(p.clone()))
}
fn playlist(s: &State) -> El {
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
                    "Open in Spotify"
                },
                true,
                move |s| s.play_context(uri.clone()),
            ),
        ))
        .child(track_list(s, &s.tracks))
        .child(pagination(s, s.tracks.len(), s.tracks_total))
}

fn search_results(s: &State) -> El {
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
            .child(track_list(s, &s.results.tracks));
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
                        if s.premium { "Play" } else { "Open in Spotify" },
                        false,
                        move |s| s.play_context(uri.clone()),
                    )),
            );
        }
    }
    base
}
fn track_list(s: &State, tracks: &[TrackView]) -> El {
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
                .fill(c(ROW))
                .child(label(format!("{:02}", i + 1), 11., 520., MUTED).w(23.))
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(2.)
                        .child(label(t.name.clone(), 13., 650., PRIMARY).truncate_fade())
                        .child(label(t.artists.clone(), 11., 500., MUTED).truncate_fade()),
                )
                .child(
                    label(t.album.clone(), 11., 490., MUTED)
                        .w(145.)
                        .truncate_fade(),
                )
                .child(label(duration(t.duration_ms), 11., 520., MUTED).w(38.))
                .child(button(
                    format!("open-track-{i}"),
                    if s.premium { "Play" } else { "Open in Spotify" },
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

fn footer(s: &State) -> El {
    let shell = row()
        .w_full()
        .h(65.)
        .px(14.)
        .gap(10.)
        .radius(12.)
        .fill(c(SIDE))
        .center_y();
    if !s.premium {
        return shell
            .child(glyph("↗", 0x22472e, 34.))
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(2.)
                    .child(label("Playback stays in Spotify", 13., 680., PRIMARY))
                    .child(label(
                        "Open the official app or the Web Player.",
                        11.,
                        500.,
                        MUTED,
                    )),
            )
            .child(button(
                "footer-web",
                "Open Web Player",
                false,
                State::open_web,
            ))
            .child(button("premium", "Enable Premium player", false, |s| {
                s.send(Cmd::EnablePlayer)
            }))
            .child(button("footer-open", "Open in Spotify", true, |s| {
                s.open(s.last_uri.clone().unwrap_or_else(|| "spotify:".into()))
            }));
    }
    let playback = s.playback.clone().unwrap_or_default();
    let progress = playback.progress_ms;
    let total = playback.duration_ms;
    let volume = playback.volume.unwrap_or(70);
    let mut controls = row()
        .gap(5.)
        .center_y()
        .child(button("previous", "Prev", false, |s| s.send(Cmd::Prev)))
        .child(button(
            "toggle",
            if playback.is_playing { "Pause" } else { "Play" },
            true,
            move |s| {
                s.send(if playback.is_playing {
                    Cmd::Pause
                } else {
                    Cmd::Resume
                })
            },
        ))
        .child(button("next", "Next", false, |s| s.send(Cmd::Next)))
        .child(button(
            "shuffle",
            if s.shuffle { "Shuffle on" } else { "Shuffle" },
            false,
            |s| {
                s.shuffle = !s.shuffle;
                s.send(Cmd::Shuffle(s.shuffle));
            },
        ))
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
    controls = controls
        .child(button("seek-forward", "+10s", false, move |s| {
            s.send(Cmd::Seek(progress.saturating_add(10000).min(total)))
        }))
        .child(button("volume-down", "Vol −", false, move |s| {
            s.send(Cmd::SetVolume(volume.saturating_sub(10)))
        }))
        .child(button("volume-up", "Vol +", false, move |s| {
            s.send(Cmd::SetVolume(volume.saturating_add(10).min(100)))
        }));
    shell
        .child(
            col()
                .grow(1.)
                .min_w(65.)
                .gap(3.)
                .child(
                    label(
                        if playback.track_name.is_empty() {
                            "Nothing playing".into()
                        } else {
                            playback.track_name
                        },
                        12.,
                        675.,
                        PRIMARY,
                    )
                    .truncate_fade(),
                )
                .child(label(
                    format!("{} / {} · {}%", duration(progress), duration(total), volume),
                    10.,
                    500.,
                    MUTED,
                )),
        )
        .child(controls)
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
}

fn device_picker(s: &State) -> El {
    if !s.premium || !s.devices_open {
        return el();
    }
    let mut panel = col()
        .w_full()
        .gap(5.)
        .padding(10.)
        .radius(10.)
        .fill(c(CARD))
        .child(label("Playback devices", 13., 700., PRIMARY));
    if s.devices.is_empty() {
        return panel.child(label(
            "No Spotify Connect devices detected.",
            12.,
            500.,
            MUTED,
        ));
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
    panel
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
