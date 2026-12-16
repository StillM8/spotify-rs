//! Shared Home and Explore: private listening summaries and explicit playback sources.
use std::path::{Path, PathBuf};

use crate::{
    listening::PlayCount,
    state::{Page, State},
    view::{
        ACCENT, CARD, HOVER, LINE, MUTED, PRIMARY, artwork, button, c, device_tracks, feedback,
        ink, label, local_sleeve, orbit_icon, server_tracks,
    },
};
use rune::{El, Shape, col, el, row};

fn rule() -> El {
    el().w_full().h(1.).shrink_by(0.).fill(c(LINE))
}

fn local_history_path(s: &State, item: &PlayCount) -> Option<PathBuf> {
    // Use the same existing identities as the recorder. A matching display title alone
    // is not enough. Unresolved history remains visible but must not start another track.
    if item.key.starts_with("rec-") {
        s.discovery.recording_for_link_key(&item.key)?;
        let path = s.discovery.links.get(&item.key)?;
        return s
            .library
            .entries()
            .iter()
            .any(|entry| entry.path == path)
            .then(|| path.to_owned());
    }

    if item.key.len() != 64 {
        return None;
    }
    s.library
        .entries()
        .iter()
        .filter(|entry| {
            entry
                .path
                .file_stem()
                .is_some_and(|part| part.to_string_lossy() == item.title)
        })
        .find(|entry| {
            use std::fmt::Write as _;
            let mut fingerprint = String::with_capacity(64);
            for byte in openssl::sha::sha256(entry.path.to_string_lossy().as_bytes()) {
                let _ = write!(fingerprint, "{byte:02x}");
            }
            fingerprint == item.key
        })
        .map(|entry| entry.path.clone())
}

fn is_current(s: &State, path: &Path) -> bool {
    s.is_on_device_route()
        && s.local_audio.snapshot().path.as_deref() == Some(path)
        && s.transport_info().can_seek
}

fn history_row(s: &State, item: &PlayCount, phone: bool, compact: bool) -> El {
    let l = s.preferences.language;
    let path = local_history_path(s, item);
    let current = path.as_deref().is_some_and(|path| is_current(s, path));
    let transport = current.then(|| s.transport_info());
    let playing = transport.as_ref().is_some_and(|info| info.playing);
    let palette = ink(&item.title);
    let side = if phone { 36. } else { 42. };
    let mut art = path
        .as_deref()
        .map_or_else(
            || artwork(side, palette),
            |path| local_sleeve(s, path, side, palette),
        )
        .shrink_by(0.);
    if playing {
        art = art.child(orbit_icon("bars", ACCENT).absolute((side - 18.) / 2., (side - 18.) / 2.));
    } else if path.is_some() {
        art = art.child(orbit_icon("play", PRIMARY).absolute((side - 18.) / 2., (side - 18.) / 2.));
    }
    let status = if playing {
        Some(l.tr("Playing", "En reproducción"))
    } else if current {
        Some(l.tr("Paused", "En pausa"))
    } else {
        None
    };
    let artist = match (status, item.artist.is_empty()) {
        (Some(status), false) => format!("{status} · {}", item.artist),
        (Some(status), true) => status.to_owned(),
        (None, _) => item.artist.clone(),
    };
    let count = if item.plays == 1 {
        format!("1 {}", l.tr("play", "reproducción"))
    } else {
        format!("{} {}", item.plays, l.tr("plays", "reproducciones"))
    };
    let mut details = col()
        .grow(1.)
        .min_w(0.)
        .gap(3.)
        .child(label(&item.title, 14., 670., PRIMARY).truncate_fade());
    if !artist.is_empty() {
        details = details.child(label(artist, 12., 520., MUTED).truncate_fade());
    }
    let mut tile = row()
        .key(format!("stats-track-{}", item.key))
        .w_full()
        .min_h(53.)
        .radius(9.)
        .center_y()
        .gap(9.)
        .px(8.)
        .py(5.)
        .fill(if current {
            c(HOVER)
        } else {
            rune::Color::TRANSPARENT
        })
        .child(
            el().size(2., 34.)
                .shrink_by(0.)
                .radius(1.)
                .fill(if current {
                    c(ACCENT)
                } else {
                    rune::Color::TRANSPARENT
                }),
        )
        .child(art.inert())
        .child(details);
    if !phone {
        if !compact {
            tile = tile.child(label(&count, 11., 550., MUTED).shrink_by(0.));
        }
        let duration = transport
            .as_ref()
            .filter(|info| info.duration_ms > 0)
            .map_or(String::new(), |info| {
                let secs = info.duration_ms / 1_000;
                format!("{}:{:02}", secs / 60, secs % 60)
            });
        tile = tile.child(label(duration, 11., 530., MUTED).w(32.).shrink_by(0.));
    }
    if let Some(path) = path {
        let verb = if playing {
            l.tr("Pause", "Pausar")
        } else if current {
            l.tr("Resume", "Reanudar")
        } else {
            l.tr("Play", "Reproducir")
        };
        tile = feedback(
            tile.role("button")
                .label(format!("{verb}: {}, {count}", item.title))
                .focusable(true)
                .hover(c(HOVER))
                .on_press(move |s: &mut State| {
                    if is_current(s, &path) {
                        s.apply_transport(crate::transport::Action::Toggle);
                    } else {
                        s.play_library_occurrence(&path);
                    }
                }),
        );
    }
    tile
}

