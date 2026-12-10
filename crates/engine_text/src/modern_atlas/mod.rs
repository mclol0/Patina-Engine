//! A bounded, paged GPU glyph cache. Layouts retain their image handles, so adding
//! glyphs or clearing the cache cannot disturb rectangles used by an existing layout.
mod distance;
mod draw;
pub use draw::{AtlasGlyph, AtlasLayout, ModernText2d, extract_modern_text2d};

use std::collections::{BTreeMap, BTreeSet};

use cosmic_text::{CacheKey, SubpixelBin, SwashCache, SwashContent, SwashImage};
use engine_assets::{AssetServer, GlyphImageKind, Handle, ImageAsset};
use engine_render::SpriteRect;
use glam::Vec2;

use crate::modern::{FontStack, ShapedText};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GlyphMode {
    /// Hinted coverage or an embedded colour glyph at the requested text size.
    Raster,
    /// A reusable outline distance field. Bitmap-only or colour glyphs use raster pages.
    Msdf,
}

struct Bitmap {
    width: u16,
    height: u16,
    left: i32,
    top: i32,
    rgba: Vec<u8>,
    kind: GlyphImageKind,
}

impl Bitmap {
    fn from_raster(image: SwashImage) -> Option<Self> {
        let p = image.placement;
        if p.width == 0 || p.height == 0 {
            return None;
        }
        let rgba = match image.content {
            SwashContent::Color => image.data,
            SwashContent::Mask => image
                .data
                .into_iter()
                .flat_map(|a| [255, 255, 255, a])
                .collect(),
            SwashContent::SubpixelMask => image
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|c| [255, 255, 255, c[0].max(c[1]).max(c[2])])
                .collect(),
        };
        Some(Self {
            width: u16::try_from(p.width).ok()?,
            height: u16::try_from(p.height).ok()?,
            left: p.left,
            top: -p.top,
            rgba,
            kind: GlyphImageKind::Raster,
        })
    }
}

struct Page {
    image: Handle<ImageAsset>,
    kind: GlyphImageKind,
    x: u16,
    y: u16,
    row_height: u16,
}

impl Page {
    /// One gutter texel separates adjacent glyphs and the page boundary.
    fn reserve(&mut self, side: u16, width: u16, height: u16) -> Option<(u16, u16)> {
        let next_row = self.x + width >= side;
        let (x, y) = if next_row {
            (1, self.y + self.row_height + 1)
        } else {
            (self.x, self.y)
        };
        if y + height >= side {
            return None;
        }
        self.x = x + width + 1;
        self.y = y;
        self.row_height = if next_row {
            height
        } else {
            self.row_height.max(height)
        };
        Some((x, y))
    }
}

#[derive(Clone)]
struct Entry {
    image: Handle<ImageAsset>,
    source: SpriteRect,
    bearing: Vec2,
}

type GlyphKey = (u64, GlyphMode, CacheKey);

/// Cache storage is shared between font stacks, keyed by their independent database IDs.
pub struct GlyphAtlas {
    side: u16,
    max_pages: u8,
    pages: Vec<Page>,
    entries: BTreeMap<GlyphKey, Entry>,
    empty: BTreeSet<GlyphKey>,
    swash: SwashCache,
}

