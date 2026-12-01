//! **Patina Studio** visual design system & theme (`docs/studio-design/tokens.json` & `README.md`).
//!
//! Provides `PATINA_DARK` (oxidized copper `#DA8A52` & verdigris `#3DBEA3` on deep obsidian slate)
//! and `PATINA_LIGHT` (warm studio stone & verdigris), tuned for WCAG `>= 4.5:1` text contrast,
//! `>= 3:1` control borders, `15 px` body typography, and `2 px` high-visibility focus rings.

use std::sync::Arc;

use egui::{
    Color32, ColorImage, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Pos2,
    Rect, RichText, Sense, Shadow, Stroke, Style, TextStyle, Theme, Ui, Visuals,
    style::HandleShape, vec2,
};

use crate::state::StudioTheme;

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// One theme's colour tokens (`docs/studio-design/design-system.md`).
#[derive(Clone, Copy, Debug)]
pub struct PatinaPalette {
    /// Outer window / titlebar / statusbar background.
    pub bg_app: Color32,
    /// Map stage canvas background behind the map bounds.
    pub bg_canvas: Color32,
    /// Side panel & document header background.
    pub bg_panel: Color32,
    /// Raised card & button surface.
    pub bg_raised: Color32,
    /// Sunken input / code / well surface.
    pub bg_sunken: Color32,
    /// Modal / popover / floating tooltip surface.
    pub bg_overlay: Color32,
    /// Hovered control background.
    pub bg_hover: Color32,
    /// Pressed control background.
    pub bg_pressed: Color32,
    /// Active / selected row or card fill.
    pub bg_selected: Color32,
    /// Subtle structural divider.
    pub border_subtle: Color32,
    /// Standard card/panel border.
    pub border_default: Color32,
    /// High-contrast `>= 3:1` interactive control border.
    pub border_control: Color32,
    /// Primary readable text (`>= 4.5:1`).
    pub text_primary: Color32,
    /// Secondary label text.
    pub text_secondary: Color32,
    /// Muted metadata / keycap text.
    pub text_tertiary: Color32,
    /// Disabled control text.
    pub text_disabled: Color32,
    /// Dark/light label on solid verdigris accent fills.
    pub text_on_accent: Color32,
    /// Dark/light label on solid copper Play fills.
    pub text_on_copper: Color32,
    /// Signature verdigris editing accent.
    pub accent: Color32,
    /// Readable verdigris accent text.
    pub accent_text: Color32,
    /// Signature warm copper Play-mode accent.
    pub copper: Color32,
    /// Readable copper text.
    pub copper_text: Color32,
    /// Validation clean / success green.
    pub success: Color32,
    /// Validation / dirty warning amber.
    pub warning: Color32,
    /// Validation / error coral-red.
    pub error: Color32,
    /// Informational sky-blue.
    pub info: Color32,
    /// `2 px` keyboard focus ring colour.
    pub focus: Color32,
    /// Text selection highlight fill.
    pub selection: Color32,
    /// Window / popover drop shadow colour.
    pub shadow: Color32,
}

/// Patina Studio Dark palette (`tokens.json`).
pub const PATINA_DARK: PatinaPalette = PatinaPalette {
    bg_app: rgb(0x131617),
    bg_canvas: rgb(0x0E1011),
    bg_panel: rgb(0x1A1E20),
    bg_raised: rgb(0x22272A),
    bg_sunken: rgb(0x121517),
    bg_overlay: rgb(0x2A3033),
    bg_hover: rgb(0x2B3236),
    bg_pressed: rgb(0x343C40),
    bg_selected: rgb(0x183D37),
    border_subtle: rgb(0x252B2E),
    border_default: rgb(0x343B3F),
    border_control: rgb(0x65727A),
    text_primary: rgb(0xECEFEF),
    text_secondary: rgb(0xB4BDC0),
    text_tertiary: rgb(0x919CA0),
    text_disabled: rgb(0x5C666A),
    text_on_accent: rgb(0x08201B),
    text_on_copper: rgb(0x1D0E05),
    accent: rgb(0x3DBEA3),
    accent_text: rgb(0x62D5BC),
    copper: rgb(0xDA8A52),
    copper_text: rgb(0xEBA477),
    success: rgb(0x5CC777),
    warning: rgb(0xEDB548),
    error: rgb(0xF2705F),
    info: rgb(0x68B2F2),
    focus: rgb(0x9BEBD8),
    selection: rgb(0x235A50),
    shadow: Color32::from_black_alpha(115),
};

