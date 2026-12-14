use crate::{
    discovery::CatalogTab,
    preferences::{
        Bitrate, EqualizerPreset, Language, LibraryDisplay, Preferences, StartupPage, WindowMode,
        ZOOM_STEPS,
    },
    state::{Page, State},
    view::{
        ACCENT, CARD, LINE, MUTED, PRIMARY, SIDE, artwork, badge, button, c, display, kicker, label,
    },
};
use rune::{El, TextEdit, TextStyle, col, el, row, text_input};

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

pub fn render(s: &State) -> El {
    let l = s.preferences.language;
    let tabs = |items: &[SettingsTab]| {
        let mut tabs = row().w_full().center_y().gap(7.);
        for &tab in items {
            tabs = tabs.child(button(
                format!("settings-tab-{}", tab.key()),
                tab.label(l),
                s.settings_tab == tab,
                move |s| {
                    s.settings_tab = tab;
                    s.preferences_status.clear();
                },
            ));
        }
        tabs
    };
    let mut page = col()
        .key("settings-page")
        .w_full()
        .gap(13.)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(13.)
                .padding(17.)
                .radius(15.)
                .fill(c(0x322832))
                .linear_gradient(2.05, [(0., c(0x462b39)), (0.82, c(0x282432))])
                .border(1., c(0xbd7596).alpha(0.27))
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(5.)
                        .child(kicker(l.tr("MAKE IT YOURS", "HAZLO TUYO"), ACCENT))
                        .child(display(l.tr("Settings", "Ajustes"), 37.))
                        .child(
                            label(
                                l.tr(
                                    "Make Rune look and play the way you like.",
                                    "Ajusta el aspecto y el sonido de Rune a tu gusto.",
                                ),
                                13.,
                                520.,
                                PRIMARY,
                            )
                            .wrap(),
                        ),
                )
                .child(artwork(57., 1)),
        )
        .child(tabs(&[
            SettingsTab::Display,
            SettingsTab::Playback,
            SettingsTab::Privacy,
        ]))
        .child(tabs(&[SettingsTab::Connection, SettingsTab::Startup]));
    if !s.preferences_status.is_empty() {
        page = page.child(
            label(&s.preferences_status, 12., 575., ACCENT)
                .key("preferences-status")
                .wrap(),
        );
    }
    page.child(match s.settings_tab {
        SettingsTab::Display => display_panel(s),
        SettingsTab::Playback => playback_panel(s),
        SettingsTab::Privacy => privacy_panel(s),
        SettingsTab::Connection => connection_panel(s),
        SettingsTab::Startup => startup_panel(s),
    })
}

fn section(title: &str, detail: &str, key: &'static str) -> El {
    col()
        .key(key)
        .w_full()
        .gap(10.)
        .child(display(title, 25.).max_lines(2))
        .child(label(detail, 12., 500., MUTED).wrap())
}

fn group(title: &str, detail: &str) -> El {
    col()
        .w_full()
        .padding(12.)
        .gap(8.)
        .radius(10.)
        .fill(c(SIDE))
        .border(1., c(LINE))
        .child(label(title, 14., 660., PRIMARY).wrap())
        .child(label(detail, 12., 496., MUTED).wrap())
}

fn toggle(l: Language, key: &'static str, current: bool, update: fn(&mut Preferences, bool)) -> El {
    row()
        .gap(8.)
        .child(button(
            format!("{key}-on"),
            l.tr("On", "Sí"),
            current,
            move |s| {
                update(&mut s.preferences, true);
                s.save_preferences();
            },
        ))
        .child(button(
            format!("{key}-off"),
            l.tr("Off", "No"),
            !current,
            move |s| {
                update(&mut s.preferences, false);
                s.save_preferences();
            },
        ))
}

