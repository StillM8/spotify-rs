//! The local queue and playlist UI is rendered by the same code on desktop
//! and Android. The worker's acknowledged order is the display authority.
use crate::{
    queue_order::{Direction, Selection},
    state::{Page, State},
    transport::Action,
    view::{ACCENT, CARD, LINE, MUTED, PRIMARY, SIDE, button, c, ink, label, local_sleeve, orbit_icon},
};
use rune::{El, ScrollSpec, TextStyle, Tx, col, el, row, text_input};
use std::path::Path;

pub(crate) const LOCAL_TRIGGER: &str = "local-queue-open";
pub(crate) const PLAYER_TRIGGER: &str = "island-local-queue";
const CLOSE: &str = "local-queue-close";

pub(crate) fn toggle(s: &mut State, tx: &mut Tx, trigger: &'static str) {
    if s.queue_panel_open {
        close(s, tx);
        return;
    }
    s.queue_focus_return = Some(trigger);
    s.queue_panel_open = true;
    tx.focus(CLOSE, true);
}

pub(crate) fn close(s: &mut State, tx: &mut Tx) {
    s.queue_panel_open = false;
    let trigger = s.queue_focus_return.take().unwrap_or(PLAYER_TRIGGER);
    if s.local_audio.queue_owned() {
        let trigger = if trigger == LOCAL_TRIGGER && s.page != Page::Local {
            PLAYER_TRIGGER
        } else {
            trigger
        };
        tx.scroll_into_view(trigger);
        tx.focus(trigger, true);
    }
}

fn title(path: &Path) -> String {
    path.file_stem().or_else(|| path.file_name())
        .map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| "Local audio".into())
}

pub(crate) fn collections(s: &State) -> El {
    let count = s.local_playlists.entries().len();
    let selected = s.local_playlist_selected.as_deref();
    let picked = selected.and_then(|id| s.local_playlists.get(id));
    let length = picked.map_or(s.library.entries().len(), |playlist| s.local_playlists.track_slots(&playlist.id, &s.library).len());
    let mut section = col().key("local-collections").w_full().gap(8.)
        .child(label(picked.map_or("Local collection", |p| p.name.as_str()), 21., 730., PRIMARY).truncate_fade())
        .child(label(format!("On device · {length} tracks"), 11., 550., MUTED));
    let mut controls = row().w_full().center_y().gap(6.);
    if length != 0 {
        controls = controls
            .child(button("local-collection-play", "Play", false, |s| s.play_selected_collection(false)))
            .child(button("local-shuffle-play", "Shuffle Play", true, |s| s.play_selected_collection(true)));
    }
    if s.local_audio.queue_owned() {
        controls = controls.child(
            button(LOCAL_TRIGGER, "Queue", false, |_| {})
                .expanded(s.queue_panel_open)
                .on_press(|s: &mut State, tx: &mut Tx| toggle(s, tx, LOCAL_TRIGGER))
        );
    }
    section = section.child(controls);
    if count > 0 {
        let mut list = col().w_full().gap(5.).child(button("local-collection-all",
            "Local collection", selected.is_none(), |s| s.local_playlist_selected = None));
        for (i, playlist) in s.local_playlists.entries().iter().enumerate() {
            let id = playlist.id.clone();
            list = list.child(button(format!("local-playlist-select-{i}"), &playlist.name,
                Some(id.as_str()) == selected, move |s| s.local_playlist_selected = Some(id.clone())));
        }
        section = section.child(list.max_h(108.).scroll(ScrollSpec::default()));
    }
    if let Some(playlist) = picked {
        let entries = s.local_playlists.track_slots(&playlist.id, &s.library);
        let playing_slot = s.local_audio.snapshot().occurrence.filter(|_| {
            s.local_audio.queue_session().is_some_and(|q| {
                q.paths().iter().eq(entries.iter().map(|(_, path)| path))
            })
        });
        for (i, (slot, path)) in entries.into_iter().enumerate() {
            let id = playlist.id.clone();
            let rm = id.clone();
            let name = title(&path);
            section = section.child(row().w_full().gap(5.).center_y()
                .child(local_sleeve(s, &path, 31., ink(&name)))
                .child(button(format!("local-playlist-track-{slot}"), format!("{}. {name}", i + 1),
                    playing_slot.is_some_and(|p| p.slot == i),
                    move |s| s.play_playlist_occurrence(&id, slot)).grow(1.).min_w(0.))
                .child(button(format!("local-playlist-remove-{slot}"), "Remove", false,
                    move |s| {
                        s.library_status = s.local_playlists.remove_slot(&rm, slot)
                            .map(|_| "Removed that playlist slot. The file is still in your library.".into())
                            .unwrap_or_else(|err| err);
                    })));
        }
    }
    section.child(row().w_full().center_y().gap(6.)
        .child(text_input(&s.local_playlist_name, TextStyle::new(12., 550.))
            .key("local-playlist-name").label("New on-device playlist name")
            .placeholder("New playlist name", c(MUTED)).single_line().h(36.)
            .grow(1.).min_w(0.).px(8.).radius(7.).fill(c(CARD)).color(c(PRIMARY))
            .focus_ring(2., 1., c(ACCENT))
            .on_edit(|s: &mut State| &mut s.local_playlist_name)
            .on_submit(|s: &mut State, _| s.create_local_playlist()))
        .child(button("local-playlist-create", "Create playlist", false, State::create_local_playlist)))
}