/// Patina Studio Light palette (`tokens.json`).
pub const PATINA_LIGHT: PatinaPalette = PatinaPalette {
    bg_app: rgb(0xE4E8E8),
    bg_canvas: rgb(0xCDD4D5),
    bg_panel: rgb(0xF6F7F7),
    bg_raised: rgb(0xFFFFFF),
    bg_sunken: rgb(0xFFFFFF),
    bg_overlay: rgb(0xFFFFFF),
    bg_hover: rgb(0xE9EDED),
    bg_pressed: rgb(0xDCE2E3),
    bg_selected: rgb(0xD3EEE7),
    border_subtle: rgb(0xE3E7E8),
    border_default: rgb(0xD0D6D8),
    border_control: rgb(0x7E8A91),
    text_primary: rgb(0x192022),
    text_secondary: rgb(0x465258),
    text_tertiary: rgb(0x5B686E),
    text_disabled: rgb(0x9EA8AC),
    text_on_accent: rgb(0xFFFFFF),
    text_on_copper: rgb(0xFFFFFF),
    accent: rgb(0x157C6A),
    accent_text: rgb(0x11705F),
    copper: rgb(0xB0561F),
    copper_text: rgb(0x9E4C1A),
    success: rgb(0x26803E),
    warning: rgb(0x9A6200),
    error: rgb(0xC2362B),
    info: rgb(0x2466B5),
    focus: rgb(0x0B6E5E),
    selection: rgb(0xBFE6DC),
    shadow: Color32::from_black_alpha(46),
};

/// Signature verdigris patina accent (`#3DBEA3`).
pub const PATINA_TEAL: Color32 = PATINA_DARK.accent;
/// Warm oxidized copper highlight (`#DA8A52`).
pub const PATINA_BRONZE: Color32 = PATINA_DARK.copper;
/// Clean emerald status accent (`#5CC777`).
pub const PLAY_EMERALD: Color32 = PATINA_DARK.success;
/// High-visibility coral error colour (`#F2705F`).
pub const ALERT_CORAL: Color32 = PATINA_DARK.error;
/// Amber warning badge colour (`#EDB548`).
pub const WARN_AMBER: Color32 = PATINA_DARK.warning;

/// Returns the active `PatinaPalette` for `theme`.
pub const fn palette_for(theme: StudioTheme) -> &'static PatinaPalette {
    match theme {
        StudioTheme::PatinaDark => &PATINA_DARK,
        StudioTheme::PatinaLight => &PATINA_LIGHT,
    }
}

