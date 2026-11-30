//! The data-driven [`UiTheme`]: images, colours, fonts, text styles, 9-slices, panels,
//! buttons, bars, rings, icons, the focus style, spacing, touch sizes, the pointer sprite and
//! layout breakpoints, loaded from JSON.

use std::collections::HashMap;
use std::fmt;

use engine_assets::{AssetServer, Handle, ImageAsset};
use engine_core::Color;
use engine_render::SpriteRect;
use engine_text::Fonts;
use glam::{IVec2, UVec2};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::geometry::Insets;
use crate::nine_slice::SliceMode;

/// Why a theme could not be loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThemeError {
    /// Invalid JSON or a field of the wrong type.
    Json(String),
    /// An `extends` chain refers to a missing style or loops.
    Extends(String),
}

impl fmt::Display for ThemeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(e) => write!(f, "UI theme JSON: {e}"),
            Self::Extends(e) => write!(f, "UI theme extends: {e}"),
        }
    }
}

impl std::error::Error for ThemeError {}

/// A text style: font (with an optional large-text variant), colour, shadow and spacing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextStyle {
    /// Font name in `engine_text::Fonts`.
    pub font: String,
    /// Font used when `UiSettings::large_text` is on.
    pub large_font: Option<String>,
    /// Text colour (`#hex` or a theme colour name).
    pub color: String,
    /// Drop-shadow colour; `None` for no shadow.
    pub shadow: Option<String>,
    /// Shadow offset in font pixels (default `[1, 1]`).
    pub shadow_offset: [i32; 2],
    /// Extra pixels between lines.
    pub line_spacing: i32,
    /// Extra pixels between characters.
    pub letter_spacing: i32,
    /// Integer text scale.
    pub scale: u32,
    /// Integer text scale when `UiSettings::large_text` is on (default: `scale`).
    pub large_scale: Option<u32>,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font: "default".to_owned(),
            large_font: None,
            color: "#ffffff".to_owned(),
            shadow: None,
            shadow_offset: [1, 1],
            line_spacing: 0,
            letter_spacing: 0,
            scale: 1,
            large_scale: None,
        }
    }
}

/// A 9-slice frame inside a theme image.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NineSliceStyle {
    /// Theme image name.
    pub image: String,
    /// `[x, y, width, height]` inside the image (default: the whole image).
    pub rect: Option<[u32; 4]>,
    /// Corner sizes.
    pub border: Insets,
    /// How the four edges fill their length.
    pub edges: SliceMode,
    /// How the centre fills (`hidden` for a hollow frame).
    pub center: SliceMode,
}

impl Default for NineSliceStyle {
    fn default() -> Self {
        Self {
            image: String::new(),
            rect: None,
            border: Insets::all(4),
            edges: SliceMode::Stretch,
            center: SliceMode::Stretch,
        }
    }
}

/// A panel: an optional solid fill, an optional 9-slice and the content padding.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelStyle {
    /// 9-slice name.
    pub slice: Option<String>,
    /// Solid fill colour drawn under the slice (or alone).
    pub color: Option<String>,
    /// Tint multiplied with the slice (one white frame, many coloured panels).
    pub tint: Option<String>,
    /// Padding added to the node's own padding.
    pub padding: Insets,
}

/// A button: a 9-slice and tint per state, text colours and the pressed offset.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ButtonStyle {
    /// 9-slice when idle.
    pub normal: Option<String>,
    /// 9-slice under the mouse (default: `normal`).
    pub hover: Option<String>,
    /// 9-slice when focused (default: `hover`, then `normal`).
    pub focused: Option<String>,
    /// 9-slice while pressed (default: `focused`).
    pub pressed: Option<String>,
    /// 9-slice when disabled (default: `normal`).
    pub disabled: Option<String>,
    /// Tint for every state.
    pub tint: Option<String>,
    /// Tint under the mouse / when focused (default: `tint`).
    pub hover_tint: Option<String>,
    /// Tint while pressed (default: `hover_tint`).
    pub pressed_tint: Option<String>,
    /// Tint when disabled (default: `tint`).
    pub disabled_tint: Option<String>,
    /// Text style for labels inside the button that have no explicit colour.
    pub text_style: Option<String>,
    /// Text colour inherited by labels inside the button.
    pub text_color: Option<String>,
    /// Inherited text colour when disabled.
    pub disabled_text_color: Option<String>,
    /// Content shift while pressed, in UI pixels.
    pub pressed_offset: [i32; 2],
    /// Padding added to the node's own padding.
    pub padding: Insets,
}

