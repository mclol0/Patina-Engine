//! Text layout: colour-span markup, greedy word wrapping by width, alignment and line height,
//! all in whole pixels.

use std::ops::Range;

use engine_core::Color;
use engine_render::SpriteRect;
use glam::{IVec2, UVec2};
use serde::{Deserialize, Serialize};

use crate::bmfont::BmFont;

/// Horizontal alignment of each line inside the layout box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    /// Lines start at the left edge.
    #[default]
    Left,
    /// Lines are centred (the odd pixel goes to the right).
    Center,
    /// Lines end at the right edge.
    Right,
}

/// A run of text with an optional colour (`None` uses [`LayoutOptions::color`]).
#[derive(Debug, Clone, PartialEq)]
pub struct TextSpan {
    /// The characters of the run.
    pub text: String,
    /// Colour override for the run.
    pub color: Option<Color>,
}

impl TextSpan {
    /// A span in the default colour.
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            color: None,
        }
    }

    /// A span in `color`.
    pub fn colored(text: impl Into<String>, color: Color) -> Self {
        Self {
            text: text.into(),
            color: Some(color),
        }
    }
}

/// Parses simple colour markup into spans.
///
/// - `[c=#rrggbb]…[/c]` or `[c=#rrggbbaa]…[/c]` colours a run (runs nest);
/// - `[c=name]…[/c]` asks `resolve` for a named colour (for example a theme palette entry);
///   unknown names keep the surrounding colour;
/// - `[[` is a literal `[`; any other bracket that is not a tag is kept as text.
pub fn parse_markup(source: &str, resolve: impl Fn(&str) -> Option<Color>) -> Vec<TextSpan> {
    let mut spans = Vec::new();
    let mut stack: Vec<Option<Color>> = Vec::new();
    let mut current = String::new();
    let mut rest = source;
    let flush = |spans: &mut Vec<TextSpan>, text: &mut String, color: Option<Color>| {
        if !text.is_empty() {
            spans.push(TextSpan {
                text: std::mem::take(text),
                color,
            });
        }
    };
    while let Some(pos) = rest.find('[') {
        current.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        let top = stack.last().copied().flatten();
        if let Some(after) = tail.strip_prefix("[[") {
            current.push('[');
            rest = after;
        } else if let Some(after) = tail.strip_prefix("[/c]") {
            flush(&mut spans, &mut current, top);
            stack.pop();
            rest = after;
        } else if let Some(value) = tail
            .strip_prefix("[c=")
            .and_then(|t| t.find(']').map(|end| (&t[..end], &t[end + 1..])))
        {
            let (name, after) = value;
            flush(&mut spans, &mut current, top);
            let color = if name.starts_with('#') {
                Color::from_hex(name)
            } else {
                resolve(name)
            };
            stack.push(color.or(top));
            rest = after;
        } else {
            current.push('[');
            rest = &tail[1..];
        }
    }
    current.push_str(rest);
    flush(&mut spans, &mut current, stack.last().copied().flatten());
    spans
}

/// Concatenated text of `spans` without markup.
pub fn plain_text(spans: &[TextSpan]) -> String {
    spans
        .iter()
        .flat_map(|s| displayed_chars(&s.text))
        .collect()
}

// Directional controls (including Fluent's interpolation isolates) have no bitmap glyph or reveal tick.
fn displayed_chars(s: &str) -> impl Iterator<Item = char> + '_ {
    s.chars().filter(|c| !matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
}

/// How to lay text out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutOptions {
    /// Wrap width in pixels; `None` never wraps (only `\n` breaks lines).
    pub max_width: Option<u32>,
    /// Line alignment inside the layout box.
    pub align: TextAlign,
    /// Extra pixels between lines (added to the font's line height; may be negative).
    pub line_spacing: i32,
    /// Extra pixels after every character.
    pub letter_spacing: i32,
    /// Colour of spans without their own colour.
    pub color: Color,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        Self {
            max_width: None,
            align: TextAlign::Left,
            line_spacing: 0,
            letter_spacing: 0,
            color: Color::WHITE,
        }
    }
}