/// Builds the `egui::Visuals` for Patina Studio's dark or light theme.
pub fn patina_theme(theme: StudioTheme) -> Visuals {
    let p = palette_for(theme);
    let mut v = match theme {
        StudioTheme::PatinaDark => Visuals::dark(),
        StudioTheme::PatinaLight => Visuals::light(),
    };
    let r_sm = CornerRadius::same(5);
    let r_md = CornerRadius::same(7);
    let r_lg = CornerRadius::same(10);

    v.panel_fill = p.bg_panel;
    v.window_fill = p.bg_overlay;
    v.extreme_bg_color = p.bg_sunken;
    v.text_edit_bg_color = Some(p.bg_sunken);
    v.code_bg_color = p.bg_sunken;
    v.faint_bg_color = p.bg_raised;
    v.window_stroke = Stroke::new(1.0, p.border_default);
    v.window_corner_radius = r_lg;
    v.menu_corner_radius = r_md;
    v.window_shadow = Shadow {
        offset: [0, 12],
        blur: 32,
        spread: 0,
        color: p.shadow,
    };
    v.popup_shadow = Shadow {
        offset: [0, 4],
        blur: 12,
        spread: 0,
        color: p.shadow,
    };

    v.override_text_color = None;
    v.weak_text_color = Some(p.text_tertiary);
    v.hyperlink_color = p.accent_text;
    v.warn_fg_color = p.warning;
    v.error_fg_color = p.error;
    v.selection.bg_fill = p.selection;
    v.selection.stroke = Stroke::new(1.0, p.text_primary);
    v.text_cursor.stroke = Stroke::new(2.0, p.accent_text);

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.bg_panel;
    w.noninteractive.weak_bg_fill = p.bg_panel;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.border_subtle);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text_secondary);
    w.noninteractive.corner_radius = r_sm;

    w.inactive.bg_fill = p.bg_raised;
    w.inactive.weak_bg_fill = p.bg_raised;
    w.inactive.bg_stroke = Stroke::new(1.0, p.border_default);
    w.inactive.fg_stroke = Stroke::new(1.0, p.text_primary);
    w.inactive.corner_radius = r_md;
    w.inactive.expansion = 0.0;

    w.hovered.bg_fill = p.bg_hover;
    w.hovered.weak_bg_fill = p.bg_hover;
    w.hovered.bg_stroke = Stroke::new(1.0, p.border_control);
    w.hovered.fg_stroke = Stroke::new(1.5, p.text_primary);
    w.hovered.corner_radius = r_md;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = p.bg_pressed;
    w.active.weak_bg_fill = p.bg_pressed;
    w.active.bg_stroke = Stroke::new(2.0, p.focus);
    w.active.fg_stroke = Stroke::new(1.5, p.text_primary);
    w.active.corner_radius = r_md;
    w.active.expansion = 0.0;

    w.open.bg_fill = p.bg_raised;
    w.open.weak_bg_fill = p.bg_raised;
    w.open.bg_stroke = Stroke::new(1.0, p.border_control);
    w.open.fg_stroke = Stroke::new(1.0, p.text_primary);
    w.open.corner_radius = r_md;

    v.button_frame = true;
    v.collapsing_header_frame = false;
    v.indent_has_left_vline = true;
    v.striped = false;
    v.slider_trailing_fill = true;
    v.handle_shape = HandleShape::Circle;
    v.disabled_alpha = 0.5;
    v
}

/// Full `egui::Style`: visuals plus Patina type scale (`20 / 15 / 14 / 13 / 14`) and `4/8 px` spacing.
pub fn patina_style(theme: StudioTheme) -> Style {
    let mut s = Style {
        visuals: patina_theme(theme),
        ..Style::default()
    };
    s.text_styles = [
        (
            TextStyle::Heading,
            FontId::new(20.0, FontFamily::Proportional),
        ),
        (TextStyle::Body, FontId::new(15.0, FontFamily::Proportional)),
        (
            TextStyle::Button,
            FontId::new(14.0, FontFamily::Proportional),
        ),
        (
            TextStyle::Small,
            FontId::new(13.0, FontFamily::Proportional),
        ),
        (
            TextStyle::Monospace,
            FontId::new(13.5, FontFamily::Monospace),
        ),
    ]
    .into();
    let sp = &mut s.spacing;
    sp.item_spacing = vec2(8.0, 7.0);
    sp.button_padding = vec2(10.0, 5.0);
    sp.window_margin = Margin::same(16);
    sp.menu_margin = Margin::same(4);
    sp.indent = 16.0;
    sp.interact_size = vec2(30.0, 30.0);
    sp.slider_width = 140.0;
    sp.slider_rail_height = 4.0;
    sp.combo_height = 280.0;
    sp.icon_width = 18.0;
    sp.icon_width_inner = 10.0;
    sp.icon_spacing = 8.0;
    sp.tooltip_width = 340.0;
    sp.menu_spacing = 4.0;
    s.interaction.tooltip_delay = 0.35;
    s
}

/// Registers both Patina styles (`Dark` & `Light`) and activates `theme`.
pub fn apply_studio_theme(ctx: &egui::Context, theme: StudioTheme) {
    ctx.set_style_of(Theme::Dark, patina_style(StudioTheme::PatinaDark));
    ctx.set_style_of(Theme::Light, patina_style(StudioTheme::PatinaLight));
    ctx.set_theme(match theme {
        StudioTheme::PatinaDark => Theme::Dark,
        StudioTheme::PatinaLight => Theme::Light,
    });
}

