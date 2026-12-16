//! Shared on-device Signal Deck. All commands still use the acknowledged transport;
//! the deck's seek preview never commits until the initiating occurrence is released.
use crate::{
    bookmark_view, motion, navigation, playback_rate_view, queue_view, sleep_timer_view,
    state::State,
    transport::{Action, TransportInfo},
    view::{
        ACCENT, BG, LINE, MUTED, PRIMARY, artwork, c, feedback, ink, label, local_sleeve,
        orbit_icon,
    },
};
use rune::{El, Phase, Transition, Tx, col, el, row};

const PANEL: u32 = 0x142731;
const PANEL_HI: u32 = 0x1b3541;
const CONTROL: u32 = 0x20404a;
pub(crate) const ON_MINT: u32 = 0x13362e;
pub(crate) const UTILITY_SURFACE: u32 = 0x1a3541;
pub(crate) const UTILITY_HOVER: u32 = 0x2c4f58;
pub(crate) const UTILITY_ACTIVE: u32 = 0x2b4b4e;
const CUE: &str = "orbit-seek";
const MORE: &str = "signal-deck-tools";

#[derive(Clone, Debug, Eq, PartialEq)]
struct Scope {
    profile: String,
    generation: (u64, u64),
    plane: Option<(String, String)>,
}