/// One positioned glyph quad of a [`TextLayout`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LaidGlyph {
    /// Index of the character in the visible text (spaces and line breaks count).
    pub char_index: usize,
    /// The character.
    pub ch: char,
    /// Font page.
    pub page: u32,
    /// Rectangle in the page texture.
    pub source: SpriteRect,
    /// Top-left corner relative to the layout origin, in whole pixels.
    pub position: IVec2,
    /// Glyph colour.
    pub color: Color,
}

/// One line of a [`TextLayout`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextLine {
    /// Range into [`TextLayout::glyphs`].
    pub glyphs: Range<usize>,
    /// Range of character indices on this line (including trailing spaces and the line break).
    pub chars: Range<usize>,
    /// Alignment offset of the line.
    pub x: i32,
    /// Top of the line.
    pub y: i32,
    /// Advance width of the line without trailing whitespace.
    pub width: u32,
}

/// The result of [`layout_text`]: glyph quads in whole pixels plus line metrics.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextLayout {
    /// Glyph quads in reading order.
    pub glyphs: Vec<LaidGlyph>,
    /// Lines, top to bottom.
    pub lines: Vec<TextLine>,
    /// Layout box: the wrap width (or the widest line) by the total line height.
    pub size: UVec2,
    /// Width of the widest line.
    pub content_width: u32,
    /// Every visible character, indexable by [`LaidGlyph::char_index`].
    pub chars: Vec<char>,
}

impl TextLayout {
    /// Number of characters (for a [`crate::Typewriter`]).
    pub fn char_count(&self) -> usize {
        self.chars.len()
    }
}

#[derive(Default)]
struct LineBuild {
    glyphs: Vec<LaidGlyph>,
    first_char: usize,
    width: i32,
}

/// Lays `spans` out with `font`: greedy word wrap at `max_width` (words longer than a line are
/// broken between characters), explicit `\n` breaks, kerning, letter spacing, line spacing and
/// alignment. Every coordinate is a whole pixel.
pub fn layout_text(font: &BmFont, spans: &[TextSpan], options: &LayoutOptions) -> TextLayout {
    let items: Vec<(char, Color)> = spans
        .iter()
        .flat_map(|s| {
            let color = s.color.unwrap_or(options.color);
            displayed_chars(&s.text).map(move |c| (c, color))
        })
        .collect();
    let max = options.max_width.map(|w| w as i32);
    let ls = options.letter_spacing;

    let advance_of = |ch: char| font.glyph_or_fallback(ch).map_or(0, |g| g.x_advance);
    let mut lines: Vec<LineBuild> = Vec::new();
    let mut line = LineBuild::default();
    let mut pen = 0i32;
    let mut prev: Option<char> = None;
    let mut wrapped = false;

    let finish = |lines: &mut Vec<LineBuild>, line: &mut LineBuild, next_char: usize| {
        let done = std::mem::take(line);
        line.first_char = next_char;
        lines.push(done);
    };

    let mut i = 0;
    while i < items.len() {
        let (ch, color) = items[i];
        if ch == '\n' {
            finish(&mut lines, &mut line, i + 1);
            pen = 0;
            prev = None;
            wrapped = false;
            i += 1;
            continue;
        }
        if ch.is_whitespace() {
            // Leading whitespace after an automatic wrap is swallowed.
            if !(wrapped && line.glyphs.is_empty() && pen == 0) {
                let kern = prev.map_or(0, |p| font.kerning(p, ch));
                pen += kern + advance_of(ch) + ls;
                prev = Some(ch);
            }
            i += 1;
            continue;
        }
        // A word: the run of non-whitespace characters starting at `i`.
        let end = items[i..]
            .iter()
            .position(|(c, _)| c.is_whitespace())
            .map_or(items.len(), |p| i + p);
        if let Some(max) = max {
            let mut w = prev.map_or(0, |p| font.kerning(p, ch));
            let mut p = None;
            for (c, _) in &items[i..end] {
                w += p.map_or(0, |p| font.kerning(p, *c)) + advance_of(*c);
                p = Some(*c);
            }
            w += ls * (end - i - 1) as i32;
            if pen + w > max && line.width > 0 {
                finish(&mut lines, &mut line, i);
                pen = 0;
                prev = None;
                wrapped = true;
            }
        }
        for (k, &(c, _)) in items.iter().enumerate().take(end).skip(i) {
            let color = if k == i { color } else { items[k].1 };
            let Some(glyph) = font.glyph_or_fallback(c) else {
                prev = Some(c);
                continue;
            };
            let mut kern = prev.map_or(0, |p| font.kerning(p, c));
            if let Some(max) = max
                && line.width > 0
                && pen + kern + glyph.x_advance > max
                && k > i
            {
                // The word is longer than a whole line: break between characters.
                finish(&mut lines, &mut line, k);
                pen = 0;
                kern = 0;
                wrapped = true;
            }
            let x = pen + kern;
            if glyph.width > 0 && glyph.height > 0 {
                line.glyphs.push(LaidGlyph {
                    char_index: k,
                    ch: c,
                    page: glyph.page,
                    source: SpriteRect::new(glyph.x, glyph.y, glyph.width, glyph.height),
                    position: IVec2::new(x + glyph.x_offset, glyph.y_offset),
                    color,
                });
            }
            line.width = line.width.max(x + glyph.x_advance);
            pen = x + glyph.x_advance + ls;
            prev = Some(c);
        }
        i = end;
    }
    lines.push(line);

    let content_width = lines.iter().map(|l| l.width.max(0)).max().unwrap_or(0) as u32;
    let box_width = options.max_width.unwrap_or(content_width);
    let line_height = font.line_height() as i32;
    let step = line_height + options.line_spacing;
    let count = lines.len() as i32;
    let height = (line_height * count + options.line_spacing * (count - 1)).max(0) as u32;

    let mut out = TextLayout {
        glyphs: Vec::new(),
        lines: Vec::with_capacity(lines.len()),
        size: UVec2::new(box_width, height),
        content_width,
        chars: items.iter().map(|(c, _)| *c).collect(),
    };
    let total_chars = items.len();
    for (n, line) in lines.iter().enumerate() {
        let width = line.width.max(0);
        let x = match options.align {
            TextAlign::Left => 0,
            TextAlign::Center => (box_width as i32 - width).div_euclid(2),
            TextAlign::Right => box_width as i32 - width,
        };
        let y = step * n as i32;
        let start = out.glyphs.len();
        out.glyphs.extend(line.glyphs.iter().map(|g| LaidGlyph {
            position: g.position + IVec2::new(x, y),
            ..*g
        }));
        let char_end = lines.get(n + 1).map_or(total_chars, |l| l.first_char);
        out.lines.push(TextLine {
            glyphs: start..out.glyphs.len(),
            chars: line.first_char..char_end,
            x,
            y,
            width: width as u32,
        });
    }
    out
}

