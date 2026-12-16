//! One-tap bookmarks and the current recording's chronological saved-moments surface.

use crate::{
    bookmark_runtime::bookmark_time as timestamp,
    motion,
    signal_deck::{panel_surface, ON_MINT, UTILITY_ACTIVE, UTILITY_HOVER, UTILITY_SURFACE},
    state::State,
    transport::{Action as Playback, TransportInfo},
    view::{
        ACCENT, BG, CARD, HOVER, LINE, MUTED, PRIMARY, c, display, feedback, ink, label,
        local_sleeve,
    },
};
use rune::{Anim, El, LiveRegion, ScrollSpec, Shape, TextEdit, TextStyle, Transition, Tx, col, el, row, text_input};

const LIST: &str = "bookmark-list";
const CLOSE: &str = "bookmarks-close";
const MOMENTS_SCROLL: &str = "bookmarks-chronological";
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
    let fg = if selected { ON_MINT } else { PRIMARY };
    feedback(
        el().key(key.into()).role("button").label(accessible.into())
            .focusable(true).press_on_return().focus_ring(2., 1., c(ACCENT))
            .min_h(44.).min_w(44.).px(9.).center().radius(9.)
            .fill(c(if selected { ACCENT } else { CARD }))
            .hover(c(if selected { 0xd5fcec } else { HOVER }))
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

fn focus_row(tx: &mut Tx, id: u64) {
    let key = format!("bookmark-menu-{id}");
    // A short, keyboard-sized viewport may have unmounted the list. Its
    // restored row must be visible before focus goes back to the overflow.
    tx.instant();
    tx.scroll_into_view_in(MOMENTS_SCROLL, &key);
    tx.focus(key, true);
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
        focus_row(tx, id);
    } else {
        close(s, tx);
    }
    true
}

