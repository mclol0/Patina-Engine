//! Fonts with their page images, glyph quads at whole-pixel positions, the [`Fonts`] registry
//! and world-space [`Text2d`].

use std::collections::HashMap;

use engine_assets::{AssetLoadState, AssetServer, FontAsset, Handle, ImageAsset};
use engine_core::{
    Color, Entity, GlobalTransform, RenderLayer, Resources, Transform, Visibility, World, YSort,
};
use engine_render::{ExtractedSprite, ExtractedSprites, SpriteSortKey, UiQuad};
use glam::{IVec2, Mat2, UVec2, Vec2, Vec3};

use crate::bmfont::{BmFont, FontError};
use crate::layout::{LayoutOptions, TextLayout, TextSpan, layout_text, parse_markup};

/// A drop shadow drawn under every glyph (request #20: the 1 px drop-shadow style).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextShadow {
    /// Shadow colour (multiplied with the glyph texels, so fonts should be white).
    pub color: Color,
    /// Offset in text pixels.
    pub offset: IVec2,
}

impl TextShadow {
    /// The classic 1 px shadow down and to the right.
    pub const fn one_pixel(color: Color) -> Self {
        Self {
            color,
            offset: IVec2::new(1, 1),
        }
    }
}

/// How glyph quads are drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextDrawStyle {
    /// Optional drop shadow; every shadow is drawn before every glyph.
    pub shadow: Option<TextShadow>,
    /// Integer text scale (`1` = one font pixel per UI or world pixel).
    pub scale: u32,
}

impl Default for TextDrawStyle {
    fn default() -> Self {
        Self {
            shadow: None,
            scale: 1,
        }
    }
}

/// Font metrics plus the page images they refer to.
#[derive(Debug, Clone)]
pub struct Font {
    /// Parsed metrics.
    pub metrics: BmFont,
    /// One image per page id.
    pub pages: Vec<Handle<ImageAsset>>,
}

impl Font {
    /// A font from parsed metrics and already loaded (or procedurally inserted) pages.
    pub fn new(metrics: BmFont, pages: Vec<Handle<ImageAsset>>) -> Self {
        Self { metrics, pages }
    }

    /// Parses `asset` and starts loading its pages relative to the `.fnt` file.
    pub fn from_asset(asset: &FontAsset, assets: &mut AssetServer) -> Result<Self, FontError> {
        let metrics = BmFont::parse(&asset.fnt_text)?;
        let pages = metrics
            .pages
            .iter()
            .map(|page| {
                let path = if asset.base_dir.is_empty() {
                    page.clone()
                } else {
                    format!("{}/{page}", asset.base_dir.trim_end_matches(['/', '\\']))
                };
                assets.load_image(&path)
            })
            .collect();
        Ok(Self { metrics, pages })
    }

    /// Lays out `spans` (see [`layout_text`]).
    pub fn layout(&self, spans: &[TextSpan], options: &LayoutOptions) -> TextLayout {
        layout_text(&self.metrics, spans, options)
    }

    /// Lays out plain `text` without markup.
    pub fn layout_plain(&self, text: &str, options: &LayoutOptions) -> TextLayout {
        layout_text(&self.metrics, &[TextSpan::plain(text)], options)
    }

    /// Calls `emit(page, source, position, size, tint)` for every glyph quad of `layout` placed
    /// at `origin`: first all shadows, then all glyphs. Only glyphs with
    /// `char_index < visible_chars` are emitted (all when `None`). Positions are whole pixels.
    pub fn for_each_quad(
        &self,
        layout: &TextLayout,
        origin: IVec2,
        style: &TextDrawStyle,
        visible_chars: Option<usize>,
        mut emit: impl FnMut(&Handle<ImageAsset>, engine_render::SpriteRect, IVec2, UVec2, Color),
    ) {
        let scale = style.scale.max(1);
        let visible = |index: usize| visible_chars.is_none_or(|n| index < n);
        let passes = style
            .shadow
            .map(|s| (s.offset * scale as i32, Some(s.color)))
            .into_iter()
            .chain(std::iter::once((IVec2::ZERO, None)));
        for (offset, shadow_color) in passes {
            for glyph in layout.glyphs.iter().filter(|g| visible(g.char_index)) {
                let Some(page) = self.pages.get(glyph.page as usize) else {
                    continue;
                };
                let mut tint = shadow_color.unwrap_or(glyph.color);
                if shadow_color.is_some() {
                    tint.a *= glyph.color.a;
                }
                emit(
                    page,
                    glyph.source,
                    origin + glyph.position * scale as i32 + offset,
                    glyph.source.size() * scale,
                    tint,
                );
            }
        }
    }

