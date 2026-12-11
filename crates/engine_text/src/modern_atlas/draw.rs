use std::ops::Range;

use super::GlyphMode;
use engine_assets::{Handle, ImageAsset};
use engine_core::{
    Color, Entity, GlobalTransform, RenderLayer, Resources, Transform, Visibility, World, YSort,
};
use engine_render::{ExtractedSprite, ExtractedSprites, SpriteRect, SpriteSortKey, UiQuad};
use glam::{Mat2, Mat4, Vec2};

/// Glyph quad in presentation pixels relative to the layout's top-left corner.
#[derive(Debug, Clone)]
pub struct AtlasGlyph {
    pub image: Handle<ImageAsset>,
    pub source: SpriteRect,
    pub position: Vec2,
    pub size: Vec2,
    pub cluster: Range<usize>,
    pub mode: GlyphMode,
}

#[derive(Debug, Clone, Default)]
pub struct AtlasLayout {
    pub glyphs: Vec<AtlasGlyph>,
    pub size: Vec2,
}

impl AtlasGlyph {
    /// Builds the quad for this source cluster. Adjacent snap positions use the same rounding.
    pub fn ui_quad(&self, origin: Vec2, scale: f32, tint: Color) -> Option<UiQuad> {
        if !scale.is_finite() || scale <= 0. || !origin.is_finite() {
            return None;
        }
        let start = (origin + self.position * scale).round();
        let end = (origin + (self.position + self.size) * scale).round();
        let size = (end - start).as_uvec2();
        (size.x > 0 && size.y > 0).then(|| {
            UiQuad::new(self.image.clone(), self.source, start.as_ivec2())
                .with_size(size)
                .with_tint(tint)
        })
    }
}
impl AtlasLayout {
    /// Appends in shaped visual order. Shared quad boundaries are rounded in UI pixels.
    pub fn push_ui(&self, out: &mut Vec<UiQuad>, origin: Vec2, scale: f32, tint: Color) {
        out.extend(
            self.glyphs
                .iter()
                .filter_map(|g| g.ui_quad(origin, scale, tint)),
        );
    }
}

/// Add this component to a transformed entity to draw prepared modern text in World2d.
#[derive(Debug, Clone)]
pub struct ModernText2d {
    pub layout: AtlasLayout,
    pub scale: f32,
    pub tint: Color,
}

/// Registered by TextPlugin after normal sprite extraction.
pub fn extract_modern_text2d(world: &World, _: &Resources, render: &mut Resources) {
    let out = render.get_or_insert_default::<ExtractedSprites>();
    for (entity, text, local, global, visibility, layer, ysort) in world
        .query::<(
            Entity,
            &ModernText2d,
            Option<&Transform>,
            Option<&GlobalTransform>,
            Option<&Visibility>,
            Option<&RenderLayer>,
            Option<&YSort>,
        )>()
        .iter()
    {
        if visibility.is_some_and(|v| !v.visible) || !text.scale.is_finite() || text.scale <= 0. {
            continue;
        }
        let transform = global
            .map(|g| g.0)
            .or_else(|| local.map(Transform::compute_matrix))
            .unwrap_or(Mat4::IDENTITY);
        let origin = transform.w_axis.truncate();
        let axes = Mat2::from_cols(
            transform.x_axis.truncate().truncate(),
            transform.y_axis.truncate().truncate(),
        );
        let sort_key = SpriteSortKey::new(layer.copied().unwrap_or_default(), ysort, origin.y);
        for g in &text.layout.glyphs {
            let translation = transform.transform_point3((g.position * text.scale).extend(0.));
            out.sprites.push(ExtractedSprite {
                image: g.image.clone(),
                source_rect: Some(g.source),
                flip_x: false,
                flip_y: false,
                tint: text.tint,
                pivot: Vec2::ZERO,
                palette: None,
                translation,
                linear: axes * Mat2::from_diagonal(g.size * text.scale / g.source.size().as_vec2()),
                sort_key,
                stable_id: entity.to_bits().get(),
                mask_interaction: Default::default(),
            });
        }
    }
}
