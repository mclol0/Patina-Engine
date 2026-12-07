//! GPU-free 2D screen-to-world unprojection, reverse-`SpriteSortKey` CPU hit-testing,
//! entity foot-contact extraction, and `h_assumption` contract (`ADR-0011` `S1`).
//!
//! Per `engine_core::world_space` (`ADR-0008`), `H` is **never** `Transform.position.z` or
//! `YSort::elevation`. `S1` records exact `plane_xy`, entity/sprite `foot_contact_xy`, and an
//! explicit `h_assumption` (`0.0` ground default unless supplied by a game [`PinDescriber`]).

use std::sync::Arc;

use engine_assets::AssetServer;
use engine_core::{
    Entity, GlobalTransform, InheritedVisibility, RenderLayer, Resources, Transform,
    ViewportConfig, Visibility, World, YSort, world_space,
};
use engine_ecs::Name;
use engine_render::{
    Camera2d, CameraZoom, SceneView, Sprite, SpriteSortKey, ViewportLayout,
    composite_sharp_bilinear_sample, composite_source_texel, sub_pixel_shift,
};
use glam::{IVec2, UVec2, Vec2};
use serde::{Deserialize, Serialize};

/// Coordinate domain of a saved `S1` world-comment pin (`ADR-0011` R3 Fix 5 allow-list).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PinSpace {
    /// Inside the 2D pixel-art scene aperture (`ViewportLayout::visible_rect`).
    World2d,
    /// Retained UI quad, letterbox/pillarbox bar, or integer-zoom crop band.
    Ui,
}

/// Geometric shape of an `S1` pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PinKind {
    /// Single-pixel point reticle.
    Point,
    /// Rectangular drag-box selection.
    RegionBox,
}

/// Provenance of `h_assumption` in `comment.json` (`ADR-0011` R3 Fix 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HAssumptionSource {
    /// Default ground-plane assumption (`H = 0.0`).
    GroundZero,
    /// Domain height supplied explicitly by the game's [`PinDescriber`].
    PinDescriber,
}

/// Allow-listed domain context returned by an optional game [`PinDescriber`] (`ADR-0011` R3 Fix 5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinDescription {
    /// Concise human-readable label (e.g. `"player @ area_01 (12, 8)"`).
    pub label: String,
    /// Optional domain kind slug (`"actor"`, `"prop"`, `"tile"`, `"hud"`).
    pub entity_kind: Option<String>,
    /// Optional domain tile coordinate `[tile_x, tile_y]`.
    pub tile_coord: Option<[i32; 2]>,
    /// Optional domain foot-contact position `[x, y]` on the 2D world plane.
    pub foot_contact_xy: Option<[f32; 2]>,
    /// Optional explicit height `H` above ground in world px (never `Transform.z` or `YSort::elevation`).
    pub height_h: Option<f32>,
    /// Optional redacted one-line domain summary.
    pub details: Option<String>,
}

/// CPU sprite hit-test result in reverse [`SpriteSortKey`] draw order.
#[derive(Debug, Clone, PartialEq)]
pub struct SpriteHitInfo {
    /// Hit ECS entity handle.
    pub entity: Entity,
    /// Optional entity [`Name`].
    pub name: Option<String>,
    /// World-plane AABB `[min_x, min_y, max_x, max_y]`.
    pub world_aabb: [f32; 4],
    /// Window physical-pixel AABB `[min_x, min_y, max_x, max_y]` for frame annotation.
    pub screen_aabb: [f32; 4],
    /// Entity/sprite foot contact `[x, y]` on the 2D world plane.
    pub foot_contact_xy: [f32; 2],
    /// Physical window pixel coordinate `[x, y]` of `foot_contact_xy`.
    pub foot_contact_screen_px: [f32; 2],
}

/// Input passed to [`PinDescriber::describe_pin`].
#[derive(Debug, Clone)]
pub struct PinQuery {
    /// Resolved coordinate space (`World2d` or `Ui`).
    pub pin_space: PinSpace,
    /// Physical window pixel `[x, y]`.
    pub window_physical_px: [f32; 2],
    /// Logical window pixel `[x, y]`.
    pub window_logical_px: [f32; 2],
    /// Sampled `SceneTarget` texel `[x, y]` (when `pin_space == PinSpace::World2d`).
    pub scene_texel: Option<[i32; 2]>,
    /// Unprojected 2D world-plane position `[x, y]` (when `pin_space == PinSpace::World2d`).
    pub plane_xy: Option<[f32; 2]>,
    /// Topmost drawn ECS sprite hit at `plane_xy`, if any.
    pub sprite_hit: Option<SpriteHitInfo>,
}

