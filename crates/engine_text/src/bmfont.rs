//! AngelCode BMFont text-format (`.fnt`) parsing and fixed-grid bitmap fonts.

use std::collections::HashMap;
use std::fmt;

use glam::UVec2;
use serde::{Deserialize, Serialize};

/// The `info` block: how the font was generated.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FontInfo {
    /// Font face name.
    pub face: String,
    /// Size in pixels (negative in some generators when "match char height" was used).
    pub size: i32,
    /// Bold flag.
    pub bold: bool,
    /// Italic flag.
    pub italic: bool,
    /// Whether ids are Unicode code points.
    pub unicode: bool,
    /// Vertical stretch percentage.
    pub stretch_h: u32,
    /// Smoothing flag.
    pub smooth: bool,
    /// Supersampling level.
    pub aa: u32,
    /// Padding around each glyph `[up, right, down, left]`.
    pub padding: [i32; 4],
    /// Spacing between glyphs in the atlas `[horizontal, vertical]`.
    pub spacing: [i32; 2],
    /// Outline thickness.
    pub outline: u32,
}

/// The `common` block: metrics shared by every glyph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FontCommon {
    /// Distance in pixels between the tops of two lines.
    pub line_height: u32,
    /// Pixels from the top of a line to the baseline.
    pub base: u32,
    /// Width of the page textures.
    pub scale_w: u32,
    /// Height of the page textures.
    pub scale_h: u32,
    /// Number of pages.
    pub pages: u32,
    /// Whether channels are packed.
    pub packed: bool,
}

/// One glyph (`char` line): its atlas rectangle and placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Glyph {
    /// Character id (a Unicode code point for Unicode fonts).
    pub id: u32,
    /// Left edge in the page texture.
    pub x: u32,
    /// Top edge in the page texture.
    pub y: u32,
    /// Width in pixels (may be `0` for spaces).
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Horizontal offset from the pen to the glyph's left edge.
    pub x_offset: i32,
    /// Vertical offset from the top of the line to the glyph's top edge.
    pub y_offset: i32,
    /// How far the pen advances after this glyph.
    pub x_advance: i32,
    /// Page texture index.
    pub page: u32,
    /// Channel mask (`15` = all channels).
    pub channel: u32,
}

/// Why a font description could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontError {
    /// The `.fnt` text has no `common` line (or no usable line height).
    MissingCommon,
    /// A `key=value` pair could not be parsed.
    BadValue {
        /// 1-based line number.
        line: usize,
        /// Key name.
        key: String,
        /// Raw value.
        value: String,
    },
    /// The font uses the XML or binary `.fnt` variant, which is not supported.
    UnsupportedFormat(&'static str),
    /// A fixed-grid font description is inconsistent.
    InvalidGrid(String),
}

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingCommon => write!(f, "BMFont: missing `common` line"),
            Self::BadValue { line, key, value } => {
                write!(f, "BMFont line {line}: bad value {value:?} for `{key}`")
            }
            Self::UnsupportedFormat(kind) => {
                write!(
                    f,
                    "BMFont: the {kind} variant is not supported (use the text format)"
                )
            }
            Self::InvalidGrid(reason) => write!(f, "fixed-grid font: {reason}"),
        }
    }
}

impl std::error::Error for FontError {}

/// A parsed bitmap font: metrics, page file names, glyphs and kerning pairs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BmFont {
    /// The `info` block.
    pub info: FontInfo,
    /// The `common` block.
    pub common: FontCommon,
    /// Page file names by page id (relative to the `.fnt` file).
    pub pages: Vec<String>,
    glyphs: HashMap<u32, Glyph>,
    kernings: HashMap<(u32, u32), i32>,
    fallback: Option<u32>,
}

