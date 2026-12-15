//! Native Stillwave motion tokens derived from the D3 Motion Pro interaction presets.
//! Physical movement retains velocity when retargeted. Color and opacity never bounce.
use rune::{Anim, Curve, Easing, El, Spring, Transition};

pub const FOLLOW: Spring = Spring::from_omega_zeta(30.0, 50.0 / 60.0);
pub const SETTLE: Spring = Spring::from_omega_zeta(16.733_2, 22.0 / (2.0 * 16.733_2));
pub const SOFT: Spring = Spring::from_omega_zeta(16.124_516, 24.0 / (2.0 * 16.124_516));
pub const LEAD: Spring = Spring::from_omega_zeta(24.899_8, 36.0 / (2.0 * 24.899_8));
pub const TRAIL: Spring = Spring::from_omega_zeta(13.784_049, 19.0 / (2.0 * 13.784_049));
pub const POP: Spring = Spring::from_omega_zeta(22.803_509, 16.0 / (2.0 * 22.803_509));
pub const PAINT: Spring = Spring::from_omega_zeta(20.493_902, 1.0);

// Sampled D3 soft(p), normalized to [0, 1]. Dense initial and final samples keep
// color/opacity changes smooth without the overshoot used on tiny physical controls.
const SOFT_STOPS: &[[f32; 2]] = &[
    [0.000000, 0.000000],
    [0.031250, 0.020859],
    [0.062500, 0.072408],
    [0.093750, 0.141783],
    [0.125000, 0.219989],
    [0.156250, 0.300877],
    [0.187500, 0.380374],
    [0.218750, 0.455905],
    [0.250000, 0.525959],
    [0.281250, 0.589772],
    [0.312500, 0.647093],
    [0.343750, 0.698009],
    [0.375000, 0.742825],
    [0.406250, 0.781971],
    [0.437500, 0.815947],
    [0.468750, 0.845272],
    [0.500000, 0.870462],
    [0.531250, 0.892010],
    [0.562500, 0.910375],
    [0.593750, 0.925976],
    [0.625000, 0.939190],
    [0.656250, 0.950353],
    [0.687500, 0.959760],
    [0.718750, 0.967671],
    [0.750000, 0.974311],
    [0.781250, 0.979873],
    [0.812500, 0.984525],
    [0.843750, 0.988409],
    [0.875000, 0.991648],
    [0.906250, 0.994346],
    [0.937500, 0.996589],
    [0.968750, 0.998453],
    [1.000000, 1.000000],
];
const SOFT_EASE: Easing = Easing::Piecewise(SOFT_STOPS);

pub const fn fade(seconds: f32) -> Curve {
    Curve::tween(seconds, SOFT_EASE)
}

pub fn feedback(el: El) -> El {
    el.hover_motion(fade(0.16), fade(0.14))
        .press_motion(FOLLOW, SETTLE)
        .press_scale(0.975)
        .press_offset(0., 0.65)
        .press_brightness(0.94)
}

pub fn reveal(el: El, x: f32, y: f32, seconds: f32) -> El {
    el.transition(Transition::offset(x, y).combined(Transition::opacity()))
        .transition_motion(fade(seconds), fade(0.12))
        .enter_in_instant()
}

pub const fn nested_radius(parent: f32, padding: f32) -> f32 {
    if parent - padding < 4. {
        4.
    } else {
        parent - padding
    }
}

/// Keep both shapes on one fixed-size layer; neither changes target size or moves the title.
pub fn swap_glyph(first: El, second: El, show_second: bool) -> El {
    rune::el()
        .size(18., 18.)
        .child(
            first
                .key("glyph-a")
                .absolute(0., 0.)
                .opacity(if show_second { 0. } else { 1. })
                .opacity_motion(fade(0.15)),
        )
        .child(
            second
                .key("glyph-b")
                .absolute(0., 0.)
                .opacity(if show_second { 1. } else { 0. })
                .opacity_motion(fade(0.15)),
        )
}

/// Follow a live drag directly; settle when a keyboard/controller changes the value.
pub fn scrub_motion(dragging: bool) -> Anim {
    if dragging {
        Anim::INSTANT
    } else {
        SETTLE.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paint_curve_is_monotonic_and_endpoints_are_exact() {
        assert!(SOFT_EASE.is_monotonic_unit());
        assert_eq!(SOFT_EASE.eval(0.), 0.);
        assert_eq!(SOFT_EASE.eval(1.), 1.);
        assert!(SOFT_EASE.eval(0.5) > 0.8);
    }

    #[test]
    fn native_presets_preserve_d3_physics() {
        for (value, k, d) in [
            (FOLLOW, 900., 50.),
            (SETTLE, 280., 22.),
            (SOFT, 260., 24.),
            (LEAD, 620., 36.),
            (TRAIL, 190., 19.),
            (POP, 520., 16.),
        ] {
            let reference = Spring::from_stiffness_damping(k, d, 1.);
            assert!((value.duration - reference.duration).abs() < 0.00001);
            assert!((value.bounce - reference.bounce).abs() < 0.00001);
        }
        assert_eq!(nested_radius(24., 8.), 16.);
        assert_eq!(nested_radius(6., 8.), 4.);
    }
}