fn source_icon(server: bool) -> El {
    let device: &[&[[f32; 2]]] = &[
        &[[3., 4.], [15., 4.], [15., 12.], [3., 12.], [3., 4.]],
        &[[9., 12.], [9., 15.]],
        &[[6., 15.], [12., 15.]],
    ];
    let network: &[&[[f32; 2]]] = &[
        &[[3., 4.], [15., 4.], [15., 8.], [3., 8.], [3., 4.]],
        &[[3., 10.], [15., 10.], [15., 14.], [3., 14.], [3., 10.]],
        &[[5., 6.], [6., 6.]],
        &[[5., 12.], [6., 12.]],
    ];
    let paths = if server { network } else { device };
    let shape = paths.iter().fold(Shape::new(), |shape, path| {
        shape.stroke(path.to_vec(), 1.45, c(ACCENT))
    });
    el().size(18., 18.).shrink_by(0.).shape(shape).inert()
}

fn source_shortcut(s: &State, server: bool, compact: bool, phone: bool) -> El {
    let l = s.preferences.language;
    let title = if server {
        l.tr("Music server", "Servidor de música")
    } else if phone {
        l.tr("Explore this device", "Explorar este dispositivo")
    } else {
        l.tr("On this device", "En este dispositivo")
    };
    let detail = if server {
        l.tr("Your self-hosted library", "Tu biblioteca en el servidor")
    } else {
        l.tr(
            "Imported and offline music",
            "Música importada y sin conexión",
        )
    };
    let mut words = col()
        .grow(1.)
        .min_w(0.)
        .gap(3.)
        .child(label(title, 14., 680., PRIMARY).wrap());
    if !compact {
        words = words.child(label(detail, 12., 510., MUTED).wrap());
    }
    let shortcut = feedback(
        row()
            .key(if server {
                "home-server"
            } else {
                "stats-explore"
            })
            .role("button")
            .label(title)
            .focusable(true)
            .w_full()
            .min_h(48.)
            .center_y()
            .gap(10.)
            .px(5.)
            .py(5.)
            .radius(7.)
            .hover(c(HOVER))
            .child(source_icon(server))
            .child(words)
            .child(label("›", 19., 620., ACCENT).shrink_by(0.).inert())
            .on_press(move |s: &mut State| {
                s.explore_server = server;
                s.navigate(Page::Explore);
            }),
    );
    col().grow(1.).min_w(0.).child(rule()).child(shortcut)
}