    /// Appends the UI quads of `layout` at `origin` (UI pixels) to `out`.
    pub fn push_ui_quads(
        &self,
        layout: &TextLayout,
        origin: IVec2,
        style: &TextDrawStyle,
        visible_chars: Option<usize>,
        out: &mut Vec<UiQuad>,
    ) {
        self.for_each_quad(
            layout,
            origin,
            style,
            visible_chars,
            |image, source, position, size, tint| {
                out.push(UiQuad {
                    image: image.clone(),
                    source: Some(source),
                    position,
                    size,
                    tint,
                    flip_x: false,
                    flip_y: false,
                });
            },
        );
    }

    /// Appends world sprites for `layout` at `origin` (world pixels) to `out`, all sharing
    /// `sort_key` and `stable_id` (the batcher keeps their order, so shadows stay underneath).
    #[allow(clippy::too_many_arguments)]
    pub fn push_world_sprites(
        &self,
        layout: &TextLayout,
        origin: IVec2,
        z: f32,
        style: &TextDrawStyle,
        visible_chars: Option<usize>,
        sort_key: SpriteSortKey,
        stable_id: u64,
        out: &mut Vec<ExtractedSprite>,
    ) {
        self.for_each_quad(
            layout,
            origin,
            style,
            visible_chars,
            |image, source, position, size, tint| {
                let scale = size.as_vec2() / source.size().as_vec2();
                out.push(ExtractedSprite {
                    image: image.clone(),
                    source_rect: Some(source),
                    flip_x: false,
                    flip_y: false,
                    tint,
                    pivot: Vec2::ZERO,
                    palette: None,
                    translation: Vec3::new(position.x as f32, position.y as f32, z),
                    linear: Mat2::from_diagonal(scale),
                    sort_key,
                    stable_id,
                    mask_interaction: Default::default(),
                });
            },
        );
    }
}

/// Named fonts (a resource). Themes and [`Text2d`] refer to fonts by name.
#[derive(Debug, Default)]
pub struct Fonts {
    fonts: HashMap<String, Font>,
    pending: Vec<(String, Handle<FontAsset>)>,
    errors: Vec<(String, String)>,
}

impl Fonts {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers (or replaces) `font` under `name`.
    pub fn insert(&mut self, name: impl Into<String>, font: Font) {
        self.fonts.insert(name.into(), font);
    }

    /// The font called `name`.
    pub fn get(&self, name: &str) -> Option<&Font> {
        self.fonts.get(name)
    }

    /// Whether a font called `name` is ready.
    pub fn contains(&self, name: &str) -> bool {
        self.fonts.contains_key(name)
    }

    /// Names of the ready fonts.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.fonts.keys().map(String::as_str)
    }

    /// Starts loading the `.fnt` file at `path` and registers it as `name` once it (and its
    /// parse) succeeds; see [`resolve_pending`](Self::resolve_pending).
    pub fn load(&mut self, name: impl Into<String>, path: &str, assets: &mut AssetServer) {
        let handle = assets.load_font(path);
        self.pending.push((name.into(), handle));
    }

    /// Turns loaded `.fnt` assets into fonts (loading their pages). Returns how many fonts
    /// became ready. Failures are kept in [`errors`](Self::errors).
    pub fn resolve_pending(&mut self, assets: &mut AssetServer) -> usize {
        let mut ready = 0;
        let pending = std::mem::take(&mut self.pending);
        for (name, handle) in pending {
            match assets.state(&handle) {
                AssetLoadState::Loaded => {
                    let Some(asset) = assets.get(&handle).cloned() else {
                        continue;
                    };
                    match Font::from_asset(&asset, assets) {
                        Ok(font) => {
                            self.fonts.insert(name, font);
                            ready += 1;
                        }
                        Err(e) => self.errors.push((name, e.to_string())),
                    }
                }
                AssetLoadState::Loading => self.pending.push((name, handle)),
                AssetLoadState::Failed(e) => self.errors.push((name, e)),
                AssetLoadState::NotFound => {
                    self.errors.push((name, "font asset not found".to_owned()));
                }
            }
        }
        ready
    }

    /// Fonts still loading.
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// `(name, error)` for fonts that failed to load or parse.
    pub fn errors(&self) -> &[(String, String)] {
        &self.errors
    }
}

