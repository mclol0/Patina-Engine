//! GPU-free maths for the pixel-perfect pipeline: integer viewport layout, camera texel
//! snapping, the sub-pixel composite shift, the scene view-projection and the sprite sort key.

use engine_core::{RenderLayer, ViewportConfig, YSort};
use glam::{IVec2, Mat4, UVec2, Vec2, Vec4};

/// World `z` range mapped into the scene's `[0, 1]` depth (`z ∈ [-DEPTH_RANGE, DEPTH_RANGE]`,
/// larger `z` is nearer). 2D sprites do not depth-test; this keeps every quad inside the clip
/// volume and reserves the depth attachment for the Phase 2 3D path.
pub const DEPTH_RANGE: f32 = 65_536.0;

/// Where the scene lands on the surface for one frame (integer scale, ADR-0002 §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewportLayout {
    /// Physical surface size in pixels.
    pub surface_size: UVec2,
    /// Logical scene size `W × H` in world units (excluding the margin). Equals
    /// `ViewportConfig::internal_size` except in `Expand` mode, where it grows to fill the
    /// window in whole logical units.
    pub logical_size: UVec2,
    /// Whole-number logical upscale factor `S >= 1`.
    pub scale: u32,
    /// Internal `SceneTarget` sample density per logical world unit (`1` by default; `2` for
    /// opt-in `2×` HD world rendering).
    pub scene_density: u32,
    /// Top-left of the `W*S × H*S` aperture on the surface (negative when cropped).
    pub dst_origin: IVec2,
    /// Aperture size `logical_size * scale` in physical pixels (or fitted aspect size).
    pub dst_size: UVec2,
}

impl ViewportLayout {
    /// Computes the layout for `surface_size` using `ViewportConfig::compute_viewport`
    /// (`Letterbox`: largest fitting scale with bars; `Expand`: same scale, logical size grown to
    /// cover the window rounded up to whole texels; `IntegerCrop`: smallest covering scale,
    /// edges cropped). The scale never drops below `1`.
    pub fn compute(config: &ViewportConfig, surface_size: UVec2) -> Self {
        let surface_size = surface_size.max(UVec2::ONE);
        let vp = config.compute_viewport(surface_size);
        Self {
            surface_size,
            logical_size: vp.logical_size.max(UVec2::ONE),
            scale: vp.scale_factor.max(1),
            scene_density: config.scene_density.max(1),
            dst_origin: vp.dst_origin_px,
            dst_size: vp.dst_size_px,
        }
    }

    /// Same as [`compute`](Self::compute), but clamps the logical size so the
    /// `(W*D + 2) × (H*D + 2)` scene target fits in `max_texture_dimension` texels.
    pub fn compute_clamped(
        config: &ViewportConfig,
        surface_size: UVec2,
        max_texture_dimension: u32,
    ) -> Self {
        let mut layout = Self::compute(config, surface_size);
        let density = layout.scene_density.max(1);
        let max_logical = UVec2::splat((max_texture_dimension.saturating_sub(2) / density).max(1));
        if layout.logical_size.cmpgt(max_logical).any() {
            let clamped = layout.logical_size.min(max_logical);
            let old_dst = layout.dst_size;
            let new_dst = if layout.is_fractional_upscale() {
                UVec2::new(
                    ((u64::from(old_dst.x) * u64::from(clamped.x))
                        / u64::from(layout.logical_size.x.max(1)))
                    .max(1) as u32,
                    ((u64::from(old_dst.y) * u64::from(clamped.y))
                        / u64::from(layout.logical_size.y.max(1)))
                    .max(1) as u32,
                )
            } else {
                clamped * layout.scale
            };
            let shrink = old_dst.as_ivec2() - new_dst.as_ivec2();
            layout.logical_size = clamped;
            layout.dst_size = new_dst;
            layout.dst_origin += shrink / 2;
        }
        layout
    }

    /// Whether `dst_size` differs from `logical_size * scale` (fractional sharp-bilinear upscale).
    pub fn is_fractional_upscale(&self) -> bool {
        self.dst_size != self.logical_size * self.scale.max(1)
    }

    /// Interior `SceneTarget` resolution in texels (`logical_size * scene_density`, excluding the
    /// 1-texel margin on each side).
    pub fn scene_size(&self) -> UVec2 {
        self.logical_size.max(UVec2::ONE) * self.scene_density.max(1)
    }

