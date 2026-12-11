//! Removable dual-tier dynamic 2D lighting feature (`RenderFeature`).
//!
//! - On `Tier1WebGpuCore` / `Tier2` / `Tier3` (`has_compute && has_storage_buffers`):
//!   a `@compute` pass preprocesses active [`PointLight2d`]s (clamping radii, premultiplying
//!   intensity, writing `var<storage, read_write>`) and the lit-composite shader reads from
//!   the resulting storage buffer.
//! - On `Tier0WebGl2Compat` (WebGL2 / GLES 3.0): CPU performs the exact same preprocessing
//!   and uploads the uniform block to a GLSL ES 3.00-verified fragment shader.
//! - Disabling or unregistering [`DynamicLighting2dFeature`] leaves core 2D rendering valid
//!   with zero edits to core code.

use bytemuck::{Pod, Zeroable};
use engine_gpu::{
    DeclaredPass, DeclaredTarget, FeatureManifest, GpuTier, PassKind, RenderFeature, TextureFormat,
};
use serde::{Deserialize, Serialize};

/// Maximum dynamic 2D point lights evaluated per frame.
pub const MAX_LIGHTS_2D: usize = 16;

/// Maximum 2D shadow-caster occluder line segments evaluated per frame.
pub const MAX_SHADOW_SEGMENTS_2D: usize = 32;

/// One 2D opaque shadow-casting line segment in logical scene-pixel coordinates.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ShadowSegment2d {
    /// Segment start endpoint `(x, y)` in scene-pixel coordinates.
    pub a_px: [f32; 2],
    /// Segment end endpoint `(x, y)` in scene-pixel coordinates.
    pub b_px: [f32; 2],
}

impl ShadowSegment2d {
    /// Creates a shadow segment connecting `a_px` and `b_px`.
    #[must_use]
    pub const fn new(a_px: [f32; 2], b_px: [f32; 2]) -> Self {
        Self { a_px, b_px }
    }

    /// Creates the four perimeter shadow segments for an axis-aligned rectangle `(x, y, w, h)`.
    #[must_use]
    pub fn from_rect(pos_px: [f32; 2], size_px: [f32; 2]) -> [Self; 4] {
        let x0 = pos_px[0];
        let y0 = pos_px[1];
        let x1 = x0 + size_px[0];
        let y1 = y0 + size_px[1];
        [
            Self::new([x0, y0], [x1, y0]),
            Self::new([x1, y0], [x1, y1]),
            Self::new([x1, y1], [x0, y1]),
            Self::new([x0, y1], [x0, y0]),
        ]
    }
}

/// CPU mirror of the GPU 2D ray-segment shadow occlusion test (`true` if `seg` blocks `origin -> target`).
#[must_use]
pub fn segment_occludes_ray_2d(origin: [f32; 2], target: [f32; 2], seg: ShadowSegment2d) -> bool {
    let dx = target[0] - origin[0];
    let dy = target[1] - origin[1];
    let ex = seg.b_px[0] - seg.a_px[0];
    let ey = seg.b_px[1] - seg.a_px[1];
    let denom = dx * ey - dy * ex;
    if denom.abs() <= 1e-4 {
        return false;
    }
    let qx = seg.a_px[0] - origin[0];
    let qy = seg.a_px[1] - origin[1];
    let t = (qx * ey - qy * ex) / denom;
    let u = (qx * dy - qy * dx) / denom;
    t > 0.002 && t < 0.998 && (0.0..=1.0).contains(&u)
}

/// One 2D dynamic point light in logical scene-pixel coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PointLight2d {
    /// Light center in logical pixels `(x, y)` relative to the scene target top-left.
    pub pos_px: [f32; 2],
    /// Attenuation radius in logical pixels (`> 0`).
    pub radius_px: f32,
    /// Linear intensity multiplier (`>= 0`).
    pub intensity: f32,
    /// Linear RGB light color.
    pub color_rgb: [f32; 3],
}

/// Scene-wide 2D lighting parameters shared identically by modern compute and WebGL2 fallback paths.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lighting2dSettings {
    /// Ambient base RGB illumination (`[1, 1, 1]` = unlit fullbright).
    pub ambient_rgb: [f32; 3],
    /// Active point lights (at most [`MAX_LIGHTS_2D`]).
    pub lights: Vec<PointLight2d>,
    /// Optional 2D shadow-casting line segments blocking point lights (at most [`MAX_SHADOW_SEGMENTS_2D`]).
    #[serde(default)]
    pub occluders: Vec<ShadowSegment2d>,
}

impl Default for Lighting2dSettings {
    fn default() -> Self {
        Self {
            ambient_rgb: [0.25, 0.28, 0.36],
            lights: Vec::new(),
            occluders: Vec::new(),
        }
    }
}

/// GPU-packed single light entry (`32` bytes, std140 & std430 compatible).
#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct GpuLight2d {
    /// `(pos_x, pos_y, inv_radius_sq, intensity)`.
    pub pos_inv_r2_intensity: [f32; 4],
    /// `(r, g, b, enabled_flag)`.
    pub color_enabled: [f32; 4],
}

