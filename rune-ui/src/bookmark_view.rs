//! One-tap bookmarks and the current recording's chronological saved-moments surface.

use crate::{
    bookmark_runtime::bookmark_time as timestamp,
    motion,
    state::State,
    transport::{Action as Playback, TransportInfo},
    view::{
        ACCENT, BG, CARD, HOVER, LINE, MUTED, PRIMARY, c, display, feedback, ink, label,
        local_sleeve, smoky_glass,
    },
};
use rune::{Anim, El, LiveRegion, ScrollSpec, Shape, TextEdit, TextStyle, Transition, Tx, col, el, row, text_input};

const MILK: u32 = 0xd8c2fa;
const PEACH_INK: u32 = 0x2e1c15;
const LIST: &str = "bookmark-list";
const CLOSE: &str = "bookmarks-close";
const RENAME_INPUT: &str = "bookmark-rename-input";

/// Extra height to keep the one-tap actions on a separate row on phones as well as desktops.
pub(crate) const QUICK_HEIGHT: f32 = 52.;

fn icon(name: &str, color: u32) -> El {
    let path = match name {
        "save" => vec![[4., 2.], [12., 2.], [12., 14.], [8., 10.], [4., 14.], [4., 2.]],
        "saved" => vec![[3., 8.], [6.5, 11.5], [13., 4.]],
        "next" => vec![[6., 4.], [10., 8.], [6., 12.]],
        _ => vec![],
    };
    el().size(16., 16.).shrink_by(0.).shape(Shape::new().stroke(path, 1.4, c(color)))
}

fn small_button(
    key: impl Into<String>,
    title: impl Into<String>,
    accessible: impl Into<String>,
    selected: bool,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let fg = if selected { PEACH_INK } else { PRIMARY };
    feedback(
        el().key(key.into()).role("button").label(accessible.into())
            .focusable(true).focus_ring(2., 1., c(ACCENT))
            .min_h(44.).min_w(44.).px(9.).center().radius(9.)
            .fill(c(if selected { ACCENT } else { CARD }))
            .hover(c(if selected { 0xffd7b8 } else { HOVER }))
            .border(1., c(LINE))
            .child(label(title, 12., 680., fg).truncate_fade())
            .on_press(on_press),
    )
}

fn reset_nested(s: &mut State) {
    s.bookmarks_ui.menu_id = None;
    s.bookmarks_ui.rename_id = None;
    s.bookmarks_ui.remove_id = None;
    s.bookmarks_ui.rename_text = TextEdit::new("");
}

fn close(s: &mut State, tx: &mut Tx) {
    reset_nested(s);
    s.bookmarks_ui.open = false;
    tx.focus(LIST, true);
}

/// Escape takes a nested decision back to its row before dismissing the whole panel.
pub(crate) fn dismiss(s: &mut State, tx: &mut Tx) -> bool {
    if !s.bookmarks_ui.open {
        return false;
    }
    if let Some(id) = s.bookmarks_ui.rename_id
        .or(s.bookmarks_ui.remove_id)
        .or(s.bookmarks_ui.menu_id)
    {
        reset_nested(s);
        tx.focus(format!("bookmark-menu-{id}"), true);
    } else {
        close(s, tx);
    }
    true
}

pub(crate) fn quick_actions(s: &State) -> El {
    let l = s.preferences.language;
    let add = l.tr("Bookmark here", "Guardar momento");
    let count = s.bookmark_entries().len();
    let saved_moment = s.bookmarks_ui.just_saved;
    let short_label = if saved_moment {
        s.bookmarks_ui.notice.as_str()
    } else {
        add
    };
    let list = match count {
        1 => l.tr("1 saved moment", "1 momento guardado").to_owned(),
        n => format!("{n} {}", l.tr("saved moments", "momentos guardados")),
    };
    let save_button = feedback(
        row().key("bookmark-add").role("button").label(add)
            .focusable(true).focus_ring(2., 1., c(ACCENT))
            .h(44.).px(8.).gap(5.).grow(1.).min_w(0.).center()
            .radius(11.).fill(c(if saved_moment { 0x593a2e } else { 0x362732 }))
            .hover(c(0x634957)).border(1., c(ACCENT).alpha(if saved_moment { 0.51 } else { 0.22 }))
            .motion(motion::PAINT)
            .child(icon(if saved_moment { "saved" } else { "save" }, ACCENT))
            .child(label(short_label, 12., 690., ACCENT).truncate_fade())
            .on_press(|s: &mut State, tx: &mut Tx| {
                s.add_playback_bookmark();
                if !s.bookmarks_ui.notice.is_empty() {
                    tx.announce(&s.bookmarks_ui.notice, LiveRegion::Polite);
                }
            }),
    );
    let list_button = feedback(
        row().key(LIST).role("button").label(&list).expanded(s.bookmarks_ui.open)
            .focusable(true).focus_ring(2., 1., c(ACCENT))
            .h(44.).px(8.).gap(3.).grow(1.).min_w(0.).center()
            .radius(11.).fill(c(CARD)).hover(c(HOVER)).border(1., c(LINE))
            .child(label(list, 12., 650., PRIMARY).truncate_fade())
            .child(icon("next", MUTED))
            .on_press(|s: &mut State, tx: &mut Tx| {
                if !s.bookmark_available() {
                    return;
                }
                if s.bookmarks_ui.open {
                    close(s, tx);
                } else {
                    reset_nested(s);
                    s.open_bookmarks();
                    tx.focus(CLOSE, true);
                }
            }),
    );
    row().key("bookmark-actions").w_full().gap(6.).child(save_button).child(list_button)
}