/// Fill colour used while the bar's ratio is at or below `below`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FillThreshold {
    /// Upper bound of the ratio in `[0, 1]`.
    pub below: f32,
    /// Colour.
    pub color: String,
}

/// A progress bar: track, fill colours by threshold, highlight row and segments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BarStyle {
    /// Track 9-slice.
    pub track: Option<String>,
    /// Solid track colour.
    pub track_color: Option<String>,
    /// Fill area inside the node rectangle.
    pub fill_inset: Insets,
    /// Default fill colour.
    pub fill_color: String,
    /// Colours for low ratios (the smallest matching `below` wins).
    pub fill_colors: Vec<FillThreshold>,
    /// Colour of the fill's top pixel row.
    pub fill_highlight: Option<String>,
    /// Number of segments (`0` = continuous).
    pub segments: u32,
    /// Pixels between segments.
    pub segment_gap: u32,
    /// Colour of the empty part of each segment.
    pub empty_color: Option<String>,
    /// Height used when the node's height is `Auto`.
    pub height: u32,
}

impl Default for BarStyle {
    fn default() -> Self {
        Self {
            track: None,
            track_color: None,
            fill_inset: Insets::ZERO,
            fill_color: "#ffffff".to_owned(),
            fill_colors: Vec::new(),
            fill_highlight: None,
            segments: 0,
            segment_gap: 1,
            empty_color: None,
            height: 4,
        }
    }
}

/// A ring or gauge drawn from a sheet of frames (frame `0` empty, last frame full).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RingStyle {
    /// Theme image name.
    pub image: String,
    /// Top-left of frame `0` in the image.
    pub origin: [u32; 2],
    /// Frame size.
    pub frame_size: [u32; 2],
    /// Number of frames.
    pub frames: u32,
    /// Frames per row.
    pub columns: u32,
}

impl Default for RingStyle {
    fn default() -> Self {
        Self {
            image: String::new(),
            origin: [0, 0],
            frame_size: [16, 16],
            frames: 1,
            columns: 16,
        }
    }
}

impl RingStyle {
    /// Source rectangle of `frame`.
    pub fn frame_rect(&self, frame: u32) -> SpriteRect {
        let columns = self.columns.max(1);
        let frame = frame.min(self.frames.saturating_sub(1));
        SpriteRect::new(
            self.origin[0] + (frame % columns) * self.frame_size[0],
            self.origin[1] + (frame / columns) * self.frame_size[1],
            self.frame_size[0],
            self.frame_size[1],
        )
    }
}

/// An icon: a region of a theme image.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct IconStyle {
    /// Theme image name.
    pub image: String,
    /// `[x, y, width, height]` (default: the whole image).
    pub rect: Option<[u32; 4]>,
}

/// How the focused widget is outlined (always visible; the pulse respects reduced motion).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FocusStyle {
    /// Outline colour.
    pub color: String,
    /// Second colour the outline pulses to (`None` = steady).
    pub alt_color: Option<String>,
    /// Outline thickness in UI pixels.
    pub width: u32,
    /// Distance from the widget's edge (positive = outside).
    pub offset: i32,
    /// Pulse frequency in Hz, clamped to `0..=2` (photosensitivity, request #19).
    pub pulse_hz: f32,
    /// A 9-slice frame drawn instead of plain lines.
    pub slice: Option<String>,
    /// When non-zero, only corner brackets of this length are drawn.
    pub corner_length: u32,
}

impl Default for FocusStyle {
    fn default() -> Self {
        Self {
            color: "#ffd84a".to_owned(),
            alt_color: None,
            width: 1,
            offset: 1,
            pulse_hz: 0.0,
            slice: None,
            corner_length: 0,
        }
    }
}

/// Touch rules.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TouchStyle {
    /// Minimum hit target in CSS pixels (default `44`).
    pub min_target_css_px: f32,
}

impl Default for TouchStyle {
    fn default() -> Self {
        Self {
            min_target_css_px: 44.0,
        }
    }
}

