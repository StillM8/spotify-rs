use crate::motion;
use crate::{
    discovery::CatalogTab,
    preferences::{
        Bitrate, EqualizerPreset, Language, LibraryDisplay, MAX_CROSSFADE_SECONDS, Preferences,
        StartupPage, TransitionMode, WindowMode, ZOOM_STEPS,
    },
    replay_gain::Mode as ReplayGainMode,
    state::{Page, State},
    view::{c, label},
};
use rune::{El, TextEdit, TextStyle, col, el, row, text_input};

const WHITE: u32 = 0xf3f8f6;
const COPY: u32 = 0xa8bcc4;
const BORDER: u32 = 0x344e5b;
const FIELD: u32 = 0x142b35;
const HOVER: u32 = 0x344e5b;
const INK: u32 = 0x102b2b;
const MINT: u32 = 0xb3f5dc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsTab {
    #[default]
    Display,
    Playback,
    Privacy,
    Connection,
    Startup,
}

impl SettingsTab {
    fn key(self) -> &'static str {
        match self {
            Self::Display => "display",
            Self::Playback => "playback",
            Self::Privacy => "privacy",
            Self::Connection => "connection",
            Self::Startup => "startup",
        }
    }

    fn label(self, l: Language) -> &'static str {
        match self {
            Self::Display => l.tr("Display", "Pantalla"),
            Self::Playback => l.tr("Playback", "Reproducción"),
            Self::Privacy => l.tr("Privacy", "Privacidad"),
            Self::Connection => l.tr("Connection", "Conexión"),
            Self::Startup => l.tr("Startup", "Inicio"),
        }
    }
}

pub fn render(s: &State, width: f32) -> El {
    use SettingsTab::*;
    let l = s.preferences.language;
    let narrow = width < 470.;
    let tabs = |items: &[SettingsTab]| {
        let mut nav = row().w_full().h(34.).center_y().gap(4.);
        for &tab in items {
            let active = tab == s.settings_tab;
            let title = tab.label(l);
            nav = nav.child(motion::feedback(
                col()
                    .key(format!("settings-tab-{}", tab.key()))
                    .role("button")
                    .label(title)
                    .focusable(true).press_on_return()
                    .focus_ring(1., 1., c(MINT))
                    .h(34.)
                    .px(if width < 270. { 5. } else if narrow { 8. } else { 11. })
                    .gap(4.)
                    .center()
                    .hover(c(FIELD))
                    .radius(4.)
                    .child(label(
                        title,
                        13.,
                        if active { 700. } else { 560. },
                        if active { WHITE } else { COPY },
                    ))
                    .child(
                        el().w_full()
                            .h(2.)
                            .fill(c(MINT))
                            .opacity(if active { 1. } else { 0. })
                            .opacity_motion(motion::fade(0.16)),
                    )
                    .on_press(move |s: &mut State| {
                        s.settings_tab = tab;
                        s.preferences_status.clear();
                        s.scrub = None;
                    }),
            ));
        }
        nav
    };
    let mut page = col().key("settings-page").w_full().gap(10.).child(
        row()
            .w_full()
            .center_y()
            .gap(14.)
            .child(
                label(
                    l.tr("Settings", "Ajustes"),
                    if narrow { 25. } else { 29. },
                    770.,
                    WHITE,
                )
                .grow(1.)
                .min_w(0.),
            )
            .child(label(&s.profiles.active().name, 12., 580., COPY).truncate_fade()),
    );
    page = if width < 270. {
        page.child(tabs(&[Display, Playback]))
            .child(tabs(&[Privacy, Connection, Startup]))
    } else if narrow {
        page.child(tabs(&[Display, Playback, Privacy]))
            .child(tabs(&[Connection, Startup]))
    } else {
        page.child(tabs(&[Display, Playback, Privacy, Connection, Startup]))
    };
    page = page.child(el().w_full().h(1.).fill(c(BORDER)));
    // Keep one line reserved so a save confirmation cannot move the active control.
    page = page.child(
        label(&s.preferences_status, 12., 575., COPY)
            .key("preferences-status")
            .min_h(17.)
            .wrap(),
    );
    page.child(motion::reveal(match s.settings_tab {
        Display => display(s, width),
        Playback => playback(s, width),
        Privacy => privacy(s, width),
        Connection => connection(s, width),
        Startup => startup(s, width),
    }, 0., 5., 0.20))
}