/// Marks are decoration inside the slider's own hit box, never buttons or accessibility stops.
pub(crate) fn notches(s: &State, max: u32, logical_width: f32) -> El {
    let mut marks = el().key("bookmark-notches").absolute(0., 0.).size(logical_width, 20.).inert();
    if max == 0 || logical_width < 4. {
        return marks;
    }
    let max = u64::from(max);
    for mark in s.bookmark_entries().iter().filter(|mark| mark.at_ms <= max) {
        let p = (mark.at_ms as f64 / max as f64) as f32;
        let active = s.bookmarks_ui.feedback_id == Some(mark.id);
        // The five-point tick ends above the existing progress line.
        marks = marks.child(
            el().key(format!("bookmark-notch-{}", mark.id))
                .absolute((logical_width - 2.) * p, 1.).size(2., 5.).radius(1.)
                .fill(c(if active { ACCENT } else { MILK })),
        );
    }
    marks
}

fn finish_rename(s: &mut State, tx: &mut Tx) {
    let Some(id) = s.bookmarks_ui.rename_id else { return; };
    let name = s.bookmarks_ui.rename_text.text.trim().to_owned();
    if name.is_empty() {
        s.bookmarks_ui.notice = s.preferences.language.tr(
            "Enter a name for this moment.",
            "Escribe un nombre para este momento.",
        ).into();
        tx.focus(RENAME_INPUT, true);
        return;
    }
    s.rename_playback_bookmark(id, &name);
    // Keep the field available if the action failed to save rather than losing the edit.
    if s.bookmark_entries().iter().any(|mark| mark.id == id && mark.label == name) {
        reset_nested(s);
        tx.focus(format!("bookmark-menu-{id}"), true);
    }
}

fn confirmation(s: &State, id: u64) -> El {
    let l = s.preferences.language;
    let cancel = l.tr("Cancel", "Cancelar");
    let remove = l.tr("Remove", "Eliminar");
    if s.bookmarks_ui.rename_id == Some(id) {
        return col().key("bookmark-rename-form").w_full().gap(6.).pb(9.)
            .child(
                text_input(&s.bookmarks_ui.rename_text, TextStyle::new(14., 540.))
                    .key(RENAME_INPUT).single_line().w_full().h(44.).px(9.).radius(8.)
                    .fill(c(CARD)).color(c(PRIMARY)).border(1., c(LINE)).focus_ring(2., 1., c(ACCENT))
                    .label(l.tr("Moment name", "Nombre del momento"))
                    .placeholder(l.tr("Moment name", "Nombre del momento"), c(MUTED))
                    .on_edit(|s: &mut State| &mut s.bookmarks_ui.rename_text)
                    .on_submit(finish_rename),
            )
            .child(row().w_full().gap(6.)
                .child(small_button("bookmark-rename-cancel", cancel, cancel, false, |s, tx| { dismiss(s, tx); }).grow(1.))
                .child(small_button("bookmark-rename-submit", l.tr("Save", "Guardar"), l.tr("Save moment name", "Guardar el nombre"), true, finish_rename).grow(1.)));
    }
    if s.bookmarks_ui.remove_id == Some(id) {
        return col().key("bookmark-remove-prompt").w_full().gap(5.).pb(9.)
            .child(label(l.tr("Remove this saved moment?", "¿Eliminar este momento guardado?"), 13., 680., PRIMARY).wrap())
            .child(row().w_full().gap(6.)
                .child(small_button("bookmark-remove-cancel", cancel, cancel, false, |s, tx| { dismiss(s, tx); }).grow(1.))
                .child(small_button("bookmark-remove-confirm", remove, l.tr("Confirm remove saved moment", "Confirmar la eliminación"), true, move |s, tx| {
                    s.remove_playback_bookmark(id);
                    if !s.bookmark_entries().iter().any(|mark| mark.id == id) {
                        reset_nested(s);
                        tx.focus(CLOSE, true);
                    }
                }).grow(1.)));
    }
    let rename = l.tr("Rename", "Renombrar");
    row().key("bookmark-options").w_full().gap(6.).pb(7.)
        .child(small_button(format!("bookmark-rename-{id}"), rename, rename, false, move |s, tx| {
            let Some(name) = s.bookmark_entries().iter()
                .find(|mark| mark.id == id).map(|mark| mark.label.clone()) else { return; };
            reset_nested(s);
            s.bookmarks_ui.rename_id = Some(id);
            s.bookmarks_ui.rename_text = TextEdit::new(&name);
            tx.focus(RENAME_INPUT, true);
        }).grow(1.))
        .child(small_button(format!("bookmark-remove-{id}"), remove, remove, false, move |s, tx| {
            reset_nested(s);
            s.bookmarks_ui.remove_id = Some(id);
            // Focus the safer option; a second Enter must not confirm deletion by accident.
            tx.focus("bookmark-remove-cancel", true);
        }).grow(1.))
}