/// World-space text drawn as sprites through the renderer at whole-pixel positions.
///
/// Place it with a `Transform` (or `GlobalTransform`); `anchor` picks the point of the layout
/// box at that position (`(0, 0)` top-left, `(0.5, 1)` bottom-centre). Sorts like a sprite
/// with the entity's `RenderLayer` and `YSort`.
#[derive(Debug, Clone, PartialEq)]
pub struct Text2d {
    /// Text with optional `[c=…]` colour markup (`#hex` colours only).
    pub text: String,
    /// Font name in [`Fonts`].
    pub font: String,
    /// Wrapping, alignment, spacing and default colour.
    pub options: LayoutOptions,
    /// Shadow and integer scale.
    pub style: TextDrawStyle,
    /// Anchor inside the layout box in `[0, 1]²`.
    pub anchor: Vec2,
    /// Characters to show (typewriter); `None` shows everything.
    pub visible_chars: Option<usize>,
}

impl Text2d {
    /// Left-aligned text in `font` with a top-left anchor.
    pub fn new(text: impl Into<String>, font: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            font: font.into(),
            options: LayoutOptions::default(),
            style: TextDrawStyle::default(),
            anchor: Vec2::ZERO,
            visible_chars: None,
        }
    }
}

/// Extract system: pushes the glyph sprites of every visible [`Text2d`] into
/// [`ExtractedSprites`]. Register it after `RenderPlugin` (whose extract clears the list).
pub fn extract_text2d(world: &World, res: &Resources, render_world: &mut Resources) {
    let Some(fonts) = res.get::<Fonts>() else {
        return;
    };
    let out = render_world.get_or_insert_default::<ExtractedSprites>();
    let mut query = world.query::<(
        Entity,
        &Text2d,
        Option<&Transform>,
        Option<&GlobalTransform>,
        Option<&Visibility>,
        Option<&RenderLayer>,
        Option<&YSort>,
    )>();
    for (entity, text, transform, global, visibility, layer, ysort) in query.iter() {
        if visibility.is_some_and(|v| !v.visible) {
            continue;
        }
        let Some(font) = fonts.get(&text.font) else {
            continue;
        };
        let position = match (global, transform) {
            (Some(g), _) => g.0.w_axis.truncate(),
            (None, Some(t)) => t.position,
            (None, None) => Vec3::ZERO,
        };
        #[cfg(feature = "i18n")]
        let resolved = res.get::<crate::i18n::Localizer>().and_then(|locale| {
            world
                .get::<&crate::i18n::Message>(entity)
                .ok()
                .map(|m| locale.get(&m))
        });
        #[cfg(feature = "i18n")]
        let content = resolved.as_deref().unwrap_or(&text.text);
        #[cfg(not(feature = "i18n"))]
        let content = &text.text;
        let spans = parse_markup(content, |_| None);
        let layout = font.layout(&spans, &text.options);
        let size = (layout.size * text.style.scale.max(1)).as_vec2();
        let origin = (position.truncate() - text.anchor * size)
            .round()
            .as_ivec2();
        let key = SpriteSortKey::new(layer.copied().unwrap_or_default(), ysort, position.y);
        font.push_world_sprites(
            &layout,
            origin,
            position.z,
            &text.style,
            text.visible_chars,
            key,
            entity.to_bits().get(),
            &mut out.sprites,
        );
    }
}

/// Registers [`Fonts`], resolves `Fonts::load` requests every `Update`, and extracts
/// [`Text2d`] entities. Add it after `RenderPlugin` (and after `AssetPlugin` for `.fnt` loads).
#[derive(Debug, Default)]
pub struct TextPlugin;