fn panel(key: &'static str) -> El {
    col().key(key).w_full().gap(0.)
}

fn section(title: &str) -> El {
    label(title, 17., 720., WHITE)
        .w_full()
        .pt(11.)
        .pb(4.)
        .wrap()
}

fn setting(width: f32, title: &str, description: &str, right: El) -> El {
    let mut names = col()
        .grow(1.)
        .min_w(0.)
        .gap(2.)
        .child(label(title, 14., 635., WHITE).wrap());
    if !description.is_empty() {
        names = names.child(label(description, 12., 490., COPY).wrap());
    }
    let layout = if width >= 590. {
        row().w_full().center_y().gap(17.).child(names).child(right)
    } else {
        col()
            .w_full()
            .gap(8.)
            .child(names)
            .child(row().w_full().child(right))
    };
    layout.py(11.).border_sides([0., 0., 1., 0.], c(BORDER))
}

fn note(value: &str) -> El {
    label(value, 12., 470., COPY).w_full().py(8.).wrap()
}

fn control(
    key: impl Into<String>,
    title: &'static str,
    selected: bool,
    click: impl Fn(&mut State) + 'static,
) -> El {
    motion::feedback(el().key(key.into())
        .role("button")
        .label(title)
        .focusable(true).press_on_return()
        .focus_ring(2., 1., c(MINT))
        .h(30.)
        .px(9.)
        .center()
        .radius(6.)
        .fill(c(if selected { MINT } else { FIELD }))
        .hover(c(if selected { 0xc9ffe8 } else { HOVER }))
        .motion(motion::PAINT)
        .child(label(title, 12., 620., if selected { INK } else { WHITE }))
        .on_press(click))
}

fn switch(l: Language, key: &'static str, current: bool, change: fn(&mut Preferences, bool)) -> El {
    let state = if current {
        l.tr("On", "Sí")
    } else {
        l.tr("Off", "No")
    };
    let action = if current {
        l.tr("Switch off", "Desactivar")
    } else {
        l.tr("Switch on", "Activar")
    };
    motion::feedback(row()
        .key(key)
        .role("switch")
        .label(action)
        .checked(current)
        .focusable(true).press_on_return()
        .focus_ring(2., 1., c(MINT))
        .h(30.)
        .gap(7.)
        .center_y()
        .px(1.)
        .radius(6.)
        .child(label(state, 12., 600., if current { WHITE } else { COPY }).w(24.).motion(motion::PAINT))
        .child(
            el().size(36., 20.)
                .radius(10.)
                .motion(motion::PAINT)
                .fill(c(if current { MINT } else { HOVER }))
                .child(
                    el().key("switch-thumb").size(14., 14.)
                        .radius(motion::nested_radius(10., 3.))
                        .frame_motion(motion::LEAD)
                        .motion(motion::PAINT)
                        .absolute(if current { 19. } else { 3. }, 3.)
                        .fill(c(if current { INK } else { 0xd3d3d4 })),
                ),
        )
        .on_press(move |s: &mut State| {
            change(&mut s.preferences, !current);
            s.save_preferences();
        }))
}

fn segmented<T: Copy + PartialEq + 'static>(
    prefix: &'static str,
    current: T,
    options: &[(&'static str, &'static str, T)],
    update: fn(&mut Preferences, T),
) -> El {
    let mut controls = row().gap(3.).padding(2.).radius(8.).fill(c(FIELD));
    for &(id, title, value) in options {
        controls = controls.child(control(
            format!("{prefix}-{id}"),
            title,
            current == value,
            move |s| {
                update(&mut s.preferences, value);
                s.save_preferences();
            },
        ));
    }
    controls
}