fn choose<T: Copy + PartialEq + 'static>(
    prefix: &'static str,
    current: T,
    options: &[(&'static str, &'static str, T)],
    update: fn(&mut Preferences, T),
) -> El {
    let mut controls = row().w_full().center_y().gap(7.);
    for &(id, title, value) in options {
        controls = controls.child(button(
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

fn display_panel(s: &State) -> El {
    let p = &s.preferences;
    let l = p.language;
    let zoom = ["85%", "100%", "115%", "130%"];
    let mut zoom_controls = row().w_full().gap(6.);
    for (id, pct) in ZOOM_STEPS.iter().copied().enumerate() {
        zoom_controls = zoom_controls.child(button(
            format!("settings-zoom-{pct}"),
            zoom[id],
            p.zoom_percent == pct,
            move |s| {
                s.preferences.zoom_percent = pct;
                s.save_preferences();
            },
        ));
    }
    section(
        l.tr("Language & display", "Idioma y pantalla"),
        l.tr("The interface on this device.", "La interfaz en este dispositivo."),
        "settings-display-panel",
    )
    .child(
        group(
            l.tr("Interface language", "Idioma de la interfaz"),
            l.tr(
                "Changes Rune’s controls. Titles, credits, and server content stay in their original language.",
                "Cambia los controles de Rune. Los títulos, créditos y el contenido del servidor conservan su idioma original.",
            ),
        )
        .child(choose(
            "settings-language",
            p.language,
            &[
                ("en", "English", Language::English),
                ("es", "Español", Language::Spanish),
            ],
            |p, v| p.language = v,
        )),
    )
    .child(
        group(
            l.tr("Library layout", "Vista de biblioteca"),
            l.tr(
                "Choose a cover shelf or a compact playlist list.",
                "Elige una galería de portadas o una lista compacta.",
            ),
        )
        .child(choose(
            "settings-library",
            p.library_display,
            &[
                ("covers", l.tr("Covers", "Portadas"), LibraryDisplay::Covers),
                ("list", l.tr("List", "Lista"), LibraryDisplay::List),
            ],
            |p, v| p.library_display = v,
        )),
    )
    .child(
        group(
            l.tr("Artwork motion", "Animación de portadas"),
            l.tr(
                "Animate Rune’s cover entrances. System Reduce Motion still applies. Spotify Canvas and video covers are not supported.",
                "Anima la entrada de las portadas de Rune. Se respeta la opción del sistema de reducir movimiento. Spotify Canvas y las portadas de vídeo no son compatibles.",
            ),
        )
        .child(toggle(l, "settings-art", p.animated_art, |p, v| {
            p.animated_art = v
        })),
    )
    .child(
        group(
            l.tr("Interface zoom", "Zoom de la interfaz"),
            l.tr(
                "Scale text, controls, and spacing in this window.",
                "Ajusta el tamaño del texto, los controles y el espacio en esta ventana.",
            ),
        )
        .child(zoom_controls),
    )
}

fn playback_panel(s: &State) -> El {
    let p = &s.preferences;
    let l = p.language;
    section(
        l.tr("Playback & quality", "Reproducción y calidad"),
        l.tr(
            "Separate controls for your own audio and native Spotify playback.",
            "Controles independientes para tus archivos y la reproducción nativa de Spotify.",
        ),
        "settings-playback-panel",
    )
    .child(
        group(
            l.tr("Autoplay local library", "Reproducción automática local"),
            l.tr(
                "Continue to the next saved local track when one finishes. Repeat can still override this.",
                "Continúa con la siguiente pista local guardada al terminar. El modo de repetición tiene prioridad.",
            ),
        )
        .child(toggle(l, "settings-autoplay", p.autoplay, |p, v| p.autoplay = v)),
    )
    .child(
        group(
            l.tr("Start local library shuffled", "Iniciar biblioteca en aleatorio"),
            l.tr(
                "Shuffle the local library by default when a new profile session starts. Orbit can still change shuffle while playing.",
                "Activa el orden aleatorio al iniciar una nueva sesión del perfil. Puedes cambiarlo en Orbit durante la reproducción.",
            ),
        )
        .child(toggle(
            l,
            "settings-shuffle",
            p.shuffle_on_library,
            |p, v| p.shuffle_on_library = v,
        )),
    )
    .child(
        group(
            l.tr("Spotify bitrate", "Tasa de bits de Spotify"),
            l.tr(
                "Applies the next time the native Spotify Premium player starts. Auto uses 160 kbps; it is not adaptive. Spotify Free in your browser and your own files are unchanged.",
                "Se aplica la próxima vez que inicies el reproductor nativo de Spotify Premium. Auto usa 160 kbps y no es adaptativo. No cambia Spotify Free en el navegador ni tus propios archivos.",
            ),
        )
        .child(choose(
            "settings-bitrate",
            p.bitrate,
            &[
                ("auto", l.tr("Auto", "Auto"), Bitrate::Auto),
                ("normal", "96 kbps", Bitrate::Normal),
            ],
            |p, v| p.bitrate = v,
        ))
        .child(choose(
            "settings-bitrate",
            p.bitrate,
            &[
                ("high", "160 kbps", Bitrate::High),
                ("very-high", "320 kbps", Bitrate::VeryHigh),
            ],
            |p, v| p.bitrate = v,
        )),
    )
    .child(
        group(
            l.tr("Local equalizer", "Ecualizador local"),
            l.tr(
                "Shape local and buffered server audio. Native Spotify and browser playback are unaffected.",
                "Ajusta el sonido de archivos locales y pistas del servidor ya cargadas. No afecta a Spotify ni al navegador.",
            ),
        )
        .child(choose(
            "settings-equalizer",
            p.equalizer,
            &[
                ("flat", l.tr("Flat", "Plano"), EqualizerPreset::Flat),
                ("warm", l.tr("Warm", "Cálido"), EqualizerPreset::Warm),
            ],
            |p, v| p.equalizer = v,
        ))
        .child(choose(
            "settings-equalizer",
            p.equalizer,
            &[
                ("bright", l.tr("Bright", "Brillante"), EqualizerPreset::Bright),
                ("vocal", l.tr("Vocal", "Voz"), EqualizerPreset::Vocal),
            ],
            |p, v| p.equalizer = v,
        )),
    )
    .child(
        group(
            l.tr("Prefer original lossless playback", "Preferir audio original sin pérdidas"),
            l.tr(
                "Bypass Rune’s EQ for lossless originals such as FLAC. Server processing or the system mixer can still alter the signal. This is not Spotify Lossless or a bit-perfect guarantee.",
                "Omite el ecualizador de Rune para originales sin pérdidas como FLAC. El servidor o el mezclador del sistema aún pueden alterar la señal. No equivale a Spotify Lossless ni garantiza una salida bit a bit.",
            ),
        )
        .child(toggle(
            l,
            "settings-lossless",
            p.lossless_bypass,
            |p, v| p.lossless_bypass = v,
        )),
    )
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

fn metric(title: &str, value: String) -> El {
    col()
        .grow(1.)
        .min_w(0.)
        .padding(10.)
        .gap(4.)
        .radius(9.)
        .fill(c(CARD))
        .child(label(title, 11., 560., MUTED).wrap())
        .child(label(value, 18., 680., PRIMARY).truncate_fade())
}

fn privacy_panel(s: &State) -> El {
    let l = s.preferences.language;
    let referenced = s
        .library
        .entries()
        .iter()
        .fold(0_u64, |sum, entry| sum.saturating_add(entry.bytes));
    section(
        l.tr("Privacy & storage", "Privacidad y almacenamiento"),
        l.tr("See what this profile stores on the device.", "Consulta lo que este perfil guarda en el dispositivo."),
        "settings-privacy-panel",
    )
    .child(
        group(
            l.tr("Listening history", "Historial de escucha"),
            l.tr(
                "Qualified play counts stay on this device and are never included in shared playlists.",
                "Los recuentos de reproducción permanecen en este dispositivo y no se incluyen en listas compartidas.",
            ),
        )
        .child(
            row()
                .center_y()
                .gap(8.)
                .child(badge(
                    if s.discovery.tracking { l.tr("ON", "ACTIVO") } else { l.tr("OFF", "INACTIVO") },
                    ACCENT,
                ))
                .child(label(
                    format!("{} {}", s.discovery.listens.most_played().len(), l.tr("recordings counted", "grabaciones contadas")),
                    12.,
                    520.,
                    PRIMARY,
                ).wrap()),
        )
        .child(row().child(button(
            "settings-listening",
            l.tr("Manage listening history", "Gestionar historial"),
            false,
            |s| {
                s.navigate(Page::Catalog);
                s.discovery.tab = CatalogTab::Listening;
            },
        ))),
    )
    .child(
        group(
            l.tr("On this device", "En este dispositivo"),
            l.tr(
                "The library remembers paths without copying your original files. Downloads is the total saved by this profile.",
                "La biblioteca recuerda rutas sin copiar tus archivos originales. Descargas indica el total guardado por este perfil.",
            ),
        )
        .child(
            row().w_full().gap(7.)
                .child(metric(
                    l.tr("Library bookmarks", "Referencias de biblioteca"),
                    s.library.entries().len().to_string(),
                ))
                .child(metric(
                    l.tr("Size of referenced files", "Tamaño de archivos referenciados"),
                    amount(referenced),
                )),
        )
        .child(
            row().w_full().gap(7.)
                .child(metric(l.tr("Profile downloads", "Descargas del perfil"), amount(s.profile_downloads_bytes)))
                .child(el().grow(1.).min_w(0.)),
        )
        .child(row().child(button("settings-profile", l.tr("Open profile", "Abrir perfil"), false, |s| s.navigate(Page::Profile)))),
    )
}

fn save_proxy(s: &mut State) {
    let l = s.preferences.language;
    match s.preferences.set_proxy(&s.proxy_draft.text) {
        Ok(()) => {
            s.proxy_draft = TextEdit::new(s.preferences.proxy_url.as_deref().unwrap_or_default());
            s.save_preferences();
        }
        Err(_) => {
            s.preferences_status = l.tr(
                "Enter an HTTPS proxy host and optional port. Leave out credentials, path, query, and fragment.",
                "Introduce un servidor proxy HTTPS y, si hace falta, un puerto. No incluyas credenciales, ruta, consulta ni fragmento.",
            ).into();
        }
    }
}

fn connection_panel(s: &State) -> El {
    let l = s.preferences.language;
    let show = if s.preferences.proxy_url.is_some() {
        l.tr("SAVED HTTPS PROXY", "PROXY HTTPS GUARDADO")
    } else {
        l.tr("DIRECT CONNECTION", "CONEXIÓN DIRECTA")
    };
    section(
        l.tr("Connection", "Conexión"),
        l.tr("Choose how Rune reaches your own music server.", "Elige cómo se conecta Rune a tu servidor de música."),
        "settings-connection-panel",
    )
    .child(
        group(
            l.tr("OpenSubsonic HTTPS proxy", "Proxy HTTPS de OpenSubsonic"),
            l.tr(
                "Only affects your OpenSubsonic source. Reconnect that source after a change. Leave the field empty for a direct connection. Use only a proxy you trust.",
                "Solo afecta a tu fuente OpenSubsonic. Vuelve a conectar la fuente después de un cambio. Deja el campo vacío para una conexión directa. Usa solo un proxy de confianza.",
            ),
        )
        .child(row().child(badge(show, ACCENT)))
        .child(
            text_input(&s.proxy_draft, TextStyle::new(13., 550.))
                .key("settings-proxy")
                .label(l.tr("HTTPS proxy address", "Dirección del proxy HTTPS"))
                .single_line()
                .placeholder("https://proxy.example:8443", c(MUTED))
                .w_full()
                .h(36.)
                .px(8.)
                .radius(8.)
                .border(1., c(LINE))
                .fill(c(CARD))
                .color(c(PRIMARY))
                .on_edit(|s: &mut State| &mut s.proxy_draft)
                .on_submit(|s: &mut State, _| save_proxy(s)),
        )
        .child(
            row()
                .gap(7.)
                .child(button("settings-save-proxy", l.tr("Save proxy", "Guardar proxy"), true, save_proxy))
                .child(button("settings-direct", l.tr("Use direct", "Usar conexión directa"), false, |s| {
                    s.proxy_draft = TextEdit::new("");
                    save_proxy(s);
                })),
        ),
    )
    .child(
        group(
            l.tr("Sources & control API", "Fuentes y API de control"),
            l.tr(
                "Manage OpenSubsonic in Music sources. The optional playback API only listens on loopback and is configured at launch.",
                "Gestiona OpenSubsonic en Fuentes de música. La API de reproducción opcional solo escucha en la interfaz local y se configura al iniciar.",
            ),
        )
        .child(
            row().gap(7.).center_y()
                .child(button("settings-sources", l.tr("Music sources", "Fuentes de música"), false, |s| s.navigate(Page::Sources)))
                .child(label(if s.control_api.is_some() { l.tr("API active", "API activa") } else { l.tr("API off", "API desactivada") }, 12., 560., MUTED).wrap()),
        ),
    )
}

fn startup_panel(s: &State) -> El {
    let l = s.preferences.language;
    let p = &s.preferences;
    section(
        l.tr("Startup & window", "Inicio y ventana"),
        l.tr("Remember where and how this profile opens.", "Recuerda dónde y cómo se abre este perfil."),
        "settings-startup-panel",
    )
    .child(
        group(
            l.tr("Start on", "Abrir en"),
            l.tr(
                "Choose the first page on the next launch. Home can require Spotify sign-in.",
                "Elige la primera página en el próximo inicio. Inicio puede requerir iniciar sesión en Spotify.",
            ),
        )
        .child(choose(
            "settings-start",
            p.startup_page,
            &[
                ("home", l.tr("Home", "Inicio"), StartupPage::Home),
                ("local", l.tr("Local audio", "Audio local"), StartupPage::Local),
                ("catalog", l.tr("Catalog", "Catálogo"), StartupPage::Catalog),
            ],
            |p, v| p.startup_page = v,
        )),
    )
    .child(
        group(
            l.tr("Initial window size", "Tamaño inicial de ventana"),
            l.tr(
                "Applies the next time Rune starts. You can still resize the window normally.",
                "Se aplica la próxima vez que inicies Rune. Puedes seguir cambiando el tamaño de la ventana.",
            ),
        )
        .child(choose(
            "settings-window",
            p.window_mode,
            &[
                ("compact", l.tr("Compact", "Compacta"), WindowMode::Compact),
                ("standard", l.tr("Standard", "Estándar"), WindowMode::Standard),
                ("wide", l.tr("Wide", "Ancha"), WindowMode::Wide),
            ],
            |p, v| p.window_mode = v,
        )),
    )
}