/// The mouse pointer sprite, drawn at the UI scale.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CursorStyle {
    /// Icon name.
    pub icon: String,
    /// Pixel of the icon at the pointer position.
    pub hotspot: [i32; 2],
}

/// A named layout breakpoint by UI canvas size.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Breakpoint {
    /// Name reported by [`UiTheme::breakpoint`].
    pub name: String,
    /// Applies when the canvas is at most this wide.
    pub max_width: Option<u32>,
    /// Applies when the canvas is at most this tall.
    pub max_height: Option<u32>,
}

/// A complete UI skin. Load it with [`UiTheme::from_json`], then call [`UiTheme::prepare`] to
/// load its images (and register procedural ones with [`UiTheme::set_image`]).
///
/// Every style section (`text_styles`, `slices`, `panels`, `buttons`, `bars`, `rings`,
/// `icons`) accepts `"extends": "<other style>"` to inherit missing fields. Colours are
/// `#rrggbb`, `#rrggbbaa` or a name from `colors`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UiTheme {
    /// Image name to asset path; an empty path means "registered at runtime".
    pub images: HashMap<String, String>,
    /// Named colours.
    pub colors: HashMap<String, String>,
    /// Font name to `.fnt` path; fonts may also be registered directly in `Fonts`.
    pub fonts: HashMap<String, String>,
    /// Text styles.
    pub text_styles: HashMap<String, TextStyle>,
    /// 9-slice frames.
    pub slices: HashMap<String, NineSliceStyle>,
    /// Panel styles.
    pub panels: HashMap<String, PanelStyle>,
    /// Button styles.
    pub buttons: HashMap<String, ButtonStyle>,
    /// Progress bar styles.
    pub bars: HashMap<String, BarStyle>,
    /// Ring / gauge styles.
    pub rings: HashMap<String, RingStyle>,
    /// Icons.
    pub icons: HashMap<String, IconStyle>,
    /// Focus outline.
    pub focus: FocusStyle,
    /// Named spacing values.
    pub spacing: HashMap<String, i32>,
    /// Touch rules.
    pub touch: TouchStyle,
    /// Optional pointer sprite.
    pub cursor: Option<CursorStyle>,
    /// Optional colour drawn over the whole canvas under each pushed modal.
    pub modal_dim: Option<String>,
    /// Layout breakpoints, first match wins.
    pub breakpoints: Vec<Breakpoint>,
    #[serde(skip)]
    handles: HashMap<String, Handle<ImageAsset>>,
    #[serde(skip)]
    white: Option<Handle<ImageAsset>>,
}

const STYLE_SECTIONS: [&str; 7] = [
    "text_styles",
    "slices",
    "panels",
    "buttons",
    "bars",
    "rings",
    "icons",
];

impl UiTheme {
    /// Parses a theme, resolving `extends` inside every style section.
    pub fn from_json(json: &str) -> Result<Self, ThemeError> {
        let mut value: Value =
            serde_json::from_str(json).map_err(|e| ThemeError::Json(e.to_string()))?;
        if let Some(root) = value.as_object_mut() {
            for section in STYLE_SECTIONS {
                if let Some(Value::Object(styles)) = root.get_mut(section) {
                    resolve_extends(styles, section)?;
                }
            }
        }
        serde_json::from_value(value).map_err(|e| ThemeError::Json(e.to_string()))
    }

    /// Loads every image with a path (once), registers the white pixel used for solid fills
    /// and outlines, and starts loading fonts with a path into `fonts` (if given).
    pub fn prepare(&mut self, assets: &mut AssetServer, fonts: Option<&mut Fonts>) {
        for (name, path) in &self.images {
            if !path.is_empty() && !self.handles.contains_key(name) {
                self.handles.insert(name.clone(), assets.load_image(path));
            }
        }
        if self.white.is_none() {
            self.white = Some(assets.insert(ImageAsset::solid(1, 1, [255; 4])));
        }
        if let Some(fonts) = fonts {
            for (name, path) in &self.fonts {
                if !path.is_empty() && !fonts.contains(name) {
                    fonts.load(name.clone(), path, assets);
                }
            }
        }
    }

    /// Registers (or replaces) the image called `name` (procedural or preloaded art).
    pub fn set_image(&mut self, name: impl Into<String>, image: Handle<ImageAsset>) {
        self.handles.insert(name.into(), image);
    }