/// Optional game hook supplying domain-specific labels, foot contact, and height `H` (`ADR-0011` R3).
pub trait PinDescriber: Send + Sync + 'static {
    /// Describes the world or UI element under `query`.
    fn describe_pin(
        &self,
        world: &World,
        res: &Resources,
        query: &PinQuery,
    ) -> Option<PinDescription>;
}

/// Resource wrapper holding a game's [`PinDescriber`].
#[derive(Clone)]
pub struct PinDescriberResource(pub Arc<dyn PinDescriber>);

impl PinDescriberResource {
    /// Wraps `describer` for insertion into `App::resources`.
    pub fn new<D: PinDescriber>(describer: D) -> Self {
        Self(Arc::new(describer))
    }
}

/// Camera and viewport inputs for 2D unprojection.
#[derive(Debug, Clone)]
pub struct Unproject2dParams {
    /// Viewport scaling configuration.
    pub viewport: ViewportConfig,
    /// Physical window surface dimensions in pixels.
    pub surface_size: UVec2,
    /// Window DPI scale factor.
    pub scale_factor: f32,
    /// GPU maximum 2D texture dimension (`8192` default).
    pub max_texture_dimension: u32,
    /// Active 2D camera center and integer zoom.
    pub camera: Camera2d,
    /// Active integer zoom steps from [`CameraZoom`], if any.
    pub zoom_steps: u32,
    /// Maximum allowed zoom ratio from [`CameraZoom`] (`f32::INFINITY` when unbounded).
    pub zoom_max_ratio: f32,
    /// Grid tile width/height in world pixels (`16` default) used when no `PinDescriber` overrides `tile_coord`.
    pub tile_size_px: u32,
    /// Optional physical-pixel UI rectangles `[min_x, min_y, max_x, max_y]` classifying clicks as [`PinSpace::Ui`].
    pub ui_hit_rects_physical: Vec<[f32; 4]>,
}

impl Default for Unproject2dParams {
    fn default() -> Self {
        Self {
            viewport: ViewportConfig::default(),
            surface_size: UVec2::new(1280, 720),
            scale_factor: 1.0,
            max_texture_dimension: 8192,
            camera: Camera2d::default(),
            zoom_steps: 0,
            zoom_max_ratio: f32::INFINITY,
            tile_size_px: 16,
            ui_hit_rects_physical: Vec::new(),
        }
    }
}

impl Unproject2dParams {
    /// Extracts live camera, zoom, and viewport parameters from `world` and `res`.
    pub fn from_world_and_resources(
        world: &World,
        res: &Resources,
        fallback_surface_size: UVec2,
        tile_size_px: u32,
    ) -> Self {
        let viewport = res.get::<ViewportConfig>().cloned().unwrap_or_default();
        let (surface_size, scale_factor) = res.get::<engine_platform::WindowResource>().map_or(
            (fallback_surface_size.max(UVec2::ONE), 1.0),
            |w| {
                (
                    w.physical_size.max(UVec2::ONE),
                    (w.scale_factor as f32).max(0.01),
                )
            },
        );

        // Match engine_render camera selection: lowest Entity::id() with Camera2d wins over resource.
        let mut best_cam: Option<(u32, Camera2d, Option<CameraZoom>)> = None;
        for (entity, cam, cz) in world
            .query::<(Entity, &Camera2d, Option<&CameraZoom>)>()
            .iter()
        {
            if best_cam.is_none_or(|(best_id, _, _)| entity.id() < best_id) {
                best_cam = Some((entity.id(), *cam, cz.copied()));
            }
        }
        let (camera, zoom_opt) = match best_cam {
            Some((_, cam, cz)) => (cam, cz),
            None => (res.get::<Camera2d>().copied().unwrap_or_default(), None),
        };
        let (zoom_steps, zoom_max_ratio) = match zoom_opt {
            Some(cz) => (cz.steps, cz.max_ratio()),
            None => (0, f32::INFINITY),
        };

        Self {
            viewport,
            surface_size,
            scale_factor,
            max_texture_dimension: 8192,
            camera,
            zoom_steps,
            zoom_max_ratio,
            tile_size_px: tile_size_px.max(1),
            ui_hit_rects_physical: Vec::new(),
        }
    }
}