/// Draws the `2 px` offset focus ring (`3 px` expansion + `bg_app` contrast gap) around controls when keyboard-focused.
pub fn paint_focus_ring(ui: &egui::Ui, response: &egui::Response, theme: StudioTheme) {
    let focused = response.has_focus() || ui.ctx().memory(|m| m.focused() == Some(response.id));
    if focused {
        let p = palette_for(theme);
        ui.painter().rect_stroke(
            response.rect.expand(1.5),
            CornerRadius::same(8),
            Stroke::new(2.0, p.bg_app),
            egui::StrokeKind::Outside,
        );
        ui.painter().rect_stroke(
            response.rect.expand(3.5),
            CornerRadius::same(9),
            Stroke::new(2.0, p.focus),
            egui::StrokeKind::Outside,
        );
    }
}

// ---------------- OFL Fonts (`Inter` + `JetBrains Mono`) & Icon Atlas v2 (`T-25`) ----------------

const INTER_REGULAR_TTF: &[u8] =
    include_bytes!("../../../docs/studio-design/fonts/Inter-Regular.ttf");
const INTER_SEMIBOLD_TTF: &[u8] =
    include_bytes!("../../../docs/studio-design/fonts/Inter-SemiBold.ttf");
const JETBRAINS_MONO_TTF: &[u8] =
    include_bytes!("../../../docs/studio-design/fonts/JetBrainsMono-Regular.ttf");
const ICON_ATLAS_2X_PNG: &[u8] =
    include_bytes!("../../../docs/studio-design/icons/atlas/icons@2x.png");

/// Named `egui::FontFamily` key for `Inter-SemiBold` (`600` weight titles & section headers).
pub const INTER_SEMIBOLD_FAMILY: &str = "InterSemiBold";

/// Installs OFL `Inter` (Regular + SemiBold) and `JetBrains Mono` into `ctx` while retaining
/// `egui`'s built-in symbol fallbacks.
pub fn install_studio_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "Inter-Regular".to_owned(),
        Arc::new(FontData::from_static(INTER_REGULAR_TTF)),
    );
    fonts.font_data.insert(
        "Inter-SemiBold".to_owned(),
        Arc::new(FontData::from_static(INTER_SEMIBOLD_TTF)),
    );
    fonts.font_data.insert(
        "JetBrainsMono-Regular".to_owned(),
        Arc::new(FontData::from_static(JETBRAINS_MONO_TTF)),
    );

    if let Some(prop) = fonts.families.get_mut(&FontFamily::Proportional) {
        prop.insert(0, "Inter-Regular".to_owned());
    }
    if let Some(mono) = fonts.families.get_mut(&FontFamily::Monospace) {
        mono.insert(0, "JetBrainsMono-Regular".to_owned());
    }

    let mut semibold_chain = vec!["Inter-SemiBold".to_owned(), "Inter-Regular".to_owned()];
    if let Some(prop) = fonts.families.get(&FontFamily::Proportional) {
        for f in prop {
            if !semibold_chain.contains(f) {
                semibold_chain.push(f.clone());
            }
        }
    }
    fonts.families.insert(
        FontFamily::Name(INTER_SEMIBOLD_FAMILY.into()),
        semibold_chain,
    );

    ctx.set_fonts(fonts);
}

/// Formats `text` using `Inter-SemiBold` (`600` weight) at `size` px (`design-system.md` type scale).
pub fn semibold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(FontId::new(
        size,
        FontFamily::Name(INTER_SEMIBOLD_FAMILY.into()),
    ))
}