fn display(s: &State, width: f32) -> El {
    let p = &s.preferences;
    let l = p.language;
    let mut zoom = row().gap(4.);
    for (name, pct) in ["85%", "100%", "115%", "130%"].into_iter().zip(ZOOM_STEPS) {
        zoom = zoom.child(control(
            format!("settings-zoom-{pct}"),
            name,
            p.zoom_percent == pct,
            move |s| {
                s.preferences.zoom_percent = pct;
                s.save_preferences();
            },
        ));
    }
    panel("settings-display-panel")
        .child(section(l.tr("Appearance", "Apariencia")))
        .child(setting(
            width,
            l.tr("Language", "Idioma"),
            l.tr(
                "Changes Sillypee’s controls and navigation.",
                "Cambia los controles y la navegación de Sillypee.",
            ),
            segmented(
                "settings-language",
                p.language,
                &[
                    ("en", "English", Language::English),
                    ("es", "Español", Language::Spanish),
                ],
                |p, v| p.language = v,
            ),
        ))
        .child(setting(
            width,
            l.tr("Library view", "Vista de biblioteca"),
            l.tr(
                "Choose how your playlists are laid out.",
                "Elige cómo se muestran tus listas.",
            ),
            segmented(
                "settings-library",
                p.library_display,
                &[
                    ("covers", l.tr("Covers", "Portadas"), LibraryDisplay::Covers),
                    ("list", l.tr("List", "Lista"), LibraryDisplay::List),
                ],
                |p, v| p.library_display = v,
            ),
        ))
        .child(setting(width, l.tr("Zoom", "Zoom"), "", zoom))
        .child(setting(
            width,
            l.tr("Animate covers", "Animar portadas"),
            l.tr(
                "Follows the system Reduce Motion preference.",
                "Respeta la preferencia Reducir movimiento del sistema.",
            ),
            switch(l, "settings-art", p.animated_art, |p, v| p.animated_art = v),
        ))
        .child(note(l.tr(
            "Spotify Canvas and video covers aren’t supported.",
            "Spotify Canvas y las portadas de vídeo no son compatibles.",
        )))
}

const FADE_SLIDER: &str = "settings-crossfade";

fn set_fade(s: &mut State, seconds: u8) {
    s.scrub = None;
    let seconds = seconds.clamp(1, MAX_CROSSFADE_SECONDS);
    if s.preferences.crossfade_seconds != seconds {
        s.preferences.crossfade_seconds = seconds;
        s.save_preferences();
    }
}

fn crossfade(s: &State, width: f32) -> El {
    let display = s
        .scrub
        .filter(|(key, _)| *key == FADE_SLIDER)
        .map(|(_, v)| v.clamp(1, u32::from(MAX_CROSSFADE_SECONDS)) as u8)
        .unwrap_or(s.preferences.active_crossfade_seconds());
    let range = f32::from(MAX_CROSSFADE_SECONDS - 1);
    let selected = f32::from(display.saturating_sub(1)) / range;
    let track_width: f32 = if width < 370. { 141. } else { 182. };
    let knob = 12.;
    let start = knob * 0.5;
    let progress = (track_width - knob) * selected;
    let dragging = s.scrub.is_some_and(|(key, _)| key == FADE_SLIDER);
    let l = s.preferences.language;
    row()
        // The focus ring extends 3 points beyond the slider. When this
        // control stacks flush left, leave clearance inside the scroll clip.
        .pl(if width < 590. { 4. } else { 0. })
        .center_y()
        .gap(8.)
        .child(
            el().key(FADE_SLIDER)
                .role("slider")
                .label(l.tr("Crossfade seconds", "Segundos de fundido"))
                .range_value(f64::from(display), 1., f64::from(MAX_CROSSFADE_SECONDS))
                .range_step(1.)
                .size(track_width, 34.)
                .focusable(true)
                .radius(5.)
                .focus_ring(2., 1., c(MINT))
                .child(
                    el().absolute(start, 15.)
                        .size(track_width - knob, 4.)
                        .radius(2.)
                        .fill(c(HOVER)),
                )
                .child(
                    el().key("crossfade-fill").absolute(start, 15.)
                        .frame_motion(motion::scrub_motion(dragging))
                        .size(progress, 4.)
                        .radius(2.)
                        .fill(c(MINT)),
                )
                .child(
                    el().key("crossfade-thumb").absolute(progress, 11.)
                        .frame_motion(motion::scrub_motion(dragging))
                        .size(knob, knob)
                        .radius(6.)
                        .fill(c(WHITE)),
                )
                .on_step(move |s: &mut State, delta, _| {
                    let next = (i32::from(display) + delta)
                        .clamp(1, i32::from(MAX_CROSSFADE_SECONDS))
                        as u8;
                    set_fade(s, next);
                })
                .on_drag(move |s: &mut State, drag, _| {
                    let part = ((drag.x - start) / (drag.w - knob).max(1.)).clamp(0., 1.);
                    let choice = 1 + (part * range).round() as u8;
                    match drag.phase {
                        rune::Phase::Up if drag.cancelled() => s.scrub = None,
                        rune::Phase::Up => set_fade(s, choice),
                        _ => s.scrub = Some((FADE_SLIDER, u32::from(choice))),
                    }
                }),
        )
        .child(
            label(format!("{display} s"), 12., 660., WHITE)
                .key("settings-crossfade-value")
                .font_features([(*b"tnum", 1)])
                .w(36.),
        )
}