/// Complete unprojected 2D / UI pin result ready for annotation and `comment.json` serialization.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedPin2d {
    /// `Point` or `RegionBox`.
    pub kind: PinKind,
    /// `World2d` or `Ui`.
    pub pin_space: PinSpace,
    /// Anchor physical window pixel `[x, y]`.
    pub window_physical_px: [f32; 2],
    /// Anchor logical window pixel `[x, y]`.
    pub window_logical_px: [f32; 2],
    /// Optional `[min_px, max_px]` physical coordinates when `kind == PinKind::RegionBox`.
    pub region_box_physical_px: Option<[[f32; 2]; 2]>,
    /// Sampled `SceneTarget` texel `[x, y]` (interior texels start at `[1, 1]`).
    pub scene_texel: Option<[i32; 2]>,
    /// Unprojected 2D world-plane coordinate `[x, y]` (`+X` right, `+Y` down).
    pub plane_xy: Option<[f32; 2]>,
    /// Entity/sprite foot contact `[x, y]` on the 2D world plane, if an entity was hit or described.
    pub foot_contact_xy: Option<[f32; 2]>,
    /// Explicit height assumption `H` in world px (never `Transform.z` or `YSort::elevation`).
    pub h_assumption: f32,
    /// Source of `h_assumption` (`GroundZero` vs `PinDescriber`).
    pub h_assumption_source: HAssumptionSource,
    /// Lighting-space `(X, Y, H) = world_space::from_plane(plane_xy, h_assumption)` when in `World2d`.
    pub world_xyh: Option<[f32; 3]>,
    /// Grid tile coordinate `[tile_x, tile_y]` when in `World2d`.
    pub tile_coord: Option<[i32; 2]>,
    /// Topmost drawn ECS sprite hit, if any.
    pub sprite_hit: Option<SpriteHitInfo>,
    /// Optional domain description from [`PinDescriber`].
    pub describer: Option<PinDescription>,
    /// Computed active `ViewportLayout` used for this frame.
    pub drawn_layout: ViewportLayout,
    /// Effective zoom steps drawn (`0` when unzoomed).
    pub effective_zoom_steps: u32,
}