impl BmFont {
    /// Parses the AngelCode BMFont **text** format (`info`, `common`, `page`, `chars`, `char`,
    /// `kernings`, `kerning`). Unknown tags and keys are ignored.
    pub fn parse(text: &str) -> Result<Self, FontError> {
        let trimmed = text.trim_start_matches('\u{feff}').trim_start();
        if trimmed.starts_with('<') {
            return Err(FontError::UnsupportedFormat("XML"));
        }
        if trimmed.as_bytes().starts_with(b"BMF") {
            return Err(FontError::UnsupportedFormat("binary"));
        }
        let mut font = Self::default();
        let mut has_common = false;
        for (index, raw) in trimmed.lines().enumerate() {
            let line = index + 1;
            let mut tokens = tokenize(raw);
            let Some(tag) = tokens.next() else {
                continue;
            };
            let pairs: Vec<(String, String)> = tokens
                .filter_map(|t| t.split_once('=').map(|(k, v)| (k.to_owned(), unquote(v))))
                .collect();
            let get = |key: &str| {
                pairs
                    .iter()
                    .find(|(k, _)| k == key)
                    .map(|(_, v)| v.as_str())
            };
            let int = |key: &str| -> Result<i64, FontError> {
                match get(key) {
                    None => Ok(0),
                    Some(v) => v.trim().parse::<i64>().map_err(|_| FontError::BadValue {
                        line,
                        key: key.to_owned(),
                        value: v.to_owned(),
                    }),
                }
            };
            let list = |key: &str| -> Result<Vec<i32>, FontError> {
                match get(key) {
                    None => Ok(Vec::new()),
                    Some(v) => v
                        .split(',')
                        .map(|p| p.trim().parse::<i32>())
                        .collect::<Result<_, _>>()
                        .map_err(|_| FontError::BadValue {
                            line,
                            key: key.to_owned(),
                            value: v.to_owned(),
                        }),
                }
            };
            match tag.as_str() {
                "info" => {
                    let padding = list("padding")?;
                    let spacing = list("spacing")?;
                    font.info = FontInfo {
                        face: get("face").unwrap_or_default().to_owned(),
                        size: int("size")? as i32,
                        bold: int("bold")? != 0,
                        italic: int("italic")? != 0,
                        unicode: int("unicode")? != 0,
                        stretch_h: int("stretchH")?.max(0) as u32,
                        smooth: int("smooth")? != 0,
                        aa: int("aa")?.max(0) as u32,
                        padding: [0, 1, 2, 3].map(|i| padding.get(i).copied().unwrap_or(0)),
                        spacing: [0, 1].map(|i| spacing.get(i).copied().unwrap_or(0)),
                        outline: int("outline")?.max(0) as u32,
                    };
                }
                "common" => {
                    font.common = FontCommon {
                        line_height: int("lineHeight")?.max(0) as u32,
                        base: int("base")?.max(0) as u32,
                        scale_w: int("scaleW")?.max(0) as u32,
                        scale_h: int("scaleH")?.max(0) as u32,
                        pages: int("pages")?.max(0) as u32,
                        packed: int("packed")? != 0,
                    };
                    has_common = true;
                }
                "page" => {
                    let id = int("id")?.max(0) as usize;
                    let file = get("file").unwrap_or_default().to_owned();
                    if font.pages.len() <= id {
                        font.pages.resize(id + 1, String::new());
                    }
                    font.pages[id] = file;
                }
                "char" => {
                    let glyph = Glyph {
                        id: int("id")?.max(0) as u32,
                        x: int("x")?.max(0) as u32,
                        y: int("y")?.max(0) as u32,
                        width: int("width")?.max(0) as u32,
                        height: int("height")?.max(0) as u32,
                        x_offset: int("xoffset")? as i32,
                        y_offset: int("yoffset")? as i32,
                        x_advance: int("xadvance")? as i32,
                        page: int("page")?.max(0) as u32,
                        channel: int("chnl")?.max(0) as u32,
                    };
                    font.glyphs.insert(glyph.id, glyph);
                }
                "kerning" => {
                    let first = int("first")?.max(0) as u32;
                    let second = int("second")?.max(0) as u32;
                    let amount = int("amount")? as i32;
                    if amount != 0 {
                        font.kernings.insert((first, second), amount);
                    }
                }
                _ => {}
            }
        }
        if !has_common || font.common.line_height == 0 {
            return Err(FontError::MissingCommon);
        }
        font.pick_default_fallback();
        Ok(font)
    }

