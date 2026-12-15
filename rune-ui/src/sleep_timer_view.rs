//! Orbit's local playback sleep timer. The runtime owns time and pause decisions.

use crate::{
    motion, navigation,
    sleep_timer_runtime::{SleepTimerChoice, TimerView},
    state::State,
    view::{ACCENT, BG, MUTED, PRIMARY, c, display, feedback, kicker, label, smoky_glass},
};
use rune::{Anim, El, LiveRegion, ScrollSpec, Shape, Transition, Tx, col, el, row};

const TOGGLE: &str = "sleep-timer-toggle";
const CLOSE: &str = "sleep-timer-close";
const NIGHT: u32 = 0x2c2536;
const NIGHT_HOVER: u32 = 0x45364d;
const EDGE: u32 = 0x635066;
const LILAC: u32 = 0xdcc8f5;

fn timestamp(seconds: u32) -> String {
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

fn moon() -> El {
    el().size(15., 15.).shrink_by(0.).inert().shape(
        Shape::new().fill_svg(
            "M 7.9 0.9 A 6.6 6.6 0 1 0 14 10.5 A 5.9 5.9 0 0 1 7.9 0.9 Z",
            c(ACCENT),
        ),
    )
}

fn button(key: &str, accessible: &str, content: El, action: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    feedback(
        row().key(key).role("button").label(accessible)
            .focusable(true).press_on_return().min_w(44.).min_h(44.).center().gap(5.).px(6.)
            .radius(10.).fill(c(NIGHT)).hover(c(NIGHT_HOVER)).border(1., c(EDGE))
            .motion(motion::PAINT).child(content).on_press(action),
    )
}

fn close(s: &mut State, tx: &mut Tx) {
    s.sleep_timer_open = false;
    tx.focus(TOGGLE, true);
}

/// Escape dismisses the sheet, never the timer itself.
pub(crate) fn dismiss(s: &mut State, tx: &mut Tx) -> bool {
    if !s.sleep_timer_open {
        return false;
    }
    close(s, tx);
    true
}

/// Dock control: no permanent extra row, and no timer service for another source.
pub(crate) fn control(s: &State) -> El {
    if !s.sleep_timer_available() {
        return el().key("sleep-timer-unavailable").size(0., 0.).inert();
    }
    let l = s.preferences.language;
    let title = l.tr("Sleep timer", "Temporizador");
    let paused = l.tr("Paused", "En pausa");
    let (short, accessible) = match s.sleep_timer_view() {
        TimerView::Off => (None, title.to_owned()),
        TimerView::Countdown(seconds) => {
            let remaining = timestamp(seconds);
            let description = format!("{title}, {} {remaining}", l.tr("remaining", "restante"));
            (Some(remaining), description)
        }
        TimerView::EndOfTrack => (
            Some(l.tr("Track end", "Fin de pista").to_owned()),
            format!("{title}, {}", l.tr("end of this track", "fin de esta pista")),
        ),
        TimerView::Finished => (
            Some(paused.to_owned()),
            format!("{title}, {}", l.tr("timer ended, paused", "temporizador terminado, en pausa")),
        ),
    };
    let mut glyphs = row().gap(5.).center_y().child(moon());
    let active = short.is_some();
    if let Some(short) = short {
        glyphs = glyphs.child(label(short, 11., 700., ACCENT).font_features([(*b"tnum", 1)]));
    }
    let trigger = button(TOGGLE, &accessible, glyphs, |s, tx| {
        if !s.sleep_timer_available() || dismiss(s, tx) {
            return;
        }
        s.open_sleep_timer();
        if s.sleep_timer_open {
            tx.focus(CLOSE, true);
        }
    }).expanded(s.sleep_timer_open).help(&accessible).h(44.).shrink_by(0.);
    if active {
        trigger.fill(c(0x493442)).border(1., c(ACCENT).alpha(0.48))
    } else {
        trigger
    }
}

fn choose(s: &mut State, tx: &mut Tx, choice: SleepTimerChoice) {
    if !s.sleep_timer_available() {
        return;
    }
    if matches!(choice, SleepTimerChoice::EndOfTrack) && !s.sleep_timer_end_available() {
        return;
    }
    // Acceptance is synchronous; the countdown snapshot arrives from the
    // playback worker later. Do not wait on it to restore keyboard focus.
    if s.set_sleep_timer(choice) {
        tx.announce(
            s.preferences.language.tr("Sleep timer set", "Temporizador activado"),
            LiveRegion::Polite,
        );
        close(s, tx);
    }
}

fn preset(s: &State, key: &str, minutes: u8) -> El {
    let unit = s.preferences.language.tr("minutes", "minutos");
    let text = col().center().gap(1.)
        .child(label(minutes.to_string(), 17., 730., PRIMARY).font_features([(*b"tnum", 1)]))
        .child(label(unit, 11., 530., MUTED));
    button(key, &format!("{minutes} {unit}"), text, move |s, tx| {
        choose(s, tx, SleepTimerChoice::Minutes(minutes));
    }).h(54.).grow(1.).min_w(44.)
}

fn placement(
    width: f32,
    height: f32,
    inset: f32,
    phone: bool,
    desired: f32,
    orbit_anchor: Option<(f32, f32)>,
) -> (f32, f32, f32, f32) {
    let lane = (width - inset * 2.).max(1.);
    let w = if phone { lane } else { lane.min(360.) };
    let (orbit_w, orbit_y) = orbit_anchor.unwrap_or((w, height - inset));
    let desktop_bottom = orbit_y - 9.;
    let bottom = if !phone && desktop_bottom - inset >= desired {
        desktop_bottom
    } else {
        height - inset
    };
    let h = (bottom - inset).max(1.).min(desired);
    let x = if phone {
        (width - w) * 0.5
    } else {
        ((width + orbit_w) * 0.5 - w).clamp(inset, (width - inset - w).max(inset))
    };
    (x, (bottom - h).max(0.), w, h)
}

pub(crate) fn overlay(
    s: &State,
    width: f32,
    height: f32,
    inset: f32,
    solid: bool,
    orbit_anchor: Option<(f32, f32)>,
) -> Option<(Option<El>, El)> {
    if !s.sleep_timer_open || !s.sleep_timer_available() {
        return None;
    }

    let l = s.preferences.language;
    let title = l.tr("Sleep timer", "Temporizador");
    let phone = width < navigation::PHONE_MAX_WIDTH;
    let view = s.sleep_timer_view();
    let active = matches!(view, TimerView::Countdown(_) | TimerView::EndOfTrack);
    let end_available = s.sleep_timer_end_available();
    let desired = if active { 252. } else { 259. + if end_available { 50. } else { 0. } };
    let (x, y, w, h) = placement(width, height, inset, phone, desired, orbit_anchor);
    let mut panel = col().key("sleep-timer-panel").role("dialog").label(title)
        .size(w, h).gap(6.).padding(12.)
        .transition(Transition::offset(0., if phone { 12. } else { 5. }).combined(Transition::opacity()))
        .transition_motion(motion::fade(0.19), Anim::INSTANT);
    if phone {
        panel = panel.child(row().w_full().center().child(
            el().size(32., 3.).radius(3.).fill(c(LILAC).alpha(0.43)).inert(),
        ));
    }
    let heading_size = if w < 245. { 18. } else { 23. };
    panel = panel.child(row().w_full().center_y().gap(8.)
        .child(moon())
        .child(display(title, heading_size).grow(1.).min_w(0.).truncate_fade())
        .child(button(
            CLOSE, l.tr("Close sleep timer", "Cerrar temporizador"),
            label("×", 19., 550., PRIMARY), close,
        ).w(44.).h(44.)));

    let mut body = col().w_full().min_h(0.).grow(1.).gap(7.)
        .key("sleep-timer-options").scroll(ScrollSpec::default());
    if active {
        let (caption, metric, size) = match view {
            TimerView::Countdown(seconds) => (
                l.tr("TIME UNTIL PAUSE", "TIEMPO HASTA LA PAUSA"), timestamp(seconds), 42.,
            ),
            _ => (
                l.tr("PAUSES AT", "SE PAUSA AL"), l.tr("End of this track", "Fin de esta pista").to_owned(), 24.,
            ),
        };
        let cancel = l.tr("Cancel timer", "Cancelar temporizador");
        body = body.child(col().w_full().center().py(10.).min_h(86.).gap(3.)
            .child(label(metric, size, 730., ACCENT).font_features([(*b"tnum", 1)]).truncate_fade())
            .child(kicker(caption, LILAC).truncate_fade()))
            .child(button("sleep-timer-cancel", cancel, label(cancel, 13., 700., PRIMARY), |s, tx| {
                s.cancel_sleep_timer();
                tx.announce(
                    s.preferences.language.tr("Sleep timer canceled", "Temporizador cancelado"),
                    LiveRegion::Polite,
                );
                close(s, tx);
            }).w_full().h(44.))
            .child(label(
                l.tr("Canceling doesn’t change playback.", "Cancelar no cambia la reproducción."),
                11., 540., MUTED,
            ).wrap());
    } else {
        let finished = matches!(view, TimerView::Finished);
        let (subtitle, tone) = if finished {
            (l.tr("Timer ended · Paused", "Temporizador terminado · En pausa"), ACCENT)
        } else {
            (l.tr("Pauses this player. No alarm.", "Pausa este reproductor. Sin alarma."), MUTED)
        };
        body = body.child(label(subtitle, 12., 580., tone).wrap())
            .child(el().w_full().h(1.).shrink_by(0.).fill(c(EDGE)))
            .child(row().w_full().gap(7.)
                .child(preset(s, "sleep-timer-15", 15))
                .child(preset(s, "sleep-timer-30", 30)))
            .child(row().w_full().gap(7.)
                .child(preset(s, "sleep-timer-45", 45))
                .child(preset(s, "sleep-timer-60", 60)));
        if end_available {
            let end = l.tr("End of this track", "Fin de esta pista");
            body = body.child(button("sleep-timer-end", end, row().w_full().center_y().gap(6.)
                .child(label(end, 13., 690., PRIMARY).grow(1.).min_w(0.).truncate_fade())
                .child(label("›", 19., 600., LILAC)), |s, tx| {
                    choose(s, tx, SleepTimerChoice::EndOfTrack);
                }).w_full().h(44.).px(10.));
        }
        body = body.child(label(
            l.tr("Pick a duration to start.", "Elige una duración para empezar."),
            11., 540., MUTED,
        ).wrap());
    }
    let panel = smoky_glass(panel.child(body), 17., phone || solid)
        .absolute(x, y).raise().modal_tx(true, close);
    let backdrop = phone.then(|| {
        el().key("sleep-timer-backdrop").size(width, height).absolute(0., 0.)
            .fill(c(BG).alpha(0.59)).raise()
    });
    Some((backdrop, panel))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remaining_label_supports_sixty_minute_preset() {
        assert_eq!(timestamp(3600), "60:00");
        assert_eq!(timestamp(1799), "29:59");
        assert_eq!(timestamp(2), "00:02");
    }

    #[test]
    fn desktop_anchors_and_phone_sheet_fits_zoomed_logical_window() {
        assert_eq!(
            placement(1440., 900., 16., false, 309., Some((464., 816.))),
            (592., 498., 360., 309.),
        );
        let (x, y, w, h) = placement(320. / 1.3, 320. / 1.3, 10., true, 309., None);
        assert!(x >= 9.99 && y >= 9.99 && x + w <= 320. / 1.3 && y + h <= 320. / 1.3);
    }
}
