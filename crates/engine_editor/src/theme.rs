//! **Patina Studio** visual themes (`PatinaDark` — oxidized bronze & verdigris teal on warm
//! obsidian slate — and `PatinaLight` — warm studio parchment & verdigris), tuned for `>= 4.5:1`
//! body text contrast and comfortable `15 px` logical reading size (`docs/design/studio-workspace.md`).

use egui::{Color32, CornerRadius, FontFamily, FontId, Stroke, Style, TextStyle, Theme, Visuals};

use crate::state::StudioTheme;

/// Signature verdigris patina accent colour (`#2EC4A6`).
pub const PATINA_TEAL: Color32 = Color32::from_rgb(46, 196, 166);
/// Warm oxidized bronze highlight (`#D99B52`).
pub const PATINA_BRONZE: Color32 = Color32::from_rgb(217, 155, 82);
/// Crisp emerald Play-Mode accent (`#34D399`).
pub const PLAY_EMERALD: Color32 = Color32::from_rgb(52, 211, 153);
/// High-visibility coral error colour (`#F87171`).
pub const ALERT_CORAL: Color32 = Color32::from_rgb(248, 113, 113);
/// Amber warning badge colour (`#FBBF24`).
pub const WARN_AMBER: Color32 = Color32::from_rgb(251, 191, 36);

/// Applies `theme` to `ctx` with `15 px` body text, distinct monospace coordinates, and clear focus borders.
pub fn apply_studio_theme(ctx: &egui::Context, theme: StudioTheme) {
    let egui_theme = match theme {
        StudioTheme::PatinaDark => Theme::Dark,
        StudioTheme::PatinaLight => Theme::Light,
    };
    ctx.set_theme(egui_theme);

    let mut style: Style = (*ctx.style_of(egui_theme)).clone();

    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.window_margin = egui::Margin::same(12);
    style.spacing.indent = 14.0;

    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(18.0, FontFamily::Proportional),
    );
    style
        .text_styles
        .insert(TextStyle::Body, FontId::new(15.0, FontFamily::Proportional));
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(14.5, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Small,
        FontId::new(12.5, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new(13.5, FontFamily::Monospace),
    );

    let mut visuals = match theme {
        StudioTheme::PatinaDark => {
            let mut v = Visuals::dark();
            v.panel_fill = Color32::from_rgb(22, 26, 33);
            v.window_fill = Color32::from_rgb(26, 31, 40);
            v.extreme_bg_color = Color32::from_rgb(14, 17, 23);
            v.faint_bg_color = Color32::from_rgb(31, 37, 47);
            v.code_bg_color = Color32::from_rgb(18, 22, 29);
            v.override_text_color = Some(Color32::from_rgb(235, 240, 247));

            v.widgets.noninteractive.bg_fill = Color32::from_rgb(28, 34, 44);
            v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(56, 67, 84));
            v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, Color32::from_rgb(224, 232, 242));

            v.widgets.inactive.bg_fill = Color32::from_rgb(35, 43, 56);
            v.widgets.inactive.weak_bg_fill = Color32::from_rgb(31, 38, 50);
            v.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(66, 78, 98));
            v.widgets.inactive.fg_stroke = Stroke::new(1.0, Color32::from_rgb(232, 238, 246));

            v.widgets.hovered.bg_fill = Color32::from_rgb(44, 58, 74);
            v.widgets.hovered.weak_bg_fill = Color32::from_rgb(40, 52, 68);
            v.widgets.hovered.bg_stroke = Stroke::new(1.5, PATINA_TEAL);
            v.widgets.hovered.fg_stroke = Stroke::new(1.5, Color32::WHITE);

            v.widgets.active.bg_fill = Color32::from_rgb(28, 114, 98);
            v.widgets.active.weak_bg_fill = Color32::from_rgb(28, 114, 98);
            v.widgets.active.bg_stroke = Stroke::new(1.5, PATINA_TEAL);
            v.widgets.active.fg_stroke = Stroke::new(1.5, Color32::WHITE);

            v.selection.bg_fill = Color32::from_rgb(30, 126, 108);
            v.selection.stroke = Stroke::new(1.5, Color32::from_rgb(240, 253, 250));
            v.window_stroke = Stroke::new(1.0, Color32::from_rgb(64, 76, 96));
            v
        }
        StudioTheme::PatinaLight => {
            let mut v = Visuals::light();
            v.panel_fill = Color32::from_rgb(244, 241, 234);
            v.window_fill = Color32::from_rgb(250, 248, 243);
            v.extreme_bg_color = Color32::from_rgb(255, 255, 255);
            v.faint_bg_color = Color32::from_rgb(235, 231, 222);
            v.override_text_color = Some(Color32::from_rgb(24, 30, 38));
            v.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(158, 152, 140));
            v.widgets.hovered.bg_stroke = Stroke::new(1.5, Color32::from_rgb(20, 128, 108));
            v.selection.bg_fill = Color32::from_rgb(24, 134, 114);
            v.selection.stroke = Stroke::new(1.5, Color32::WHITE);
            v
        }
    };

    let radius = CornerRadius::same(5);
    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.widgets.noninteractive.corner_radius = radius;
    visuals.widgets.inactive.corner_radius = radius;
    visuals.widgets.hovered.corner_radius = radius;
    visuals.widgets.active.corner_radius = radius;
    visuals.widgets.open.corner_radius = radius;

    style.visuals = visuals;
    ctx.set_style_of(egui_theme, style);
}