pub(crate) fn library_shortcuts(s: &State) -> El {
    let mut shortcuts = col().w_full().gap(4.);
    for (i, playlist) in s.local_playlists.entries().iter().take(6).enumerate() {
        let id = playlist.id.clone();
        shortcuts = shortcuts.child(button(format!("rail-local-playlist-{i}"), &playlist.name,
            s.page == Page::Local && s.local_playlist_selected.as_deref() == Some(id.as_str()),
            move |s| {
                s.local_playlist_selected = Some(id.clone());
                s.library_drawer_open = false;
                s.navigate(Page::Local);
            }));
    }
    shortcuts
}

fn queue_line(s: &State, selection: Selection, key: &str, current: bool) -> El {
    let Some(q) = s.local_audio.queue_session() else { return el() };
    let Some(path) = q.path(selection) else { return el() };
    let name = title(path);
    row().key(key.to_owned()).w_full().h(44.).px(6.).radius(8.).gap(7.).center_y()
        .fill(c(if current { 0x342720 } else { CARD }))
        .child(local_sleeve(s, path, 31., ink(&name)))
        .child(col().grow(1.).min_w(0.).gap(1.)
            .child(label(name, 13., 690., if current { ACCENT } else { PRIMARY }).truncate_fade())
            .child(label(format!("Playlist slot {}", selection.slot + 1), 10., 530., MUTED)))
}

pub(crate) const DOCK_WIDTH: f32 = 310.;

// Leave enough space for Play / Shuffle Play / Queue and the actual content.
// The caller subtracts the Library dock and page insets before this test.
pub(crate) fn can_dock(center_width: f32, gap: f32) -> bool {
    center_width - DOCK_WIDTH - gap >= 370.
}

pub(crate) fn panel(s: &State, width: f32, height: f32, modal: bool) -> Option<El> {
    let q = s.local_audio.queue_session()?;
    if !s.queue_panel_open { return None; }
    let info = s.transport_info();
    let pending = q.plan(Direction::Next, false, false);
    let played = q.plan(Direction::Previous, false, false);
    let w = if modal { (width - 20.).clamp(1., 580.) } else { DOCK_WIDTH };
    let h = (height - 65.).clamp(240., 484.).min((height - 24.).max(1.));
    let mut list = col().key("local-queue-list").w_full().gap(4.).scroll(ScrollSpec::default()).grow(1.).min_h(0.);
    if let Some(current) = q.current() {
        list = list.child(label(if info.playing { "Now playing" } else { "Current · paused" }, 11., 630., ACCENT))
            .child(queue_line(s, current, "local-queue-current", true));
    }
    list = list.child(row().w_full().gap(5.)
        .child(label("Up next", 13., 700., PRIMARY).grow(1.))
        .child(label(format!("{} remaining", pending.candidates().len()), 10., 540., MUTED)));
    for (i, &slot) in pending.candidates().iter().take(64).enumerate() {
        list = list.child(queue_line(s, slot, &format!("local-queue-upcoming-{i}"), false));
    }
    if pending.candidates().len() > 64 {
        list = list.child(label(format!("{} more in this round", pending.candidates().len() - 64), 10., 540., MUTED));
    }
    if !played.candidates().is_empty() {
        list = list.child(label(format!("Already played this round: {}", played.candidates().len()), 10., 540., MUTED));
    }
    let panel = col().key("local-queue-panel").role(if modal { "dialog" } else { "region" }).label("On-device queue")
        .w(w).shrink_by(0.).gap(9.).padding(11.).radius(15.).fill(c(SIDE)).border(1., c(LINE))
        .child(row().w_full().center_y().gap(6.)
            .child(label("Queue", 19., 720., PRIMARY).grow(1.))
            .child(button(CLOSE, "Close", false, |_| {})
                .focus_ring(2., 1., c(ACCENT)).on_press(close)))
        .child(row().w_full().center_y().gap(7.)
            .child(orbit_icon("shuffle", ACCENT))
            .child(button("local-queue-shuffle", if q.shuffle() { "Shuffle on" } else { "Shuffle off" },
                q.shuffle(), |s| { s.apply_transport(Action::Shuffle); })
                .focus_ring(2., 1., c(ACCENT)))
            .child(label(match info.repeat {
                "one" => "Repeat one", "all" => "Repeat all", _ => "Repeat off",
            }, 10., 540., MUTED)))
        .child(list);
    Some(if modal {
        panel.h(h).absolute(((width - w) / 2.).max(0.), (height - h - 12.).max(0.)).raise()
            .modal_tx(true, close)
    } else {
        panel.h_full().min_h(0.)
    })
}

