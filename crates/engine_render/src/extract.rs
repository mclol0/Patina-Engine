//! `Stage::Extract`: copies visible sprites and the active camera into the `RenderWorld`.

use engine_assets::{Handle, ImageAsset};
use engine_core::{
    Color, Entity, GlobalTransform, InheritedVisibility, PreviousTransform, RenderLayer, Resources,
    Time, Transform, ViewportConfig, Visibility, World, YSort,
};
use engine_ecs::Parent;
use engine_platform::WindowResource;
use glam::{Mat2, Mat4, UVec2, Vec2, Vec3};

use crate::DEFAULT_INTERNAL_SIZE;
use crate::components::{Camera2d, Sprite, SpritePalette, SpriteRect};
use crate::math::{SceneView, SpriteSortKey, ViewportLayout};

/// A sprite snapshot ready for sorting and instancing.
#[derive(Debug, Clone)]
pub struct ExtractedSprite {
    /// Image to sample.
    pub image: Handle<ImageAsset>,
    /// Optional atlas frame.
    pub source_rect: Option<SpriteRect>,
    /// Horizontal mirror.
    pub flip_x: bool,
    /// Vertical mirror.
    pub flip_y: bool,
    /// Tint colour.
    pub tint: Color,
    /// Pivot in frame pixels.
    pub pivot: Vec2,
    /// Indexed palette remap (`image` is then an index image).
    pub palette: Option<SpritePalette>,
    /// World translation of the pivot (`z` is carried for the depth attachment).
    pub translation: Vec3,
    /// 2×2 linear part (rotation and scale) of the world transform.
    pub linear: Mat2,
    /// Draw-order key.
    pub sort_key: SpriteSortKey,
    /// Stable tie-breaker (entity bits for ECS sprites), so equal keys never flicker.
    pub stable_id: u64,
}

impl ExtractedSprite {
    /// Builds a snapshot of `sprite` placed by the world matrix `world`.
    pub fn new(sprite: &Sprite, world: &Mat4, sort_key: SpriteSortKey, stable_id: u64) -> Self {
        Self {
            image: sprite.image.clone(),
            source_rect: sprite.source_rect,
            flip_x: sprite.flip_x,
            flip_y: sprite.flip_y,
            tint: sprite.tint,
            pivot: sprite.pivot,
            palette: sprite.palette.clone(),
            translation: world.w_axis.truncate(),
            linear: Mat2::from_cols(
                world.x_axis.truncate().truncate(),
                world.y_axis.truncate().truncate(),
            ),
            sort_key,
            stable_id,
        }
    }
}

/// All sprites extracted this frame. [`extract_sprites`] clears and refills it; other plugins'
/// extract systems registered after `RenderPlugin` may push more (tiles, text glyphs, …).
#[derive(Debug, Clone, Default)]
pub struct ExtractedSprites {
    /// Unsorted sprite snapshots.
    pub sprites: Vec<ExtractedSprite>,
}

/// Camera snapshot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExtractedCamera {
    /// Centre of the view in world pixels.
    pub position: Vec2,
    /// Whole-number zoom (`>= 1`).
    pub zoom: u32,
}

impl From<Camera2d> for ExtractedCamera {
    fn from(c: Camera2d) -> Self {
        Self {
            position: c.position,
            zoom: c.zoom.max(1),
        }
    }
}

/// Per-frame view snapshot: camera plus the viewport configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedView {
    /// Active camera.
    pub camera: ExtractedCamera,
    /// Internal resolution, scaling mode, clear colour.
    pub viewport: ViewportConfig,
}

impl ExtractedView {
    /// World rectangle the scene will cover when presented to an output of `output_size`
    /// physical pixels (margin texels included), or to the bare internal resolution when the
    /// output size is unknown.
    pub fn world_bounds(&self, output_size: Option<UVec2>) -> ExtractedViewBounds {
        let logical = output_size.map_or(self.viewport.internal_size, |size| {
            ViewportLayout::compute(&self.viewport, size).logical_size
        });
        let logical = logical.max(self.viewport.internal_size);
        let (min, max) =
            SceneView::new(self.camera.position, self.camera.zoom, logical).world_bounds();
        ExtractedViewBounds { min, max }
    }
}

/// World-space rectangle visible this frame, written by [`extract_sprites`] next to
/// [`ExtractedView`] so later extract systems (tile chunks, particles) can cull coarse work
/// before pushing sprites. It is computed for the platform window; external targets of a
/// different size may see slightly more or less, so callers should cull with a margin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExtractedViewBounds {
    /// Top-left world corner (pixels, +Y down).
    pub min: Vec2,
    /// Bottom-right world corner.
    pub max: Vec2,
}

impl ExtractedViewBounds {
    /// The rectangle grown by `margin` world pixels on every side.
    #[must_use]
    pub fn expanded(self, margin: f32) -> Self {
        Self {
            min: self.min - Vec2::splat(margin),
            max: self.max + Vec2::splat(margin),
        }
    }

    /// Whether the rectangle `[min, max)` overlaps these bounds.
    pub fn overlaps(&self, min: Vec2, max: Vec2) -> bool {
        min.x < self.max.x && max.x > self.min.x && min.y < self.max.y && max.y > self.min.y
    }
}