    /// Whole-number physical pixels per `SceneTarget` texel when `dst_size` is an exact integer
    /// multiple of [`scene_size`](Self::scene_size), or `None` when fractional / downsampling
    /// composite filtering is required.
    pub fn texel_upscale(&self) -> Option<u32> {
        let density = self.scene_density.max(1);
        (!self.is_fractional_upscale() && self.scale.is_multiple_of(density))
            .then(|| (self.scale / density).max(1))
    }

    /// Size of the scene target including the 1-texel margin on every edge.
    pub fn scene_target_size(&self) -> UVec2 {
        self.scene_size() + UVec2::splat(2)
    }
}

/// Split of a texel-space camera position into a whole-texel origin and a sub-texel remainder.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraSnap {
    /// `floor(position)`: the scene is rendered with the camera snapped here.
    pub texel_origin: IVec2,
    /// `position - floor(position)`, always in `[0, 1)`; applied at upscale.
    pub frac: Vec2,
}

impl CameraSnap {
    /// Splits `texel_position` per axis (`floor` + remainder, also for negative values).
    pub fn split(texel_position: Vec2) -> Self {
        let mut origin = texel_position.floor();
        let mut frac = texel_position - origin;
        // `x - floor(x)` can round up to exactly 1.0 for tiny negative x; keep frac in [0, 1).
        if frac.x >= 1.0 {
            origin.x += 1.0;
            frac.x = 0.0;
        }
        if frac.y >= 1.0 {
            origin.y += 1.0;
            frac.y = 0.0;
        }
        Self {
            texel_origin: origin.as_ivec2(),
            frac: frac.max(Vec2::ZERO),
        }
    }
}

/// Physical-pixel shift applied at upscale: `round(frac * scale)` per axis, in `[0, scale]`.
/// The composite samples `(d + shift) / scale`, i.e. the image moves by `-shift` pixels.
pub fn sub_pixel_shift(frac: Vec2, scale: u32) -> IVec2 {
    let s = scale.max(1);
    let shift = (frac.clamp(Vec2::ZERO, Vec2::ONE) * s as f32)
        .round()
        .as_ivec2();
    shift.clamp(IVec2::ZERO, IVec2::splat(s as i32))
}

/// Scene texel sampled by physical pixel `pixel` during integer `CompositeUpscale`, or `None`
/// for a letterbox bar. Mirrors the exact integer branch of `composite.wgsl`.
pub fn composite_source_texel(
    layout: &ViewportLayout,
    shift: IVec2,
    pixel: IVec2,
) -> Option<IVec2> {
    let d = pixel - layout.dst_origin;
    let size = layout.dst_size.as_ivec2();
    if d.x < 0 || d.y < 0 || d.x >= size.x || d.y >= size.y {
        return None;
    }
    let scale = layout.texel_upscale().unwrap_or(layout.scale.max(1)) as i32;
    let max = layout.scene_target_size().as_ivec2() - IVec2::ONE;
    Some(((d + shift) / scale + IVec2::ONE).clamp(IVec2::ZERO, max))
}

/// 4-tap sharp-bilinear (or linear-light bilinear downsample when `dst_size < scene_size`) sample
/// coordinates `(t0, t1, blend)` in `SceneTarget` texel space for physical pixel `pixel`, or
/// `None` for a letterbox bar. Mirrors the filtered branch of `composite.wgsl`.
pub fn composite_sharp_bilinear_sample(
    layout: &ViewportLayout,
    sub_texel_frac: Vec2,
    pixel: IVec2,
) -> Option<(IVec2, IVec2, Vec2)> {
    let d = pixel - layout.dst_origin;
    let dst = layout.dst_size.as_ivec2();
    if d.x < 0 || d.y < 0 || d.x >= dst.x || d.y >= dst.y {
        return None;
    }
    let scene = layout.scene_size().max(UVec2::ONE).as_ivec2();
    let raw_scale_xy = (dst.as_vec2() / scene.as_vec2()).max(Vec2::splat(0.0001));
    let sharpness = raw_scale_xy.max(Vec2::ONE);
    let frac = sub_texel_frac.clamp(Vec2::ZERO, Vec2::ONE);
    let src = (d.as_vec2() + Vec2::splat(0.5)) / raw_scale_xy + frac;
    let centered = src - Vec2::splat(0.5);
    let base_floor = centered.floor();
    let f = centered - base_floor;
    let f_sharp =
        ((f - Vec2::splat(0.5)) * sharpness + Vec2::splat(0.5)).clamp(Vec2::ZERO, Vec2::ONE);
    let min_t = IVec2::ONE;
    let max_t = IVec2::new(
        if frac.x > 0.0 { scene.x + 1 } else { scene.x },
        if frac.y > 0.0 { scene.y + 1 } else { scene.y },
    );
    let base_i = base_floor.as_ivec2();
    let t0 = (base_i + IVec2::ONE).clamp(min_t, max_t);
    let t1 = (base_i + IVec2::splat(2)).clamp(min_t, max_t);
    Some((t0, t1, f_sharp))
}

