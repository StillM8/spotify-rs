//! The phone home has private statistics; Explore only lists playable sources.
use crate::{
    state::{Page, State},
    view::{
        ACCENT, LINE, MUTED, PRIMARY, SIDE, artwork, button, c, device_tracks, display, ink, label,
        server_tracks,
    },
};
use rune::{El, col, el, row};

pub fn stats(s: &State) -> El {
    let l = s.preferences.language;
    let t = |en, es| l.tr(en, es);
    let plays = s.discovery.listens.most_played();
    let total: u64 = plays.iter().map(|p| u64::from(p.plays)).sum();
    let stat = |key, number, title| {
        col()
            .key(key)
            .grow(1.)
            .min_w(0.)
            .gap(4.)
            .child(display(number, 28.))
            .child(label(title, 12., 585., MUTED).wrap())
    };
    let mut root = col()
        .key("home-stats")
        .w_full()
        .gap(13.)
        .child(display(t("Home", "Inicio"), 32.))
        .child(
            label(
                t(
                    "Your listening, on this device",
                    "Tu actividad en este dispositivo",
                ),
                13.,
                540.,
                MUTED,
            )
            .wrap(),
        )
        .child(
            row()
                .w_full()
                .gap(10.)
                .padding(14.)
                .radius(12.)
                .fill(c(SIDE))
                .border(1., c(LINE))
                .child(stat(
                    "stats-device-count",
                    s.library.entries().len().to_string(),
                    t("Saved tracks", "Pistas guardadas"),
                ))
                .child(el().w(1.).h(42.).fill(c(LINE)))
                .child(stat(
                    "stats-play-count",
                    if s.discovery.tracking || total > 0 {
                        total.to_string()
                    } else {
                        "—".to_owned()
                    },
                    t("Tracked plays", "Reproducciones"),
                )),
        );
    let mut list = col().w_full().gap(5.).child(label(
        t("Most played", "Más reproducidas"),
        17.,
        705.,
        PRIMARY,
    ));
    if plays.is_empty() {
        let empty = if s.discovery.tracking {
            t(
                "Your top tracks will appear as you listen.",
                "Tus canciones favoritas aparecerán aquí.",
            )
        } else {
            t(
                "Listening history is off. Turn it on in Privacy to see your top tracks.",
                "Activa el historial en Privacidad para ver tus canciones favoritas.",
            )
        };
        list = list.child(label(empty, 13., 535., MUTED).wrap());
        if !s.discovery.tracking {
            list = list.child(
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
        }
    } else {
        if !s.discovery.tracking {
            list = list.child(label(
                t("History is paused.", "Historial en pausa."),
                12.,
                540.,
                MUTED,
            ));
        }
        for (i, item) in plays.into_iter().take(5).enumerate() {
            list = list.child(
                row()
                    .key(format!("stats-track-{i}"))
                    .w_full()
                    .min_h(48.)
                    .center_y()
                    .gap(9.)
                    .child(artwork(34., ink(&item.title)))
                    .child(
                        col()
                            .grow(1.)
                            .min_w(0.)
                            .gap(3.)
                            .child(label(&item.title, 14., 650., PRIMARY).truncate_fade())
                            .child(label(&item.artist, 12., 520., MUTED).truncate_fade()),
                    )
                    .child(label(item.plays.to_string(), 12., 700., ACCENT)),
            );
        }
    }
    root = root.child(list);
    if s.library.entries().is_empty() {
        root = root.child(
            row().child(
                button(
                    "stats-explore",
                    t("Explore music", "Explorar música"),
                    true,
                    |s| s.navigate(Page::Explore),
                )
                .h(45.),
            ),
        );
    }
    root.child(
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

pub fn render(s: &State, hover_reveal: bool) -> El {
    let l = s.preferences.language;
    let t = |en, es| l.tr(en, es);
    let sources = row()
        .w_full()
        .gap(7.)
        .child(
            button(
                "explore-device",
                t("On device", "Dispositivo"),
                !s.explore_server,
                |s| {
                    s.row_menu = None;
                    s.explore_server = false;
                },
            )
            .h(44.),
        )
        .child(
            button(
                "explore-server",
                t("My server", "Mi servidor"),
                s.explore_server,
                |s| {
                    s.row_menu = None;
                    s.explore_server = true;
                    s.source.browse(false);
                },
            )
            .h(44.),
        );
    let mut page = col()
        .key("explore-view")
        .w_full()
        .gap(13.)
        .child(display(t("Explore", "Explorar"), 32.))
        .child(sources);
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
