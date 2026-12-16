//! Current-occurrence playback speed controls for supported on-device audio.
use crate::{
    local_audio::PlaybackRate,
    motion, navigation,
    signal_deck::{panel_surface, UTILITY_ACTIVE, UTILITY_HOVER, UTILITY_SURFACE},
    state::State,
    view::{ACCENT, BG, MUTED, PRIMARY, c, display, feedback, label, LINE},
};
use rune::{Anim, El, ScrollSpec, Transition, Tx, col, el, row};

const TOGGLE: &str = "playback-rate-toggle";
const CLOSE: &str = "playback-rate-close";
const PANEL: &str = "playback-rate-panel";
// A 2px focus ring with a 2px offset must clear the scroller's clip.
const FOCUS_GUTTER: f32 = 5.;
const OPTIONS: [(PlaybackRate, &str, &str); 6] = [
    (PlaybackRate::X075, "playback-rate-075", "0.75×"),
    (PlaybackRate::X100, "playback-rate-100", "1×"),
    (PlaybackRate::X125, "playback-rate-125", "1.25×"),
    (PlaybackRate::X150, "playback-rate-150", "1.5×"),
    (PlaybackRate::X175, "playback-rate-175", "1.75×"),
    (PlaybackRate::X200, "playback-rate-200", "2×"),
];

/// Freeze the origin of the opened dialog so a late press cannot edit a new
/// track, including a repeated occurrence of the exact same file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Scope {
    profile: String,
    occurrence: (u64, u64),
}

impl Scope {
    fn current(s: &State) -> Self {
        Self {
            profile: s.profiles.active().id.clone(),
            occurrence: s.local_audio.track_key(),
        }
    }

    fn matches(&self, s: &State) -> bool {
        self.profile == s.profiles.active().id
            && self.occurrence == s.local_audio.track_key()
    }
}

pub(crate) fn available(s: &State) -> bool {
    s.is_on_device_route() && s.local_audio.snapshot().playback_rate_eligible
}

fn open(s: &State) -> bool {
    available(s) && s.playback_rate_open.as_ref().is_some_and(|scope| scope.matches(s))
}

pub(crate) fn poll(s: &mut State) -> bool {
    if s.playback_rate_open.is_some() && !open(s) {
        s.playback_rate_open = None;
        return true;
    }
    false
}

fn close(s: &mut State, tx: &mut Tx) {
    s.playback_rate_open = None;
    if available(s) {
        tx.focus(TOGGLE, true);
    }
}

pub(crate) fn dismiss(s: &mut State, tx: &mut Tx) -> bool {
    if s.playback_rate_open.is_none() {
        return false;
    }
    close(s, tx);
    true
}

fn rate_text(rate: PlaybackRate) -> &'static str {
    OPTIONS.iter().find(|(r, _, _)| *r == rate).map_or("1×", |(_, _, label)| *label)
}

fn button(key: &str, accessible: &str, text: &str, active: bool, action: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    feedback(el().key(key).role("button").label(accessible)
        .focusable(true).press_on_return().min_w(44.).min_h(44.).h(44.).px(6.).center()
        .radius(10.)
        .fill(c(if active { UTILITY_ACTIVE } else { UTILITY_SURFACE }))
        .hover(c(UTILITY_HOVER))
        .border(1., c(if active { ACCENT } else { LINE }))
        .motion(motion::PAINT)
        .child(label(text, 13., 740., PRIMARY).font_features([(*b"tnum", 1)]))
        .on_press(action))
}

pub(crate) fn control(s: &State) -> El {
    let l = s.preferences.language;
    let selected = s.local_audio.snapshot().playback_rate;
    let title = l.tr("Playback speed", "Velocidad de reproducción");
    let ratio = rate_text(selected);
    let accessible = format!("{title}, {ratio}");
    let scope = Scope::current(s);
    button(TOGGLE, &accessible, ratio, selected != PlaybackRate::X100, move |s, tx| {
        if !available(s) || !scope.matches(s) || dismiss(s, tx) {
            return;
        }
        s.bookmarks_ui.open = false;
        s.sleep_timer_open = false;
        s.queue_panel_open = false;
        s.row_menu = None;
        s.shortcuts_open = false;
        s.playback_rate_open = Some(scope.clone());
        tx.focus(CLOSE, true);
    }).expanded(open(s)).help(title).help_above().shrink_by(0.)
}

fn geometry(
    width: f32, height: f32, inset: f32, phone: bool,
    orbit_anchor: (f32, f32),
) -> (f32, f32, f32, f32, usize) {
    let lane = (width - inset * 2.).max(1.);
    let w = if phone { lane } else { lane.min(428.) };
    let columns = if w < 298. { 2 } else { 3 };
    // Reserve a short second explanatory line at 1× too, to avoid jumping
    // when the worker acknowledges a newly-selected rate.
    let note_allowance = if w < 280. { 80. } else { 62. };
    let h_target = 88. + (6 / columns) as f32 * 50. + note_allowance;
    let by = orbit_anchor.1 - 8.;
    let bottom = if by >= inset + h_target { by } else { height - inset };
    let h = h_target.min((bottom - inset).max(1.));
    ((width - w) * 0.5, (bottom - h).max(0.), w, h, columns)
}