/// The camera as seen by the low-resolution scene for one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SceneView {
    /// Logical scene size `W × H` (excluding the margin).
    pub logical_size: UVec2,
    /// Whole-number camera zoom (`>= 1`).
    pub zoom: u32,
    /// Texel snap of the view's top-left corner.
    pub snap: CameraSnap,
}

impl SceneView {
    /// View of `logical_size` texels centred on `camera_position` (world pixels) at `zoom`.
    ///
    /// The top-left of the view sits at `camera_position * zoom - floor(logical_size / 2)` in
    /// world-texel units; its integer part becomes the render origin and its fraction the
    /// composite shift.
    pub fn new(camera_position: Vec2, zoom: u32, logical_size: UVec2) -> Self {
        let zoom = zoom.max(1);
        let logical_size = logical_size.max(UVec2::ONE);
        let half = (logical_size / 2).as_vec2();
        let texel_position = camera_position * zoom as f32 - half;
        Self {
            logical_size,
            zoom,
            snap: CameraSnap::split(texel_position),
        }
    }

    /// Scene target size including the 1-texel margin.
    pub fn target_size(&self) -> UVec2 {
        self.logical_size + UVec2::splat(2)
    }

    /// World-texel coordinate of scene-target texel `(0, 0)` (the top-left margin texel).
    pub fn target_origin_texels(&self) -> IVec2 {
        self.snap.texel_origin - IVec2::ONE
    }

    /// Maps a world point (pixels) to scene-target texel coordinates.
    pub fn world_to_target(&self, world: Vec2) -> Vec2 {
        world * self.zoom as f32 - self.target_origin_texels().as_vec2()
    }

    /// World-space rectangle `(min, max)` covered by the scene target, margin included.
    pub fn world_bounds(&self) -> (Vec2, Vec2) {
        let z = self.zoom as f32;
        let min = self.target_origin_texels().as_vec2() / z;
        let max = (self.target_origin_texels() + self.target_size().as_ivec2()).as_vec2() / z;
        (min, max)
    }

    /// Orthographic `view_proj` for the `CameraUniform`: world pixels (+Y down, `z` in
    /// `[-DEPTH_RANGE, DEPTH_RANGE]`) to the scene target's clip space (depth `[0, 1]`).
    pub fn view_proj(&self) -> Mat4 {
        let size = self.target_size().as_dvec2();
        let origin = self.target_origin_texels().as_dvec2();
        let z = f64::from(self.zoom);
        let sx = 2.0 * z / size.x;
        let sy = -2.0 * z / size.y;
        let tx = -2.0 * origin.x / size.x - 1.0;
        let ty = 2.0 * origin.y / size.y + 1.0;
        let sz = -0.5 / f64::from(DEPTH_RANGE);
        Mat4::from_cols(
            Vec4::new(sx as f32, 0.0, 0.0, 0.0),
            Vec4::new(0.0, sy as f32, 0.0, 0.0),
            Vec4::new(0.0, 0.0, sz as f32, 0.0),
            Vec4::new(tx as f32, ty as f32, 0.5, 1.0),
        )
    }
}

/// Maps an `f32` to a `u32` whose unsigned order matches the float's numeric order
/// (`-0.0` is folded into `0.0`, NaN is treated as `0.0`).
pub fn ordered_f32_bits(value: f32) -> u32 {
    let v = if value.is_nan() { 0.0 } else { value + 0.0 };
    let bits = v.to_bits();
    if bits & 0x8000_0000 != 0 {
        !bits
    } else {
        bits | 0x8000_0000
    }
}