/// Extract system: writes [`ExtractedSprites`], [`ExtractedView`] and [`ExtractedViewBounds`]
/// into the `RenderWorld`.
///
/// A sprite is skipped when its `Visibility` is hidden or its `InheritedVisibility` is false.
/// Root entities use their `Transform`, interpolated with `PreviousTransform` and
/// `Time::fixed_alpha()` when present; parented entities use `GlobalTransform` (plus the same
/// interpolated local offset).
pub fn extract_sprites(world: &World, res: &Resources, render_world: &mut Resources) {
    let alpha = res.get::<Time>().map_or(1.0, Time::fixed_alpha);

    let view = ExtractedView {
        camera: find_camera(world, res).into(),
        viewport: res
            .get::<ViewportConfig>()
            .cloned()
            .unwrap_or_else(|| ViewportConfig {
                internal_size: DEFAULT_INTERNAL_SIZE,
                ..ViewportConfig::default()
            }),
    };
    let window_size = res.get::<WindowResource>().map(|w| w.physical_size);
    render_world.insert(view.world_bounds(window_size));
    render_world.insert(view);

    let out = render_world.get_or_insert_default::<ExtractedSprites>();
    out.sprites.clear();

    let mut query = world.query::<(
        Entity,
        &Sprite,
        Option<&Transform>,
        Option<&PreviousTransform>,
        Option<&GlobalTransform>,
        Option<&Parent>,
        Option<&Visibility>,
        Option<&InheritedVisibility>,
        Option<&RenderLayer>,
        Option<&YSort>,
    )>();
    for (entity, sprite, transform, previous, global, parent, vis, inherited, layer, ysort) in
        query.iter()
    {
        if vis.is_some_and(|v| !v.visible) || inherited.is_some_and(|v| !v.0) {
            continue;
        }
        let interpolated = match (transform, previous) {
            (Some(t), Some(p)) => Some(Transform::interpolate(&p.0, t, alpha)),
            (Some(t), None) => Some(*t),
            _ => None,
        };
        let world_matrix = match (parent, global, interpolated) {
            (Some(_), Some(g), local) => {
                let mut m = g.0;
                if let (Some(local), Some(t)) = (local, transform) {
                    let delta = local.position - t.position;
                    m.w_axis += delta.extend(0.0);
                }
                m
            }
            (_, _, Some(local)) => local.compute_matrix(),
            (_, Some(g), None) => g.0,
            (_, None, None) => Mat4::IDENTITY,
        };
        let world_y = world_matrix.w_axis.y;
        let key = SpriteSortKey::new(layer.copied().unwrap_or_default(), ysort, world_y);
        out.sprites.push(ExtractedSprite::new(
            sprite,
            &world_matrix,
            key,
            entity.to_bits().get(),
        ));
    }
}

/// Entity camera with the lowest id, else a `Camera2d` resource, else the default camera.
fn find_camera(world: &World, res: &Resources) -> Camera2d {
    let mut query = world.query::<(Entity, &Camera2d)>();
    query
        .iter()
        .min_by_key(|(e, _)| e.to_bits().get())
        .map(|(_, c)| *c)
        .or_else(|| res.get::<Camera2d>().copied())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_assets::AssetServer;

    #[test]
    fn extracts_visible_sprites_camera_and_viewport() {
        let mut world = World::new();
        let mut server = AssetServer::new("assets");
        let image = server.insert(ImageAsset::solid(2, 2, [1, 2, 3, 255]));

        world.spawn((Camera2d::new(Vec2::new(5.0, 6.0)).with_zoom(2),));
        world.spawn((
            Sprite::new(image.clone()),
            Transform::from_xyz(10.0, 20.0, 1.0),
            RenderLayer::OVERHEAD,
        ));
        world.spawn((Sprite::new(image.clone()), Visibility::HIDDEN));
        world.spawn((Sprite::new(image.clone()), InheritedVisibility(false)));
        world.spawn((
            Sprite::new(image),
            Transform::from_xy(30.0, 0.0),
            PreviousTransform(Transform::from_xy(10.0, 0.0)),
        ));

        let res = Resources::new();
        let mut render_world = Resources::new();
        extract_sprites(&world, &res, &mut render_world);

        let view = render_world.get::<ExtractedView>().unwrap();
        assert_eq!(view.camera.position, Vec2::new(5.0, 6.0));
        assert_eq!(view.camera.zoom, 2);
        assert_eq!(view.viewport.internal_size, DEFAULT_INTERNAL_SIZE);

        let sprites = &render_world.get::<ExtractedSprites>().unwrap().sprites;
        assert_eq!(sprites.len(), 2);
        let overhead = sprites
            .iter()
            .find(|s| s.sort_key.layer() == RenderLayer::OVERHEAD.0)
            .unwrap();
        assert_eq!(overhead.translation, Vec3::new(10.0, 20.0, 1.0));
        assert_eq!(overhead.linear, Mat2::IDENTITY);
        // No `Time` resource: alpha = 1, i.e. the current transform.
        assert!(sprites.iter().any(|s| s.translation.x == 30.0));

        // Re-extracting replaces, never accumulates.
        extract_sprites(&world, &res, &mut render_world);
        assert_eq!(
            render_world
                .get::<ExtractedSprites>()
                .unwrap()
                .sprites
                .len(),
            2
        );
    }
}