pub fn stats(s: &State, width: f32, phone: bool) -> El {
    let l = s.preferences.language;
    let t = |en, es| l.tr(en, es);
    let split = !phone && width >= 570.;
    let compact = phone || width < 760.;
    let plays = if s.discovery.tracking {
        s.discovery.listens.most_played()
    } else {
        Vec::new()
    };
    let total: u64 = plays.iter().map(|p| u64::from(p.plays)).sum();
    let stat = |key, number: String, title, color| {
        col()
            .key(key)
            .grow(1.)
            .min_w(0.)
            .gap(7.)
            .child(label(number, if compact { 29. } else { 46. }, 730., color).truncate_fade())
            .child(label(title, 12., 540., MUTED).wrap())
    };
    let listening = col()
        .key("home-listening")
        .grow(1.)
        .min_w(0.)
        .gap(11.)
        .child(label(
            t("Your listening", "Tu actividad"),
            17.,
            680.,
            PRIMARY,
        ))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(if compact { 10. } else { 16. })
                .child(stat(
                    "stats-device-count",
                    s.library.entries().len().to_string(),
                    t("Saved tracks", "Pistas guardadas"),
                    ACCENT,
                ))
                .child(
                    el().w(1.)
                        .h(if compact { 45. } else { 74. })
                        .shrink_by(0.)
                        .fill(c(LINE)),
                )
                .child(stat(
                    "stats-play-count",
                    if s.discovery.tracking {
                        total.to_string()
                    } else {
                        "—".into()
                    },
                    t("Tracked plays", "Reproducciones"),
                    PRIMARY,
                )),
        );
    let mut list = col()
        .key("home-most-played")
        .grow(if split { 1.35 } else { 1. })
        .min_w(0.)
        .gap(7.);
    if !s.discovery.tracking {
        list = list
            .child(
                label(
                    t("Listening history is off", "El historial está desactivado"),
                    17.,
                    680.,
                    PRIMARY,
                )
                .wrap(),
            )
            .child(
                label(
                    t(
                        "Your music is still on this device.",
                        "Tu música sigue en este dispositivo.",
                    ),
                    13.,
                    520.,
                    MUTED,
                )
                .wrap(),
            )
            .child(
                row().child(
                    button(
                        "stats-privacy",
                        t("Privacy settings", "Privacidad"),
                        false,
                        |s| {
                            s.settings_tab = crate::settings_view::SettingsTab::Privacy;
                            s.navigate(Page::Settings);
                        },
                    )
                    .h(44.),
                ),
            );
    } else {
        list = list.child(label(
            t("Most played", "Más reproducidas"),
            17.,
            680.,
            PRIMARY,
        ));
        if plays.is_empty() {
            list = list.child(
                label(
                    t(
                        "Your top tracks will appear as you listen.",
                        "Tus canciones favoritas aparecerán aquí.",
                    ),
                    13.,
                    520.,
                    MUTED,
                )
                .wrap(),
            );
        } else {
            for item in plays.into_iter().take(if phone { 3 } else { 5 }) {
                list = list.child(history_row(s, item, phone, compact));
            }
        }
    }
    let overview = if split {
        row()
            .w_full()
            .gap(16.)
            .child(listening)
            .child(el().w(1.).h(142.).shrink_by(0.).fill(c(LINE)))
            .child(list)
    } else {
        col()
            .w_full()
            .gap(12.)
            .child(listening)
            .child(rule())
            .child(list)
    };

    let source_section = if phone {
        source_shortcut(s, false, true, true).w_full()
    } else if !split {
        col()
            .w_full()
            .gap(7.)
            .child(label(t("Your sources", "Tus fuentes"), 16., 680., PRIMARY))
            .child(source_shortcut(s, false, true, false).w_full())
            .child(source_shortcut(s, true, true, false).w_full())
    } else {
        col()
            .w_full()
            .gap(8.)
            .child(label(t("Your sources", "Tus fuentes"), 16., 680., PRIMARY))
            .child(
                row()
                    .w_full()
                    .gap(18.)
                    .child(source_shortcut(s, false, compact, false))
                    .child(source_shortcut(s, true, compact, false)),
            )
    };
    col()
        .key("home-stats")
        .w_full()
        .gap(if compact { 15. } else { 22. })
        .child(label(
            t("Home", "Inicio"),
            if compact { 36. } else { 50. },
            730.,
            PRIMARY,
        ))
        .child(rule())
        .child(overview)
        .child(source_section)
        .child(
            row().child(
                button(
                    "home-spotify-library",
                    t("Spotify Library", "Biblioteca de Spotify"),
                    false,
                    |s| s.navigate(Page::SpotifyLibrary),
                )
                .h(44.),
            ),
        )
}