pub(crate) fn overlay(
    s: &State, width: f32, height: f32, inset: f32, solid: bool,
    orbit_anchor: Option<(f32, f32)>,
) -> Option<(Option<El>, El)> {
    let anchor = orbit_anchor?;
    if !open(s) {
        return None;
    }
    let l = s.preferences.language;
    let selected = s.local_audio.snapshot().playback_rate;
    let standard_note = selected != PlaybackRate::X100;
    let title = l.tr("Playback speed", "Velocidad de reproducción");
    let phone = width < navigation::PHONE_MAX_WIDTH;
    let (x, y, w, h, columns) = geometry(width, height, inset, phone, anchor);
    let mut panel = col().key(PANEL).role("dialog").label(title)
        .size(w, h).gap(6.).padding(12.)
        .transition(Transition::offset(0., if phone { 10. } else { 5. }).combined(Transition::opacity()))
        .transition_motion(motion::fade(0.19), Anim::INSTANT);
    if phone {
        panel = panel.child(row().w_full().center().child(
            el().size(32., 3.).radius(3.).fill(c(ACCENT).alpha(0.44)).inert(),
        ));
    }
    panel = panel.child(row().key("playback-rate-heading").w_full().center_y().gap(6.)
        .child(display(title, if w < 280. { 19. } else { 23. }).grow(1.).min_w(0.).wrap())
        .child(button(CLOSE, l.tr("Close playback speed", "Cerrar velocidad de reproducción"), "×", false, close).w(44.).shrink_by(0.)));

    let mut body = col().key("playback-rate-options").w_full().grow(1.).min_h(0.).gap(6.)
        .px(FOCUS_GUTTER)
        .scroll(ScrollSpec::default())
        .child(label(
            l.tr("Keep voices at their natural pitch.", "Mantiene el tono natural de las voces."),
            11., 560., MUTED,
        ).wrap().shrink_by(0.));
    // Keep all six options under one keyed parent. Switching columns while
    // resizing then moves buttons without replacing the focused option.
    let cell_width = ((w - 24. - 2. * FOCUS_GUTTER - (columns - 1) as f32 * 6.)
        / columns as f32)
        .max(44.);
    let mut options = el().key("playback-rate-grid").w_full()
        .h((OPTIONS.len() / columns) as f32 * 50. - 6.).shrink_by(0.);
    for (i, (rate, key, ratio)) in OPTIONS.into_iter().enumerate() {
        let active = rate == selected;
        let accessible = if active {
            format!("{ratio}, {}", l.tr("current speed", "velocidad actual"))
        } else {
            ratio.to_owned()
        };
        // Selection feedback follows the worker's acknowledged snapshot.
        options = options.child(button(key, &accessible, ratio, active, move |s, _| {
            if open(s) {
                s.local_audio.set_playback_rate(rate);
            }
        }).w(cell_width).a11y_selected(active).absolute(
            (i % columns) as f32 * (cell_width + 6.), (i / columns) as f32 * 50.,
        ));
    }
    body = body.child(options).child(label(
        l.tr("This track only. Next track returns to 1×.", "Solo esta pista. La siguiente vuelve a 1×."),
        11., 590., PRIMARY,
    ).wrap().shrink_by(0.));
    if standard_note {
        body = body.child(label(
            l.tr("Uses Standard track transitions at this speed.", "Usa transiciones Estándar a esta velocidad."),
            11., 530., MUTED,
        ).wrap().shrink_by(0.));
    }
    let panel = panel_surface(panel.child(body), 16., phone || solid)
        .absolute(x, y).raise().modal_tx(true, close);
    let backdrop = phone.then(|| {
        el().key("playback-rate-backdrop").size(width, height).absolute(0., 0.)
            .fill(c(BG).alpha(0.58)).raise()
    });
    Some((backdrop, panel))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phone_grid_wraps_and_fits_at_max_zoom() {
        let width = 320. / 1.3;
        let height = 568. / 1.3;
        let (x, y, w, h, columns) = geometry(width, height, 13., true, (220., 288.));
        assert_eq!(columns, 2);
        assert!(x >= 12.99 && y >= 12.99 && x + w < width && y + h < height);
        assert!(w >= 2. * 44. + 6. + 24. + 2. * FOCUS_GUTTER);
    }

    #[test]
    fn desktop_popup_anchors_above_orbit_with_three_columns() {
        let (_, y, w, h, columns) = geometry(1140., 690., 22., false, (464., 580.));
        assert_eq!(w, 428.);
        assert_eq!(columns, 3);
        assert_eq!(y + h, 572.);
    }
}