impl Scope {
    fn current(s: &State) -> Self {
        Self {
            profile: s.profiles.active().id.clone(),
            generation: s.local_audio.track_key(),
            plane: s.server_track_label.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct CueLane {
    x: f32,
    y: f32,
    width: f32,
    full: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Scrub {
    scope: Scope,
    lane: CueLane,
    ms: u32,
}

impl Scrub {
    fn still_on(&self, scope: &Scope, lane: CueLane) -> bool {
        self.scope == *scope && self.lane == lane
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

fn width_for(view: f32, inset: f32, phone: bool, expanded: bool) -> f32 {
    let rail = if phone {
        0.
    } else {
        navigation::SIGNAL_RAIL_WIDTH + 8.
    };
    let available = (view - rail - 2. * inset).max(1.);
    if expanded && !phone {
        available.min(840.)
    } else {
        available
    }
}

fn secondary(s: &State) -> f32 {
    let more = s.row_menu.as_deref() == Some(MORE);
    let speed_or_timer = playback_rate_view::available(s) || s.sleep_timer_available();
    (if more { 42. } else { 0. })
        + if speed_or_timer { 48. } else { 0. }
        + if s.server_track_label.is_some() {
            31.
        } else {
            0.
        }
}

fn base_height(width: f32, viewport_h: f32, phone: bool) -> f32 {
    if !phone && width >= 548. {
        246.
    } else if phone && viewport_h >= 650. {
        372.
    } else {
        199.
    }
}

pub(crate) fn player_reserve(s: &State, phone: bool) -> f32 {
    (if phone { 62. } else { 71. })
        + if s.bookmark_available() {
            bookmark_view::QUICK_HEIGHT
        } else {
            0.
        }
}

pub(crate) fn placement(
    s: &State,
    width: f32,
    height: f32,
    inset: f32,
    phone: bool,
    phone_tabs: bool,
    expanded: bool,
) -> Rect {
    let w = width_for(width, inset, phone, expanded);
    let base = if expanded && phone {
        inset.min(10.)
    } else if phone_tabs {
        inset + navigation::PHONE_TABS_HEIGHT + 7.
    } else {
        17.
    };
    let bookmark = if s.bookmark_available() {
        bookmark_view::QUICK_HEIGHT
    } else {
        0.
    };
    let preferred = if expanded {
        base_height(w, height, phone) + secondary(s) + bookmark + 11.
    } else {
        player_reserve(s, phone)
    };
    let h = preferred.min((height - base - 7.).max(1.));
    Rect {
        x: (width - inset - w).max(0.),
        y: (height - base - h).max(0.),
        w,
        h,
    }
}

pub(crate) fn dim(width: f32, height: f32, key: &'static str) -> El {
    el().key(key)
        .size(width, height)
        .absolute(0., 0.)
        .fill(c(BG).alpha(0.55))
        .raise()
}

pub(crate) fn panel_surface(panel: El, radius: f32, solid: bool) -> El {
    let alpha = if solid { 1. } else { 0.98 };
    panel
        .radius(radius)
        .fill(c(PANEL).alpha(alpha))
        .linear_gradient(
            1.15,
            [
                (0., c(PANEL_HI).alpha(alpha)),
                (0.57, c(PANEL).alpha(alpha)),
                (1., c(0x10232d).alpha(alpha)),
            ],
        )
        .border_gradient(1., c(0x6b9a9c), c(LINE))
        .shadow(6., 14., c(0x061018).alpha(0.52))
}

fn time(ms: u32) -> String {
    let sec = ms / 1_000;
    if sec >= 3_600 {
        format!("{}:{:02}:{:02}", sec / 3600, sec / 60 % 60, sec % 60)
    } else {
        format!("{}:{:02}", sec / 60, sec % 60)
    }
}

fn source(s: &State) -> &'static str {
    let l = s.preferences.language;
    if s.server_track_label.is_some() {
        l.tr("Home server", "Servidor local")
    } else {
        l.tr("On this device", "En este dispositivo")
    }
}

fn art(s: &State, size: f32, palette: usize) -> El {
    if s.server_track_label.is_none()
        && let Some(path) = s.local_audio.snapshot().path.as_deref()
    {
        return local_sleeve(s, path, size, palette);
    }
    artwork(size, palette)
}

pub(crate) fn toggle_deck(s: &mut State, tx: &mut Tx) {
    s.signal_scrub = None;
    s.island_open = !s.island_open;
    if s.row_menu.as_deref() == Some(MORE) {
        s.row_menu = None;
    }
    tx.focus("island-expand", false);
}

pub(crate) fn close_deck(s: &mut State, tx: &mut Tx) {
    if s.island_open {
        toggle_deck(s, tx);
    }
}

pub(crate) fn tools_open(s: &State) -> bool {
    s.row_menu.as_deref() == Some(MORE)
}

pub(crate) fn dismiss_tools(s: &mut State, tx: &mut Tx) -> bool {
    if s.row_menu.as_deref() != Some(MORE) {
        return false;
    }
    s.row_menu = None;
    tx.focus("signal-tools", true);
    true
}

fn control(
    key: &'static str,
    title: &str,
    glyph: &str,
    enabled: bool,
    emphasis: bool,
    size: f32,
    fire: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let ink = if emphasis {
        ON_MINT
    } else if enabled {
        PRIMARY
    } else {
        MUTED
    };
    let mark = match glyph {
        "play" | "pause" => motion::swap_glyph(
            orbit_icon("play", ink),
            orbit_icon("pause", ink),
            glyph == "pause",
        ),
        "up" | "down" => motion::swap_glyph(
            orbit_icon("up", ink),
            orbit_icon("down", ink),
            glyph == "down",
        ),
        _ => orbit_icon(glyph, ink),
    };
    feedback(
        el().key(key)
            .role("button")
            .label(title)
            .help(title)
            .help_above()
            .focusable(enabled)
            .press_on_return()
            .disabled(!enabled)
            .shrink_by(0.)
            .size(size, size)
            .center()
            .radius(if emphasis { size * 0.5 } else { 9. })
            .fill(if emphasis {
                c(ACCENT)
            } else {
                c(CONTROL).alpha(0.54)
            })
            .hover(c(if emphasis { 0xd6f9ed } else { 0x315964 }))
            .border(1., c(LINE).alpha(if emphasis { 0. } else { 0.73 }))
            .child(mark)
            .on_press(move |s: &mut State, tx: &mut Tx| {
                if enabled {
                    fire(s, tx);
                }
            }),
    )
}

fn action(
    key: &'static str,
    title: &str,
    icon: &str,
    enabled: bool,
    main: bool,
    size: f32,
    value: Action,
) -> El {
    control(key, title, icon, enabled, main, size, move |s, _| {
        s.apply_transport(value);
    })
}

fn queue_control(s: &State, size: f32) -> El {
    control(
        queue_view::PLAYER_TRIGGER,
        s.preferences
            .language
            .tr("Open local queue", "Abrir cola local"),
        "queue",
        s.local_audio.queue_owned(),
        false,
        size,
        |s, tx| {
            s.signal_scrub = None;
            s.playback_rate_open = None;
            s.sleep_timer_open = false;
            s.bookmarks_ui.open = false;
            s.shortcuts_open = false;
            s.row_menu = None;
            if !s.queue_panel_open {
                // The same expanded deck is behind the queue after dismissal,
                // so its trigger still exists even if the window shrinks.
                s.island_open = true;
            }
            queue_view::toggle(s, tx, queue_view::PLAYER_TRIGGER);
        },
    )
    .expanded(s.queue_panel_open)
}

fn title_control(s: &State, info: &TransportInfo, size: f32, expanded: bool, with_art: bool) -> El {
    use crate::sleep_timer_runtime::TimerView;
    let l = s.preferences.language;
    let sub = if expanded {
        if let Some((_, artist)) = &s.server_track_label {
            artist.trim().to_owned()
        } else if let Some(format) = info.subtitle.strip_suffix(" · On this device") {
            format.to_owned()
        } else if matches!(
            info.subtitle.as_str(),
            "On this device" | "Opening file…" | "Playback unavailable"
        ) {
            String::new()
        } else {
            info.subtitle.trim().to_owned()
        }
    } else {
        match s.sleep_timer_view() {
            TimerView::Countdown(secs) => format!(
                "{} {}",
                l.tr("Sleep", "Dormir"),
                time(secs.saturating_mul(1_000))
            ),
            TimerView::EndOfTrack => l.tr("Sleep at track end", "Dormir al terminar").to_owned(),
            TimerView::Finished => l
                .tr("Timer ended · Paused", "Temporizador terminado · En pausa")
                .to_owned(),
            TimerView::Off => info.subtitle.clone(),
        }
    };
    let mut line = row()
        .key("island-title")
        .role("button")
        .label(if expanded {
            l.tr("Fold Signal Deck", "Plegar reproductor")
        } else {
            l.tr("Open Signal Deck", "Abrir reproductor")
        })
        .focusable(true)
        .press_on_return()
        .center_y()
        .gap(8.)
        .min_w(0.)
        .w_full()
        .h(size)
        .radius(8.)
        .on_press(toggle_deck);
    if with_art {
        line = line.child(art(s, size.min(44.), ink(&info.title)).shrink_by(0.));
    }
    let mut text =
        col().grow(1.).min_w(0.).gap(3.).child(
            label(&info.title, if expanded { 17. } else { 13. }, 725., PRIMARY).truncate_fade(),
        );
    if !sub.is_empty() {
        text =
            text.child(label(sub, if expanded { 12. } else { 11. }, 510., MUTED).truncate_fade());
    }
    feedback(line.child(text))
}

fn time_label(ms: u32, at: f32, top: f32) -> El {
    label(time(ms), 10., 580., MUTED)
        .font_features([(*b"tnum", 1)])
        .absolute(at, top)
        .inert()
}

fn timeline(
    s: &State,
    info: &TransportInfo,
    panel: Rect,
    x: f32,
    y: f32,
    w: f32,
    interactive: bool,
    full: bool,
) -> El {
    let scope = Scope::current(s);
    let lane = CueLane {
        x: panel.x + x,
        y: panel.y + y,
        width: w,
        full,
    };
    let dragging = s
        .signal_scrub
        .as_ref()
        .filter(|drag| drag.still_on(&scope, lane));
    let max = info.duration_ms;
    let shown = dragging.map_or(info.position_ms, |drag| drag.ms).min(max);
    let fraction = shown as f32 / max.max(1) as f32;
    let pad = if full { 5. } else { 2. };
    let usable = (w - 2. * pad).max(1.);
    let position = pad + usable * fraction;
    let rail_y = if full { 13. } else { 6. };
    let height = if full { 34. } else { 20. };
    let ticks = if full { 16 } else { 8 };
    let mut element = el()
        .key(CUE)
        .size(w, height)
        .absolute(x, y)
        .frame_motion(motion::SOFT)
        .child(
            el().size(usable, 1.)
                .absolute(pad, rail_y)
                .fill(c(0x526e7c))
                .inert(),
        );
    for tick in 0..=ticks {
        let h = if tick % 4 == 0 { 6. } else { 3. };
        element = element.child(
            el().size(1., h)
                .absolute(
                    pad + usable * tick as f32 / ticks as f32,
                    rail_y - (h - 1.) * 0.5,
                )
                .fill(c(0x587985))
                .inert(),
        );
    }
    if shown > 0 {
        element = element.child(
            el().size(usable * fraction, 2.)
                .absolute(pad, rail_y)
                .fill(c(ACCENT))
                .inert(),
        );
    }
    if max > 0 {
        element = element.child(
            el().size(7., 7.)
                .radius(4.)
                .absolute(position - 3.5, rail_y - 3.)
                .fill(c(ACCENT))
                .scale(if dragging.is_some() { 1.25 } else { 1. })
                .scale_motion(motion::POP)
                .inert(),
        );
    }
    if interactive && !full {
        // The desktop mini player gets a single seek ruler, not a second progress strip.
        element = element
            .child(time_label(shown, pad, rail_y + 4.))
            .child(time_label(max, (w - pad - 35.).max(pad), rail_y + 4.));
    } else if full {
        element = element
            .child(time_label(shown, pad, rail_y + 8.))
            .child(time_label(max, (w - pad - 35.).max(pad), rail_y + 8.));
        if s.bookmark_available() && info.can_seek {
            element = element.child(
                bookmark_view::notches(s, max)
                    .absolute(2., 11.)
                    .w((w - 4.).max(1.)),
            );
        }
    }
    if !interactive || !info.can_seek || max == 0 {
        return if !interactive {
            element.inert()
        } else {
            element
        };
    }
    if let Some(active) = dragging {
        let bubble_x = (position - 24.).clamp(0., (w - 48.).max(0.));
        element = element.child(
            el().key("signal-cue-time")
                .size(48., 23.)
                .absolute(bubble_x, -18.)
                .center()
                .radius(6.)
                .fill(c(ACCENT))
                .inert()
                .child(label(time(active.ms), 11., 710., ON_MINT).font_features([(*b"tnum", 1)])),
        );
    }
    let step_scope = scope.clone();
    element
        .role("slider")
        .label(
            s.preferences
                .language
                .tr("Playback position", "Posición de reproducción"),
        )
        .focusable(true)
        .focus_ring(2., 1., c(ACCENT))
        .range_value(f64::from(shown), 0., f64::from(max))
        .range_step(5_000.)
        .on_step(move |s: &mut State, delta, _| {
            if step_scope != Scope::current(s) {
                return;
            }
            let now = s.transport_info();
            if now.can_seek && now.duration_ms == max {
                let at = (i64::from(now.position_ms) + i64::from(delta) * 5_000)
                    .clamp(0, i64::from(max)) as u32;
                s.apply_transport(Action::Seek(at));
            }
        })
        .on_drag(move |s: &mut State, drag, _| {
            let scope_now = Scope::current(s);
            let info = s.transport_info();
            let valid = info.source == "local" && info.can_seek && info.duration_ms == max;
            let at =
                (((drag.x - pad) / (drag.w - 2. * pad).max(1.)).clamp(0., 1.) * max as f32) as u32;
            match drag.phase {
                Phase::Down if valid && scope == scope_now => {
                    s.signal_scrub = Some(Scrub {
                        scope: scope_now,
                        lane,
                        ms: at,
                    })
                }
                Phase::Up => {
                    let active = s
                        .signal_scrub
                        .take()
                        .is_some_and(|seek| seek.still_on(&scope_now, lane));
                    // Rune captures the pressed width but updates pointer coordinates
                    // in the live layout. After a resize, those no longer describe the
                    // same timeline. Let go without committing a stale-width seek.
                    if active && valid && !drag.cancelled() {
                        s.apply_transport(Action::Seek(at));
                    }
                }
                _ if valid => match s.signal_scrub.as_mut() {
                    Some(seek) if seek.still_on(&scope_now, lane) => seek.ms = at,
                    _ => s.signal_scrub = None,
                },
                _ => s.signal_scrub = None,
            }
        })
}

fn more_actions(s: &State, info: &TransportInfo, size: f32) -> El {
    let l = s.preferences.language;
    let repeat = match info.repeat {
        "all" => l.tr("Repeat all", "Repetir todo"),
        "one" => l.tr("Repeat one", "Repetir pista"),
        _ => l.tr("Repeat off", "Sin repetición"),
    };
    row()
        .w_full()
        .gap(6.)
        .center_y()
        .child(action(
            "island-shuffle",
            if info.shuffle {
                l.tr("Shuffle on", "Aleatorio activado")
            } else {
                l.tr("Shuffle", "Aleatorio")
            },
            "shuffle",
            info.can_toggle_modes && info.can_skip,
            info.shuffle,
            size,
            Action::Shuffle,
        ))
        .child(action(
            "island-repeat",
            repeat,
            "repeat",
            info.can_toggle_modes,
            info.repeat != "off",
            size,
            Action::Repeat,
        ))
        .child(action(
            "island-stop",
            l.tr("Stop local playback", "Detener reproducción local"),
            "stop",
            info.can_play,
            false,
            size,
            Action::Stop,
        ))
        .child(control(
            "island-help",
            l.tr("Keyboard shortcuts", "Atajos de teclado"),
            "keys",
            true,
            false,
            size,
            |s, tx| {
                s.shortcuts_open = true;
                tx.focus("close-shortcuts", true);
            },
        ))
}

pub(crate) fn render(
    s: &State,
    info: &TransportInfo,
    rect: Rect,
    viewport_h: f32,
    phone: bool,
    solid: bool,
) -> El {
    let l = s.preferences.language;
    let expanded = s.island_open;
    let w = rect.w;
    let pad = if w < 330. { 10. } else { 14. };
    let inner = (w - 2. * pad).max(1.);
    let play = if info.playing {
        l.tr("Pause", "Pausa")
    } else {
        l.tr("Play", "Reproducir")
    };
    let glyph = if info.playing { "pause" } else { "play" };
    let hint = |node: El| if phone { node.help("") } else { node };
    let expand = hint(
        control(
            "island-expand",
            if expanded {
                l.tr("Fold Signal Deck", "Plegar reproductor")
            } else {
                l.tr("Open Signal Deck", "Abrir reproductor")
            },
            if expanded { "down" } else { "up" },
            true,
            false,
            if expanded { 42. } else { 40. },
            toggle_deck,
        )
        .expanded(expanded),
    );
    let mut panel = el()
        .key("orbit-player")
        .size(w, rect.h)
        .frame_motion(motion::SOFT)
        .transition(Transition::offset(0., 7.).combined(Transition::opacity()))
        .transition_motion(motion::fade(0.20), motion::fade(0.12));
    if !expanded {
        if phone || w < 557. {
            let show_q = !phone && s.local_audio.queue_owned() && w >= 313.;
            let gap = 5.;
            let buttons = 90. + if show_q { 38. + gap } else { 0. };
            let title_w = (inner - buttons - gap).max(1.);
            let mut tools = row().gap(gap).center_y();
            if show_q {
                tools = tools.child(queue_control(s, 38.));
            }
            tools = tools.child(expand).child(hint(action(
                "island-toggle",
                play,
                glyph,
                info.can_play,
                true,
                44.,
                Action::Toggle,
            )));
            panel = panel
                .child(
                    title_control(s, info, 36., false, w > 228.)
                        .w(title_w)
                        .absolute(pad, 14.),
                )
                .child(tools.absolute(pad + title_w + gap, 10.))
                .child(timeline(s, info, rect, pad, 1., inner, false, false));
        } else {
            let centered = w * 0.50;
            let cue_w = (w * 0.37).clamp(168., 338.);
            let lane = centered - cue_w * 0.5;
            let title_w = (lane - pad - 12.).max(1.);
            let transport = row()
                .gap(7.)
                .center_y()
                .child(action(
                    "island-prev",
                    l.tr("Previous track", "Pista anterior"),
                    "previous",
                    info.can_skip,
                    false,
                    34.,
                    Action::Previous,
                ))
                .child(action(
                    "island-toggle",
                    play,
                    glyph,
                    info.can_play,
                    true,
                    36.,
                    Action::Toggle,
                ))
                .child(action(
                    "island-next",
                    l.tr("Next track", "Pista siguiente"),
                    "next",
                    info.can_skip,
                    false,
                    34.,
                    Action::Next,
                ));
            panel = panel
                .child(
                    title_control(s, info, 42., false, true)
                        .w(title_w)
                        .absolute(pad, 13.),
                )
                .child(transport.absolute(centered - 59., 7.))
                .child(timeline(s, info, rect, lane, 46., cue_w, true, false))
                .child(expand.absolute(w - pad - 39., 16.));
            if s.local_audio.queue_owned() {
                panel = panel.child(queue_control(s, 40.).absolute(w - pad - 86., 16.));
            }
        }
        if s.bookmark_available() {
            panel = panel.child(bookmark_view::quick_actions(s, w < 355.).w(inner).absolute(
                pad,
                player_reserve(s, phone) - bookmark_view::QUICK_HEIGHT + 1.,
            ));
        }
        return panel_surface(panel, 13., solid)
            .absolute(rect.x, rect.y)
            .raise();
    }

    let wide = !phone && w >= 548.;
    let tall = phone && viewport_h >= 650.;
    let mut layout = col()
        .key("orbit-details")
        .w_full()
        .h_full()
        .gap(6.)
        .px(pad)
        .py(2.);
    let main_h = base_height(w, viewport_h, phone);
    let title = l.tr("Now playing", "Reproduciendo");
    let local = s.local_audio.snapshot();
    let status = if local.loading {
        l.tr("Opening…", "Abriendo…")
    } else if local.error.is_some() {
        l.tr("Playback unavailable", "Reproducción no disponible")
    } else if local.crossfading {
        l.tr("Crossfading", "Fundido activo")
    } else if !info.playing {
        l.tr("Paused", "En pausa")
    } else {
        title
    };
    let subtitle = source(s);
    let header = row()
        .w(inner)
        .h(42.)
        .center_y()
        .gap(4.)
        .child(
            label(status, 13., 700., ACCENT)
                .grow(1.)
                .min_w(0.)
                .truncate_fade(),
        )
        .child(expand);
    panel = panel.child(header.absolute(pad, 6.));

    let album = if wide {
        192.
    } else if tall {
        132.
    } else {
        45.
    };
    let art_x = if tall { (w - album) * 0.5 } else { pad };
    let art_y = 51.;
    let tx = if tall { pad } else { pad + album + 13. };
    let title_y = if tall { art_y + album + 11. } else { 52. };
    let title_w = (w - tx - pad).max(1.);
    let source_y = title_y + 42.;
    panel = panel.child(
        el().key("signal-sleeve-frame")
            .size(album + 5., album + 5.)
            .center()
            .radius(8.)
            .fill(c(0x0c2029))
            .border(1., c(LINE))
            .absolute(art_x - 2., art_y - 2.)
            .inert()
            .child(art(s, album, ink(&info.title))),
    );
    panel = panel
        .child(
            title_control(s, info, 37., true, false)
                .w(title_w)
                .absolute(tx, title_y),
        )
        .child(
            label(subtitle, 11., 610., MUTED)
                .absolute(tx, source_y)
                .w(title_w)
                .truncate_fade(),
        );
    // This keyed cue remains a sibling of the header and controls in each layout.
    // Rune can therefore retarget its actual rect instead of animating a second seekbar.
    let cue_y = source_y + 33.;
    let cue_x = if wide { tx } else { pad };
    let cue_w = (w - cue_x - pad).max(1.);
    panel = panel.child(timeline(s, info, rect, cue_x, cue_y, cue_w, true, true));
    let items = if s.local_audio.queue_owned() { 5. } else { 4. };
    let gaps = (items - 1.) * 5.;
    let size = ((cue_w - gaps - 1.) / items).clamp(29., 43.);
    let mut transport = row().gap(5.).center_y();
    transport = transport
        .child(hint(action(
            "island-prev",
            l.tr("Previous track", "Pista anterior"),
            "previous",
            info.can_skip,
            false,
            size,
            Action::Previous,
        )))
        .child(hint(action(
            "island-toggle",
            play,
            glyph,
            info.can_play,
            true,
            size + 1.,
            Action::Toggle,
        )))
        .child(hint(action(
            "island-next",
            l.tr("Next track", "Pista siguiente"),
            "next",
            info.can_skip,
            false,
            size,
            Action::Next,
        )));
    if s.local_audio.queue_owned() {
        transport = transport.child(hint(queue_control(s, size)));
    }
    transport = transport.child(hint(
        control(
            "signal-tools",
            l.tr("Playback options", "Opciones de reproducción"),
            "more",
            true,
            false,
            size,
            |s, tx| {
                let was_open = s.row_menu.as_deref() == Some(MORE);
                s.row_menu = if was_open { None } else { Some(MORE.into()) };
                if !was_open {
                    tx.scroll_into_view("island-help");
                    tx.focus("island-help", false);
                }
            },
        )
        .expanded(s.row_menu.as_deref() == Some(MORE)),
    ));
    let transport_y = cue_y + 36.;
    let used = size * items + gaps + 1.;
    let transport_x = cue_x + ((cue_w - used) * 0.5).max(0.);
    panel = panel.child(transport.absolute(transport_x, transport_y));

    let aux_top = main_h.max(transport_y + size + 5.);
    if playback_rate_view::available(s) || s.sleep_timer_available() {
        let mut extras = row().w(inner).h(44.).gap(6.).center_y();
        if playback_rate_view::available(s) {
            extras = extras.child(hint(playback_rate_view::control(s)));
        }
        if s.sleep_timer_available() {
            extras = extras.child(hint(sleep_timer_view::control(s)));
        }
        layout = layout.child(extras);
    }
    if s.row_menu.as_deref() == Some(MORE) {
        layout = layout.child(more_actions(s, info, 34.));
    }
    if s.bookmark_available() {
        layout = layout.child(bookmark_view::quick_actions(s, w < 355.));
    }
    if s.server_track_label.is_some() {
        layout = layout.child(
            label(
                l.tr(
                    "Speed, bookmarks and sleep are for device files.",
                    "Velocidad, marcadores y temporizador: solo archivos locales.",
                ),
                11.,
                540.,
                MUTED,
            )
            .w(inner)
            .wrap()
            .shrink_by(0.),
        );
    }
    let remaining = rect.h - aux_top;
    if remaining > 4. {
        // Complex combinations at high zoom are scrollable without moving the cue itself.
        panel = panel.child(
            layout
                .w(w)
                .h(remaining)
                .absolute(0., aux_top)
                .scroll(rune::ScrollSpec::default()),
        );
    }
    panel_surface(
        panel
            .role("dialog")
            .label(l.tr("Signal Deck", "Reproductor Signal Deck")),
        17.,
        solid,
    )
    .absolute(rect.x, rect.y)
    .raise()
    .modal_tx(true, |s: &mut State, tx| {
        if !dismiss_tools(s, tx) {
            close_deck(s, tx);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_geometry_stays_inside_all_release_viewports() {
        let s = State::new();
        for (width, height) in [(1140., 760.), (740., 550.), (390., 844.), (320., 568.)] {
            for zoom in [1., 1.3] {
                let (w, h) = (width / zoom, height / zoom);
                let phone = w < navigation::PHONE_MAX_WIDTH;
                let inset = if w < 880. { 13. } else { 22. };
                let closed = placement(&s, w, h, inset, phone, phone, false);
                let open = placement(&s, w, h, inset, phone, phone, true);
                for rect in [closed, open] {
                    assert!(rect.x >= 0. && rect.y >= 0.);
                    assert!(rect.w >= 196. && rect.h >= 60.);
                    assert!(rect.x + rect.w <= w && rect.y + rect.h <= h);
                    assert!(
                        rect.x
                            >= if phone {
                                0.
                            } else {
                                navigation::SIGNAL_RAIL_WIDTH
                            }
                    );
                }
                assert!(open.y < closed.y);
            }
        }
    }

    #[test]
    fn signal_scrub_does_not_follow_a_profile_change() {
        let mut s = State::new();
        let scope = Scope::current(&s);
        s.signal_scrub = Some(Scrub {
            scope: scope.clone(),
            lane: CueLane {
                x: 18.,
                y: 210.,
                width: 250.,
                full: true,
            },
            ms: 42_000,
        });
        let next = s.profiles.create("Other listener").unwrap();
        s.activate_profile(&next);
        assert_ne!(Scope::current(&s), scope);
        assert!(s.signal_scrub.is_none());
        assert!(!s.island_open);
        assert!(!s.queue_panel_open);
    }

    #[test]
    fn signal_scrub_cannot_commit_after_its_ruler_moves_or_resizes() {
        let s = State::new();
        let scope = Scope::current(&s);
        let lane = CueLane {
            x: 340.,
            y: 562.,
            width: 380.,
            full: true,
        };
        let drag = Scrub {
            scope: scope.clone(),
            lane,
            ms: 42_000,
        };
        assert!(drag.still_on(&scope, lane));
        assert!(!drag.still_on(
            &scope,
            CueLane {
                x: 19.,
                y: 591.,
                width: 358.,
                ..lane
            }
        ));
        assert!(!drag.still_on(
            &scope,
            CueLane {
                width: 381.,
                ..lane
            }
        ));
        assert!(!drag.still_on(
            &scope,
            CueLane {
                full: false,
                ..lane
            }
        ));
    }
}