impl GlyphAtlas {
    /// Allocates pages lazily within the supplied budget. Each RGBA8 page uses
    /// exactly four bytes per texel in CPU memory and another four bytes after GPU upload.
    pub fn new(page_side: u16, max_pages: u8) -> Result<Self, String> {
        if !(16..=2048).contains(&page_side)
            || max_pages == 0
            || u64::from(page_side).pow(2) * 4 * u64::from(max_pages) > 64 * 1024 * 1024
        {
            return Err("glyph atlas requires 16..=2048 texels per side and a positive page budget of at most 64 MiB".into());
        }
        Ok(Self {
            side: page_side,
            max_pages,
            pages: Vec::new(),
            entries: BTreeMap::new(),
            empty: BTreeSet::new(),
            swash: SwashCache::new(),
        })
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Releases the cache's ownership. Extracted layouts retain their pages for drawing.
    pub fn clear(&mut self) {
        self.pages.clear();
        self.entries.clear();
        self.empty.clear();
        self.swash = SwashCache::new();
    }

    /// Rasterizes only new glyphs. Prepare after shaping or a style/text change, then
    /// retain the resulting layout across frames. Capacity errors preserve existing layouts.
    pub fn prepare(
        &mut self,
        stack: &mut FontStack,
        text: &ShapedText,
        mode: GlyphMode,
        assets: &mut AssetServer,
    ) -> Result<AtlasLayout, String> {
        if text.atlas_namespace != stack.atlas_namespace() {
            return Err("shaped text belongs to a different font stack".into());
        }
        let mut glyphs = Vec::new();
        for g in text.lines.iter().flat_map(|line| &line.glyphs) {
            let key = g.physical.cache_key;
            let size = f32::from_bits(key.font_size_bits);
            if !size.is_finite() || size <= 0. {
                return Err("glyph size must be positive finite pixels".into());
            }
            let outline = if mode == GlyphMode::Msdf {
                let canonical = CacheKey {
                    font_size_bits: distance::EM.to_bits(),
                    x_bin: SubpixelBin::Zero,
                    y_bin: SubpixelBin::Zero,
                    ..key
                };
                self.lookup(stack, canonical, GlyphMode::Msdf, assets)?
            } else {
                None
            };
            let (entry, scale, fraction, used_mode) = if let Some(e) = outline {
                (
                    e,
                    size / distance::EM,
                    Vec2::new(key.x_bin.as_float(), key.y_bin.as_float()),
                    GlyphMode::Msdf,
                )
            } else if let Some(e) = self.lookup(stack, key, GlyphMode::Raster, assets)? {
                (e, 1., Vec2::ZERO, GlyphMode::Raster)
            } else {
                continue;
            };
            let baseline = Vec2::new(g.physical.x as f32, g.physical.y as f32);
            glyphs.push(AtlasGlyph {
                image: entry.image,
                source: entry.source,
                position: baseline + fraction + entry.bearing * scale,
                size: entry.source.size().as_vec2() * scale,
                cluster: g.cluster.clone(),
                mode: used_mode,
            });
        }
        Ok(AtlasLayout {
            glyphs,
            size: text.size,
        })
    }

    fn lookup(
        &mut self,
        stack: &mut FontStack,
        key: CacheKey,
        mode: GlyphMode,
        assets: &mut AssetServer,
    ) -> Result<Option<Entry>, String> {
        let id = (stack.atlas_namespace(), mode, key);
        if let Some(entry) = self.entries.get(&id) {
            return Ok(Some(entry.clone()));
        }
        if self.empty.contains(&id) {
            return Ok(None);
        }
        let bitmap = match mode {
            GlyphMode::Msdf => stack
                .font_system()
                .db()
                .with_face_data(key.font_id, |bytes, index| {
                    distance::rasterize(bytes, index, key)
                })
                .flatten()
                .filter(|b| self.fits(b)),
            GlyphMode::Raster => {
                let size = f32::from_bits(key.font_size_bits);
                if size > f32::from(self.side) {
                    return Err(format!(
                        "requested raster font size {size} exceeds {}-texel page side",
                        self.side
                    ));
                }
                self.swash
                    .get_image_uncached(stack.font_system_mut(), key)
                    .and_then(Bitmap::from_raster)
            }
        };
        if let Some(bitmap) = bitmap {
            let entry = self.pack(assets, bitmap)?;
            self.entries.insert(id, entry.clone());
            Ok(Some(entry))
        } else {
            // Empty glyphs and fallbacks occupy no texels. Bound their metadata even if a
            // long-running client tries many different font sizes or replaces its font stack.
            if self.empty.len() >= 1024 {
                self.empty.pop_first();
            }
            self.empty.insert(id);
            Ok(None)
        }
    }

    fn fits(&self, b: &Bitmap) -> bool {
        b.width <= self.side - 2 && b.height <= self.side - 2
    }

    fn pack(&mut self, assets: &mut AssetServer, b: Bitmap) -> Result<Entry, String> {
        if !self.fits(&b) {
            return Err(format!(
                "glyph {}×{} exceeds {}-texel page side",
                b.width, b.height, self.side
            ));
        }
        let side = self.side;
        let slot = self
            .pages
            .iter_mut()
            .filter(|p| p.kind == b.kind)
            .find_map(|page| {
                let (x, y) = page.reserve(side, b.width, b.height)?;
                Some((page.image.clone(), x, y))
            });
        let (image, x, y) = if let Some(slot) = slot {
            slot
        } else {
            if self.pages.len() >= usize::from(self.max_pages) {
                return Err(format!(
                    "glyph atlas reached its {}-page budget",
                    self.max_pages
                ));
            }
            let background = match b.kind {
                GlyphImageKind::Raster => [255, 255, 255, 0],
                GlyphImageKind::Msdf => [0, 0, 0, 255],
            };
            let image = assets.insert_glyph_page(
                ImageAsset::solid(u32::from(side), u32::from(side), background),
                b.kind,
            );
            self.pages.push(Page {
                image: image.clone(),
                kind: b.kind,
                x: 1 + b.width + 1,
                y: 1,
                row_height: b.height,
            });
            (image, 1, 1)
        };
        let page = assets
            .get_mut(&image)
            .ok_or("glyph page was unloaded from its asset server")?;
        let stride = usize::from(side) * 4;
        for (i, row) in b.rgba.chunks_exact(usize::from(b.width) * 4).enumerate() {
            let at = (usize::from(y) + i) * stride + usize::from(x) * 4;
            page.rgba8[at..at + row.len()].copy_from_slice(row);
        }
        let source = SpriteRect::new(
            u32::from(x),
            u32::from(y),
            u32::from(b.width),
            u32::from(b.height),
        );
        Ok(Entry {
            image,
            source,
            bearing: Vec2::new(b.left as f32, b.top as f32),
        })
    }
}