/// Append-only icon indices matching `docs/studio-design/icons/atlas/icons.json` (v2, 16 cols, 48 px pitch).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum StudioIcon {
    Select = 0,
    Move = 1,
    Brush = 2,
    Eraser = 3,
    Fill = 4,
    Layers = 5,
    Tiles = 6,
    Place = 7,
    Inspector = 8,
    Play = 9,
    Stop = 10,
    Pause = 11,
    Undo = 12,
    Redo = 13,
    Save = 14,
    Problems = 15,
    Search = 16,
    Settings = 17,
    Folder = 18,
    File = 19,
    Image = 20,
    Sound = 21,
    Script = 22,
    Prefab = 23,
    Grid = 24,
    Eye = 25,
    EyeOff = 26,
    Lock = 27,
    Plus = 28,
    Chevron = 29,
    Help = 30,
    CommandPalette = 31,
    ArrowLeft = 32,
    Book = 33,
    Bug = 34,
    Camera = 35,
    Cards = 36,
    Character = 37,
    Check = 38,
    ChevronRight = 39,
    Clock = 40,
    Close = 41,
    Code = 42,
    Collision = 43,
    Console = 44,
    Copy = 45,
    Decor = 46,
    Error = 47,
    External = 48,
    FocusView = 49,
    Ground = 50,
    History = 51,
    Info = 52,
    Keyboard = 53,
    Lightbulb = 54,
    Map = 55,
    Menu = 56,
    Minus = 57,
    Moon = 58,
    More = 59,
    Pin = 60,
    Profiler = 61,
    Sparkle = 62,
    Success = 63,
    Sun = 64,
    Unlock = 65,
    Warning = 66,
    ZoomIn = 67,
    ZoomOut = 68,
    Link = 69,
}

impl StudioIcon {
    /// UV rectangle inside `icons@2x.png` (`768 × 240`, `40×40` icon on `48 px` pitch with `4 px` padding).
    pub const fn uv_rect(self) -> Rect {
        let idx = self as u32;
        let col = idx % 16;
        let row = idx / 16;
        let x = (col * 48 + 4) as f32;
        let y = (row * 48 + 4) as f32;
        Rect::from_min_max(
            Pos2::new(x / 768.0, y / 240.0),
            Pos2::new((x + 40.0) / 768.0, (y + 40.0) / 240.0),
        )
    }
}

/// Decodes `docs/studio-design/icons/atlas/icons@2x.png` (straight-alpha white RGBA) into an `egui::ColorImage`.
pub fn load_icon_atlas_image() -> ColorImage {
    let decoder = png::Decoder::new(std::io::Cursor::new(ICON_ATLAS_2X_PNG));
    let mut reader = decoder
        .read_info()
        .expect("Valid embedded icons@2x.png header");
    let mut buf = vec![0u8; reader.output_buffer_size().unwrap_or(768 * 240 * 4)];
    let info = reader
        .next_frame(&mut buf)
        .expect("Valid embedded icons@2x.png pixels");
    let bytes = &buf[..info.buffer_size()];
    let mut rgba = Vec::with_capacity((info.width * info.height * 4) as usize);
    match info.color_type {
        png::ColorType::Rgba => rgba.extend_from_slice(bytes),
        png::ColorType::GrayscaleAlpha => {
            for px in bytes.as_chunks::<2>().0 {
                rgba.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
        }
        png::ColorType::Rgb => {
            for px in bytes.as_chunks::<3>().0 {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        _ => {
            rgba.resize((info.width * info.height * 4) as usize, 255);
        }
    }
    ColorImage::from_rgba_unmultiplied([info.width as usize, info.height as usize], &rgba)
}

/// Allocates and paints a tinted `size × size` icon from `icons@2x.png`.
pub fn draw_studio_icon(
    ui: &mut Ui,
    icon_tex: Option<egui::TextureId>,
    icon: StudioIcon,
    size: f32,
    tint: Color32,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    if let Some(tex_id) = icon_tex {
        ui.painter().image(tex_id, rect, icon.uv_rect(), tint);
    }
}

/// Paints a tinted `StudioIcon` centered inside an existing `rect`.
pub fn paint_studio_icon_in(
    ui: &Ui,
    icon_tex: Option<egui::TextureId>,
    rect: Rect,
    icon: StudioIcon,
    size: f32,
    tint: Color32,
) {
    if let Some(tex_id) = icon_tex {
        let dst = Rect::from_center_size(rect.center(), vec2(size, size));
        ui.painter().image(tex_id, dst, icon.uv_rect(), tint);
    }
}