fn playback_radio(
    key: impl Into<String>,
    title: &str,
    description: &str,
    active: bool,
    click: impl Fn(&mut State) + 'static,
) -> El {
    motion::feedback(
        row().key(key.into())
            .role("radio").label(title).checked(active)
            .focusable(true).press_on_return().focus_ring(2., 1., c(MINT))
            .w_full().center_y().gap(11.).px(11.).py(9.)
            .min_h(52.).radius(9.)
            .fill(c(if active { 0x173540 } else { 0x13262f }))
            .hover(c(if active { 0x1b424d } else { 0x18333e }))
            .border(1., c(if active { 0x508378 } else { BORDER }))
            .motion(motion::PAINT)
            .child(el().size(16., 16.).radius(8.).border(1., c(if active { MINT } else { COPY }))
                .center().child(el().size(6., 6.).radius(3.).fill(c(MINT)).opacity(if active { 1. } else { 0. })))
            .child(col().grow(1.).min_w(0.).gap(2.)
                .child(label(title, 14., 670., if active { MINT } else { WHITE }).wrap())
                .child(label(description, 12., 490., COPY).wrap()))
            .on_press(click),
    )
}

fn volume_normalization(s: &State) -> El {
    use ReplayGainMode::*;
    let l = s.preferences.language;
    let current = s.preferences.replay_gain;
    let heading = l.tr("Volume normalization", "Normalización de volumen");
    let mut options = col().w_full().gap(7.).role("radiogroup").label(heading);
    for (key, mode, title, description) in [
        ("settings-replaygain-off", Off, l.tr("Off", "Desactivada"),
            l.tr("Keep each track at its original loudness.", "Mantiene la sonoridad original de cada pista.")),
        ("settings-replaygain-track", Track, l.tr("Track", "Pista"),
            l.tr("Match loudness song by song.", "Iguala la sonoridad pista por pista.")),
        ("settings-replaygain-album", Album, l.tr("Album", "Álbum"),
            l.tr("Keep the balance between tracks on an album.", "Mantiene el equilibrio entre las pistas de un álbum.")),
    ] {
        options = options.child(playback_radio(key, title, description, current == mode, move |s| {
            if s.preferences.replay_gain != mode {
                s.preferences.replay_gain = mode;
                s.save_preferences();
            }
        }));
    }
    let hint = match current {
        Off => l.tr("Changes apply starting with the next track.", "Los cambios se aplican a partir de la siguiente pista."),
        Track => l.tr("Peak tags, when present, limit boosts. Changes start with the next track.", "Las etiquetas de pico, si existen, limitan la amplificación. El cambio empieza en la siguiente pista."),
        Album => l.tr("If album gain is missing, use track gain when available. Changes start with the next track.", "Si falta la ganancia del álbum, se usa la de la pista si está disponible. El cambio empieza en la siguiente pista."),
    };
    col().key("settings-volume-normalization").w_full().gap(7.)
        .child(section(heading))
        .child(label(
            l.tr("Only for tagged local FLAC. Untagged files play unchanged. Files are never rewritten.", "Solo para FLAC locales con etiquetas. Los archivos sin etiquetas se reproducen sin cambios y nunca se reescriben."),
            12., 490., COPY,
        ).wrap())
        .child(options)
        .child(note(hint).key("settings-replaygain-hint"))
}