pub fn phone_meta_tabs(s: &State, catalog: bool) -> El {
    let l = s.preferences.language;
    let tab = |key, title: &str, selected, route| {
        feedback(
            col()
                .key(key)
                .role("button")
                .label(title)
                .help(title)
                .focusable(true)
                .grow(1.)
                .min_w(0.)
                .min_h(44.)
                .child(el().grow(1.))
                .child(row().w_full().center().child(
                    label(title, 13., 650., if selected { PRIMARY } else { MUTED }).truncate_fade(),
                ))
                .child(el().grow(1.))
                .child(el().w_full().h(2.).shrink_by(0.).fill(c(if selected {
                    ACCENT
                } else {
                    LINE
                })))
                .on_press(move |s: &mut State| {
                    if s.page != route {
                        s.navigate(route);
                    }
                }),
        )
    };
    row()
        .key("explore-meta-tabs")
        .w_full()
        .gap(9.)
        .child(tab(
            "explore-your-music",
            l.tr("Your music", "Tu música"),
            !catalog,
            Page::Explore,
        ))
        .child(tab(
            "explore-catalog",
            l.tr("Catalog", "Catálogo"),
            catalog,
            Page::Catalog,
        ))
}

fn explore_source_tab(
    key: &'static str,
    title: &str,
    server: bool,
    selected: bool,
    phone: bool,
) -> El {
    let tab = feedback(
        row()
            .key(key)
            .role("button")
            .label(title)
            .checked(selected)
            .focusable(true)
            .min_h(44.)
            .min_w(0.)
            .gap(7.)
            .px(9.)
            .center_y()
            .radius(8.)
            .border(
                1.,
                c(if selected { ACCENT } else { LINE }).alpha(if selected { 0.55 } else { 1. }),
            )
            .fill(c(if selected { HOVER } else { CARD }))
            .hover(c(HOVER))
            .child(source_icon(server))
            .child(
                label(title, 12., 650., if selected { PRIMARY } else { MUTED })
                    .grow(1.)
                    .min_w(0.)
                    .truncate_fade(),
            )
            .on_press(move |s: &mut State| {
                s.row_menu = None;
                s.explore_server = server;
                if server {
                    s.source.browse(false);
                }
            }),
    );
    if phone {
        tab.grow(1.)
    } else {
        tab.w(127.).shrink_by(0.)
    }
}