const SIGNAL_SURFACE: u32 = 0x142731;
const SIGNAL_LINE: u32 = 0x344c58;
const SIGNAL_ACCENT: u32 = 0xb3f5dc;
const SIGNAL_INK: u32 = 0xeef5f4;
const SIGNAL_MUTED: u32 = 0xa7bfc6;

fn signal_line(s: &State, selection: Selection, key: String, current: bool) -> El {
    let Some(path) = s.local_audio.queue_session().and_then(|q| q.path(selection)) else {
        return el();
    };
    let name = title(path);
    let l = s.preferences.language;
    let line = row().key(key).w_full().h(52.).shrink_by(0.).gap(10.).center_y()
        .child(local_sleeve(s, path, 41., ink(&name)))
        .child(col().grow(1.).min_w(0.).gap(1.)
            .child(label(name, 14., 690., SIGNAL_INK).truncate_fade())
            .child(label(format!("{} {}", l.tr("Playlist slot", "Pista"), selection.slot + 1), 11., 530., SIGNAL_MUTED).truncate_fade()));
    if current { line.child(orbit_icon("bars", SIGNAL_ACCENT)) } else { line }
}

fn signal_rule() -> El {
    el().w_full().h(1.).shrink_by(0.).fill(c(SIGNAL_LINE))
}