fn track_transitions(s: &State, width: f32) -> El {
    use TransitionMode::*;
    let l = s.preferences.language;
    let current = s.preferences.transition_mode();
    let heading = l.tr("Track transitions", "Transición entre pistas");
    let mut options = col().w_full().gap(7.).role("radiogroup").label(heading);
    for (id, mode, title, description) in [
        ("standard", Standard, l.tr("Standard", "Estándar"), l.tr("Play each track separately.", "Reproduce cada pista por separado.")),
        ("gapless", Gapless, l.tr("Gapless", "Sin pausas"), l.tr("No added silence or overlap.", "No añade silencios ni superpone pistas.")),
        ("crossfade", Crossfade, l.tr("Crossfade", "Fundido"), l.tr("Blend the end of one track into the next.", "Mezcla el final de una pista con el inicio de la siguiente.")),
    ] {
        options = options.child(playback_radio(
            format!("settings-transition-{id}"),
            title,
            description,
            current == mode,
            move |s: &mut State| {
                s.scrub = None;
                if s.preferences.transition_mode() != mode {
                    s.preferences.set_transition_mode(mode);
                    s.save_preferences();
                }
            },
        ));
    }
    let panel = col().w_full().gap(7.)
        .child(section(heading))
        .child(label(
            l.tr("Choose how one track leads into the next.", "Elige cómo pasar de una pista a la siguiente."),
            12., 490., COPY,
        ).wrap())
        .child(options);
    match current {
        Gapless => panel.child(note(l.tr(
            "For compatible FLAC files on this device. Silence in the recording is kept.",
            "Para archivos FLAC compatibles en este dispositivo. Conserva los silencios de la grabación.",
        ))),
        Crossfade => panel.child(setting(width, l.tr("Crossfade length", "Duración del fundido"), "", crossfade(s, width))),
        Standard => panel,
    }
}

fn bitrate_choices(width: f32, current: Bitrate) -> El {
    let options = [
        ("auto", "Auto", Bitrate::Auto),
        ("normal", "96 kbps", Bitrate::Normal),
        ("high", "160 kbps", Bitrate::High),
        ("very-high", "320 kbps", Bitrate::VeryHigh),
    ];
    let row = |options: &[(&'static str, &'static str, Bitrate)]| {
        segmented("settings-bitrate", current, options, |p, v| p.bitrate = v)
    };
    // The single row needs ~267 logical points in the default font. Leave
    // room for the focus ring and font differences at maximum interface zoom.
    if width < 280. {
        col()
            .gap(4.)
            .child(row(&options[..2]))
            .child(row(&options[2..]))
    } else {
        row(&options)
    }
}