pub fn render(s: &State, hover_reveal: bool, phone: bool) -> El {
    let l = s.preferences.language;
    let t = |en, es| l.tr(en, es);
    let sources = row()
        .w_full()
        .gap(7.)
        .child(explore_source_tab(
            "explore-device",
            t("This device", "Dispositivo"),
            false,
            !s.explore_server,
            phone,
        ))
        .child(explore_source_tab(
            "explore-server",
            t("Music server", "Servidor"),
            true,
            s.explore_server,
            phone,
        ));
    let mut page = col().key("explore-view").w_full().gap(13.).child(label(
        t("Explore", "Explorar"),
        if phone { 36. } else { 44. },
        730.,
        PRIMARY,
    ));
    if phone {
        page = page.child(phone_meta_tabs(s, false));
    }
    page = page.child(sources);
    if !s.explore_server {
        page = page.child(
            row()
                .w_full()
                .center_y()
                .gap(6.)
                .child(
                    label(
                        t("Saved on this device", "Guardado en el dispositivo"),
                        16.,
                        690.,
                        PRIMARY,
                    )
                    .grow(1.)
                    .min_w(0.)
                    .wrap(),
                )
                .child(
                    button("explore-import", t("Add files", "Añadir"), false, |s| {
                        s.navigate(Page::Local)
                    })
                    .h(44.),
                ),
        );
        let has_samples = s
            .library
            .entries()
            .iter()
            .any(|entry| crate::open_music::is_sample(&entry.path));
        if s.library.entries().is_empty() {
            page = page.child(label(t("No music added yet. Add MP3 or FLAC files to play offline.",
                "Aún no hay música. Añade archivos MP3 o FLAC para escucharlos sin conexión."),
                13., 530., MUTED).wrap());
        } else {
            page = page.child(device_tracks(s, hover_reveal));
        }
        if crate::open_music::available() && !has_samples {
            page = page.child(
                row().child(
                    button(
                        "open-music-add",
                        if s.open_music_import.is_some() {
                            t("Adding recordings…", "Añadiendo grabaciones…")
                        } else {
                            t("Try two Bach recordings", "Probar dos piezas de Bach")
                        },
                        false,
                        State::add_open_music,
                    )
                    .h(44.),
                ),
            );
        }
        if !s.open_music_status.is_empty() {
            page = page.child(label(&s.open_music_status, 12., 555., MUTED).wrap());
        }
        if has_samples || crate::open_music::available() {
            page = page.child(
                row().child(
                    button(
                        "open-music-credits",
                        t("Kimiko Ishizaka · CC BY 3.0", "Kimiko Ishizaka · CC BY 3.0"),
                        false,
                        |_| {},
                    )
                    .h(44.)
                    .on_press(|s: &mut State, tx: &mut rune::Tx| {
                        if tx
                            .open_url_then(crate::open_music::LICENSE_URL, |s: &mut State, r, _| {
                                if r.is_err() {
                                    s.open_music_status = crate::open_music::LICENSE_URL.into();
                                }
                            })
                            .is_err()
                        {
                            s.open_music_status = crate::open_music::LICENSE_URL.into();
                        }
                    }),
                ),
            );
        }
        return page;
    }
    if !s.source.connected {
        let message = if s.source.address.text.trim().is_empty() {
            t(
                "Connect a music server to browse and play your collection.",
                "Conecta un servidor de música para explorar tu colección.",
            )
        } else {
            t(
                "Reconnect to browse your server’s music.",
                "Vuelve a conectar para explorar tu música.",
            )
        };
        return page.child(label(message, 13., 530., MUTED).wrap()).child(
            row().child(
                button(
                    "explore-connect",
                    t("Music sources", "Fuentes"),
                    true,
                    |s| s.navigate(Page::Sources),
                )
                .h(45.),
            ),
        );
    }
    page = page
        .child(label(
            t("From your server", "Desde tu servidor"),
            16.,
            690.,
            PRIMARY,
        ))
        .child(
            row()
                .w_full()
                .gap(7.)
                .child(
                    button(
                        "explore-server-search",
                        t("Search server", "Buscar"),
                        false,
                        |s| s.navigate(Page::Sources),
                    )
                    .h(44.),
                )
                .child(
                    button(
                        "explore-server-refresh",
                        t("Refresh", "Actualizar"),
                        false,
                        |s| s.source.browse(true),
                    )
                    .h(44.),
                ),
        );
    if let Some(status) = &s.source.browse_status {
        page = page.child(label(status, 12., 530., MUTED).wrap());
    }
    if s.source.browse_status.is_none() && !s.source.status.is_empty() {
        page = page.child(label(&s.source.status, 12., 530., MUTED).wrap());
    }
    page.child(server_tracks(s, &s.source.browse_tracks, hover_reveal))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play_count(key: String, title: &str) -> PlayCount {
        serde_json::from_value(serde_json::json!({
            "key": key, "title": title, "artist": "Test Artist", "plays": 2, "last_sequence": 1
        }))
        .unwrap()
    }

    #[test]
    fn most_played_replays_only_the_exact_saved_local_identity() {
        let mut s = State::new();
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let a = first.path().join("same title.flac");
        let b = second.path().join("same title.flac");
        for path in [&a, &b] {
            std::fs::write(path, b"fLaC").unwrap();
            s.library.add(path).unwrap();
        }
        let a = a.canonicalize().unwrap();
        let mut key = String::new();
        for byte in openssl::sha::sha256(a.to_string_lossy().as_bytes()) {
            use std::fmt::Write as _;
            write!(key, "{byte:02x}").unwrap();
        }
        let correct = play_count(key, "same title");
        assert_eq!(local_history_path(&s, &correct), Some(a.clone()));
        assert!(local_history_path(&s, &play_count("0".repeat(64), "same title")).is_none());
        s.library.remove(&a).unwrap();
        assert!(local_history_path(&s, &correct).is_none());
    }
}