    /// Builds a font from a uniform grid of glyph cells (see [`FixedGridFont`]).
    pub fn fixed_grid(spec: &FixedGridFont) -> Result<Self, FontError> {
        if spec.cell_size.x == 0 || spec.cell_size.y == 0 || spec.columns == 0 {
            return Err(FontError::InvalidGrid(
                "cell size and column count must be non-zero".into(),
            ));
        }
        let chars: Vec<char> = match &spec.chars {
            Some(chars) => chars.chars().collect(),
            None => {
                let count = spec.char_count.unwrap_or(95);
                (0..count)
                    .filter_map(|i| char::from_u32(spec.first_char + i))
                    .collect()
            }
        };
        if let Some(widths) = &spec.glyph_widths
            && widths.len() != chars.len()
        {
            return Err(FontError::InvalidGrid(format!(
                "{} glyph widths for {} characters",
                widths.len(),
                chars.len()
            )));
        }
        let rows = (chars.len() as u32).div_ceil(spec.columns);
        let mut font = Self {
            info: FontInfo {
                face: spec.page.clone(),
                size: spec.cell_size.y as i32,
                unicode: true,
                stretch_h: 100,
                ..FontInfo::default()
            },
            common: FontCommon {
                line_height: spec.line_height.unwrap_or(spec.cell_size.y),
                base: spec.base.unwrap_or(spec.cell_size.y),
                scale_w: spec.columns * spec.cell_size.x,
                scale_h: rows * spec.cell_size.y,
                pages: 1,
                packed: false,
            },
            pages: vec![spec.page.clone()],
            ..Self::default()
        };
        for (i, ch) in chars.iter().enumerate() {
            let column = i as u32 % spec.columns;
            let row = i as u32 / spec.columns;
            let width = spec
                .glyph_widths
                .as_ref()
                .map_or(spec.cell_size.x, |w| w[i].min(spec.cell_size.x));
            let advance = match (&spec.glyph_widths, spec.advance) {
                (Some(_), _) => width as i32 + spec.spacing,
                (None, Some(advance)) => advance,
                (None, None) => spec.cell_size.x as i32 + spec.spacing,
            };
            font.glyphs.insert(
                *ch as u32,
                Glyph {
                    id: *ch as u32,
                    x: column * spec.cell_size.x,
                    y: row * spec.cell_size.y,
                    width,
                    height: spec.cell_size.y,
                    x_offset: 0,
                    y_offset: 0,
                    x_advance: advance,
                    page: 0,
                    channel: 15,
                },
            );
        }
        font.pick_default_fallback();
        Ok(font)
    }

    fn pick_default_fallback(&mut self) {
        self.fallback = ['?', '\u{fffd}', ' ']
            .into_iter()
            .map(|c| c as u32)
            .find(|id| self.glyphs.contains_key(id));
    }

    /// Glyph for `ch`, if the font has one.
    pub fn glyph(&self, ch: char) -> Option<&Glyph> {
        self.glyphs.get(&(ch as u32))
    }

    /// Glyph for `ch`, or the fallback glyph (`?`, U+FFFD or space) for missing characters.
    pub fn glyph_or_fallback(&self, ch: char) -> Option<&Glyph> {
        self.glyph(ch)
            .or_else(|| self.fallback.and_then(|id| self.glyphs.get(&id)))
    }

    /// Sets the character used for missing glyphs (`None` draws nothing for them).
    pub fn set_fallback(&mut self, ch: Option<char>) {
        self.fallback = ch.map(|c| c as u32);
    }

    /// Adds or replaces a glyph.
    pub fn insert_glyph(&mut self, glyph: Glyph) {
        self.glyphs.insert(glyph.id, glyph);
    }

    /// Adds, replaces or (with `0`) removes a kerning pair.
    pub fn set_kerning(&mut self, first: char, second: char, amount: i32) {
        let key = (first as u32, second as u32);
        if amount == 0 {
            self.kernings.remove(&key);
        } else {
            self.kernings.insert(key, amount);
        }
    }