fn playback(s: &State, width: f32) -> El {
    let p = &s.preferences;
    let l = p.language;
    let eq_options = [
        ("flat", l.tr("Flat", "Plano"), EqualizerPreset::Flat),
        ("warm", l.tr("Warm", "Cálido"), EqualizerPreset::Warm),
        ("bright", l.tr("Bright", "Claro"), EqualizerPreset::Bright),
        ("vocal", l.tr("Vocal", "Voz"), EqualizerPreset::Vocal),
    ];
    let eq_row = |items: &[(&'static str, &'static str, EqualizerPreset)]| {
        segmented("settings-equalizer", p.equalizer, items, |p, v| p.equalizer = v)
    };
    let equalizer = if width < 240. {
        col().gap(4.).child(eq_row(&eq_options[..2])).child(eq_row(&eq_options[2..]))
    } else {
        eq_row(&eq_options)
    };
    panel("settings-playback-panel")
        .child(volume_normalization(s))
        .child(track_transitions(s, width))
        .child(section(l.tr("Local playback", "Reproducción local")))
        .child(setting(width, l.tr("Autoplay", "Reproducción automática"),
            l.tr("Continue to the next saved track, including when shuffled.", "Continúa con la siguiente pista guardada, incluso en aleatorio."),
            switch(l, "settings-autoplay", p.autoplay, |p, v| p.autoplay = v)))
        .child(setting(width, l.tr("Shuffle by default", "Aleatorio al iniciar"),
            l.tr("Start this profile’s local library in shuffle mode.", "Inicia la biblioteca local del perfil en modo aleatorio."),
            switch(l, "settings-shuffle", p.shuffle_on_library, |p, v| p.shuffle_on_library = v)))
        .child(setting(width, l.tr("Equalizer", "Ecualizador"),
            l.tr("Affects local and buffered server audio.", "Afecta al audio local y al del servidor cargado."),
            equalizer))
        .child(setting(width, l.tr("Bypass EQ for FLAC", "Omitir EQ para FLAC"),
            l.tr("Skip Sillypee’s EQ on lossless files. Normalization, crossfade, and the system mixer can still alter output.", "Omite el EQ de Sillypee en archivos sin pérdidas. La normalización, el fundido y el mezclador aún pueden alterar la salida."),
            switch(l, "settings-lossless", p.lossless_bypass, |p, v| p.lossless_bypass = v)))
        .child(section(l.tr("Spotify Premium", "Spotify Premium")))
        .child(setting(width, l.tr("Streaming quality", "Calidad de transmisión"),
            l.tr("Applies next time the in-app player starts. Auto uses 160 kbps.", "Se aplica la próxima vez que se inicia el reproductor. Auto usa 160 kbps."),
            bitrate_choices(width, p.bitrate)))
}

fn amount(bytes: u64) -> String {
    if bytes >= 1_073_741_824 {
        format!("{:.1} GiB", bytes as f64 / 1_073_741_824.)
    } else if bytes >= 1_048_576 {
        format!("{:.1} MiB", bytes as f64 / 1_048_576.)
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.)
    } else {
        format!("{bytes} B")
    }
}

fn privacy(s: &State, width: f32) -> El {
    let l = s.preferences.language;
    let linked_bytes = s
        .library
        .entries()
        .iter()
        .fold(0_u64, |total, entry| total.saturating_add(entry.bytes));
    let stat = |value: String| label(value, 13., 650., WHITE);
    panel("settings-privacy-panel")
        .child(section(l.tr("Privacy", "Privacidad")))
        .child(setting(
            width,
            l.tr("Listening history", "Historial de escucha"),
            if s.discovery.tracking {
                l.tr("Tracking on this device.", "Se guarda en este dispositivo.")
            } else {
                l.tr("Tracking is off.", "El seguimiento está desactivado.")
            },
            control(
                "settings-listening",
                l.tr("Manage history", "Gestionar historial"),
                false,
                |s| {
                    s.navigate(Page::Catalog);
                    s.discovery.tab(CatalogTab::Listening);
                },
            ),
        ))
        .child(setting(
            width,
            l.tr("Public profile card", "Tarjeta de perfil"),
            l.tr(
                "Only what you choose to share leaves this device.",
                "Solo se comparte lo que elijas.",
            ),
            control(
                "settings-profile",
                l.tr("Open profile", "Abrir perfil"),
                false,
                |s| s.navigate(Page::Profile),
            ),
        ))
        .child(section(l.tr("Storage", "Almacenamiento")))
        .child(setting(
            width,
            l.tr("Library bookmarks", "Referencias de biblioteca"),
            "",
            stat(s.library.entries().len().to_string()),
        ))
        .child(setting(
            width,
            l.tr("Referenced files", "Archivos referenciados"),
            l.tr(
                "Your original files aren’t copied into Sillypee.",
                "Sillypee no copia tus archivos originales.",
            ),
            stat(amount(linked_bytes)),
        ))
        .child(setting(
            width,
            l.tr("Profile downloads", "Descargas del perfil"),
            "",
            stat(amount(s.profile_downloads_bytes)),
        ))
}

