use crate::{
    backend::Cmd,
    profile_card::ProfileCard,
    state::{Page, State},
    view::{
        ACCENT, CARD, LINE, MUTED, PRIMARY, SIDE, artwork, badge, button, c, display, ink, kicker,
        label,
    },
};
use rune::{El, TextEdit, TextStyle, col, row, text_input};

pub fn render(s: &State, compact: bool) -> El {
    let language = s.preferences.language;
    let t = |en, es| language.tr(en, es);
    let selected = s.profiles.active();
    let profile = &s.profile_panel;
    let mut root = col().key("profiles-view").w_full().gap(14.).child(
        row()
            .w_full()
            .center_y()
            .gap(16.)
            .padding(18.)
            .radius(15.)
            .fill(c(0x2c2231))
            .linear_gradient(
                2.3,
                [(0., c(0x492c3e)), (0.65, c(0x2c2231)), (1., c(0x242831))],
            )
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(4.)
                    .child(kicker(t("YOUR SPACE", "TU ESPACIO"), ACCENT))
                    .child(display(
                        t("Profiles", "Perfiles"),
                        if compact { 32. } else { 44. },
                    ))
                    .child(
                        label(
                            t(
                                "Switch listeners without mixing libraries or settings.",
                                "Cambia de perfil sin mezclar bibliotecas ni ajustes.",
                            ),
                            13.,
                            570.,
                            PRIMARY,
                        )
                        .max_lines(2),
                    ),
            )
            .child(artwork(
                if compact { 60. } else { 87. },
                ink(&selected.name),
            )),
    );
    if !profile.message.is_empty() {
        root = root.child(label(&profile.message, 12., 600., ACCENT).wrap());
    }

    let mut profiles = panel()
        .child(display(t("On this device", "En este dispositivo"), 25.))
        .child(
            label(
                t(
                    "Only the selected profile plays. Saved sign-ins stay with their profile.",
                    "Solo se reproduce el perfil activo. Cada perfil conserva su sesión.",
                ),
                12.,
                530.,
                MUTED,
            )
            .wrap(),
        );
    for p in s.profiles.entries() {
        let active = p.id == selected.id;
        let id = p.id.clone();
        let action = if active {
            badge(t("ACTIVE", "ACTIVO"), ACCENT)
        } else {
            button(
                format!("switch-profile-{id}"),
                t("Switch", "Cambiar"),
                false,
                move |s| s.activate_profile(&id),
            )
        };
        profiles = profiles.child(
            row()
                .key(format!("profile-row-{}", p.id))
                .w_full()
                .h(48.)
                .gap(10.)
                .px(8.)
                .center_y()
                .radius(8.)
                .fill(c(if active { 0x39303a } else { SIDE }))
                .child(artwork(31., ink(&p.name)))
                .child(
                    label(&p.name, 14., 690., PRIMARY)
                        .grow(1.)
                        .min_w(0.)
                        .truncate_fade(),
                )
                .child(action),
        );
    }
    profiles = profiles
        .child(row().w_full().center_y().gap(7.)
            .child(field("profile-create-name", t("New profile name", "Nombre del nuevo perfil"), &profile.create_name, |s| &mut s.profile_panel.create_name))
            .child(button("profile-create", t("Add profile", "Añadir perfil"), true, State::create_profile)))
        .child(row().w_full().center_y().gap(7.)
            .child(field("profile-rename-name", t("Rename active profile", "Renombrar perfil activo"), &profile.rename_name, |s| &mut s.profile_panel.rename_name))
            .child(button("profile-rename", t("Rename", "Renombrar"), false, State::rename_profile)))
        .child(label(t("Local profiles are not password-protected. Use separate OS logins for privacy on a shared computer.", "Los perfiles locales no tienen contraseña. Usa cuentas del sistema separadas para mayor privacidad."), 11., 540., MUTED).wrap());
    root = root.child(profiles);

    let spotify = panel().child(display(t("Spotify session", "Sesión de Spotify"), 25.))
        .child(if let Some(name) = &s.account {
            row().w_full().center_y().gap(8.)
                .child(label(name, 13., 670., PRIMARY).grow(1.).min_w(0.).truncate_fade())
                .child(button("profile-spotify-signout", t("Sign out of Spotify", "Cerrar sesión de Spotify"), false, |s| {
                    if s.demo { s.account = None; s.premium = false; s.playback = None; }
                    else { s.send(Cmd::Logout); }
                }))
        } else {
            row().w_full().center_y().gap(8.)
                .child(label(t("Not signed in", "Sin sesión"), 13., 560., MUTED).grow(1.))
                .child(button("profile-spotify-login", t("Connect Spotify", "Conectar Spotify"), false, |s| s.navigate(Page::Home)))
        })
        .child(label(t("Choose the intended account on Spotify’s website. Rune never asks for your Spotify password.", "Elige la cuenta en el sitio de Spotify. Rune nunca solicita tu contraseña de Spotify."), 11., 540., MUTED).wrap());
    root = root.child(spotify);

    let mut card = panel().child(display(t("Public profile card", "Tarjeta de perfil"), 25.))
        .child(label(t("Share an alias and the highlights you choose. Rune never posts it automatically.", "Comparte un alias y los datos que elijas. Rune nunca publica la tarjeta automáticamente."), 12., 550., MUTED).wrap())
        .child(field("profile-public-alias", t("Public display name (type an alias)", "Nombre público (escribe un alias)"),
            &profile.public_name, |s| &mut s.profile_panel.public_name))
        .child(row().w_full().gap(7.)
            .child(choice("profile-share-artists", t("Top artists", "Artistas"), profile.share_artists,
                |s| s.profile_panel.share_artists = !s.profile_panel.share_artists))
            .child(choice("profile-share-tracks", t("Top tracks", "Canciones"), profile.share_tracks,
                |s| s.profile_panel.share_tracks = !s.profile_panel.share_tracks))
            .child(choice("profile-share-counts", t("Play counts", "Reproducciones"), profile.share_counts,
                |s| s.profile_panel.share_counts = !s.profile_panel.share_counts)))
        .child(row().w_full().gap(8.)
            .child(button("profile-preview", t("Preview card", "Ver tarjeta"), true, State::preview_public_profile))
            .child(button("profile-listening-link", t("Listening insights", "Estadísticas"), false, |s| {
                s.discovery.tab(crate::discovery::CatalogTab::Listening);
                s.navigate(Page::Catalog);
            })));
    if let Some(preview) = &profile.preview {
        card = card.child(card_preview(preview, t("PREVIEW", "VISTA PREVIA")));
    }
    card = card.child(
        row()
            .w_full()
            .center_y()
            .gap(7.)
            .child(field(
                "profile-card-path",
                t(
                    "Path to a profile card file",
                    "Ruta al archivo de la tarjeta",
                ),
                &profile.card_path,
                |s| &mut s.profile_panel.card_path,
            ))
            .child(button(
                "profile-card-save",
                t("Save card", "Guardar"),
                false,
                State::save_public_profile,
            ))
            .child(button(
                "profile-card-open",
                t("Open card", "Abrir"),
                false,
                State::open_public_profile,
            )),
    );
    if let Some(received) = &profile.received {
        card = card.child(card_preview(
            received,
            t("RECEIVED CARD", "TARJETA RECIBIDA"),
        ));
    }
    root.child(card)
}