/// GPU-packed lighting + shadow-occluder uniform/storage block (`32 + 512 + 512 = 1,056` bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct GpuLighting2dBlock {
    /// `(ambient_r, ambient_g, ambient_b, light_count_f32)`.
    pub ambient_count: [f32; 4],
    /// `(scene_width, scene_height, occluder_count_f32, 0)`.
    pub viewport_pad: [f32; 4],
    /// Fixed-size array of [`MAX_LIGHTS_2D`] lights.
    pub lights: [GpuLight2d; MAX_LIGHTS_2D],
    /// Fixed-size array of [`MAX_SHADOW_SEGMENTS_2D`] shadow segments `[ax, ay, bx, by]`.
    pub occluders: [[f32; 4]; MAX_SHADOW_SEGMENTS_2D],
}

const _: () = {
    assert!(std::mem::size_of::<GpuLight2d>() == 32);
    assert!(std::mem::size_of::<GpuLighting2dBlock>() == 1056);
};

/// Packs raw lights and shadow occluders into a GPU input block prior to compute or CPU preprocessing.
#[must_use]
pub fn pack_raw_lights(settings: &Lighting2dSettings, viewport_px: [u32; 2]) -> GpuLighting2dBlock {
    let count = settings.lights.len().min(MAX_LIGHTS_2D);
    let mut lights = [GpuLight2d::default(); MAX_LIGHTS_2D];
    for (dst, src) in lights.iter_mut().zip(settings.lights.iter().take(count)) {
        dst.pos_inv_r2_intensity = [
            src.pos_px[0],
            src.pos_px[1],
            src.radius_px.max(1.0),
            src.intensity.max(0.0),
        ];
        dst.color_enabled = [src.color_rgb[0], src.color_rgb[1], src.color_rgb[2], 1.0];
    }
    let occ_count = settings.occluders.len().min(MAX_SHADOW_SEGMENTS_2D);
    let mut occluders = [[0.0_f32; 4]; MAX_SHADOW_SEGMENTS_2D];
    for (dst, seg) in occluders
        .iter_mut()
        .zip(settings.occluders.iter().take(occ_count))
    {
        *dst = [seg.a_px[0], seg.a_px[1], seg.b_px[0], seg.b_px[1]];
    }
    #[allow(clippy::cast_precision_loss)]
    let count_f32 = count as f32;
    #[allow(clippy::cast_precision_loss)]
    let occ_count_f32 = occ_count as f32;
    #[allow(clippy::cast_precision_loss)]
    let vp = [
        viewport_px[0].max(1) as f32,
        viewport_px[1].max(1) as f32,
        occ_count_f32,
        0.0,
    ];
    GpuLighting2dBlock {
        ambient_count: [
            settings.ambient_rgb[0].max(0.0),
            settings.ambient_rgb[1].max(0.0),
            settings.ambient_rgb[2].max(0.0),
            count_f32,
        ],
        viewport_pad: vp,
        lights,
        occluders,
    }
}

/// CPU fallback mirror of the `Tier1+` compute light preprocessing pass (produces identical data).
#[must_use]
pub fn preprocess_lights_cpu(raw: &GpuLighting2dBlock) -> GpuLighting2dBlock {
    let mut out = *raw;
    for light in &mut out.lights {
        if light.color_enabled[3] > 0.5 {
            let r = light.pos_inv_r2_intensity[2].max(1.0);
            let intensity = light.pos_inv_r2_intensity[3].max(0.0);
            light.pos_inv_r2_intensity[2] = 1.0 / (r * r);
            light.color_enabled[0] *= intensity;
            light.color_enabled[1] *= intensity;
            light.color_enabled[2] *= intensity;
        }
    }
    out
}

/// Coarse removable `RenderFeature` declaration for dynamic 2D lighting.
#[derive(Debug, Default, Clone, Copy)]
pub struct DynamicLighting2dFeature;

impl RenderFeature for DynamicLighting2dFeature {
    fn manifest(&self) -> FeatureManifest {
        FeatureManifest {
            name: "lighting_2d".to_owned(),
            version: 1,
            required_tier: GpuTier::Tier0WebGl2Compat,
            optional: true,
            fallback_description:
                "uses compute light preprocessing on Tier1+ and CPU+fragment fallback on Tier0; disabling outputs unlit sprites".to_owned(),
            declared_targets: vec![DeclaredTarget {
                name: "lit_color".to_owned(),
                format: TextureFormat::Rgba8Unorm,
                external: false,
            }],
            declared_passes: vec![
                DeclaredPass {
                    name: "lighting_2d_compute_prep".to_owned(),
                    kind: PassKind::Compute,
                    required_tier: GpuTier::Tier1WebGpuCore,
                    requires_compute: true,
                    requires_storage_buffers: true,
                    fallback_pass: Some("lighting_2d_cpu_prep".to_owned()),
                    ..DeclaredPass::default()
                },
                DeclaredPass {
                    name: "lighting_2d_cpu_prep".to_owned(),
                    kind: PassKind::Transfer,
                    required_tier: GpuTier::Tier0WebGl2Compat,
                    ..DeclaredPass::default()
                },
                DeclaredPass {
                    name: "lighting_2d_composite".to_owned(),
                    kind: PassKind::Render,
                    required_tier: GpuTier::Tier0WebGl2Compat,
                    inputs: vec!["scene_color".to_owned()],
                    outputs: vec!["lit_color".to_owned()],
                    optional: true,
                    ..DeclaredPass::default()
                },
            ],
            ..FeatureManifest::default()
        }
    }
}