impl engine_core::Plugin for TextPlugin {
    fn build(&self, app: &mut engine_core::App) {
        if !app.resources.contains::<Fonts>() {
            app.insert_resource(Fonts::new());
        }
        app.add_system(engine_core::Stage::Update, |_world, res| {
            let pending = res.get::<Fonts>().is_some_and(|f| f.pending_count() > 0);
            if !pending {
                return;
            }
            let (Some(mut fonts), Some(mut assets)) =
                (res.remove::<Fonts>(), res.remove::<AssetServer>())
            else {
                return;
            };
            fonts.resolve_pending(&mut assets);
            res.insert(assets);
            res.insert(fonts);
        });
        app.add_extract_system(extract_text2d);
        #[cfg(feature = "modern-text")]
        app.add_extract_system(crate::modern_atlas::extract_modern_text2d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bmfont::FixedGridFont;

    fn grid_font(server: &mut AssetServer) -> Font {
        let metrics = BmFont::fixed_grid(&FixedGridFont {
            page: "g.png".into(),
            cell_size: UVec2::new(3, 5),
            columns: 16,
            spacing: 1,
            ..FixedGridFont::default()
        })
        .unwrap();
        let page = server.insert(ImageAsset::solid(48, 30, [255; 4]));
        Font::new(metrics, vec![page])
    }

    #[test]
    fn quads_are_whole_pixels_shadows_first_and_respect_reveal() {
        let mut server = AssetServer::new("");
        let font = grid_font(&mut server);
        let layout = font.layout_plain("ab c", &LayoutOptions::default());
        let shadow = Color::from_rgba8(0, 0, 0, 128);
        let style = TextDrawStyle {
            shadow: Some(TextShadow::one_pixel(shadow)),
            scale: 2,
        };
        let mut quads = Vec::new();
        font.push_ui_quads(&layout, IVec2::new(10, 20), &style, Some(2), &mut quads);
        // 'a' and 'b' visible: 2 shadows then 2 glyphs.
        assert_eq!(quads.len(), 4);
        assert_eq!(quads[0].position, IVec2::new(12, 22));
        assert_eq!(quads[0].tint, shadow);
        assert_eq!(quads[1].position, IVec2::new(20, 22)); // 'b' at 10 + 4 * 2, shadow + 2
        assert_eq!(quads[2].position, IVec2::new(10, 20));
        assert_eq!(quads[2].tint, Color::WHITE);
        assert_eq!(quads[2].size, UVec2::new(6, 10));
        let a = font.metrics.glyph('a').unwrap();
        assert_eq!(
            quads[2].source,
            Some(engine_render::SpriteRect::new(a.x, a.y, 3, 5))
        );

        quads.clear();
        font.push_ui_quads(
            &layout,
            IVec2::ZERO,
            &TextDrawStyle::default(),
            None,
            &mut quads,
        );
        assert_eq!(quads.len(), 3); // whitespace never produces a quad
        assert_eq!(quads[2].position, IVec2::new(12, 0));
    }

    #[test]
    fn text2d_extracts_snapped_sprites_and_fonts_resolve_loads() {
        let mut server = AssetServer::new("");
        let font = grid_font(&mut server);
        let mut fonts = Fonts::new();
        fonts.insert("ui", font);
        let mut res = Resources::new();
        res.insert(fonts);
        res.insert(server);
        let mut world = World::new();
        let mut text = Text2d::new("hi", "ui");
        text.anchor = Vec2::new(0.5, 1.0);
        world.spawn((text, Transform::from_xy(100.4, 50.0)));
        world.spawn((Text2d::new("x", "missing"), Transform::from_xy(0.0, 0.0)));
        let mut render_world = Resources::new();
        extract_text2d(&world, &res, &mut render_world);
        let sprites = &render_world.get::<ExtractedSprites>().unwrap().sprites;
        assert_eq!(sprites.len(), 2);
        // Box 8x5 (two 4 px advances), anchored bottom-centre at (100.4, 50) -> (96, 45).
        assert_eq!(sprites[0].translation, Vec3::new(96.0, 45.0, 0.0));
        assert_eq!(sprites[1].translation, Vec3::new(100.0, 45.0, 0.0));

        let mut fonts = res.remove::<Fonts>().unwrap();
        let mut assets = res.remove::<AssetServer>().unwrap();
        let fnt = "common lineHeight=8 base=6 pages=1\npage id=0 file=\"p.png\"\nchar id=65 x=0 y=0 width=4 height=6 xadvance=5";
        let handle = assets.insert(FontAsset {
            path: "fonts/a.fnt".into(),
            base_dir: "fonts".into(),
            fnt_text: fnt.into(),
        });
        fonts.pending.push(("a".into(), handle));
        assert_eq!(fonts.resolve_pending(&mut assets), 1);
        assert!(fonts.contains("a"));
        assert_eq!(fonts.get("a").unwrap().pages.len(), 1);
    }
}