/// Unprojects a window physical pixel (and optional drag-box corner `region_end_px`) into
/// [`PinSpace::World2d`] or [`PinSpace::Ui`], performs reverse-[`SpriteSortKey`] hit-testing,
/// extracts foot contact + `h_assumption`, and queries any registered [`PinDescriber`].
pub fn unproject_2d_pin(
    world: &World,
    res: &Resources,
    params: &Unproject2dParams,
    physical_px: Vec2,
    region_end_px: Option<Vec2>,
) -> ResolvedPin2d {
    let scale_factor = params.scale_factor.max(0.01);
    let (kind, anchor_px, region_box_physical_px) = match region_end_px {
        Some(end_px) if (end_px - physical_px).length() >= 4.0 => {
            let min_p = physical_px.min(end_px);
            let max_p = physical_px.max(end_px);
            let center = 0.5 * (min_p + max_p);
            (
                PinKind::RegionBox,
                center,
                Some([[min_p.x, min_p.y], [max_p.x, max_p.y]]),
            )
        }
        _ => (PinKind::Point, physical_px, None),
    };

    let logical_px = anchor_px / scale_factor;
    let base = ViewportLayout::compute_clamped(
        &params.viewport,
        params.surface_size.max(UVec2::ONE),
        params.max_texture_dimension.max(4),
    );
    let (vis_lo, vis_hi) = base.visible_rect();
    let vis_non_empty = vis_hi.x > vis_lo.x && vis_hi.y > vis_lo.y;

    let allowed = base.zoom_scales(params.zoom_max_ratio).count();
    let clamped_steps = params
        .zoom_steps
        .min(u32::try_from(allowed).unwrap_or(u32::MAX));
    let zoomed_candidate = base.zoomed(clamped_steps);
    let (drawn, effective_zoom_steps) =
        if clamped_steps > 0 && zoomed_candidate != base && vis_non_empty {
            (zoomed_candidate, clamped_steps)
        } else {
            (base, 0)
        };

    let px_i = IVec2::new(anchor_px.x.floor() as i32, anchor_px.y.floor() as i32);
    let in_ui_rect = params.ui_hit_rects_physical.iter().any(|r| {
        anchor_px.x >= r[0] && anchor_px.x < r[2] && anchor_px.y >= r[1] && anchor_px.y < r[3]
    });
    let inside_aperture = vis_non_empty
        && px_i.x >= vis_lo.x
        && px_i.y >= vis_lo.y
        && px_i.x < vis_hi.x
        && px_i.y < vis_hi.y;

    if in_ui_rect || !inside_aperture {
        let query = PinQuery {
            pin_space: PinSpace::Ui,
            window_physical_px: [anchor_px.x, anchor_px.y],
            window_logical_px: [logical_px.x, logical_px.y],
            scene_texel: None,
            plane_xy: None,
            sprite_hit: None,
        };
        let describer = res
            .get::<PinDescriberResource>()
            .and_then(|d| d.0.describe_pin(world, res, &query));
        return ResolvedPin2d {
            kind,
            pin_space: PinSpace::Ui,
            window_physical_px: [anchor_px.x, anchor_px.y],
            window_logical_px: [logical_px.x, logical_px.y],
            region_box_physical_px,
            scene_texel: None,
            plane_xy: None,
            foot_contact_xy: None,
            h_assumption: 0.0,
            h_assumption_source: HAssumptionSource::GroundZero,
            world_xyh: None,
            tile_coord: None,
            sprite_hit: None,
            describer,
            drawn_layout: drawn,
            effective_zoom_steps,
        };
    }

    let density = drawn.scene_density.max(1);
    let scene_size = drawn.scene_size();
    let view = SceneView::new(
        params.camera.position,
        params.camera.zoom.max(1).saturating_mul(density),
        scene_size,
    );
    let shift = drawn
        .texel_upscale()
        .map_or(IVec2::ZERO, |ts| sub_pixel_shift(view.snap.frac, ts));

    let sampled: Option<(IVec2, Vec2)> = if drawn.texel_upscale().is_some() {
        composite_source_texel(&drawn, shift, px_i).map(|texel| {
            let plane =
                (texel.as_vec2() + view.target_origin_texels().as_vec2()) / (view.zoom as f32);
            (texel, plane)
        })
    } else {
        composite_sharp_bilinear_sample(&drawn, view.snap.frac, px_i).map(|(t0, t1, blend)| {
            let nearest = IVec2::new(
                if blend.x < 0.5 { t0.x } else { t1.x },
                if blend.y < 0.5 { t0.y } else { t1.y },
            );
            let interp_texel = t0.as_vec2() + (t1 - t0).as_vec2() * blend;
            let plane = (interp_texel + view.target_origin_texels().as_vec2()) / (view.zoom as f32);
            (nearest, plane)
        })
    };

    let Some((scene_texel, plane_xy)) = sampled else {
        let query = PinQuery {
            pin_space: PinSpace::Ui,
            window_physical_px: [anchor_px.x, anchor_px.y],
            window_logical_px: [logical_px.x, logical_px.y],
            scene_texel: None,
            plane_xy: None,
            sprite_hit: None,
        };
        let describer = res
            .get::<PinDescriberResource>()
            .and_then(|d| d.0.describe_pin(world, res, &query));
        return ResolvedPin2d {
            kind,
            pin_space: PinSpace::Ui,
            window_physical_px: [anchor_px.x, anchor_px.y],
            window_logical_px: [logical_px.x, logical_px.y],
            region_box_physical_px,
            scene_texel: None,
            plane_xy: None,
            foot_contact_xy: None,
            h_assumption: 0.0,
            h_assumption_source: HAssumptionSource::GroundZero,
            world_xyh: None,
            tile_coord: None,
            sprite_hit: None,
            describer,
            drawn_layout: drawn,
            effective_zoom_steps,
        };
    };

    let sprite_hit =
        hit_test_sprites_reverse_draw_order(world, res, plane_xy, &drawn, &view, shift);
    let query = PinQuery {
        pin_space: PinSpace::World2d,
        window_physical_px: [anchor_px.x, anchor_px.y],
        window_logical_px: [logical_px.x, logical_px.y],
        scene_texel: Some([scene_texel.x, scene_texel.y]),
        plane_xy: Some([plane_xy.x, plane_xy.y]),
        sprite_hit: sprite_hit.clone(),
    };
    let describer = res
        .get::<PinDescriberResource>()
        .and_then(|d| d.0.describe_pin(world, res, &query));

    let foot_contact_xy = describer
        .as_ref()
        .and_then(|d| d.foot_contact_xy)
        .or_else(|| sprite_hit.as_ref().map(|h| h.foot_contact_xy));

    let (h_assumption, h_assumption_source) = match describer.as_ref().and_then(|d| d.height_h) {
        Some(h) if h.is_finite() => (h, HAssumptionSource::PinDescriber),
        _ => (0.0, HAssumptionSource::GroundZero),
    };

    let world_xyh_vec = world_space::from_plane(plane_xy, h_assumption);
    let tile_size = params.tile_size_px.max(1) as f32;
    let ground_xy = world_space::ground_under(plane_xy, h_assumption);
    let default_tile = [
        (ground_xy.x / tile_size).floor() as i32,
        (ground_xy.y / tile_size).floor() as i32,
    ];
    let tile_coord = describer
        .as_ref()
        .and_then(|d| d.tile_coord)
        .or(Some(default_tile));

    ResolvedPin2d {
        kind,
        pin_space: PinSpace::World2d,
        window_physical_px: [anchor_px.x, anchor_px.y],
        window_logical_px: [logical_px.x, logical_px.y],
        region_box_physical_px,
        scene_texel: Some([scene_texel.x, scene_texel.y]),
        plane_xy: Some([plane_xy.x, plane_xy.y]),
        foot_contact_xy,
        h_assumption,
        h_assumption_source,
        world_xyh: Some([world_xyh_vec.x, world_xyh_vec.y, world_xyh_vec.z]),
        tile_coord,
        sprite_hit,
        describer,
        drawn_layout: drawn,
        effective_zoom_steps,
    }
}

