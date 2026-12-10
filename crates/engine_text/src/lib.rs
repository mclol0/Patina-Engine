#![forbid(unsafe_code)]
//! Bitmap text for pixel-art games: AngelCode BMFont (`.fnt` text format) and fixed-grid fonts,
//! colour-span markup, word wrapping, alignment, kerning, a 1 px drop-shadow style, glyph quads
//! at whole-pixel positions, and a [`Typewriter`] reveal with per-character callbacks.
//!
//! # Drawing
//!
//! Text is drawn as sprites through `engine_render`:
//! - in the UI layer, [`Font::push_ui_quads`] appends `UiQuad`s (UI pixels) that a UI crate puts
//!   in the frame's `ExtractedUi` list;
//! - in the world, a [`Text2d`] component is extracted into `ExtractedSprites` by
//!   [`TextPlugin`].
//!
//! Every glyph lands on a whole pixel (layout is integer-only), so text is exactly as crisp as
//! the font art at any integer scale. Fonts should be white so the colour tint and the shadow
//! colour are exact.
//!
//! # Example
//!
//! ```
//! use engine_text::{BmFont, LayoutOptions, TextAlign, TextSpan, layout_text};
//!
//! let fnt = "common lineHeight=8 base=6 pages=1\n\
//!            page id=0 file=\"font.png\"\n\
//!            char id=72 x=0 y=0 width=4 height=6 xadvance=5\n\
//!            char id=105 x=4 y=0 width=1 height=6 xadvance=2";
//! let font = BmFont::parse(fnt).unwrap();
//! let options = LayoutOptions { max_width: Some(20), align: TextAlign::Center, ..Default::default() };
//! let layout = layout_text(&font, &[TextSpan::plain("Hi")], &options);
//! assert_eq!(layout.lines[0].width, 7);
//! assert_eq!(layout.glyphs[0].position.x, 6); // (20 - 7) / 2
//! ```

mod bmfont;
mod draw;
#[cfg(feature = "modern-text")]
pub mod modern;
#[cfg(feature = "modern-text")]
pub mod modern_atlas;
pub use engine_core::message::StringKey;

#[cfg(feature = "i18n")]
pub mod i18n;
mod layout;
mod typewriter;

pub use bmfont::{BmFont, FixedGridFont, FontCommon, FontError, FontInfo, Glyph};
pub use draw::{Font, Fonts, Text2d, TextDrawStyle, TextPlugin, TextShadow, extract_text2d};
pub use layout::{
    LaidGlyph, LayoutOptions, TextAlign, TextLayout, TextLine, TextSpan, layout_text, measure_text,
    parse_markup, plain_text,
};
pub use typewriter::{TypedChar, Typewriter, TypewriterConfig};