pub(crate) fn overlay(
    s: &State,
    info: &TransportInfo,
    width: f32,
    height: f32,
    inset: f32,
    solid: bool,
    orbit: Option<(f32, f32)>,
) -> Option<(Option<El>, El)> {
    if !s.bookmarks_ui.open || !s.bookmark_available() {
        return None;
    }
    let l = s.preferences.language;
    let phone = width < crate::navigation::PHONE_MAX_WIDTH;
    let lane_w = (width - 2. * inset).max(1.);
    let w = if phone { lane_w } else { lane_w.min(420.) };
    let (orbit_w, orbit_y) = orbit.unwrap_or((w, height - inset));
    let desktop_anchor = orbit_y - 9.;
    // On a short desktop window stay on-screen, even if that means overlaying part of Orbit.
    let desktop_bottom = if desktop_anchor - inset >= 234. {
        desktop_anchor
    } else {
        height - inset
    };
    let bottom = if phone { height - inset } else { desktop_bottom };
    let available = (bottom - inset).max(1.);
    let marker_rows = s.bookmark_entries().len().min(5) as f32;
    let nested_space = if s.bookmarks_ui.rename_id.is_some() {
        94.
    } else if s.bookmarks_ui.remove_id.is_some() {
        70.
    } else if s.bookmarks_ui.menu_id.is_some() {
        48.
    } else {
        0.
    };
    // Keep a short list close to its content; reserve room for controls before scrolling.
    let desired = (200. + 48. * marker_rows).max(225.) + nested_space;
    let h = available.min(desired).min(if phone { 408. } else { 392. });
    let y = (bottom - h).max(0.);
    let x = if phone { (width - w) * 0.5 } else {
        ((width + orbit_w) * 0.5 - w).clamp(inset, (width - inset - w).max(inset))
    };
    let mut list = col().key("bookmarks-chronological").role("list")
        .label(l.tr("Saved moments in time order", "Momentos guardados por tiempo"))
        .w_full().min_h(0.).grow(1.).gap(4.).scroll(ScrollSpec::default());
    let mut entries: Vec<_> = s.bookmark_entries().iter().collect();
    entries.sort_unstable_by_key(|mark| (mark.at_ms, mark.id));
    if entries.is_empty() {
        list = list.child(
            label(l.tr("No saved moments yet. Use Bookmark here while listening.", "Todavía no hay momentos guardados. Usa Guardar momento mientras escuchas."), 13., 540., MUTED)
                .key("bookmarks-empty").wrap().py(12.),
        );
    }
    for mark in entries {
        let id = mark.id;
        let at = timestamp(mark.at_ms);
        let active = s.bookmarks_ui.feedback_id == Some(id);
        let expanded = s.bookmarks_ui.menu_id == Some(id)
            || s.bookmarks_ui.rename_id == Some(id)
            || s.bookmarks_ui.remove_id == Some(id);
        let title = if mark.label.is_empty() {
            format!("{} {at}", l.tr("Bookmark at", "Momento en"))
        } else {
            mark.label.clone()
        };
        let jump = feedback(
            row().key(format!("bookmark-jump-{id}")).role("button")
                .label(format!("{} {at}: {title}", l.tr("Jump to", "Ir a")))
                .focusable(true).focus_ring(2., 1., c(ACCENT)).h(44.)
                .grow(1.).min_w(0.).gap(7.).center_y().px(7.).radius(8.)
                .hover(c(HOVER))
                .child(el().size(7., 7.).radius(4.).shrink_by(0.).fill(c(if active { ACCENT } else { MILK })))
                .child(label(at, 14., 700., if active { ACCENT } else { MILK })
                    .font_features([(*b"tnum", 1)]).w(57.).shrink_by(0.))
                .child(label(&title, 13., 600., PRIMARY).truncate_fade().grow(1.).min_w(0.))
                .on_press(move |s: &mut State| s.jump_playback_bookmark(id)),
        );
        let menu = small_button(
            format!("bookmark-menu-{id}"), "⋯",
            format!("{} {title}", l.tr("Options for", "Opciones para")),
            false, move |s, tx| {
                reset_nested(s);
                if !expanded {
                    s.bookmarks_ui.menu_id = Some(id);
                    tx.focus(format!("bookmark-rename-{id}"), true);
                }
            },
        ).expanded(expanded);
        let mut item = col().role("listitem").w_full().gap(4.)
            .radius(10.).fill(c(if active { 0x342631 } else { 0x1a171f }))
            .border(1., c(if active { 0x674b52 } else { LINE }))
            .child(row().w_full().gap(4.).center_y().child(jump).child(menu));
        if expanded {
            item = item.child(confirmation(s, id).px(7.));
        }
        list = list.child(item);
    }

    let heading = l.tr("Saved moments", "Momentos guardados");
    let mut panel = col().key("bookmarks-panel").role(if phone { "dialog" } else { "region" })
        .label(heading).size(w, h).gap(7.).padding(12.)
        .transition(Transition::offset(0., if phone { 12. } else { 5. }).combined(Transition::opacity()))
        .transition_motion(motion::fade(0.2), Anim::INSTANT);
    if phone {
        panel = panel.child(row().w_full().center().child(el().size(32., 3.).radius(3.).fill(c(MILK).alpha(0.40))));
    }
    let mut header = row().w_full().gap(8.).center_y();
    if let Some(path) = s.local_audio.snapshot().path.as_deref() {
        header = header.child(local_sleeve(s, path, 36., ink(&info.title)).shrink_by(0.).inert());
    }
    panel = panel.child(
        header.child(col().grow(1.).min_w(0.).gap(2.)
            .child(display(heading, if phone { 22. } else { 25. }).truncate_fade())
            .child(label(&info.title, 12., 550., MUTED).truncate_fade()))
            .child(small_button(CLOSE, "×", l.tr("Close saved moments", "Cerrar momentos guardados"), false, close)),
    );
    panel = panel.child(list)
        .child(label(&s.bookmarks_ui.notice, 12., 650., ACCENT)
            .key("bookmark-notice").role("status").min_h(16.).wrap())
        .child(row().w_full().gap(8.).center_y()
            .child(small_button(
                "bookmarks-play-toggle", if info.playing { "Ⅱ" } else { "▶" },
                if info.playing { l.tr("Pause", "Pausar") } else { l.tr("Play", "Reproducir") },
                false, |s, _| { s.apply_transport(Playback::Toggle); },
            ))
            .child(label(format!("{} / {}", timestamp(u64::from(info.position_ms)), timestamp(u64::from(info.duration_ms))),
                12., 650., PRIMARY).grow(1.).min_w(0.).truncate_fade())
            .child(label(if info.playing { l.tr("Playing", "Reproduciendo") } else { l.tr("Paused", "En pausa") },
                11., 550., MUTED).truncate_fade()));
    let panel = smoky_glass(panel, 19., if phone { true } else { solid })
        .absolute(x, y).raise()
        .on_escape(|s: &mut State, tx| { dismiss(s, tx); });
    let panel = if phone {
        panel.modal_tx(true, close)
    } else {
        panel
    };
    let backdrop = phone.then(|| {
        el().key("bookmarks-backdrop").size(width, height).absolute(0., 0.)
            .fill(c(BG).alpha(0.61)).raise()
    });
    Some((backdrop, panel))
}