/// Deterministic draw-order key: `RenderLayer`, then `elevation`, then foot-pivot `y`
/// (larger `y` = nearer the viewer = drawn later), then `z_bias`.
///
/// Floats are compared exactly (no quantisation), and negative coordinates sort correctly.
/// Ties are broken by the batcher with the texture id and then a stable per-entity id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SpriteSortKey {
    layer: i16,
    elevation: u32,
    foot_y: u32,
    z_bias: i16,
}

impl SpriteSortKey {
    /// Builds a key from raw parts.
    pub fn from_parts(layer: i16, elevation: f32, foot_y: f32, z_bias: i16) -> Self {
        Self {
            layer,
            elevation: ordered_f32_bits(elevation),
            foot_y: ordered_f32_bits(foot_y),
            z_bias,
        }
    }

    /// Key for an entity at world `y`. Without a `YSort` the sprite still sorts by its `y`
    /// with elevation `0` and no bias; with one, `foot_offset_y`, `elevation` and `z_bias`
    /// apply.
    pub fn new(layer: RenderLayer, ysort: Option<&YSort>, world_y: f32) -> Self {
        match ysort {
            Some(ys) => {
                Self::from_parts(layer.0, ys.elevation, world_y + ys.foot_offset_y, ys.z_bias)
            }
            None => Self::from_parts(layer.0, 0.0, world_y, 0),
        }
    }

    /// Render layer component of the key.
    pub fn layer(&self) -> i16 {
        self.layer
    }