    /// Extra horizontal offset between `first` and `second` (usually negative).
    pub fn kerning(&self, first: char, second: char) -> i32 {
        self.kernings
            .get(&(first as u32, second as u32))
            .copied()
            .unwrap_or(0)
    }

    /// Number of glyphs.
    pub fn glyph_count(&self) -> usize {
        self.glyphs.len()
    }

    /// Number of kerning pairs.
    pub fn kerning_count(&self) -> usize {
        self.kernings.len()
    }

    /// Line height in pixels.
    pub fn line_height(&self) -> u32 {
        self.common.line_height
    }

    /// Baseline offset from the top of a line in pixels.
    pub fn base(&self) -> u32 {
        self.common.base
    }
}

/// A fixed-grid bitmap font: glyphs are laid out left to right, top to bottom in cells of
/// `cell_size` on a single page. Deserializable so it can live in a JSON sidecar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FixedGridFont {
    /// Page image file name (relative to the description), also used as the face name.
    pub page: String,
    /// Size of one cell in pixels.
    pub cell_size: UVec2,
    /// Cells per row.
    pub columns: u32,
    /// Explicit character order; when `None`, `char_count` consecutive code points starting at
    /// `first_char` (default: the 95 printable ASCII characters).
    pub chars: Option<String>,
    /// First code point when `chars` is `None` (default `32`, space).
    pub first_char: u32,
    /// Number of characters when `chars` is `None` (default `95`).
    pub char_count: Option<u32>,
    /// Pen advance for every glyph in a monospaced grid (default `cell width + spacing`).
    pub advance: Option<i32>,
    /// Per-character visible widths for a proportional grid (left-aligned in their cells);
    /// the advance is then `width + spacing`.
    pub glyph_widths: Option<Vec<u32>>,
    /// Extra pixels after every glyph.
    pub spacing: i32,
    /// Line height (default: the cell height).
    pub line_height: Option<u32>,
    /// Baseline from the top of a cell (default: the cell height).
    pub base: Option<u32>,
}

impl Default for FixedGridFont {
    fn default() -> Self {
        Self {
            page: String::new(),
            cell_size: UVec2::new(8, 8),
            columns: 16,
            chars: None,
            first_char: 32,
            char_count: None,
            advance: None,
            glyph_widths: None,
            spacing: 0,
            line_height: None,
            base: None,
        }
    }
}

/// Splits a `.fnt` line into the tag and `key=value` tokens, keeping quoted values whole.
fn tokenize(line: &str) -> impl Iterator<Item = String> + '_ {
    let mut chars = line.chars().peekable();
    std::iter::from_fn(move || {
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
        chars.peek()?;
        let mut token = String::new();
        let mut quoted = false;
        while let Some(&c) = chars.peek() {
            if c == '"' {
                quoted = !quoted;
            } else if c.is_whitespace() && !quoted {
                break;
            }
            token.push(c);
            chars.next();
        }
        Some(token)
    })
}

fn unquote(value: &str) -> String {
    value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .unwrap_or(value)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) const SAMPLE: &str = r#"info face="Pixel Sans" size=-8 bold=0 italic=1 charset="" unicode=1 stretchH=100 smooth=0 aa=1 padding=1,2,3,4 spacing=1,1 outline=0