    /// Sets the 1×1 white image used for solid fills (normally created by `prepare`).
    pub fn set_white_pixel(&mut self, image: Handle<ImageAsset>) {
        self.white = Some(image);
    }

    /// The image called `name`.
    pub fn image(&self, name: &str) -> Option<&Handle<ImageAsset>> {
        self.handles.get(name)
    }

    /// The 1×1 white image, once `prepare` (or `set_white_pixel`) ran.
    pub fn white_pixel(&self) -> Option<&Handle<ImageAsset>> {
        self.white.as_ref()
    }

    /// Resolves `#hex` or a colour name (names may point at another name once).
    pub fn color(&self, value: &str) -> Option<Color> {
        if value.starts_with('#') {
            return Color::from_hex(value);
        }
        let named = self.colors.get(value)?;
        if named.starts_with('#') {
            Color::from_hex(named)
        } else {
            self.colors.get(named).and_then(|v| Color::from_hex(v))
        }
    }

    /// The text style called `name`.
    pub fn text_style(&self, name: &str) -> Option<&TextStyle> {
        self.text_styles.get(name)
    }

    /// A named spacing value (`0` when missing).
    pub fn spacing(&self, name: &str) -> i32 {
        self.spacing.get(name).copied().unwrap_or(0)
    }

    /// The first breakpoint whose limits the canvas `size` fits in.
    pub fn breakpoint(&self, size: UVec2) -> Option<&str> {
        self.breakpoints
            .iter()
            .find(|b| {
                b.max_width.is_none_or(|w| size.x <= w) && b.max_height.is_none_or(|h| size.y <= h)
            })
            .map(|b| b.name.as_str())
    }

    /// Image and source rectangle of the 9-slice `name` (`assets` resolves a missing rect).
    pub fn slice_source(
        &self,
        name: &str,
        assets: Option<&AssetServer>,
    ) -> Option<(&NineSliceStyle, Handle<ImageAsset>, SpriteRect)> {
        let slice = self.slices.get(name)?;
        let image = self.handles.get(&slice.image)?;
        let rect = resolve_rect(slice.rect, image, assets)?;
        Some((slice, image.clone(), rect))
    }

    /// Image and source rectangle of the icon `name`.
    pub fn icon_source(
        &self,
        name: &str,
        assets: Option<&AssetServer>,
    ) -> Option<(Handle<ImageAsset>, SpriteRect)> {
        let icon = self.icons.get(name)?;
        let image = self.handles.get(&icon.image)?;
        let rect = resolve_rect(icon.rect, image, assets)?;
        Some((image.clone(), rect))
    }

    /// Hotspot of the pointer sprite.
    pub fn cursor_hotspot(&self) -> IVec2 {
        self.cursor
            .as_ref()
            .map_or(IVec2::ZERO, |c| IVec2::from(c.hotspot))
    }
}

fn resolve_rect(
    rect: Option<[u32; 4]>,
    image: &Handle<ImageAsset>,
    assets: Option<&AssetServer>,
) -> Option<SpriteRect> {
    match rect {
        Some([x, y, w, h]) => Some(SpriteRect::new(x, y, w, h)),
        None => assets
            .and_then(|a| a.get(image))
            .map(|i| SpriteRect::new(0, 0, i.width, i.height)),
    }
}