/// The player-triggered queue takes over the Signal Deck rectangle. The local
/// page keeps its standalone queue, including the independently docked layout.
pub(crate) fn signal_panel(s: &State, width: f32, height: f32, x: f32, y: f32) -> Option<El> {
    if !s.queue_panel_open || s.queue_focus_return != Some(PLAYER_TRIGGER) {
        return None;
    }
    let q = s.local_audio.queue_session()?;
    let info = s.transport_info();
    let l = s.preferences.language;
    let snapshot = s.local_audio.snapshot();
    let local = s.is_on_device_route();
    let playing = local && info.playing;
    let pending = q.plan(Direction::Next, false, false);
    let played = q.plan(Direction::Previous, false, false);
    let mut list = col().key("local-queue-list").w_full().gap(6.)
        .scroll(ScrollSpec::default()).grow(1.).min_h(0.);
    if let Some(current) = q.current() {
        let heading = if playing {
            l.tr("Playing now", "En reproducción")
        } else if local && snapshot.loading {
            l.tr("Opening file…", "Abriendo archivo…")
        } else if local && snapshot.error.is_some() {
            l.tr("Playback unavailable", "No se puede reproducir")
        } else if local && info.can_play {
            l.tr("Current · paused", "En pausa")
        } else {
            l.tr("Current track", "Pista actual")
        };
        list = list.child(label(heading, 19., 730., SIGNAL_INK).truncate_fade())
            .child(signal_line(s, current, "local-queue-current".into(), playing))
            .child(signal_rule());
    }
    list = list.child(row().w_full().gap(6.).center_y()
        .child(label(l.tr("Up next", "A continuación"), 19., 730., SIGNAL_INK).grow(1.).min_w(0.).truncate_fade())
        .child(label(format!("{} {}", pending.candidates().len(), l.tr("remaining", "pendientes")), 10., 540., SIGNAL_MUTED).max_w(105.).min_w(0.).truncate_fade()));
    for (i, &slot) in pending.candidates().iter().take(64).enumerate() {
        list = list.child(signal_line(s, slot, format!("local-queue-upcoming-{i}"), false));
    }
    if pending.candidates().is_empty() {
        list = list.child(label(l.tr("Nothing else queued", "No quedan pistas"), 12., 550., SIGNAL_MUTED).truncate_fade());
    } else if pending.candidates().len() > 64 {
        list = list.child(label(format!("{} {}", pending.candidates().len() - 64, l.tr("more in this round", "más en esta ronda")), 10., 540., SIGNAL_MUTED).truncate_fade());
    }
    if !played.candidates().is_empty() {
        list = list.child(label(format!("{} {}", l.tr("Already played this round:", "Ya reproducidas:"), played.candidates().len()), 10., 540., SIGNAL_MUTED).truncate_fade());
    }
    let shuffle = if q.shuffle() { l.tr("Shuffle on", "Aleatorio sí") } else { l.tr("Shuffle off", "Aleatorio no") };
    let repeat = match info.repeat {
        "one" => l.tr("Repeat one", "Repetir una"),
        "all" => l.tr("Repeat all", "Repetir todas"),
        _ => l.tr("Repeat off", "No repetir"),
    };
    let mut modes = row().w_full().gap(8.).center_y();
    if local {
        modes = modes.child(row().key("local-queue-shuffle").role("button").label(shuffle)
            .focusable(true).press_on_return().h(36.).px(8.).gap(5.).center_y().radius(8.)
            .max_w(138.).min_w(0.)
            .border(1., c(SIGNAL_LINE)).hover(c(0x244047)).focus_ring(2., 1., c(SIGNAL_ACCENT))
            .child(orbit_icon("shuffle", if q.shuffle() { SIGNAL_ACCENT } else { SIGNAL_MUTED }))
            .child(label(shuffle, 10., 630., SIGNAL_INK).min_w(0.).truncate_fade())
            .on_press(|s: &mut State| { if s.is_on_device_route() { s.apply_transport(Action::Shuffle); } }));
    } else {
        modes = modes.child(label(shuffle, 10., 630., SIGNAL_MUTED).min_w(0.).truncate_fade());
    }
    list = list.child(modes.child(label(repeat, 10., 540., SIGNAL_MUTED).grow(1.).min_w(0.).truncate_fade()));
    let mut footer = row().w_full().h(44.).shrink_by(0.).center_y()
        .child(label(l.tr("On this device", "En este dispositivo"), 12., 590., SIGNAL_MUTED).grow(1.).min_w(0.).truncate_fade());
    if local && info.can_play && !snapshot.loading {
        let (action, text, icon) = if playing {
            (Action::Pause, l.tr("Pause", "Pausar"), "pause")
        } else {
            (Action::Play, l.tr("Play", "Reproducir"), "play")
        };
        footer = footer.child(el().key("signal-queue-play").role("button").label(text)
            .focusable(true).press_on_return().size(44., 44.).shrink_by(0.).center().radius(22.).fill(c(SIGNAL_ACCENT))
            .hover(c(0xd5fcec)).focus_ring(2., 1., c(SIGNAL_ACCENT))
            .child(orbit_icon(icon, SIGNAL_SURFACE))
            .on_press(move |s: &mut State| { if s.is_on_device_route() { s.apply_transport(action); } }));
    }
    let dismiss = el().key(CLOSE).role("button").label(l.tr("Close", "Cerrar")).focusable(true).press_on_return()
        .size(44., 44.).shrink_by(0.).center().radius(10.).border(1., c(SIGNAL_LINE))
        .hover(c(0x244047)).focus_ring(2., 1., c(SIGNAL_ACCENT))
        .child(orbit_icon("down", SIGNAL_ACCENT)).on_press(close);
    let inset = if width < 320. { 12. } else { 18. };
    Some(col().key("local-queue-panel").role("dialog").label(l.tr("On-device queue", "Cola del dispositivo"))
        .w(width).h(height).shrink_by(0.).gap(7.).padding(inset).radius(18.)
        .fill(c(SIGNAL_SURFACE)).border(1., c(SIGNAL_LINE))
        .child(row().w_full().h(44.).shrink_by(0.).center_y()
            .child(label(l.tr("QUEUE", "COLA"), 11., 730., SIGNAL_ACCENT).grow(1.).min_w(0.).truncate_fade())
            .child(dismiss))
        .child(list)
        .child(signal_rule())
        .child(footer)
        .absolute(x, y).raise().modal_tx(true, close))
}