/// Size of `text` (no markup) laid out with `options`.
pub fn measure_text(font: &BmFont, text: &str, options: &LayoutOptions) -> UVec2 {
    layout_text(font, &[TextSpan::plain(text)], options).size
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bmfont::{FixedGridFont, Glyph};

    /// Monospaced 4 px cells advancing 5 px (1 px spacing), line height 8; 'k' kerns with 'o'.
    fn font() -> BmFont {
        let mut font = BmFont::fixed_grid(&FixedGridFont {
            page: "f.png".into(),
            cell_size: UVec2::new(4, 7),
            columns: 16,
            spacing: 1,
            line_height: Some(8),
            ..FixedGridFont::default()
        })
        .unwrap();
        font.set_kerning('k', 'o', -1);
        // Space: zero-size glyph, 3 px advance.
        font.insert_glyph(Glyph {
            id: ' ' as u32,
            x_advance: 3,
            ..Glyph::default()
        });
        font
    }

    fn line_texts(layout: &TextLayout) -> Vec<String> {
        layout
            .lines
            .iter()
            .map(|l| layout.chars[l.chars.clone()].iter().collect())
            .collect()
    }

    #[test]
    fn markup_spans_nest_and_escape() {
        let red = Color::from_rgba8(255, 0, 0, 255);
        let accent = Color::from_rgba8(1, 2, 3, 255);
        let spans = parse_markup(
            "a[c=#ff0000]b[c=accent]c[/c]d[/c]e [[x] [c=nope]f[/c] [b]",
            |n| (n == "accent").then_some(accent),
        );
        let got: Vec<(&str, Option<Color>)> =
            spans.iter().map(|s| (s.text.as_str(), s.color)).collect();
        assert_eq!(
            got,
            vec![
                ("a", None),
                ("b", Some(red)),
                ("c", Some(accent)),
                ("d", Some(red)),
                ("e [x] ", None),
                ("f", None),
                (" [b]", None),
            ]
        );
        assert_eq!(plain_text(&spans), "abcde [x] f [b]");
    }

    #[test]
    fn single_line_positions_kerning_and_colours() {
        let f = font();
        let blue = Color::from_rgba8(0, 0, 255, 255);
        let spans = vec![TextSpan::plain("ko "), TextSpan::colored("A", blue)];
        let layout = layout_text(&f, &spans, &LayoutOptions::default());
        let xs: Vec<i32> = layout.glyphs.iter().map(|g| g.position.x).collect();
        // k at 0; o kerned to 4 (advance 5 includes the 1 px spacing); space advances 3; A at 12.
        assert_eq!(xs, vec![0, 4, 12]);
        assert_eq!(layout.glyphs[2].color, blue);
        assert_eq!(layout.glyphs[0].color, Color::WHITE);
        assert_eq!(layout.glyphs[2].char_index, 3);
        assert_eq!(layout.size, UVec2::new(17, 8));
        assert_eq!(layout.char_count(), 4);
    }

    #[test]
    fn wraps_words_by_width_and_breaks_long_words() {
        let f = font();
        // Glyphs advance 5 px, spaces 3 px: "aaa" = 15, " bb" ends at 28, "cc" would end at 41.
        let opts = LayoutOptions {
            max_width: Some(30),
            ..LayoutOptions::default()
        };
        let layout = layout_text(&f, &[TextSpan::plain("aaa bb cc dddddddd")], &opts);
        assert_eq!(line_texts(&layout), vec!["aaa bb ", "cc ", "dddddd", "dd"]);
        assert_eq!(layout.lines[0].width, 28);
        assert_eq!(
            layout.lines.iter().map(|l| l.y).collect::<Vec<_>>(),
            vec![0, 8, 16, 24]
        );
        // Wrapped lines start at x = 0 (leading space swallowed).
        let first_c = layout.glyphs.iter().find(|g| g.ch == 'c').unwrap();
        assert_eq!(first_c.position, IVec2::new(0, 8));
        assert_eq!(layout.size, UVec2::new(30, 32));
        assert_eq!(layout.content_width, 30);

        // Explicit newline and line spacing.
        let spaced = LayoutOptions {
            line_spacing: 2,
            ..LayoutOptions::default()
        };
        let two = layout_text(&f, &[TextSpan::plain("ab\ncd")], &spaced);
        assert_eq!(line_texts(&two), vec!["ab\n", "cd"]);
        assert_eq!(two.lines[1].y, 10);
        assert_eq!(two.size.y, 18);
    }

    #[test]
    fn aligns_lines_inside_the_box() {
        let f = font();
        let text = [TextSpan::plain("aa bbbb")];
        let mut opts = LayoutOptions {
            max_width: Some(24),
            align: TextAlign::Center,
            ..LayoutOptions::default()
        };
        let layout = layout_text(&f, &text, &opts);
        // Lines "aa " (width 10) and "bbbb" (width 20).
        assert_eq!(layout.lines[0].x, 7); // (24 - 10) / 2
        assert_eq!(layout.lines[1].x, 2); // (24 - 20) / 2
        opts.align = TextAlign::Right;
        let right = layout_text(&f, &text, &opts);
        assert_eq!(right.lines[0].x, 14);
        assert_eq!(right.lines[1].x, 4);
        assert_eq!(right.glyphs[0].position.x, 14);
        // Without a wrap width the box is the widest line.
        let auto = layout_text(
            &f,
            &[TextSpan::plain("a\nbbb")],
            &LayoutOptions {
                align: TextAlign::Right,
                ..LayoutOptions::default()
            },
        );
        assert_eq!(auto.size.x, 15);
        assert_eq!(auto.lines[0].x, 10);
        assert_eq!(
            measure_text(&f, "abc", &LayoutOptions::default()),
            UVec2::new(15, 8)
        );
    }

    #[test]
    fn empty_text_is_one_empty_line() {
        let layout = layout_text(&font(), &[], &LayoutOptions::default());
        assert_eq!(layout.lines.len(), 1);
        assert_eq!(layout.size, UVec2::new(0, 8));
        assert!(layout.glyphs.is_empty());
    }
}