/// Copies the fields of each style's `extends` chain into it (own fields win).
fn resolve_extends(
    styles: &mut serde_json::Map<String, Value>,
    section: &str,
) -> Result<(), ThemeError> {
    let names: Vec<String> = styles.keys().cloned().collect();
    for name in names {
        let mut merged = serde_json::Map::new();
        let mut current = name.clone();
        let mut depth = 0;
        loop {
            let Some(Value::Object(style)) = styles.get(&current) else {
                return Err(ThemeError::Extends(format!(
                    "{section}.{name}: unknown style `{current}`"
                )));
            };
            for (k, v) in style {
                if k != "extends" && !merged.contains_key(k) {
                    merged.insert(k.clone(), v.clone());
                }
            }
            match style.get("extends").and_then(Value::as_str) {
                Some(parent) => {
                    depth += 1;
                    if depth > 16 {
                        return Err(ThemeError::Extends(format!(
                            "{section}.{name}: `extends` loops"
                        )));
                    }
                    current = parent.to_owned();
                }
                None => break,
            }
        }
        styles.insert(name, Value::Object(merged));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const THEME: &str = r##"{
        "images": { "skin": "", "sheet": "ui/sheet.png" },
        "colors": { "ink": "#2b2836", "text": "ink", "teal": "#3aa597" },
        "text_styles": {
            "body": { "font": "body", "color": "text", "shadow": "#00000040" },
            "big": { "extends": "body", "scale": 2, "large_font": "body_large" }
        },
        "slices": { "panel": { "image": "skin", "rect": [0, 0, 24, 24], "border": 8, "edges": "tile" } },
        "panels": { "card": { "slice": "panel", "padding": [6, 4] } },
        "buttons": {
            "base": { "normal": "panel", "pressed_offset": [0, 1], "text_color": "ink" },
            "red": { "extends": "base", "tint": "#e9806e" }
        },
        "bars": { "hp": { "fill_color": "teal", "fill_colors": [{ "below": 0.2, "color": "#d9534f" }], "segments": 0 } },
        "rings": { "level": { "image": "skin", "origin": [0, 24], "frame_size": [20, 20], "frames": 13, "columns": 8 } },
        "icons": { "fire": { "image": "skin", "rect": [24, 0, 12, 12] } },
        "focus": { "color": "#ffd84a", "width": 1, "offset": 2, "pulse_hz": 9 },
        "spacing": { "s": 4 },
        "breakpoints": [ { "name": "compact", "max_width": 480 } ]
    }"##;

    #[test]
    fn parses_resolves_extends_colours_and_rects() {
        let mut theme = UiTheme::from_json(THEME).unwrap();
        assert_eq!(theme.color("text"), Color::from_hex("#2b2836"));
        assert_eq!(theme.color("#ff0000"), Color::from_hex("#ff0000"));
        assert_eq!(theme.color("nope"), None);
        let big = theme.text_style("big").unwrap();
        assert_eq!((big.font.as_str(), big.scale), ("body", 2));
        assert_eq!(big.shadow.as_deref(), Some("#00000040"));
        let red = &theme.buttons["red"];
        assert_eq!(red.normal.as_deref(), Some("panel"));
        assert_eq!(red.pressed_offset, [0, 1]);
        assert_eq!(red.tint.as_deref(), Some("#e9806e"));
        assert_eq!(theme.panels["card"].padding, Insets::hv(6, 4));
        assert_eq!(theme.slices["panel"].edges, SliceMode::Tile);
        assert_eq!(theme.slices["panel"].border, Insets::all(8));
        assert_eq!(
            theme.rings["level"].frame_rect(9),
            SpriteRect::new(20, 44, 20, 20)
        );
        assert_eq!(theme.spacing("s"), 4);
        assert_eq!(theme.breakpoint(UVec2::new(480, 270)), Some("compact"));
        assert_eq!(theme.breakpoint(UVec2::new(640, 360)), None);

        let mut assets = AssetServer::new("");
        let skin = assets.insert(ImageAsset::solid(64, 64, [255; 4]));
        theme.set_image("skin", skin);
        theme.prepare(&mut assets, None);
        assert!(theme.white_pixel().is_some());
        assert!(theme.image("sheet").is_some()); // load started
        let (_, _, rect) = theme.slice_source("panel", Some(&assets)).unwrap();
        assert_eq!(rect, SpriteRect::new(0, 0, 24, 24));
        assert_eq!(
            theme.icon_source("fire", None).unwrap().1,
            SpriteRect::new(24, 0, 12, 12)
        );
    }

    #[test]
    fn extends_errors_are_reported() {
        let missing = r#"{ "panels": { "a": { "extends": "b" } } }"#;
        assert!(matches!(
            UiTheme::from_json(missing),
            Err(ThemeError::Extends(_))
        ));
        let looped = r#"{ "panels": { "a": { "extends": "b" }, "b": { "extends": "a" } } }"#;
        assert!(matches!(
            UiTheme::from_json(looped),
            Err(ThemeError::Extends(_))
        ));
        assert!(matches!(
            UiTheme::from_json("{ nope"),
            Err(ThemeError::Json(_))
        ));
    }
}
