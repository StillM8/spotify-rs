//! Spotify-inspired dark theme.

use eframe::egui::{self, Color32, FontFamily, FontId, TextStyle};

pub const BG: Color32 = Color32::from_rgb(0x12, 0x12, 0x12);
pub const SIDEBAR: Color32 = Color32::from_rgb(0x00, 0x00, 0x00);
pub const PANEL: Color32 = Color32::from_rgb(0x18, 0x18, 0x18);
pub const PLAYER: Color32 = Color32::from_rgb(0x0a, 0x0a, 0x0a);
pub const BORDER: Color32 = Color32::from_rgb(0x2a, 0x2a, 0x2a);
pub const TEXT: Color32 = Color32::from_rgb(0xf2, 0xf2, 0xf2);
pub const MUTED: Color32 = Color32::from_rgb(0xa7, 0xa7, 0xa7);
pub const ACCENT: Color32 = Color32::from_rgb(0x1d, 0xb9, 0x54);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(0x1e, 0xd7, 0x60);
pub const DANGER: Color32 = Color32::from_rgb(0xe9, 0x4c, 0x4c);
pub const INPUT_BG: Color32 = Color32::from_rgb(0x1f, 0x1f, 0x1f);

pub const ART_PALETTE: [Color32; 8] = [
    Color32::from_rgb(0x2d, 0x4f, 0x7c),
    Color32::from_rgb(0x7c, 0x2d, 0x4f),
    Color32::from_rgb(0x2d, 0x7c, 0x5a),
    Color32::from_rgb(0x7c, 0x5a, 0x2d),
    Color32::from_rgb(0x5a, 0x2d, 0x7c),
    Color32::from_rgb(0x2d, 0x6f, 0x7c),
    Color32::from_rgb(0x7c, 0x3d, 0x2d),
    Color32::from_rgb(0x3d, 0x7c, 0x2d),
];

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.all_styles_mut(|style| {
        let mut visuals = egui::Visuals::dark();

        visuals.panel_fill = BG;
        visuals.window_fill = PANEL;
        visuals.extreme_bg_color = INPUT_BG;
        visuals.faint_bg_color = PANEL;
        visuals.override_text_color = Some(TEXT);
        visuals.hyperlink_color = ACCENT;
        visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(0x1d, 0xb9, 0x54, 90);
        visuals.selection.stroke = egui::Stroke::new(1.0, ACCENT);

        visuals.widgets.noninteractive.bg_fill = PANEL;
        visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, BORDER);

        visuals.widgets.inactive.weak_bg_fill = PANEL;
        visuals.widgets.inactive.bg_fill = PANEL;
        visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, TEXT);

        visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x2c, 0x2c, 0x2c);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(0x2c, 0x2c, 0x2c);
        visuals.widgets.hovered.bg_stroke =
            egui::Stroke::new(1.0, Color32::from_rgb(0x3a, 0x3a, 0x3a));

        visuals.widgets.active.weak_bg_fill = Color32::from_rgb(0x38, 0x38, 0x38);
        visuals.widgets.active.bg_fill = Color32::from_rgb(0x38, 0x38, 0x38);

        style.visuals = visuals;
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);

        style
            .text_styles
            .insert(TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
        style.text_styles.insert(
            TextStyle::Button,
            FontId::new(13.0, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Heading,
            FontId::new(22.0, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Small,
            FontId::new(11.0, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Monospace,
            FontId::new(13.0, FontFamily::Monospace),
        );
    });
}