common lineHeight=10 base=8 scaleW=64 scaleH=32 pages=2 packed=0 alphaChnl=0 redChnl=4 greenChnl=4 blueChnl=4
page id=0 file="pixel sans_0.png"
page id=1 file="pixel_1.png"
chars count=4
char id=32   x=0     y=0     width=0     height=0     xoffset=0     yoffset=0     xadvance=3     page=0  chnl=15
char id=65   x=1     y=2     width=5     height=7     xoffset=0     yoffset=1     xadvance=6     page=0  chnl=15
char id=86   x=7     y=2     width=5     height=7     xoffset=-1    yoffset=1     xadvance=5     page=1  chnl=15
char id=63   x=13    y=2     width=4     height=7     xoffset=0     yoffset=1     xadvance=5     page=0  chnl=15
kernings count=2
kerning first=65  second=86  amount=-1
kerning first=86  second=65  amount=-2
"#;

    #[test]
    fn parses_info_common_pages_chars_and_kerning() {
        let font = BmFont::parse(SAMPLE).unwrap();
        assert_eq!(font.info.face, "Pixel Sans");
        assert_eq!(font.info.size, -8);
        assert!(font.info.italic && !font.info.bold && font.info.unicode && font.info.aa == 1);
        assert_eq!(font.info.padding, [1, 2, 3, 4]);
        assert_eq!(font.info.spacing, [1, 1]);
        assert_eq!(
            font.common,
            FontCommon {
                line_height: 10,
                base: 8,
                scale_w: 64,
                scale_h: 32,
                pages: 2,
                packed: false
            }
        );
        assert_eq!(font.pages, vec!["pixel sans_0.png", "pixel_1.png"]);
        assert_eq!(font.glyph_count(), 4);
        let v = font.glyph('V').unwrap();
        assert_eq!((v.x, v.y, v.width, v.height), (7, 2, 5, 7));
        assert_eq!((v.x_offset, v.y_offset, v.x_advance, v.page), (-1, 1, 5, 1));
        assert_eq!(font.kerning('A', 'V'), -1);
        assert_eq!(font.kerning('V', 'A'), -2);
        assert_eq!(font.kerning('A', 'A'), 0);
        assert_eq!(font.kerning_count(), 2);
        // Missing glyphs fall back to '?'.
        assert_eq!(font.glyph_or_fallback('Z').unwrap().id, '?' as u32);
    }

    #[test]
    fn rejects_bad_values_missing_common_and_other_variants() {
        assert_eq!(
            BmFont::parse("info face=x\nchar id=65"),
            Err(FontError::MissingCommon)
        );
        assert!(matches!(
            BmFont::parse("common lineHeight=ten base=8"),
            Err(FontError::BadValue { line: 1, .. })
        ));
        assert_eq!(
            BmFont::parse("<?xml version=\"1.0\"?><font/>"),
            Err(FontError::UnsupportedFormat("XML"))
        );
        // CRLF line endings and a BOM are fine.
        let crlf = "\u{feff}common lineHeight=9 base=7\r\nchar id=65 x=1 width=2 xadvance=3\r\n";
        let font = BmFont::parse(crlf).unwrap();
        assert_eq!(font.line_height(), 9);
        assert_eq!(font.glyph('A').unwrap().x_advance, 3);
    }

    #[test]
    fn fixed_grid_monospaced_and_proportional() {
        let mono = BmFont::fixed_grid(&FixedGridFont {
            page: "grid.png".into(),
            cell_size: UVec2::new(6, 8),
            columns: 16,
            ..FixedGridFont::default()
        })
        .unwrap();
        assert_eq!(mono.glyph_count(), 95);
        let a = mono.glyph('A').unwrap(); // index 33 -> column 1, row 2
        assert_eq!((a.x, a.y, a.width, a.height, a.x_advance), (6, 16, 6, 8, 6));
        assert_eq!((mono.common.scale_w, mono.common.scale_h), (96, 48));
        assert_eq!(mono.line_height(), 8);

        let prop = BmFont::fixed_grid(&FixedGridFont {
            page: "p.png".into(),
            cell_size: UVec2::new(8, 8),
            columns: 4,
            chars: Some("il W".into()),
            glyph_widths: Some(vec![1, 2, 3, 7]),
            spacing: 1,
            line_height: Some(10),
            ..FixedGridFont::default()
        })
        .unwrap();
        assert_eq!(prop.glyph('i').unwrap().x_advance, 2);
        assert_eq!(prop.glyph('W').unwrap().x, 24);
        assert_eq!(prop.glyph('W').unwrap().x_advance, 8);
        assert_eq!(prop.line_height(), 10);

        let bad = FixedGridFont {
            chars: Some("ab".into()),
            glyph_widths: Some(vec![1]),
            ..FixedGridFont::default()
        };
        assert!(matches!(
            BmFont::fixed_grid(&bad),
            Err(FontError::InvalidGrid(_))
        ));
    }
}