fn panel() -> El {
    col()
        .w_full()
        .padding(13.)
        .gap(9.)
        .radius(13.)
        .fill(c(SIDE))
        .border(1., c(LINE))
}

fn field(
    key: &'static str,
    title: &'static str,
    input: &TextEdit,
    write: fn(&mut State) -> &mut TextEdit,
) -> El {
    text_input(input, TextStyle::new(13., 530.))
        .key(key)
        .label(title)
        .placeholder(title, c(MUTED))
        .single_line()
        .h(37.)
        .px(9.)
        .py(8.)
        .radius(8.)
        .fill(c(CARD))
        .border(1., c(LINE))
        .color(c(PRIMARY))
        .focus_ring(2., 1., c(ACCENT))
        .grow(1.)
        .min_w(0.)
        .on_edit(write)
}

fn choice(
    key: &'static str,
    title: &'static str,
    enabled: bool,
    click: impl Fn(&mut State) + 'static,
) -> El {
    button(key, title, enabled, move |s| {
        click(s);
        s.profile_panel.preview = None;
    })
}

fn card_preview(card: &ProfileCard, heading: &'static str) -> El {
    let mut out = col()
        .w_full()
        .gap(5.)
        .padding(11.)
        .fill(c(0x392737))
        .radius(9.)
        .child(kicker(heading, ACCENT))
        .child(label(card.display_name(), 17., 690., PRIMARY).wrap());
    for item in card.top_artists().iter().chain(card.top_tracks()) {
        let text = if let Some(count) = item.play_count {
            format!("{} · {count}", item.title)
        } else {
            item.title.clone()
        };
        out = out.child(label(text, 12., 540., MUTED).wrap());
    }
    out
}
