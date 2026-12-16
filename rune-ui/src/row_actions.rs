//! Playback rows share an accessible, in-flow action menu across pointer types.
use crate::motion;
use crate::{
    state::State,
    view::{ACCENT, CARD, HOVER, LINE, MUTED, PRIMARY, c, feedback, label, orbit_icon},
};
use rune::{El, col, el, row};

pub fn icon(
    key: impl Into<String>,
    title: impl Into<String>,
    symbol: &str,
    enabled: bool,
    selected: bool,
    apply: impl Fn(&mut State) + 'static,
) -> El {
    let title = title.into();
    feedback(
        el().key(key.into())
            .role("button")
            .label(title.clone())
            .help(title)
            .focusable(enabled)
            .press_on_return()
            .focus_ring(1.5, 1., c(ACCENT))
            .disabled(!enabled)
            .size(44., 44.)
            .shrink_by(0.)
            .radius(12.)
            .center()
            .fill(c(if selected { HOVER } else { CARD }).alpha(if enabled { 1. } else { 0.46 }))
            .hover(c(HOVER))
            .child(orbit_icon(
                symbol,
                if selected {
                    ACCENT
                } else if enabled {
                    PRIMARY
                } else {
                    MUTED
                },
            ))
            .on_press(move |s: &mut State| {
                if enabled {
                    apply(s)
                }
            }),
    )
}

/// Keep the action's slot in the row so revealing it never shifts the track title.
pub fn reveal_on_hover(el: El, enabled: bool) -> El {
    if enabled {
        el.group_opacity(0., 1.)
            .group_motion(motion::fade(0.14), motion::fade(0.10))
    } else {
        el
    }
}

pub fn sleeve(
    art: El,
    size: f32,
    key: impl Into<String>,
    title: impl Into<String>,
    symbol: &str,
    enabled: bool,
    active: bool,
    hover_reveal: bool,
    apply: impl Fn(&mut State) + 'static,
) -> El {
    let title = title.into();
    let disc = (size * 0.56).clamp(27., 48.);
    let key = key.into();
    let overlay_key = format!("{key}-glyph");
    feedback(
        el().key(key)
            .role("button")
            .label(title.clone())
            .help(title)
            .focusable(enabled)
            .press_on_return()
            .focus_ring(1.5, 1., c(ACCENT))
            .disabled(!enabled)
            .size(size, size)
            .radius(9.)
            .center()
            .child(art.absolute(0., 0.))
            .child(reveal_on_hover(
                el().key(overlay_key)
                    .size(disc, disc)
                    .radius(disc / 2.)
                    .center()
                    .fill(
                        c(if active { 0xf8eee3 } else { 0x110d0b }).alpha(if active {
                            1.
                        } else {
                            0.83
                        }),
                    )
                    .border(1., c(PRIMARY).alpha(0.23))
                    .child(orbit_icon(symbol, if active { 0x231711 } else { PRIMARY })),
                hover_reveal && !active,
            ))
            .on_press(move |s: &mut State| {
                if enabled {
                    apply(s)
                }
            }),
    )
}

fn toggle(s: &mut State, id: &str) {
    s.row_menu = if s.row_menu.as_deref() == Some(id) {
        None
    } else {
        Some(id.to_owned())
    };
}

/// Adds a keyboard-accessible ellipsis. A right-click or stationary hold anywhere on the row
/// opens the same menu, including when the pointer is over a child control.
pub fn attach(
    s: &State,
    id: String,
    button_key: String,
    title: &str,
    base: El,
    items: Vec<El>,
) -> El {
    let expanded = s.row_menu.as_deref() == Some(&id);
    let secondary = id.clone();
    let touch = id.clone();
    let open = id.clone();
    let container_key = format!("{button_key}-row");
    let base = base
        .hover_group()
        .on_secondary_press(move |s: &mut State, _, _| toggle(s, &secondary))
        .on_long_press(move |s: &mut State, _, _| s.row_menu = Some(touch.clone()))
        .child(
            icon(
                button_key,
                format!("Actions for {title}"),
                "more",
                true,
                expanded,
                move |s| toggle(s, &open),
            )
            .expanded(expanded),
        );
    // Keep the trigger at the same keyed location on open and close so a focused
    // ellipsis is not replaced when the caller reveals the inline panel.
    let wrapper = col().key(container_key).w_full().gap(3.).child(base);
    if !expanded {
        return wrapper;
    }

    let actions = items
        .into_iter()
        .fold(col().w_full().gap(2.), |list, action| list.child(action));
    wrapper.child(motion::reveal(
        col()
            .key("track-actions-panel")
            .w_full()
            .padding(6.)
            .gap(2.)
            .radius(12.)
            .fill(c(CARD))
            .border(1., c(LINE))
            .child(actions),
        0.,
        4.,
        0.16,
    ))
}

pub fn item(
    key: impl Into<String>,
    title: impl Into<String>,
    symbol: &str,
    enabled: bool,
    apply: impl Fn(&mut State) + 'static,
) -> El {
    let title = title.into();
    row()
        .key(key.into())
        .role("button")
        .label(title.clone())
        .focusable(enabled)
        .press_on_return()
        .focus_ring(1.5, 1., c(ACCENT))
        .disabled(!enabled)
        .w_full()
        .min_h(44.)
        .py(5.)
        .px(9.)
        .gap(10.)
        .radius(6.)
        .center_y()
        .hover(c(HOVER))
        .child(orbit_icon(symbol, if enabled { ACCENT } else { MUTED }).shrink_by(0.))
        .child(
            label(title, 12., 640., if enabled { PRIMARY } else { MUTED })
                .grow(1.)
                .min_w(0.)
                .wrap(),
        )
        .on_press(move |s: &mut State| {
            if enabled {
                s.row_menu = None;
                apply(s);
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Cx, Env, Key, KeyEvent, Runtime};

    fn fixture(s: &State, _: &mut Cx<State>) -> El {
        attach(
            s,
            "device-fixture".into(),
            "fixture-actions".into(),
            "A device track",
            row()
                .w_full()
                .center_y()
                .child(label("A device track", 13., 600., PRIMARY).grow(1.)),
            vec![item("fixture-add", "Add to playlist", "add", true, |_| {})],
        )
    }

    #[test]
    fn keyboard_trigger_keeps_focus_while_the_inline_menu_opens_and_closes() {
        let mut rt = Runtime::new(State::new(), fixture, (240., 400.), Env::new(true, 1.0));
        let focused = |rt: &Runtime<State>| {
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("fixture-actions") && e.focused)
        };
        rt.frame(0.);
        rt.key(KeyEvent::from(Key::Tab));
        rt.frame(0.);
        assert!(focused(&rt));

        for expected_open in [true, false] {
            rt.key(KeyEvent::from(Key::Enter));
            rt.key_up(KeyEvent::from(Key::Enter));
            for _ in 0..16 {
                rt.frame(1. / 60.);
            }
            assert_eq!(rt.state.row_menu.is_some(), expected_open);
            assert_eq!(rt.find("fixture-add").is_some(), expected_open);
            assert!(focused(&rt));
        }
    }
}
