//! OpenType shaping and line layout for game-supplied fonts. All positions are presentation
//! pixels. Byte ranges refer to the original text including the original paragraph endings.
use cosmic_text::{
    Align, Attrs, Buffer, Fallback, Family, FontSystem, LineIter, Metrics, PhysicalGlyph, Shaping,
    Wrap, fontdb,
};
use glam::Vec2;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
static NEXT_STACK: AtomicU64 = AtomicU64::new(1);
use unicode_script::Script;

struct Families(Vec<&'static str>);
impl Fallback for Families {
    fn common_fallback(&self) -> &[&'static str] {
        &self.0
    }
    fn forbidden_fallback(&self) -> &[&'static str] {
        &[]
    }
    fn script_fallback(&self, _: Script, _: &str) -> &[&'static str] {
        &[]
    }
}

pub struct FontStack {
    namespace: u64,
    system: FontSystem,
    primary: String,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Alignment {
    #[default]
    Start,
    Center,
    End,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeStyle {
    pub font_size: f32,
    pub line_height: f32,
    pub width: Option<f32>,
    pub align: Alignment,
}
impl Default for ShapeStyle {
    fn default() -> Self {
        Self {
            font_size: 16.,
            line_height: 22.,
            width: None,
            align: Alignment::Start,
        }
    }
}
#[derive(Clone, Debug)]
pub struct ShapedGlyph {
    pub physical: PhysicalGlyph,
    /// Left edge of the logical advance box, before glyph or mark offsets.
    pub x: f32,
    pub cluster: Range<usize>,
    pub level: u8,
    pub advance: f32,
}
#[derive(Clone, Debug)]
pub struct ShapedLine {
    pub glyphs: Vec<ShapedGlyph>,
    pub rtl: bool,
    pub baseline: f32,
    pub top: f32,
    pub width: f32,
}
#[derive(Clone, Debug)]
pub struct ShapedText {
    pub(crate) atlas_namespace: u64,
    pub lines: Vec<ShapedLine>,
    pub size: Vec2,
}
impl FontStack {
    /// Only the supplied faces enter the database. Its fallback order and fonts travel with
    /// the game when it moves from a desktop system to a browser.
    pub fn new(
        locale: &str,
        families: &[&'static str],
        fonts: impl IntoIterator<Item = Vec<u8>>,
    ) -> Result<Self, String> {
        let first = *families.first().ok_or("provide a primary font family")?;
        let mut db = fontdb::Database::new();
        for bytes in fonts {
            let n = db.len();
            db.load_font_data(bytes);
            if db.len() == n {
                return Err("font has no readable OpenType faces".into());
            }
        }
        for name in families {
            if !db
                .faces()
                .any(|f| f.families.iter().any(|(n, _)| n == name))
            {
                return Err(format!(
                    "font family {name:?} is missing from the supplied faces"
                ));
            }
        }
        db.set_sans_serif_family(first);
        Ok(Self {
            namespace: NEXT_STACK.fetch_add(1, Ordering::Relaxed),
            system: FontSystem::new_with_locale_and_db_and_fallback(
                locale.to_owned(),
                db,
                Families(families.to_vec()),
            ),
            primary: first.into(),
        })
    }
    /// Identifies this font database to glyph caches for the life of this process.
    pub fn atlas_namespace(&self) -> u64 {
        self.namespace
    }
    pub fn font_system(&self) -> &FontSystem {
        &self.system
    }
    pub fn font_system_mut(&mut self) -> &mut FontSystem {
        &mut self.system
    }
    pub fn shape(&mut self, text: &str, style: ShapeStyle) -> Result<ShapedText, String> {
        if !style.font_size.is_finite()
            || style.font_size <= 0.
            || !style.line_height.is_finite()
            || style.line_height <= 0.
            || style.width.is_some_and(|w| !w.is_finite() || w <= 0.)
        {
            return Err(
                "text size, line height and wrap width must be positive finite pixels".into(),
            );
        }
        let metrics = Metrics::new(style.font_size, style.line_height);
        let mut buffer = Buffer::new(&mut self.system, metrics);
        let mut buffer = buffer.borrow_with(&mut self.system);
        buffer.set_size(style.width, None);
        buffer.set_wrap(Wrap::WordOrGlyph);
        let alignment = match style.align {
            Alignment::Start => None,
            Alignment::Center => Some(Align::Center),
            Alignment::End => Some(Align::End),
        };
        buffer.set_text(
            text,
            &Attrs::new().family(Family::Name(&self.primary)),
            Shaping::Advanced,
            alignment,
        );
        let offsets: Vec<_> = LineIter::new(text).map(|(range, _)| range.start).collect();
        let mut size = Vec2::ZERO;
        let lines = buffer
            .layout_runs()
            .map(|run| {
                let begin = offsets.get(run.line_i).copied().unwrap_or(text.len());
                let glyphs = run
                    .glyphs
                    .iter()
                    .map(|g| ShapedGlyph {
                        physical: g.physical((0., run.line_y), 1.),
                        x: g.x,
                        cluster: begin + g.start..begin + g.end,
                        level: g.level.number(),
                        advance: g.w,
                    })
                    .collect();
                size = size.max(Vec2::new(run.line_w, run.line_top + run.line_height));
                ShapedLine {
                    glyphs,
                    rtl: run.rtl,
                    baseline: run.line_y,
                    top: run.line_top,
                    width: run.line_w,
                }
            })
            .collect();
        Ok(ShapedText {
            lines,
            size,
            atlas_namespace: self.namespace,
        })
    }
}