    /// Z-bias component of the key.
    pub fn z_bias(&self) -> i16 {
        self.z_bias
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_core::ScalingMode;

    /// Art frame from ENGINE_REQUESTS #25: 640x360 with 32 px tiles.
    const ART: UVec2 = UVec2::new(640, 360);

    fn config(mode: ScalingMode) -> ViewportConfig {
        ViewportConfig {
            internal_size: ART,
            scaling_mode: mode,
            ..ViewportConfig::default()
        }
    }

    fn layout(mode: ScalingMode, w: u32, h: u32) -> ViewportLayout {
        ViewportLayout::compute(&config(mode), UVec2::new(w, h))
    }

    #[test]
    fn letterbox_scale_selection_at_640x360() {
        let cases = [
            ((1920, 1080), 3, (0, 0)),
            ((2560, 1440), 4, (0, 0)),
            ((3840, 2160), 6, (0, 0)),
            // Steam Deck: x2 (1280x720) with 40 px bars top and bottom.
            ((1280, 800), 2, (0, 40)),
            // Phone portrait, narrower than the art frame: the scale floors at 1 and the
            // centre of the frame is shown.
            ((390, 844), 1, (-125, 242)),
        ];
        for ((w, h), scale, origin) in cases {
            let l = layout(ScalingMode::Letterbox, w, h);
            assert_eq!(l.scale, scale, "{w}x{h}");
            assert_eq!(l.logical_size, ART, "{w}x{h}");
            assert_eq!(l.dst_size, ART * scale, "{w}x{h}");
            assert_eq!(l.dst_origin, IVec2::new(origin.0, origin.1), "{w}x{h}");
            assert_eq!(l.scene_target_size(), UVec2::new(642, 362));
        }
    }

    #[test]
    fn expand_scale_selection_at_640x360() {
        let cases = [
            ((1920, 1080), 3, (640, 360), (0, 0)),
            ((2560, 1440), 4, (640, 360), (0, 0)),
            ((3840, 2160), 6, (640, 360), (0, 0)),
            // Steam Deck: x2 and 40 more texel rows of world instead of bars.
            ((1280, 800), 2, (640, 400), (0, 0)),
            ((390, 844), 1, (640, 844), (-125, 0)),
        ];
        for ((w, h), scale, logical, origin) in cases {
            let l = layout(ScalingMode::Expand, w, h);
            assert_eq!(l.scale, scale, "{w}x{h}");
            assert_eq!(l.logical_size, UVec2::new(logical.0, logical.1), "{w}x{h}");
            assert_eq!(l.dst_size, l.logical_size * scale, "{w}x{h}");
            assert_eq!(l.dst_origin, IVec2::new(origin.0, origin.1), "{w}x{h}");
            // Expand always covers the whole surface in whole texels.
            assert!(l.dst_size.x >= w && l.dst_size.y >= h, "{w}x{h}");
        }
        // A non-multiple surface rounds the logical size up to whole texels.
        let l = layout(ScalingMode::Expand, 1921, 1081);
        assert_eq!((l.scale, l.logical_size), (3, UVec2::new(641, 361)));
    }

    #[test]
    fn integer_crop_scale_selection_at_640x360() {
        let cases = [
            ((1920, 1080), 3, (0, 0)),
            ((2560, 1440), 4, (0, 0)),
            ((3840, 2160), 6, (0, 0)),
            ((1280, 800), 3, (-320, -140)),
            ((390, 844), 3, (-765, -118)),
        ];
        for ((w, h), scale, origin) in cases {
            let l = layout(ScalingMode::IntegerCrop, w, h);
            assert_eq!(l.scale, scale, "{w}x{h}");
            assert_eq!(l.logical_size, ART, "{w}x{h}");
            assert_eq!(l.dst_origin, IVec2::new(origin.0, origin.1), "{w}x{h}");
            assert!(l.dst_size.x >= w && l.dst_size.y >= h, "{w}x{h}");
        }
    }

    #[test]
    fn clamped_layout_fits_max_texture_dimension() {
        let cfg = ViewportConfig {
            internal_size: UVec2::new(100, 100),
            scaling_mode: ScalingMode::Expand,
            ..ViewportConfig::default()
        };
        let l = ViewportLayout::compute_clamped(&cfg, UVec2::new(5000, 150), 2048);
        assert_eq!(l.scale, 1);
        assert_eq!(l.logical_size, UVec2::new(2046, 150));
        assert_eq!(l.scene_target_size().x, 2048);
        assert_eq!(l.dst_size, UVec2::new(2046, 150));
    }

    #[test]
    fn camera_snap_splits_integer_and_fraction() {
        let s = CameraSnap::split(Vec2::new(10.25, -3.75));
        assert_eq!(s.texel_origin, IVec2::new(10, -4));
        assert_eq!(s.frac, Vec2::new(0.25, 0.25));

        let s = CameraSnap::split(Vec2::new(7.0, 0.0));
        assert_eq!(s.texel_origin, IVec2::new(7, 0));
        assert_eq!(s.frac, Vec2::ZERO);

        // Tiny negatives must not produce frac == 1.0.
        let s = CameraSnap::split(Vec2::new(-1.0e-9, -0.5));
        assert!(s.frac.x < 1.0 && s.frac.x >= 0.0);
        assert_eq!(s.texel_origin.x as f32 + s.frac.x, 0.0);
        assert_eq!(s.texel_origin.y, -1);
        assert_eq!(s.frac.y, 0.5);
    }

    #[test]
    fn scene_view_centres_camera_and_keeps_fraction() {
        // 640x360 view centred on (100.25, 50.5) at zoom 1: top-left = (-219.75, -129.5).
        let v = SceneView::new(Vec2::new(100.25, 50.5), 1, ART);
        assert_eq!(v.snap.texel_origin, IVec2::new(-220, -130));
        assert_eq!(v.snap.frac, Vec2::new(0.25, 0.5));
        assert_eq!(v.target_size(), UVec2::new(642, 362));
        // World point at the snapped origin lands on target texel (1, 1) (after the margin).
        assert_eq!(v.world_to_target(Vec2::new(-220.0, -130.0)), Vec2::ONE);

        // Zoom 2: the camera position is measured in half-pixel texels.
        let v = SceneView::new(Vec2::new(10.25, 0.0), 2, UVec2::new(8, 6));
        assert_eq!(v.snap.texel_origin, IVec2::new(16, -3));
        assert_eq!(v.snap.frac, Vec2::new(0.5, 0.0));
        assert_eq!(v.world_to_target(Vec2::new(8.0, -1.5)), Vec2::ONE);
    }

    #[test]
    fn view_proj_maps_target_texels_to_clip_space() {
        let v = SceneView::new(Vec2::new(4.0, 3.0), 1, UVec2::new(8, 6));
        let m = v.view_proj();
        let origin = v.target_origin_texels().as_vec2();
        // Target top-left corner -> clip (-1, 1); bottom-right -> (1, -1).
        let tl = m * Vec4::new(origin.x, origin.y, 0.0, 1.0);
        let br = m * Vec4::new(origin.x + 10.0, origin.y + 8.0, 0.0, 1.0);
        assert!((tl.truncate().truncate() - Vec2::new(-1.0, 1.0)).length() < 1e-6);
        assert!((br.truncate().truncate() - Vec2::new(1.0, -1.0)).length() < 1e-6);
        assert!((tl.z - 0.5).abs() < 1e-6);
        let near = m * Vec4::new(0.0, 0.0, DEPTH_RANGE, 1.0);
        let far = m * Vec4::new(0.0, 0.0, -DEPTH_RANGE, 1.0);
        assert!(near.z.abs() < 1e-6 && (far.z - 1.0).abs() < 1e-6);
        let (min, max) = v.world_bounds();
        assert_eq!((min, max), (origin, origin + Vec2::new(10.0, 8.0)));
    }

    #[test]
    fn sub_pixel_shift_rounds_fraction_times_scale() {
        assert_eq!(sub_pixel_shift(Vec2::new(0.0, 0.0), 3), IVec2::ZERO);
        assert_eq!(sub_pixel_shift(Vec2::new(0.5, 0.25), 3), IVec2::new(2, 1));
        assert_eq!(sub_pixel_shift(Vec2::new(0.99, 0.1), 4), IVec2::new(4, 0));
        assert_eq!(sub_pixel_shift(Vec2::new(0.49, 0.51), 1), IVec2::new(0, 1));
    }

    #[test]
    fn composite_keeps_whole_blocks_and_moves_by_minus_shift() {
        let cfg = ViewportConfig {
            internal_size: UVec2::new(8, 6),
            scaling_mode: ScalingMode::Letterbox,
            ..ViewportConfig::default()
        };
        let l = ViewportLayout::compute(&cfg, UVec2::new(26, 20));
        assert_eq!((l.scale, l.dst_origin), (3, IVec2::new(1, 1)));
        // Bars outside the aperture.
        assert_eq!(
            composite_source_texel(&l, IVec2::ZERO, IVec2::new(0, 5)),
            None
        );
        assert_eq!(
            composite_source_texel(&l, IVec2::ZERO, IVec2::new(25, 5)),
            None
        );
        // Without shift, every 3x3 block maps to one texel, starting after the margin.
        for p in 1..4 {
            assert_eq!(
                composite_source_texel(&l, IVec2::ZERO, IVec2::new(p, p)),
                Some(IVec2::ONE)
            );
        }
        assert_eq!(
            composite_source_texel(&l, IVec2::ZERO, IVec2::new(4, 1)),
            Some(IVec2::new(2, 1))
        );
        // A shift of 2 moves the image 2 pixels left: pixel 1 now shows the third column of
        // texel 1, pixel 2 already shows texel 2.
        let shift = IVec2::new(2, 0);
        assert_eq!(
            composite_source_texel(&l, shift, IVec2::new(1, 1)),
            Some(IVec2::new(1, 1))
        );
        assert_eq!(
            composite_source_texel(&l, shift, IVec2::new(2, 1)),
            Some(IVec2::new(2, 1))
        );
        // Full-scale shift reaches into the right margin texel (index W + 1 = 9).
        let full = IVec2::new(3, 3);
        assert_eq!(
            composite_source_texel(&l, full, IVec2::new(24, 18)),
            Some(IVec2::new(9, 7))
        );
    }

    #[test]
    fn ordered_bits_preserve_float_order() {
        let values = [-1.0e9, -2.5, -1.0, -0.0, 0.0, 1.0e-6, 0.5, 1.0, 3.0e8];
        for pair in values.windows(2) {
            assert!(
                ordered_f32_bits(pair[0]) <= ordered_f32_bits(pair[1]),
                "{pair:?}"
            );
        }
        assert_eq!(ordered_f32_bits(-0.0), ordered_f32_bits(0.0));
        assert_eq!(ordered_f32_bits(f32::NAN), ordered_f32_bits(0.0));
    }

    #[test]
    fn sort_key_orders_layer_then_elevation_then_foot_y_then_bias() {
        let ys = |foot: f32, elevation: f32, z_bias: i16| YSort {
            foot_offset_y: foot,
            elevation,
            z_bias,
        };
        let ground_far_below = SpriteSortKey::new(RenderLayer::GROUND, None, 10_000.0);
        let actor_neg = SpriteSortKey::new(RenderLayer::ACTORS, Some(&ys(0.0, 0.0, 0)), -50.0);
        let actor_a = SpriteSortKey::new(RenderLayer::ACTORS, Some(&ys(16.0, 0.0, 0)), 0.0);
        let actor_b = SpriteSortKey::new(RenderLayer::ACTORS, Some(&ys(0.0, 0.0, 0)), 20.0);
        let actor_b_bias = SpriteSortKey::new(RenderLayer::ACTORS, Some(&ys(0.0, 0.0, 1)), 20.0);
        let bridge = SpriteSortKey::new(RenderLayer::ACTORS, Some(&ys(0.0, 1.0, -5)), -100.0);
        let overhead = SpriteSortKey::new(RenderLayer::OVERHEAD, None, -10_000.0);

        let mut keys = vec![
            overhead,
            bridge,
            actor_b_bias,
            actor_b,
            actor_a,
            actor_neg,
            ground_far_below,
        ];
        keys.sort();
        assert_eq!(
            keys,
            vec![
                ground_far_below,
                actor_neg,
                actor_a,
                actor_b,
                actor_b_bias,
                bridge,
                overhead
            ]
        );
        // The foot pivot, not the transform y, decides: (0 + 16) < (20 + 0).
        assert!(actor_a < actor_b);
        assert_eq!(actor_b_bias.z_bias(), 1);
        assert_eq!(overhead.layer(), RenderLayer::OVERHEAD.0);
    }

    #[test]
    fn scene_density_2x_preserves_logical_layout_while_doubling_scene_target() {
        let cfg = ViewportConfig {
            internal_size: UVec2::new(640, 360),
            scaling_mode: ScalingMode::Expand,
            min_view_size: Some(UVec2::new(568, 320)),
            max_view_size: Some(UVec2::new(880, 400)),
            sharp_upscale_below_scale: Some(2),
            scene_density: 2,
            ..ViewportConfig::default()
        };

        // 1280x720: logical 640x360, UI scale 2, SceneTarget 1280x720 -> exact 1:1 texel_upscale.
        let l_720 = ViewportLayout::compute(&cfg, UVec2::new(1280, 720));
        assert_eq!(l_720.logical_size, UVec2::new(640, 360));
        assert_eq!(l_720.scale, 2);
        assert_eq!(l_720.scene_size(), UVec2::new(1280, 720));
        assert_eq!(l_720.texel_upscale(), Some(1));

        // 1440x810 (960x540 @ 150% DPI): logical 720x400, SceneTarget 1440x800 -> exact 1:1 texel_upscale.
        let l_810 = ViewportLayout::compute(&cfg, UVec2::new(1440, 810));
        assert_eq!(l_810.logical_size, UVec2::new(720, 400));
        assert_eq!(l_810.scene_size(), UVec2::new(1440, 800));
        assert_eq!(l_810.texel_upscale(), Some(1));

        // 1920x1080: logical 640x360, UI scale 3, SceneTarget 1280x720 -> 1.5x sharp-bilinear.
        let l_1080 = ViewportLayout::compute(&cfg, UVec2::new(1920, 1080));
        assert_eq!(l_1080.scale, 3);
        assert_eq!(l_1080.scene_size(), UVec2::new(1280, 720));
        assert_eq!(l_1080.texel_upscale(), None);

        // 960x540: graceful 0.75x downsample of full 1280x720 SceneTarget into 960x540 (no crop).
        let l_540 = ViewportLayout::compute(&cfg, UVec2::new(960, 540));
        assert_eq!(l_540.scale, 1);
        assert_eq!(l_540.scene_size(), UVec2::new(1280, 720));
        assert_eq!(l_540.texel_upscale(), None);
        let (t0, t1, _) =
            composite_sharp_bilinear_sample(&l_540, Vec2::ZERO, IVec2::new(959, 539)).unwrap();
        assert_eq!((t0, t1), (IVec2::new(1279, 719), IVec2::new(1280, 720)));
    }
}