/// Maps a 2D world-plane point to physical window pixel coordinates for overlay/annotation drawing.
pub fn world_plane_to_physical_px(
    plane_xy: Vec2,
    drawn: &ViewportLayout,
    view: &SceneView,
    shift: IVec2,
) -> Vec2 {
    let target_texel = view.world_to_target(plane_xy) - Vec2::ONE;
    if let Some(ts) = drawn.texel_upscale() {
        drawn.dst_origin.as_vec2() + target_texel * (ts as f32) - shift.as_vec2()
    } else {
        let scene = drawn.scene_size().max(UVec2::ONE).as_vec2();
        let scale_xy = drawn.dst_size.as_vec2() / scene;
        drawn.dst_origin.as_vec2() + (target_texel - view.snap.frac) * scale_xy
    }
}

fn hit_test_sprites_reverse_draw_order(
    world: &World,
    res: &Resources,
    plane_xy: Vec2,
    drawn: &ViewportLayout,
    view: &SceneView,
    shift: IVec2,
) -> Option<SpriteHitInfo> {
    let assets = res.get::<AssetServer>();
    let mut candidates: Vec<(SpriteSortKey, u64, Entity)> = Vec::new();

    for (entity, _sprite, transform, global, vis, inh_vis, layer, ysort) in world
        .query::<(
            Entity,
            &Sprite,
            Option<&Transform>,
            Option<&GlobalTransform>,
            Option<&Visibility>,
            Option<&InheritedVisibility>,
            Option<&RenderLayer>,
            Option<&YSort>,
        )>()
        .iter()
    {
        if vis.is_some_and(|v| !v.visible) || inh_vis.is_some_and(|iv| !iv.0) {
            continue;
        }
        let world_y = match (global, transform) {
            (Some(g), _) => g.0.w_axis.y,
            (None, Some(t)) => t.position.y,
            (None, None) => 0.0,
        };
        let sort_key = SpriteSortKey::new(layer.copied().unwrap_or_default(), ysort, world_y);
        candidates.push((sort_key, entity.to_bits().get(), entity));
    }

    // Reverse draw order: topmost-drawn sprite first.
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));

    for (_key, _bits, entity) in candidates {
        let Ok(sprite) = world.get::<&Sprite>(entity) else {
            continue;
        };
        let asset_img = assets.and_then(|server| server.get(&sprite.image));
        let (rect_x, rect_y, frame_w, frame_h) = match sprite.source_rect {
            Some(r) => (r.x, r.y, r.width, r.height),
            None => match asset_img {
                Some(img) => (0, 0, img.width, img.height),
                None => continue,
            },
        };
        if frame_w == 0 || frame_h == 0 {
            continue;
        }

        let (pivot_world, scale_xy) = match (
            world.get::<&GlobalTransform>(entity).ok(),
            world.get::<&Transform>(entity).ok(),
        ) {
            (Some(g), _) => (
                g.0.w_axis.truncate().truncate(),
                Vec2::new(
                    g.0.x_axis.truncate().truncate().length().max(0.0001),
                    g.0.y_axis.truncate().truncate().length().max(0.0001),
                ),
            ),
            (None, Some(t)) => (
                t.position.truncate(),
                Vec2::new(t.scale.x.abs().max(0.0001), t.scale.y.abs().max(0.0001)),
            ),
            (None, None) => (Vec2::ZERO, Vec2::ONE),
        };

        let size_world = Vec2::new(frame_w as f32, frame_h as f32) * scale_xy;
        // Flipping mirrors around `pivot` (`Sprite::pivot` docs in `engine_render`), so the pivot
        // stays at `pivot_world` while the frame's top-left shifts when `pivot != size / 2`.
        let effective_pivot_px = Vec2::new(
            if sprite.flip_x {
                frame_w as f32 - sprite.pivot.x
            } else {
                sprite.pivot.x
            },
            if sprite.flip_y {
                frame_h as f32 - sprite.pivot.y
            } else {
                sprite.pivot.y
            },
        );
        let min_world = pivot_world - effective_pivot_px * scale_xy;
        let max_world = min_world + size_world;

        if plane_xy.x < min_world.x
            || plane_xy.y < min_world.y
            || plane_xy.x >= max_world.x
            || plane_xy.y >= max_world.y
        {
            continue;
        }

        // Check non-transparent texel alpha when the RGBA8 asset is resident in `AssetServer`.
        if let Some(img) = asset_img
            && sprite.palette.is_none()
            && img.rgba8.len() == (img.width as usize * img.height as usize * 4)
        {
            let local_px = ((plane_xy - min_world) / scale_xy).floor();
            let mut lx = (local_px.x as i32).clamp(0, frame_w as i32 - 1) as u32;
            let mut ly = (local_px.y as i32).clamp(0, frame_h as i32 - 1) as u32;
            if sprite.flip_x {
                lx = (frame_w - 1).saturating_sub(lx);
            }
            if sprite.flip_y {
                ly = (frame_h - 1).saturating_sub(ly);
            }
            let ax = (rect_x + lx).min(img.width.saturating_sub(1));
            let ay = (rect_y + ly).min(img.height.saturating_sub(1));
            let alpha_idx = ((ay * img.width + ax) as usize) * 4 + 3;
            if img.rgba8.get(alpha_idx).copied().unwrap_or(255) == 0 {
                continue;
            }
        }

        let foot_world = match world.get::<&YSort>(entity) {
            Ok(ys) => Vec2::new(pivot_world.x, pivot_world.y + ys.foot_offset_y),
            Err(_) => Vec2::new(0.5 * (min_world.x + max_world.x), max_world.y),
        };
        let screen_min = world_plane_to_physical_px(min_world, drawn, view, shift);
        let screen_max = world_plane_to_physical_px(max_world, drawn, view, shift);
        let foot_screen = world_plane_to_physical_px(foot_world, drawn, view, shift);
        let name = world.get::<&Name>(entity).ok().map(|n| n.0.clone());

        return Some(SpriteHitInfo {
            entity,
            name,
            world_aabb: [min_world.x, min_world.y, max_world.x, max_world.y],
            screen_aabb: [
                screen_min.x.min(screen_max.x),
                screen_min.y.min(screen_max.y),
                screen_min.x.max(screen_max.x),
                screen_min.y.max(screen_max.y),
            ],
            foot_contact_xy: [foot_world.x, foot_world.y],
            foot_contact_screen_px: [foot_screen.x, foot_screen.y],
        });
    }

    None
}