fn save_proxy(s: &mut State) {
    let l = s.preferences.language;
    match s.preferences.set_proxy(&s.proxy_draft.text) {
        Ok(()) => {
            s.proxy_draft = TextEdit::new(s.preferences.proxy_url.as_deref().unwrap_or_default());
            s.save_preferences();
        }
        Err(_) => s.preferences_status = l.tr(
            "Enter an HTTPS proxy host and optional port, without credentials or a path.",
            "Introduce un servidor proxy HTTPS y, si hace falta, un puerto, sin credenciales ni ruta.",
        ).into(),
    }
}

fn connection(s: &State, width: f32) -> El {
    let l = s.preferences.language;
    let input = text_input(&s.proxy_draft, TextStyle::new(13., 550.))
        .key("settings-proxy")
        .label(l.tr("HTTPS proxy address", "Dirección del proxy HTTPS"))
        .single_line()
        .placeholder("https://proxy.example:8443", c(COPY))
        .w(if width >= 590. {
            223.
        } else {
            width.clamp(140., 241.)
        })
        .h(34.)
        .px(8.)
        .radius(5.)
        .border(1., c(BORDER))
        .fill(c(FIELD))
        .color(c(WHITE))
        .on_edit(|s: &mut State| &mut s.proxy_draft)
        .on_submit(|s: &mut State, _| save_proxy(s));
    let edit = col().gap(5.).child(input).child(
        row()
            .gap(5.)
            .child(control(
                "settings-save-proxy",
                l.tr("Save", "Guardar"),
                true,
                save_proxy,
            ))
            .child(control(
                "settings-direct",
                l.tr("Use direct", "Usar conexión directa"),
                false,
                |s| {
                    s.proxy_draft = TextEdit::new("");
                    save_proxy(s);
                },
            )),
    );
    panel("settings-connection-panel")
        .child(section(l.tr("Network", "Red")))
        .child(setting(
            width,
            l.tr("OpenSubsonic proxy", "Proxy de OpenSubsonic"),
            l.tr(
                "For HTTPS music servers only. Reconnect the source after changing it.",
                "Solo para servidores HTTPS. Vuelve a conectar la fuente después del cambio.",
            ),
            edit,
        ))
        .child(setting(
            width,
            l.tr("Music sources", "Fuentes de música"),
            "",
            control(
                "settings-sources",
                l.tr("Open sources", "Abrir fuentes"),
                false,
                |s| s.navigate(Page::Sources),
            ),
        ))
        .child(setting(
            width,
            l.tr("Local control API", "API de control local"),
            l.tr(
                "Configured at launch. Only listens on this device.",
                "Se configura al iniciar y solo escucha en este dispositivo.",
            ),
            label(
                if s.control_api.is_some() {
                    l.tr("Active", "Activa")
                } else {
                    l.tr("Off", "No")
                },
                13.,
                620.,
                WHITE,
            ),
        ))
}

fn startup(s: &State, width: f32) -> El {
    let l = s.preferences.language;
    let p = &s.preferences;
    panel("settings-startup-panel")
        .child(section(l.tr("On launch", "Al abrir")))
        .child(setting(
            width,
            l.tr("Start page", "Página de inicio"),
            "",
            segmented(
                "settings-start",
                p.startup_page,
                &[
                    ("home", l.tr("Home", "Inicio"), StartupPage::Home),
                    (
                        "local",
                        l.tr("Local audio", "Audio local"),
                        StartupPage::Local,
                    ),
                    ("catalog", l.tr("Catalog", "Catálogo"), StartupPage::Catalog),
                ],
                |p, v| p.startup_page = v,
            ),
        ))
        .child(setting(
            width,
            l.tr("Window size", "Tamaño de ventana"),
            l.tr(
                "Sets the initial size for your next launch.",
                "Fija el tamaño inicial para el próximo inicio.",
            ),
            segmented(
                "settings-window",
                p.window_mode,
                &[
                    ("compact", l.tr("Compact", "Compacta"), WindowMode::Compact),
                    (
                        "standard",
                        l.tr("Standard", "Estándar"),
                        WindowMode::Standard,
                    ),
                    ("wide", l.tr("Wide", "Ancha"), WindowMode::Wide),
                ],
                |p, v| p.window_mode = v,
            ),
        ))
}