pub(crate) fn quick_actions(s: &State, narrow: bool) -> El {
    let l = s.preferences.language;
    let add = l.tr("Bookmark here", "Guardar momento");
    let count = s.bookmark_entries().len();
    let saved_moment = s.bookmarks_ui.just_saved;
    let short_label = if saved_moment {
        s.bookmarks_ui.notice.as_str()
    } else if narrow {
        l.tr("Bookmark", "Guardar")
    } else {
        add
    };
    let list = match count {
        1 => l.tr("1 saved moment", "1 momento guardado").to_owned(),
        n => format!("{n} {}", l.tr("saved moments", "momentos guardados")),
    };
    let list_text = if narrow {
        format!("{count} {}", l.tr("saved", "guardados"))
    } else {
        list.clone()
    };
    let save_button = feedback(
        row().key("bookmark-add").role("button").label(add)
            .focusable(true).press_on_return().focus_ring(2., 1., c(ACCENT))
            .h(44.).px(8.).gap(5.).grow(1.).min_w(0.).center()
            .radius(11.).fill(c(if saved_moment { UTILITY_ACTIVE } else { UTILITY_SURFACE }))
            .hover(c(UTILITY_HOVER)).border(1., c(ACCENT).alpha(if saved_moment { 0.51 } else { 0.22 }))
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
            .focusable(true).press_on_return().focus_ring(2., 1., c(ACCENT))
            .h(44.).px(8.).gap(3.).grow(1.).min_w(0.).center()
            .radius(11.).fill(c(CARD)).hover(c(HOVER)).border(1., c(LINE))
            .child(label(list_text, 12., 650., PRIMARY).truncate_fade())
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
pub(crate) fn notches(s: &State, max: u32) -> El {
    let mut marks = el().key("bookmark-notches").absolute(0., 0.).w_full().h(20.).inert();
    if max == 0 {
        return marks;
    }
    let max = u64::from(max);
    for mark in s.bookmark_entries().iter().filter(|mark| mark.at_ms <= max) {
        let p = (mark.at_ms as f64 / max as f64) as f32;
        let active = s.bookmarks_ui.feedback_id == Some(mark.id);
        // Same horizontal axis as the slider thumb (8 px); never intercept the slider.
        marks = marks.child(
            row().absolute(0., 1.).w_full().h(5.).px(3.)
                .child(el().grow(p).min_w(0.))
                .child(el().key(format!("bookmark-notch-{}", mark.id))
                    .size(2., 5.).radius(1.).shrink_by(0.)
                    .fill(c(if active { ACCENT } else { ACCENT })))
                .child(el().grow(1. - p).min_w(0.)),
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
        focus_row(tx, id);
    }
}

fn automatic_name(label: &str, at: &str) -> bool {
    label.is_empty() || label.strip_prefix("Bookmark at ") == Some(at)
}

fn confirmation(s: &State, id: u64, at: &str) -> El {
    let l = s.preferences.language;
    let cancel = l.tr("Cancel", "Cancelar");
    let remove = l.tr("Remove", "Eliminar");
    if s.bookmarks_ui.rename_id == Some(id) {
        return col().key("bookmark-rename-form").w_full().gap(6.).padding(5.)
            .child(label(format!("{} · {at}", l.tr("Rename moment", "Renombrar momento")), 13., 680., PRIMARY).truncate_fade())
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
        return col().key("bookmark-remove-prompt").w_full().gap(5.).padding(5.)
            .child(label(format!("{} · {at}", l.tr("Remove this saved moment?", "¿Eliminar el momento?")), 13., 680., PRIMARY).wrap())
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
    row().key("bookmark-options").w_full().gap(6.).padding(5.)
        .child(small_button(format!("bookmark-rename-{id}"), rename, rename, false, move |s, tx| {
            let Some(mark) = s.bookmark_entries().iter().find(|mark| mark.id == id) else { return; };
            let name = if automatic_name(&mark.label, &timestamp(mark.at_ms)) {
                String::new()
            } else {
                mark.label.clone()
            };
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
    let entries = s.bookmark_entries();
    let nested_id = s.bookmarks_ui.rename_id.or(s.bookmarks_ui.remove_id).or(s.bookmarks_ui.menu_id);
    let editor = nested_id.and_then(|id| entries.iter().find(|mark| mark.id == id));
    let condensed = available < 295. && editor.is_some();
    let editor_height = if s.bookmarks_ui.rename_id.is_some() { 128. }
        else if s.bookmarks_ui.remove_id.is_some() { 94. }
        else if editor.is_some() { 54. }
        else { 0. };
    // Chrome + packed rows. Keep the active form outside the scroller so a partially
    // visible row or a phone keyboard can't hide the focused editor or its buttons.
    let list_height = if entries.is_empty() { 56. } else { 4. + 50. * entries.len().min(5) as f32 };
    let desired = if condensed {
        75. + editor_height
    } else {
        (if phone { 158. } else { 148. })
            + list_height + if editor.is_some() { 7. + editor_height } else { 0. }
    };
    let h = available.min(desired).min(if phone { 408. } else { 392. });
    let y = (bottom - h).max(0.);
    let x = if phone { (width - w) * 0.5 } else {
        ((width + orbit_w) * 0.5 - w).clamp(inset, (width - inset - w).max(inset))
    };
    let mut list = col().key(MOMENTS_SCROLL).role("list")
        .label(l.tr("Saved moments in time order", "Momentos guardados por tiempo"))
        .w_full().min_h(0.).grow(1.).gap(4.).padding(4.).scroll(ScrollSpec::default());
    // The validated store already returns chronological entries.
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
        let untitled = automatic_name(&mark.label, &at);
        let title = if untitled {
            l.tr("Untitled moment", "Momento sin nombre")
        } else {
            &mark.label
        };
        let jump = feedback(
            row().key(format!("bookmark-jump-{id}")).role("button")
                .label(if untitled { format!("{} {at}", l.tr("Jump to", "Ir a")) }
                    else { format!("{} {at}: {title}", l.tr("Jump to", "Ir a")) })
                .focusable(true).press_on_return().focus_ring(2., 1., c(ACCENT)).h(44.)
                .grow(1.).min_w(0.).gap(7.).center_y().px(7.).radius(8.)
                .hover(c(HOVER))
                .child(el().size(7., 7.).radius(4.).shrink_by(0.).fill(c(if active { ACCENT } else { ACCENT })))
                .child(label(&at, 14., 700., if active { ACCENT } else { ACCENT })
                    .font_features([(*b"tnum", 1)]).min_w(if w < 245. { 37. } else { 45. }).shrink_by(0.))
                .child(label(title, 13., 600., if untitled { MUTED } else { PRIMARY })
                    .truncate_fade().grow(1.).min_w(0.))
                .on_press(move |s: &mut State| s.jump_playback_bookmark(id)),
        );
        let menu = small_button(
            format!("bookmark-menu-{id}"), "⋯",
            format!("{} {at}", l.tr("Moment options at", "Opciones del momento en")),
            false, move |s, tx| {
                reset_nested(s);
                if !expanded {
                    s.bookmarks_ui.menu_id = Some(id);
                    tx.focus(format!("bookmark-rename-{id}"), true);
                }
            },
        ).expanded(expanded).scroll_margin(4.);
        let item = col().role("listitem").w_full().shrink_by(0.)
            .radius(10.).fill(c(if active { UTILITY_ACTIVE } else { UTILITY_SURFACE }))
            .border(1., c(if active { UTILITY_HOVER } else { LINE }))
            .child(row().w_full().gap(4.).center_y().child(jump).child(menu));
        list = list.child(item);
    }

    let heading = l.tr("Saved moments", "Momentos guardados");
    let heading_size = if w < 245. {
        if l == crate::preferences::Language::Spanish { 14. } else { 17. }
    } else if phone { 22. } else { 25. };
    let mut panel = col().key("bookmarks-panel").role(if phone { "dialog" } else { "region" })
        .label(heading).size(w, h).gap(7.).padding(12.)
        // Keep the opening fade, but don't leave a ghost editor or stale focus ring
        // over the shorter list when a named form is closed.
        .instant_changes()
        .enter_in_instant()
        .transition(Transition::opacity())
        .transition_motion(motion::fade(0.2), Anim::INSTANT);
    if phone && !condensed {
        panel = panel.child(row().w_full().center().child(el().size(32., 3.).radius(3.).fill(c(ACCENT).alpha(0.40))));
    }
    let mut header = row().w_full().gap(8.).center_y();
    if w >= 292. && !condensed && let Some(path) = s.local_audio.snapshot().path.as_deref() {
        header = header.child(local_sleeve(s, path, 36., ink(&info.title)).shrink_by(0.).inert());
    }
    let subtitle = if condensed && !s.bookmarks_ui.notice.is_empty() {
        label(&s.bookmarks_ui.notice, 12., 650., ACCENT).key("bookmark-notice").role("status")
    } else {
        label(&info.title, 12., 550., MUTED)
    };
    panel = panel.child(
        header.child(col().grow(1.).min_w(0.).gap(2.)
            .child(display(heading, heading_size).truncate_fade())
            .child(subtitle.truncate_fade()))
            .child(small_button(CLOSE, "×", l.tr("Close saved moments", "Cerrar momentos guardados"), false, close)),
    );
    if !condensed {
        panel = panel.child(list);
    }
    if let Some(mark) = editor {
        panel = panel.child(confirmation(s, mark.id, &timestamp(mark.at_ms)));
    }
    let notice = label(&s.bookmarks_ui.notice, 12., 650., ACCENT)
        .key("bookmark-notice").role("status").min_w(0.).truncate_fade();
    if !condensed {
        panel = panel.child(notice.min_h(15.))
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
    }
    let panel = panel_surface(panel, 19., if phone { true } else { solid })
        .absolute(x, y).raise()
        .on_escape(|s: &mut State, tx| { dismiss(s, tx); });
    // When the expanded deck holds focus, this is its modal successor,
    // not a nonmodal sibling that would be hidden from keyboard and a11y.
    let panel = if phone || s.island_open {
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
