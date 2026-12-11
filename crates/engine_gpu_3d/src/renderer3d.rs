//! Standalone Clustered Forward+ 3D renderer (Clean PBR + Cel-Banded) over `engine_gpu`.
//!
//! Uses ZERO direct `wgpu` types. Registers:
//! - [`CoreForwardPlus3dFeature`] (non-removable core Forward+ cluster + HDR + tonemap pipeline)
//! - [`DirectionalShadow3dFeature`] (removable 2x2 PCF directional shadow-map pass)

use bytemuck::{Pod, Zeroable};
use engine_gpu::{
    AddressMode, BindGroupDesc, BindGroupEntry, BindGroupHandle, BindGroupLayoutDesc,
    BindGroupLayoutEntry, BindingKind, BindingResource, BlendMode, BufferHandle, BufferRingDesc,
    BufferUsage, ClearColor, ColorAttachment, ColorTargetState, CompareOp, CompiledFeaturePlan,
    ComputePipelineDesc, ComputePipelineHandle, CullMode, DeclaredPass, DeclaredTarget,
    DepthAttachment, DepthBias, DepthState, DynamicBufferRing, FeatureManifest, FeatureStatus,
    FilterMode, FrameTimings, GpuDevice, GpuError, GpuTier, IndexFormat, PassKind,
    PrimitiveTopology, RenderFeature, RenderFeatureRegistry, RenderPassDesc, RenderPipelineDesc,
    RenderPipelineHandle, SamplerDesc, SamplerHandle, ShaderDesc, ShaderHandle, ShaderStages,
    SurfaceFrame, TextureDesc, TextureFormat, TextureHandle, TextureUsage, VertexAttribute,
    VertexBufferLayout, VertexFormat, VertexStepMode,
};
use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};

use crate::camera3d::{Camera3d, DirectionalLight3d, PointLight3d, normal_matrix_from_model};
use crate::cluster::{
    CLUSTER_COUNT, CLUSTER_CULL_COMPUTE_WGSL, CLUSTER_X, CLUSTER_Y, CLUSTER_Z,
    ClusterCullUniform3d, ClusterMasks3d, MAX_POINT_LIGHTS_3D, PointLightGpu3d, PointLightTable3d,
    assign_clusters_cpu,
};
use crate::geometry::{MeshData3d, Vertex3d};

/// Maximum renderable mesh instances per frame in [`ObjectTable3d`] (`10,240` bytes UBO).
pub const MAX_OBJECTS_3D: u32 = 64;

/// Core Forward+ 3D render feature (required, non-removable).
#[derive(Debug, Default, Clone, Copy)]
pub struct CoreForwardPlus3dFeature;

impl RenderFeature for CoreForwardPlus3dFeature {
    fn manifest(&self) -> FeatureManifest {
        FeatureManifest {
            name: "core_forward_plus_3d".to_owned(),
            version: 1,
            required_tier: GpuTier::Tier0WebGl2Compat,
            optional: false,
            fallback_description:
                "uses @compute froxel culling + Rgba16Float HDR on Tier1+ and CPU/uniform culling + scaled HDR fallback on Tier0"
                    .to_owned(),
            declared_targets: vec![
                DeclaredTarget {
                    name: "hdr_color_3d".to_owned(),
                    format: TextureFormat::Rgba16Float,
                    external: false,
                },
                DeclaredTarget {
                    name: "scene_depth_3d".to_owned(),
                    format: TextureFormat::Depth24Plus,
                    external: false,
                },
                DeclaredTarget {
                    name: "ldr_color_3d".to_owned(),
                    format: TextureFormat::Rgba8Unorm,
                    external: false,
                },
            ],
            declared_passes: vec![
                DeclaredPass {
                    name: "cluster_cull_compute_3d".to_owned(),
                    kind: PassKind::Compute,
                    required_tier: GpuTier::Tier1WebGpuCore,
                    requires_compute: true,
                    requires_storage_buffers: true,
                    fallback_pass: Some("cluster_cull_cpu_3d".to_owned()),
                    ..DeclaredPass::default()
                },
                DeclaredPass {
                    name: "cluster_cull_cpu_3d".to_owned(),
                    kind: PassKind::Transfer,
                    required_tier: GpuTier::Tier0WebGl2Compat,
                    ..DeclaredPass::default()
                },
                DeclaredPass {
                    name: "forward_plus_hdr_3d".to_owned(),
                    kind: PassKind::Render,
                    required_tier: GpuTier::Tier0WebGl2Compat,
                    outputs: vec!["hdr_color_3d".to_owned(), "scene_depth_3d".to_owned()],
                    ..DeclaredPass::default()
                },
                DeclaredPass {
                    name: "tonemap_ldr_3d".to_owned(),
                    kind: PassKind::Render,
                    required_tier: GpuTier::Tier0WebGl2Compat,
                    inputs: vec!["hdr_color_3d".to_owned()],
                    outputs: vec!["ldr_color_3d".to_owned()],
                    ..DeclaredPass::default()
                },
            ],
            ..FeatureManifest::default()
        }
    }
}

/// Removable directional shadow-map render feature (`Depth24Plus` + hardware 2x2 PCF).
#[derive(Debug, Default, Clone, Copy)]
pub struct DirectionalShadow3dFeature;

impl RenderFeature for DirectionalShadow3dFeature {
    fn manifest(&self) -> FeatureManifest {
        FeatureManifest {
            name: "directional_shadow_3d".to_owned(),
            version: 1,
            required_tier: GpuTier::Tier0WebGl2Compat,
            optional: true,
            fallback_description: "disables directional cast shadows cleanly".to_owned(),
            declared_targets: vec![DeclaredTarget {
                name: "shadow_map_3d".to_owned(),
                format: TextureFormat::Depth24Plus,
                external: false,
            }],
            declared_passes: vec![DeclaredPass {
                name: "shadow_depth_3d".to_owned(),
                kind: PassKind::Render,
                required_tier: GpuTier::Tier0WebGl2Compat,
                outputs: vec!["shadow_map_3d".to_owned()],
                optional: true,
                ..DeclaredPass::default()
            }],
            ..FeatureManifest::default()
        }
    }
}

/// Shading model selected per 3D material inside the shared Forward+ pipeline.
#[non_exhaustive]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ShadingStyle3d {
    /// Clean Cook-Torrance GGX Metallic-Roughness PBR.
    #[default]
    Pbr,
    /// Stylized 3-band Cel shading (cast shadows enter BEFORE banding + stepped spec + rim).
    Cel,
}

/// Tonemapping operator applied by the declared `TonemapPass`.
#[non_exhaustive]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TonemapMode {
    /// Narkowicz fitted ACES filmic tone curve (default).
    #[default]
    AcesFitted,
    /// Khronos PBR Neutral hue-preserving tone curve.
    PbrNeutral,
    /// Soft stylized shoulder curve preserving cel saturation.
    StylizedCel,
}

impl TonemapMode {
    const fn as_f32(self) -> f32 {
        match self {
            Self::AcesFitted => 0.0,
            Self::PbrNeutral => 1.0,
            Self::StylizedCel => 2.0,
        }
    }
}

/// Authoring material for a 3D mesh instance.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Material3d {
    /// Shading model (`Pbr` or `Cel`).
    pub style: ShadingStyle3d,
    /// Linear RGB base albedo.
    pub base_color: [f32; 3],
    /// Metallic factor (`0.0..=1.0`, used by `Pbr`).
    pub metallic: f32,
    /// Perceptual roughness (`0.04..=1.0`, used by `Pbr` and cel highlight width).
    pub roughness: f32,
    /// Linear emissive color (for `Pbr`) or Fresnel rim tint (for `Cel`).
    pub emissive_or_rim: [f32; 3],
    /// Fresnel rim strength (`0.0..=2.0`, used by `Cel`).
    pub rim_strength: f32,
    /// Per-material tonemap influence (`1.0` = full filmic PBR, `0.35` = crisp stylized cel).
    pub tonemap_influence: f32,
    /// Optional procedural UV checker frequency (`0.0` = solid albedo, `> 0.0` = tiled floor).
    pub checker_scale: f32,
}

impl Material3d {
    /// Clean Cook-Torrance PBR material preset.
    #[must_use]
    pub const fn pbr(base_color: [f32; 3], metallic: f32, roughness: f32) -> Self {
        Self {
            style: ShadingStyle3d::Pbr,
            base_color,
            metallic,
            roughness,
            emissive_or_rim: [0.0, 0.0, 0.0],
            rim_strength: 0.0,
            tonemap_influence: 1.0,
            checker_scale: 0.0,
        }
    }

    /// Stylized Cel-banded material preset with cool rim light and reduced tonemap desaturation.
    #[must_use]
    pub const fn cel(base_color: [f32; 3], rim_color: [f32; 3], rim_strength: f32) -> Self {
        Self {
            style: ShadingStyle3d::Cel,
            base_color,
            metallic: 0.0,
            roughness: 0.35,
            emissive_or_rim: rim_color,
            rim_strength,
            tonemap_influence: 0.35,
            checker_scale: 0.0,
        }
    }
}

/// Stable index handle to an uploaded 3D mesh in [`Renderer3d`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MeshHandle3d(u32);

impl MeshHandle3d {
    /// Zero-based mesh slot index.
    #[must_use]
    pub const fn index(self) -> u32 {
        self.0
    }
}

/// One mesh instance submitted in a [`Scene3d`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawItem3d {
    /// Uploaded mesh handle.
    pub mesh: MeshHandle3d,
    /// Double-precision world-space position (translated camera-relative in `f64`).
    pub position_world: [f64; 3],
    /// Y-axis yaw rotation in radians.
    pub rotation_y_radians: f32,
    /// Non-uniform local scale.
    pub scale: [f32; 3],
    /// Material & shading style.
    pub material: Material3d,
    /// Whether this object writes into the directional shadow map.
    pub casts_shadow: bool,
}

/// Complete 3D frame description rendered by [`Renderer3d`].
#[derive(Debug, Clone)]
pub struct Scene3d {
    /// Perspective camera with `f64` world origin.
    pub camera: Camera3d,
    /// Primary directional sun light (with optional PCF shadows).
    pub sun: DirectionalLight3d,
    /// Procedural sky horizon linear RGB.
    pub sky_horizon: [f32; 3],
    /// Procedural sky zenith linear RGB.
    pub sky_zenith: [f32; 3],
    /// Linear hemisphere ground bounce color.
    pub ground_ambient: [f32; 3],
    /// Exposure multiplier applied in the tonemap pass.
    pub exposure: f32,
    /// Active tonemap operator.
    pub tonemap_mode: TonemapMode,
    /// Local point lights culled by the 3D froxel cluster grid (up to 32).
    pub point_lights: Vec<PointLight3d>,
    /// Mesh draw items (up to 64).
    pub items: Vec<DrawItem3d>,
}

impl Default for Scene3d {
    fn default() -> Self {
        Self {
            camera: Camera3d::default(),
            sun: DirectionalLight3d::default(),
            sky_horizon: [0.46, 0.66, 0.92],
            sky_zenith: [0.09, 0.22, 0.56],
            ground_ambient: [0.11, 0.12, 0.15],
            exposure: 1.0,
            tonemap_mode: TonemapMode::AcesFitted,
            point_lights: Vec::new(),
            items: Vec::new(),
        }
    }
}

/// Configuration for [`Renderer3d`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renderer3dConfig {
    /// Render width in physical pixels (`>= 16`).
    pub width: u32,
    /// Render height in physical pixels (`>= 16`).
    pub height: u32,
    /// Square shadow-map resolution in texels (default `512`).
    pub shadow_map_size: u32,
    /// Whether [`DirectionalShadow3dFeature`] is registered and active.
    pub enable_shadows: bool,
    /// Force the CPU/uniform `Tier0` cluster culling path even on `Tier1+` adapters (for parity testing).
    pub force_cpu_clusters: bool,
    /// Optional swapchain surface format for browser/window presentation.
    pub present_format: Option<TextureFormat>,
}

impl Default for Renderer3dConfig {
    fn default() -> Self {
        Self {
            width: 320,
            height: 180,
            shadow_map_size: 512,
            enable_shadows: true,
            force_cpu_clusters: false,
            present_format: None,
        }
    }
}

/// Telemetry returned by [`Renderer3d::render_frame`] for tests, diagnostics, and browser proofs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Frame3dStats {
    /// Active `engine_gpu` capability tier.
    pub tier: GpuTier,
    /// Whether GPU `@compute` froxel light culling ran (`true` on Tier1+, `false` on Tier0).
    pub used_compute_clusters: bool,
    /// Whether the `DirectionalShadow3dFeature` depth pass ran.
    pub shadows_enabled: bool,
    /// Whether the HDR scene buffer used native 16-bit half-float (`Rgba16Float`).
    pub used_hdr_float: bool,
    /// Total 3D froxel clusters (`256`).
    pub cluster_count: u32,
    /// Active point lights submitted this frame.
    pub active_point_lights: u32,
    /// Shadow-caster draw calls issued.
    pub shadow_draws: u32,
    /// Forward+ opaque draw calls issued.
    pub forward_draws: u32,
    /// Active `RenderFeature` IDs in registry order.
    pub active_features: Vec<String>,
}

/// Per-frame camera, sun, cluster grid, and shadow uniform (`304` bytes).
#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct FrameUniform3d {
    /// Camera-relative `proj * view`.
    pub view_proj: [[f32; 4]; 4],
    /// Camera-relative `view`.
    pub view: [[f32; 4]; 4],
    /// Camera-relative orthographic `light_proj * light_view`.
    pub light_view_proj: [[f32; 4]; 4],
    /// `xyz` = normalized direction toward sun, `w` = intensity.
    pub sun_dir_intensity: [f32; 4],
    /// `xyz` = linear sun RGB, `w` = `1.0` when shadows enabled else `0.0`.
    pub sun_color_shadow: [f32; 4],
    /// `xyz` = linear sky horizon RGB, `w` = camera `near`.
    pub sky_horizon_near: [f32; 4],
    /// `xyz` = linear sky zenith RGB, `w` = camera `far`.
    pub sky_zenith_far: [f32; 4],
    /// `xyz` = linear hemisphere ground ambient, `w` = `hdr_encode_scale`.
    pub ground_ambient_hdr_scale: [f32; 4],
    /// `x = width`, `y = height`, `z = ln(far / near)`, `w = shadow_texel_size`.
    pub viewport_cluster: [f32; 4],
    /// `x = point_light_count`, `y = CLUSTER_X`, `z = CLUSTER_Y`, `w = CLUSTER_Z`.
    pub counts: [u32; 4],
}

/// Per-draw object transform & PBR/Cel material entry (`160` bytes).
#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct ObjectUniform3d {
    /// Camera-relative model matrix.
    pub model: [[f32; 4]; 4],
    /// `xyz` = normal matrix col 0, `w` = `metallic`.
    pub normal_c0_metallic: [f32; 4],
    /// `xyz` = normal matrix col 1, `w` = `roughness`.
    pub normal_c1_roughness: [f32; 4],
    /// `xyz` = normal matrix col 2, `w` = `checker_scale`.
    pub normal_c2_checker: [f32; 4],
    /// `xyz` = linear base albedo, `w` = `tonemap_influence`.
    pub base_color_tonemap: [f32; 4],
    /// `xyz` = linear emissive / rim color, `w` = `style_id` (`0.0` PBR, `1.0` Cel).
    pub emissive_style: [f32; 4],
    /// `x = rim_strength`, `y = shadow_band_floor`, `z = spec_threshold`, `w = 0.0`.
    pub cel_params: [f32; 4],
}

/// Fixed-capacity object uniform table (`64 * 160 = 10,240` bytes, fits WebGL2 16 KiB UBO floor).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct ObjectTable3d {
    /// Per-draw object uniforms indexed by `@location(3) object_index: u32`.
    pub items: [ObjectUniform3d; 64],
}

impl Default for ObjectTable3d {
    fn default() -> Self {
        Self {
            items: [ObjectUniform3d::default(); 64],
        }
    }
}

/// Procedural sky uniform (`112` bytes).
#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct SkyUniform3d {
    /// `xyz` = camera right axis, `w` = `tan_half_fov_x`.
    pub cam_right_tan_x: [f32; 4],
    /// `xyz` = camera up axis, `w` = `tan_half_fov_y`.
    pub cam_up_tan_y: [f32; 4],
    /// `xyz` = camera forward axis, `w` = `hdr_encode_scale`.
    pub cam_forward_hdr_scale: [f32; 4],
    /// `xyz` = sun direction, `w` = sun intensity.
    pub sun_dir_intensity: [f32; 4],
    /// `xyz` = linear horizon color, `w = 0.0`.
    pub sky_horizon: [f32; 4],
    /// `xyz` = linear zenith color, `w = 0.0`.
    pub sky_zenith: [f32; 4],
    /// `xyz` = linear ground color, `w = 0.0`.
    pub ground_color: [f32; 4],
}

/// Tonemap pass uniform (`16` bytes).
#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct TonemapUniform3d {
    /// Exposure multiplier.
    pub exposure: f32,
    /// Inverse of HDR encode scale (`1.0` for `Rgba16Float`, `4.0` for scaled `Rgba8Unorm`).
    pub hdr_decode_scale: f32,
    /// Mode ID (`0.0` ACES, `1.0` PBR Neutral, `2.0` StylizedCel).
    pub mode: f32,
    /// Explicit alignment padding.
    pub _pad: f32,
}

const _: () = {
    assert!(std::mem::size_of::<FrameUniform3d>() == 304);
    assert!(std::mem::size_of::<ObjectUniform3d>() == 160);
    assert!(std::mem::size_of::<ObjectTable3d>() == 10_240);
    assert!(std::mem::size_of::<SkyUniform3d>() == 112);
    assert!(std::mem::size_of::<TonemapUniform3d>() == 16);
};

/// Directional shadow-map depth shader (`ShaderTier::WebGl2Compat`).
pub const SHADOW_DEPTH_WGSL: &str = r#"
struct FrameUniform3d {
    view_proj: mat4x4<f32>,
    view: mat4x4<f32>,
    light_view_proj: mat4x4<f32>,
    sun_dir_intensity: vec4<f32>,
    sun_color_shadow: vec4<f32>,
    sky_horizon_near: vec4<f32>,
    sky_zenith_far: vec4<f32>,
    ground_ambient_hdr_scale: vec4<f32>,
    viewport_cluster: vec4<f32>,
    counts: vec4<u32>,
};

struct ObjectUniform3d {
    model: mat4x4<f32>,
    normal_c0_metallic: vec4<f32>,
    normal_c1_roughness: vec4<f32>,
    normal_c2_checker: vec4<f32>,
    base_color_tonemap: vec4<f32>,
    emissive_style: vec4<f32>,
    cel_params: vec4<f32>,
};

struct ObjectTable3d {
    items: array<ObjectUniform3d, 64>,
};

@group(0) @binding(0) var<uniform> frame: FrameUniform3d;
@group(1) @binding(0) var<uniform> objects: ObjectTable3d;

@vertex
fn vs_shadow(
    @location(0) position: vec3<f32>,
    @location(3) object_index: u32,
) -> @builtin(position) vec4<f32> {
    let idx = min(object_index, 63u);
    let rel_world = objects.items[idx].model * vec4<f32>(position, 1.0);
    return frame.light_view_proj * rel_world;
}

@fragment
fn fs_shadow() {}
"#;

/// Procedural skybox shader (`ShaderTier::WebGl2Compat`).
pub const SKY_WGSL: &str = r#"
struct SkyUniform3d {
    cam_right_tan_x: vec4<f32>,
    cam_up_tan_y: vec4<f32>,
    cam_forward_hdr_scale: vec4<f32>,
    sun_dir_intensity: vec4<f32>,
    sky_horizon: vec4<f32>,
    sky_zenith: vec4<f32>,
    ground_color: vec4<f32>,
};

@group(0) @binding(0) var<uniform> sky: SkyUniform3d;

struct SkyVsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) vid: u32) -> SkyVsOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 3.0, -1.0),
        vec2<f32>(-1.0,  3.0),
    );
    let p = positions[vid];
    var out: SkyVsOut;
    out.pos = vec4<f32>(p, 0.9999, 1.0);
    out.ndc = p;
    return out;
}

@fragment
fn fs_sky(in: SkyVsOut) -> @location(0) vec4<f32> {
    let ray = normalize(
        sky.cam_forward_hdr_scale.xyz
        + in.ndc.x * sky.cam_right_tan_x.w * sky.cam_right_tan_x.xyz
        + in.ndc.y * sky.cam_up_tan_y.w * sky.cam_up_tan_y.xyz
    );
    let up_t = clamp(ray.y, 0.0, 1.0);
    let sky_grad = mix(sky.sky_horizon.xyz, sky.sky_zenith.xyz, pow(up_t, 0.58));
    let below_t = clamp(-ray.y * 4.0, 0.0, 1.0);
    var color = mix(sky_grad, sky.ground_color.xyz, below_t);

    let sun_dot = max(dot(ray, normalize(sky.sun_dir_intensity.xyz)), 0.0);
    let sun_halo = pow(sun_dot, 48.0) * 0.45 + pow(sun_dot, 384.0) * 1.4;
    color = color + vec3<f32>(1.0, 0.94, 0.80) * sun_halo;

    return vec4<f32>(color * sky.cam_forward_hdr_scale.w, 1.0);
}
"#;

macro_rules! forward_plus_wgsl {
    ($cluster_binding:literal) => {
        concat!(
            r#"
struct FrameUniform3d {
    view_proj: mat4x4<f32>,
    view: mat4x4<f32>,
    light_view_proj: mat4x4<f32>,
    sun_dir_intensity: vec4<f32>,
    sun_color_shadow: vec4<f32>,
    sky_horizon_near: vec4<f32>,
    sky_zenith_far: vec4<f32>,
    ground_ambient_hdr_scale: vec4<f32>,
    viewport_cluster: vec4<f32>,
    counts: vec4<u32>,
};

struct PointLightGpu3d {
    rel_pos_radius: vec4<f32>,
    color_intensity: vec4<f32>,
};

struct PointLightTable3d {
    items: array<PointLightGpu3d, 32>,
};

struct ClusterMasks3d {
    packed: array<vec4<u32>, 64>,
};

struct ObjectUniform3d {
    model: mat4x4<f32>,
    normal_c0_metallic: vec4<f32>,
    normal_c1_roughness: vec4<f32>,
    normal_c2_checker: vec4<f32>,
    base_color_tonemap: vec4<f32>,
    emissive_style: vec4<f32>,
    cel_params: vec4<f32>,
};

struct ObjectTable3d {
    items: array<ObjectUniform3d, 64>,
};

@group(0) @binding(0) var<uniform> frame: FrameUniform3d;
@group(0) @binding(1) var<uniform> light_table: PointLightTable3d;
"#,
            $cluster_binding,
            r#"
@group(0) @binding(3) var shadow_map: texture_depth_2d;
@group(0) @binding(4) var shadow_sampler: sampler_comparison;
@group(1) @binding(0) var<uniform> objects: ObjectTable3d;

struct VsIn3d {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) object_index: u32,
};

struct VsOut3d {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) rel_world_pos: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) view_pos: vec3<f32>,
    @location(4) light_clip: vec4<f32>,
    @location(5) @interpolate(flat) object_index: u32,
};

@vertex
fn vs_forward(in: VsIn3d) -> VsOut3d {
    let idx = min(in.object_index, 63u);
    let obj = objects.items[idx];
    let rel_world = obj.model * vec4<f32>(in.position, 1.0);
    let nmat = mat3x3<f32>(
        obj.normal_c0_metallic.xyz,
        obj.normal_c1_roughness.xyz,
        obj.normal_c2_checker.xyz,
    );
    var out: VsOut3d;
    out.clip_pos = frame.view_proj * rel_world;
    out.rel_world_pos = rel_world.xyz;
    out.world_normal = normalize(nmat * in.normal);
    out.uv = in.uv;
    out.view_pos = (frame.view * rel_world).xyz;
    out.light_clip = frame.light_view_proj * rel_world;
    out.object_index = idx;
    return out;
}

const PI: f32 = 3.14159265;

fn distribution_ggx(n_dot_h: f32, roughness: f32) -> f32 {
    let a = roughness * roughness;
    let a2 = a * a;
    let denom = n_dot_h * n_dot_h * (a2 - 1.0) + 1.0;
    return a2 / max(PI * denom * denom, 1e-5);
}

fn geometry_schlick_ggx(n_dot_v: f32, roughness: f32) -> f32 {
    let r = roughness + 1.0;
    let k = (r * r) * 0.125;
    return n_dot_v / max(n_dot_v * (1.0 - k) + k, 1e-5);
}

fn geometry_smith(n_dot_v: f32, n_dot_l: f32, roughness: f32) -> f32 {
    return geometry_schlick_ggx(n_dot_v, roughness) * geometry_schlick_ggx(n_dot_l, roughness);
}

fn fresnel_schlick(cos_theta: f32, f0: vec3<f32>) -> vec3<f32> {
    let t = clamp(1.0 - cos_theta, 0.0, 1.0);
    let t2 = t * t;
    return f0 + (vec3<f32>(1.0) - f0) * (t2 * t2 * t);
}

fn eval_pbr_light(
    n: vec3<f32>,
    v: vec3<f32>,
    l: vec3<f32>,
    radiance: vec3<f32>,
    albedo: vec3<f32>,
    metallic: f32,
    roughness: f32,
) -> vec3<f32> {
    let n_dot_l = max(dot(n, l), 0.0);
    if (n_dot_l <= 0.0) {
        return vec3<f32>(0.0);
    }
    let n_dot_v = max(dot(n, v), 1e-4);
    let h = normalize(v + l);
    let n_dot_h = max(dot(n, h), 0.0);
    let h_dot_v = max(dot(h, v), 0.0);

    let f0 = mix(vec3<f32>(0.04), albedo, metallic);
    let d = distribution_ggx(n_dot_h, roughness);
    let g = geometry_smith(n_dot_v, n_dot_l, roughness);
    let f = fresnel_schlick(h_dot_v, f0);

    let spec = (d * g * f) / max(4.0 * n_dot_v * n_dot_l, 1e-4);
    let kd = (vec3<f32>(1.0) - f) * (1.0 - metallic);
    let diff = kd * albedo / PI;
    return (diff + spec) * radiance * n_dot_l;
}

fn cel_band(x: f32, floor_band: f32) -> f32 {
    let b1 = smoothstep(0.18, 0.22, x);
    let b2 = smoothstep(0.58, 0.62, x);
    return mix(floor_band, mix(0.58, 1.0, b2), b1);
}

fn sample_shadow_pcf(light_clip: vec4<f32>) -> f32 {
    let proj = light_clip.xyz / max(light_clip.w, 1e-5);
    let uv = vec2<f32>(proj.x * 0.5 + 0.5, 0.5 - proj.y * 0.5);
    let depth = proj.z;
    let in_bounds = uv.x >= 0.002 && uv.x <= 0.998 && uv.y >= 0.002 && uv.y <= 0.998 && depth >= 0.0 && depth <= 1.0;
    let clamped_uv = clamp(uv, vec2<f32>(0.002), vec2<f32>(0.998));
    let ref_depth = clamp(depth - 0.0025, 0.0, 1.0);
    let t = frame.viewport_cluster.w;

    // Executed unconditionally in uniform control flow for WebGPU + GLSL ES 3.00 compliance.
    let s0 = textureSampleCompare(shadow_map, shadow_sampler, clamped_uv + vec2<f32>(-t, -t), ref_depth);
    let s1 = textureSampleCompare(shadow_map, shadow_sampler, clamped_uv + vec2<f32>( t, -t), ref_depth);
    let s2 = textureSampleCompare(shadow_map, shadow_sampler, clamped_uv + vec2<f32>(-t,  t), ref_depth);
    let s3 = textureSampleCompare(shadow_map, shadow_sampler, clamped_uv + vec2<f32>( t,  t), ref_depth);
    let pcf = (s0 + s1 + s2 + s3) * 0.25;
    let raw_shadow = select(1.0, pcf, in_bounds);
    return mix(1.0, raw_shadow, frame.sun_color_shadow.w);
}

fn fetch_cluster_mask(frag_xy: vec2<f32>, view_pos: vec3<f32>) -> u32 {
    let grid_x = frame.counts.y;
    let grid_y = frame.counts.z;
    let grid_z = frame.counts.w;

    let u = clamp(frag_xy.x / max(frame.viewport_cluster.x, 1.0), 0.0, 0.9999);
    let v = clamp(frag_xy.y / max(frame.viewport_cluster.y, 1.0), 0.0, 0.9999);
    let cx = min(u32(u * f32(grid_x)), grid_x - 1u);
    let cy = min(u32(v * f32(grid_y)), grid_y - 1u);

    let near_p = frame.sky_horizon_near.w;
    let far_p = frame.sky_zenith_far.w;
    let view_d = clamp(-view_pos.z, near_p, far_p);
    let z_norm = clamp(log(view_d / near_p) / max(frame.viewport_cluster.z, 1e-4), 0.0, 0.9999);
    let cz = min(u32(z_norm * f32(grid_z)), grid_z - 1u);

    let cidx = cz * (grid_x * grid_y) + cy * grid_x + cx;
    let packed = clusters.packed[cidx >> 2u];
    let lane = cidx & 3u;
    return select(
        select(packed.x, packed.y, lane == 1u),
        select(packed.z, packed.w, lane == 3u),
        lane >= 2u,
    );
}

@fragment
fn fs_forward(in: VsOut3d) -> @location(0) vec4<f32> {
    let obj = objects.items[in.object_index];
    let n = normalize(in.world_normal);
    // Camera is at origin (0, 0, 0) in camera-relative world space!
    let v = normalize(-in.rel_world_pos);
    let n_dot_v = max(dot(n, v), 1e-4);

    var albedo = obj.base_color_tonemap.xyz;
    let checker_scale = obj.normal_c2_checker.w;
    if (checker_scale > 0.0) {
        let cx = i32(floor(in.uv.x * checker_scale));
        let cy = i32(floor(in.uv.y * checker_scale));
        let odd = ((cx + cy) & 1) != 0;
        let tint = select(1.06, 0.78, odd);
        albedo = albedo * tint;
    }

    let metallic = clamp(obj.normal_c0_metallic.w, 0.0, 1.0);
    let roughness = clamp(obj.normal_c1_roughness.w, 0.04, 1.0);
    let is_cel = obj.emissive_style.w > 0.5;
    let shadow = sample_shadow_pcf(in.light_clip);
    let cluster_mask = fetch_cluster_mask(in.clip_pos.xy, in.view_pos);

    let sun_l = normalize(frame.sun_dir_intensity.xyz);
    let sun_rad = frame.sun_color_shadow.xyz * frame.sun_dir_intensity.w;

    var color = vec3<f32>(0.0);
    if (!is_cel) {
        // --- Clean Metallic-Roughness PBR (Cook-Torrance GGX) ---
        let hemi = mix(frame.ground_ambient_hdr_scale.xyz, frame.sky_horizon_near.xyz * 0.35, n.y * 0.5 + 0.5);
        let ambient = hemi * albedo * (1.0 - metallic * 0.65);
        color = ambient + obj.emissive_style.xyz;
        color = color + eval_pbr_light(n, v, sun_l, sun_rad * shadow, albedo, metallic, roughness);

        let light_count = min(frame.counts.x, 32u);
        for (var i: u32 = 0u; i < light_count; i = i + 1u) {
            if ((cluster_mask & (1u << i)) == 0u) {
                continue;
            }
            let lp = light_table.items[i];
            let to_light = lp.rel_pos_radius.xyz - in.rel_world_pos;
            let dist = length(to_light);
            let radius = max(lp.rel_pos_radius.w, 0.01);
            if (dist < radius) {
                let ratio = dist / radius;
                let window = max(1.0 - ratio * ratio, 0.0);
                let atten = (window * window) / (dist * dist + 0.25);
                let l_dir = to_light / max(dist, 1e-4);
                let rad = lp.color_intensity.xyz * (lp.color_intensity.w * atten);
                color = color + eval_pbr_light(n, v, l_dir, rad, albedo, metallic, roughness);
            }
        }
    } else {
        // --- Stylized Cel-Banded Shading (shadows enter BEFORE banding!) ---
        let shadow_floor = obj.cel_params.y;
        let sun_ndotl = max(dot(n, sun_l), 0.0) * shadow;
        let band = cel_band(sun_ndotl, shadow_floor);
        // Cool-shifted shadow tint avoids muddy grey shadows on stylized characters.
        let shadow_tint = mix(vec3<f32>(0.52, 0.58, 0.82), vec3<f32>(1.0), smoothstep(shadow_floor, 0.65, band));
        color = albedo * shadow_tint * band * (0.42 + frame.sun_color_shadow.xyz * frame.sun_dir_intensity.w * 0.26);

        // Stepped crisp specular highlight (masked by directional shadow).
        let h_sun = normalize(v + sun_l);
        let spec_step = smoothstep(obj.cel_params.z, obj.cel_params.z + 0.03, max(dot(n, h_sun), 0.0)) * shadow;
        color = color + frame.sun_color_shadow.xyz * spec_step * 0.55;

        // Crisp stylized Fresnel rim.
        let rim_pow = pow(clamp(1.0 - n_dot_v, 0.0, 1.0), 2.4);
        let rim = smoothstep(0.42, 0.50, rim_pow) * obj.cel_params.x;
        color = color + obj.emissive_style.xyz * rim;

        // Clustered local point lights contribute quantized cel-stepped illumination too.
        let light_count = min(frame.counts.x, 32u);
        for (var i: u32 = 0u; i < light_count; i = i + 1u) {
            if ((cluster_mask & (1u << i)) == 0u) {
                continue;
            }
            let lp = light_table.items[i];
            let to_light = lp.rel_pos_radius.xyz - in.rel_world_pos;
            let dist = length(to_light);
            let radius = max(lp.rel_pos_radius.w, 0.01);
            if (dist < radius) {
                let ratio = dist / radius;
                let window = max(1.0 - ratio * ratio, 0.0);
                let atten = (window * window) / (dist * dist + 0.25);
                let l_dir = to_light / max(dist, 1e-4);
                let local_ndotl = max(dot(n, l_dir), 0.0);
                let local_step = smoothstep(0.14, 0.20, local_ndotl) * 0.6 + smoothstep(0.55, 0.62, local_ndotl) * 0.4;
                color = color + albedo * lp.color_intensity.xyz * (lp.color_intensity.w * atten * local_step * 0.45);
            }
        }
    }

    let hdr_scale = frame.ground_ambient_hdr_scale.w;
    let tonemap_influence = clamp(obj.base_color_tonemap.w, 0.0, 1.0);
    return vec4<f32>(color * hdr_scale, tonemap_influence);
}
"#
        )
    };
}

/// Forward+ PBR + Cel shader reading `var<storage, read>` cluster masks (`Tier1WebGpuCore+`).
pub const FORWARD_PLUS_STORAGE_WGSL: &str =
    forward_plus_wgsl!("@group(0) @binding(2) var<storage, read> clusters: ClusterMasks3d;");

/// Forward+ PBR + Cel fallback shader reading `var<uniform>` cluster masks (`Tier0WebGl2Compat`).
pub const FORWARD_PLUS_UNIFORM_WGSL: &str =
    forward_plus_wgsl!("@group(0) @binding(2) var<uniform> clusters: ClusterMasks3d;");

/// Declared HDR -> sRGB LDR tonemap shader (`ShaderTier::WebGl2Compat`).
pub const TONEMAP_WGSL: &str = r#"
struct TonemapUniform3d {
    exposure: f32,
    hdr_decode_scale: f32,
    mode: f32,
    _pad: f32,
};

@group(0) @binding(0) var hdr_tex: texture_2d<f32>;
@group(0) @binding(1) var hdr_sampler: sampler;
@group(0) @binding(2) var<uniform> params: TonemapUniform3d;

struct TmVsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_tonemap(@builtin(vertex_index) vid: u32) -> TmVsOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 3.0, -1.0),
        vec2<f32>(-1.0,  3.0),
    );
    var uvs = array<vec2<f32>, 3>(
        vec2<f32>(0.0, 1.0),
        vec2<f32>(2.0, 1.0),
        vec2<f32>(0.0, -1.0),
    );
    var out: TmVsOut;
    out.pos = vec4<f32>(positions[vid], 0.0, 1.0);
    out.uv = uvs[vid];
    return out;
}

fn tonemap_aces(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn tonemap_pbr_neutral(color_in: vec3<f32>) -> vec3<f32> {
    let start_compression = 0.8 - 0.04;
    let desaturation = 0.15;
    let x = min(color_in.r, min(color_in.g, color_in.b));
    let offset = select(0.04, x - 6.25 * x * x, x < 0.08);
    var color = color_in - vec3<f32>(offset);
    let peak = max(color.r, max(color.g, color.b));
    if (peak < start_compression) {
        return clamp(color, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    let d = 1.0 - start_compression;
    let new_peak = 1.0 - d * d / (peak + d - start_compression);
    color = color * (new_peak / max(peak, 1e-5));
    let g = 1.0 - 1.0 / (desaturation * (peak - new_peak) + 1.0);
    return clamp(mix(color, vec3<f32>(new_peak), g), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn tonemap_stylized(x: vec3<f32>) -> vec3<f32> {
    return x / (vec3<f32>(1.0) + x * 0.45);
}

fn linear_to_srgb_channel(c: f32) -> f32 {
    let x = clamp(c, 0.0, 1.0);
    if (x <= 0.0031308) {
        return x * 12.92;
    }
    return 1.055 * pow(x, 1.0 / 2.4) - 0.055;
}

@fragment
fn fs_tonemap(in: TmVsOut) -> @location(0) vec4<f32> {
    let sample_rgba = textureSample(hdr_tex, hdr_sampler, in.uv);
    let hdr = max(sample_rgba.rgb * params.hdr_decode_scale * params.exposure, vec3<f32>(0.0));
    let influence = clamp(sample_rgba.a, 0.0, 1.0);

    var mapped = tonemap_aces(hdr);
    if (params.mode > 1.5) {
        mapped = tonemap_stylized(hdr);
    } else if (params.mode > 0.5) {
        mapped = tonemap_pbr_neutral(hdr);
    }
    let direct_soft = hdr / (vec3<f32>(1.0) + hdr * 0.15);
    let linear_ldr = mix(clamp(direct_soft, vec3<f32>(0.0), vec3<f32>(1.0)), mapped, influence);

    let srgb = vec3<f32>(
        linear_to_srgb_channel(linear_ldr.r),
        linear_to_srgb_channel(linear_ldr.g),
        linear_to_srgb_channel(linear_ldr.b),
    );
    return vec4<f32>(srgb, 1.0);
}
"#;

#[derive(Debug)]
struct UploadedMesh3d {
    vertex_buf: BufferHandle,
    index_buf: BufferHandle,
    index_count: u32,
}

#[derive(Debug)]
struct ComputeClusterResources {
    cull_uniform_buf: BufferHandle,
    cull_bgl: engine_gpu::BindGroupLayoutHandle,
    cull_bg: BindGroupHandle,
    cull_shader: ShaderHandle,
    cull_pipeline: ComputePipelineHandle,
}

/// Standalone Clustered Forward+ 3D renderer built strictly on `engine_gpu`.
pub struct Renderer3d {
    config: Renderer3dConfig,
    registry: RenderFeatureRegistry,
    compiled_plan: CompiledFeaturePlan,
    use_compute_clusters: bool,
    used_hdr_float: bool,
    hdr_encode_scale: f32,
    hdr_decode_scale: f32,

    // Targets
    shadow_depth_tex: TextureHandle,
    hdr_color_tex: TextureHandle,
    scene_depth_tex: TextureHandle,
    ldr_color_tex: TextureHandle,

    // Samplers
    shadow_sampler: SamplerHandle,
    linear_sampler: SamplerHandle,

    // Buffers + DynamicBufferRing for per-draw instance object indices
    frame_uniform_buf: BufferHandle,
    light_table_buf: BufferHandle,
    cluster_masks_buf: BufferHandle,
    object_table_buf: BufferHandle,
    sky_uniform_buf: BufferHandle,
    tonemap_uniform_buf: BufferHandle,
    instance_ring: DynamicBufferRing,

    // Pipelines & Bind Groups
    shadow_bgl_frame: engine_gpu::BindGroupLayoutHandle,
    shadow_bg_frame: BindGroupHandle,
    object_bgl: engine_gpu::BindGroupLayoutHandle,
    object_bg: BindGroupHandle,
    shadow_shader: ShaderHandle,
    shadow_pipeline: RenderPipelineHandle,

    sky_bgl: engine_gpu::BindGroupLayoutHandle,
    sky_bg: BindGroupHandle,
    sky_shader: ShaderHandle,
    sky_pipeline: RenderPipelineHandle,

    forward_bgl_scene: engine_gpu::BindGroupLayoutHandle,
    forward_bg_scene: BindGroupHandle,
    forward_shader: ShaderHandle,
    forward_pipeline: RenderPipelineHandle,

    tonemap_bgl: engine_gpu::BindGroupLayoutHandle,
    tonemap_bg: BindGroupHandle,
    tonemap_shader: ShaderHandle,
    tonemap_ldr_pipeline: RenderPipelineHandle,
    tonemap_present_pipeline: Option<RenderPipelineHandle>,

    compute_clusters: Option<ComputeClusterResources>,
    meshes: Vec<UploadedMesh3d>,
}

impl Renderer3d {
    /// Creates a new Clustered Forward+ 3D renderer configured for the active `GpuDevice` tier.
    pub fn new(gpu: &mut GpuDevice, mut config: Renderer3dConfig) -> Result<Self, GpuError> {
        let max_dim = gpu.capabilities().max_texture_dimension_2d.max(64);
        config.width = config.width.clamp(16, max_dim);
        config.height = config.height.clamp(16, max_dim);
        config.shadow_map_size = config.shadow_map_size.clamp(64, max_dim.min(2048));

        let mut registry = RenderFeatureRegistry::new();
        if config.enable_shadows {
            registry.register(Box::new(DirectionalShadow3dFeature))?;
        }
        registry.register(Box::new(CoreForwardPlus3dFeature))?;
        // Validate the declared feature pass plan right at startup!
        let compiled_plan =
            registry
                .compile_plan(gpu.capabilities())
                .map_err(|e| GpuError::InvalidDescriptor {
                    field: "PassPlan",
                    detail: e.to_string(),
                })?;

        let use_compute_clusters = !config.force_cpu_clusters
            && gpu.capabilities().has_compute
            && gpu.capabilities().has_storage_buffers;

        let used_hdr_float = gpu.capabilities().has_hdr_render_targets;
        let hdr_format = if used_hdr_float {
            TextureFormat::Rgba16Float
        } else {
            TextureFormat::Rgba8Unorm
        };
        // On restricted Tier0 adapters without Rgba16Float renderability, scale HDR by 0.25x on
        // write and 4.0x on tonemap read to retain 4.0x highlight headroom inside 8-bit targets.
        let (hdr_encode_scale, hdr_decode_scale) = if used_hdr_float {
            (1.0_f32, 1.0_f32)
        } else {
            (0.25_f32, 4.0_f32)
        };

        // 1. Render target textures
        let shadow_dim = if config.enable_shadows {
            config.shadow_map_size
        } else {
            4
        };
        let shadow_depth_tex = gpu.create_texture(&TextureDesc {
            label: "shadow_map_3d".to_owned(),
            width: shadow_dim,
            height: shadow_dim,
            format: TextureFormat::Depth24Plus,
            usage: TextureUsage::RENDER_ATTACHMENT | TextureUsage::SAMPLED,
            ..TextureDesc::default()
        })?;
        let hdr_color_tex = gpu.create_texture(&TextureDesc {
            label: "hdr_color_3d".to_owned(),
            width: config.width,
            height: config.height,
            format: hdr_format,
            usage: TextureUsage::RENDER_ATTACHMENT | TextureUsage::SAMPLED,
            ..TextureDesc::default()
        })?;
        let scene_depth_tex = gpu.create_texture(&TextureDesc {
            label: "scene_depth_3d".to_owned(),
            width: config.width,
            height: config.height,
            format: TextureFormat::Depth24Plus,
            usage: TextureUsage::RENDER_ATTACHMENT,
            ..TextureDesc::default()
        })?;
        let ldr_color_tex = gpu.create_texture(&TextureDesc {
            label: "ldr_color_3d".to_owned(),
            width: config.width,
            height: config.height,
            format: TextureFormat::Rgba8Unorm,
            usage: TextureUsage::RENDER_ATTACHMENT | TextureUsage::SAMPLED | TextureUsage::COPY_SRC,
            ..TextureDesc::default()
        })?;

        // 2. Samplers (hardware 2x2 PCF comparison sampler + linear tonemap sampler)
        let shadow_sampler = gpu.create_sampler(&SamplerDesc {
            label: "shadow_pcf_sampler".to_owned(),
            min_filter: FilterMode::Linear,
            mag_filter: FilterMode::Linear,
            mipmap_filter: FilterMode::Nearest,
            address_u: AddressMode::ClampToEdge,
            address_v: AddressMode::ClampToEdge,
            compare: Some(CompareOp::LessEqual),
        })?;
        let linear_sampler = gpu.create_sampler(&SamplerDesc {
            label: "tonemap_linear_sampler".to_owned(),
            min_filter: FilterMode::Linear,
            mag_filter: FilterMode::Linear,
            mipmap_filter: FilterMode::Nearest,
            address_u: AddressMode::ClampToEdge,
            address_v: AddressMode::ClampToEdge,
            ..SamplerDesc::default()
        })?;

        // 3. Buffers & DynamicBufferRing
        let frame_uniform_buf = gpu.create_buffer_init(
            "frame_uniform_3d",
            BufferUsage::UNIFORM,
            bytemuck::bytes_of(&FrameUniform3d::default()),
        )?;
        let light_table_buf = gpu.create_buffer_init(
            "light_table_3d",
            BufferUsage::UNIFORM,
            bytemuck::bytes_of(&PointLightTable3d::default()),
        )?;
        let cluster_usage = if use_compute_clusters {
            BufferUsage::STORAGE | BufferUsage::COPY_SRC | BufferUsage::COPY_DST
        } else {
            BufferUsage::UNIFORM | BufferUsage::COPY_DST
        };
        let cluster_masks_buf = gpu.create_buffer_init(
            "cluster_masks_3d",
            cluster_usage,
            bytemuck::bytes_of(&ClusterMasks3d::default()),
        )?;
        let object_table_buf = gpu.create_buffer_init(
            "object_table_3d",
            BufferUsage::UNIFORM,
            bytemuck::bytes_of(&ObjectTable3d::default()),
        )?;
        let sky_uniform_buf = gpu.create_buffer_init(
            "sky_uniform_3d",
            BufferUsage::UNIFORM,
            bytemuck::bytes_of(&SkyUniform3d::default()),
        )?;
        let tonemap_uniform_buf = gpu.create_buffer_init(
            "tonemap_uniform_3d",
            BufferUsage::UNIFORM,
            bytemuck::bytes_of(&TonemapUniform3d::default()),
        )?;
        let instance_ring = DynamicBufferRing::new(
            gpu,
            &BufferRingDesc {
                label: "renderer3d_instance_idx_ring".to_owned(),
                bytes_per_frame: 4096,
                frames_in_flight: 3,
                usage: BufferUsage::VERTEX,
            },
        )?;

        // 4. Shared ObjectTable bind group (@group(1) for shadow + forward)
        let object_bgl = gpu.create_bind_group_layout(&BindGroupLayoutDesc {
            label: "object_table_bgl_3d".to_owned(),
            entries: vec![BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::VERTEX_FRAGMENT,
                kind: BindingKind::UniformBuffer,
                array_count: None,
            }],
        })?;
        let object_bg = gpu.create_bind_group(&BindGroupDesc {
            label: "object_table_bg_3d".to_owned(),
            layout: object_bgl,
            entries: vec![BindGroupEntry {
                binding: 0,
                resource: BindingResource::Buffer {
                    buffer: object_table_buf,
                    offset: 0,
                    size: None,
                },
            }],
        })?;

        // 5. Shadow depth pass pipeline
        let shadow_bgl_frame = gpu.create_bind_group_layout(&BindGroupLayoutDesc {
            label: "shadow_frame_bgl_3d".to_owned(),
            entries: vec![BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::VERTEX,
                kind: BindingKind::UniformBuffer,
                array_count: None,
            }],
        })?;
        let shadow_bg_frame = gpu.create_bind_group(&BindGroupDesc {
            label: "shadow_frame_bg_3d".to_owned(),
            layout: shadow_bgl_frame,
            entries: vec![BindGroupEntry {
                binding: 0,
                resource: BindingResource::Buffer {
                    buffer: frame_uniform_buf,
                    offset: 0,
                    size: None,
                },
            }],
        })?;
        let shadow_shader = gpu.create_shader(&ShaderDesc {
            label: "shadow_depth_3d".to_owned(),
            wgsl: SHADOW_DEPTH_WGSL.to_owned(),
        })?;
        let instance_idx_layout = VertexBufferLayout {
            array_stride: 4,
            step_mode: VertexStepMode::Instance,
            attributes: vec![VertexAttribute {
                offset: 0,
                shader_location: 3,
                format: VertexFormat::Uint32,
            }],
        };
        let shadow_pos_layout = VertexBufferLayout {
            array_stride: 32,
            step_mode: VertexStepMode::Vertex,
            attributes: vec![VertexAttribute {
                offset: 0,
                shader_location: 0,
                format: VertexFormat::Float32x3,
            }],
        };
        let shadow_pipeline = gpu.create_render_pipeline(&RenderPipelineDesc {
            label: "shadow_depth_pipeline_3d".to_owned(),
            shader: shadow_shader,
            vertex_entry: "vs_shadow".to_owned(),
            fragment_entry: Some("fs_shadow".to_owned()),
            bind_group_layouts: vec![shadow_bgl_frame, object_bgl],
            vertex_buffers: vec![shadow_pos_layout, instance_idx_layout.clone()],
            color_targets: Vec::new(),
            depth: Some(DepthState {
                format: TextureFormat::Depth24Plus,
                depth_write: true,
                depth_compare: CompareOp::LessEqual,
                bias: DepthBias::shadow_default(),
            }),
            topology: PrimitiveTopology::TriangleList,
            cull_mode: CullMode::Back,
            sample_count: 1,
        })?;

        // 6. Sky pass pipeline (drawn at start of HDR render pass before opaque meshes)
        let sky_bgl = gpu.create_bind_group_layout(&BindGroupLayoutDesc {
            label: "sky_bgl_3d".to_owned(),
            entries: vec![BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::FRAGMENT,
                kind: BindingKind::UniformBuffer,
                array_count: None,
            }],
        })?;
        let sky_bg = gpu.create_bind_group(&BindGroupDesc {
            label: "sky_bg_3d".to_owned(),
            layout: sky_bgl,
            entries: vec![BindGroupEntry {
                binding: 0,
                resource: BindingResource::Buffer {
                    buffer: sky_uniform_buf,
                    offset: 0,
                    size: None,
                },
            }],
        })?;
        let sky_shader = gpu.create_shader(&ShaderDesc {
            label: "sky_3d".to_owned(),
            wgsl: SKY_WGSL.to_owned(),
        })?;
        let sky_pipeline = gpu.create_render_pipeline(&RenderPipelineDesc {
            label: "sky_pipeline_3d".to_owned(),
            shader: sky_shader,
            vertex_entry: "vs_sky".to_owned(),
            fragment_entry: Some("fs_sky".to_owned()),
            bind_group_layouts: vec![sky_bgl],
            vertex_buffers: Vec::new(),
            color_targets: vec![ColorTargetState {
                format: hdr_format,
                blend: BlendMode::Opaque,
            }],
            depth: Some(DepthState {
                format: TextureFormat::Depth24Plus,
                depth_write: false,
                depth_compare: CompareOp::Always,
                ..DepthState::default()
            }),
            topology: PrimitiveTopology::TriangleList,
            cull_mode: CullMode::None,
            sample_count: 1,
        })?;

        // 7. Forward+ PBR + Cel pipeline (storage clusters on Tier1+, uniform clusters on Tier0)
        let cluster_binding_kind = if use_compute_clusters {
            BindingKind::StorageBufferReadOnly
        } else {
            BindingKind::UniformBuffer
        };
        let forward_bgl_scene = gpu.create_bind_group_layout(&BindGroupLayoutDesc {
            label: "forward_scene_bgl_3d".to_owned(),
            entries: vec![
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::VERTEX_FRAGMENT,
                    kind: BindingKind::UniformBuffer,
                    array_count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    kind: BindingKind::UniformBuffer,
                    array_count: None,
                },
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    kind: cluster_binding_kind,
                    array_count: None,
                },
                BindGroupLayoutEntry {
                    binding: 3,
                    visibility: ShaderStages::FRAGMENT,
                    kind: BindingKind::DepthTexture2d,
                    array_count: None,
                },
                BindGroupLayoutEntry {
                    binding: 4,
                    visibility: ShaderStages::FRAGMENT,
                    kind: BindingKind::ComparisonSampler,
                    array_count: None,
                },
            ],
        })?;
        let forward_bg_scene = gpu.create_bind_group(&BindGroupDesc {
            label: "forward_scene_bg_3d".to_owned(),
            layout: forward_bgl_scene,
            entries: vec![
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::Buffer {
                        buffer: frame_uniform_buf,
                        offset: 0,
                        size: None,
                    },
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::Buffer {
                        buffer: light_table_buf,
                        offset: 0,
                        size: None,
                    },
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::Buffer {
                        buffer: cluster_masks_buf,
                        offset: 0,
                        size: None,
                    },
                },
                BindGroupEntry {
                    binding: 3,
                    resource: BindingResource::Texture(shadow_depth_tex),
                },
                BindGroupEntry {
                    binding: 4,
                    resource: BindingResource::Sampler(shadow_sampler),
                },
            ],
        })?;
        let forward_shader = gpu.create_shader(&ShaderDesc {
            label: if use_compute_clusters {
                "forward_plus_storage_3d".to_owned()
            } else {
                "forward_plus_uniform_3d".to_owned()
            },
            wgsl: if use_compute_clusters {
                FORWARD_PLUS_STORAGE_WGSL.to_owned()
            } else {
                FORWARD_PLUS_UNIFORM_WGSL.to_owned()
            },
        })?;
        let forward_pipeline = gpu.create_render_pipeline(&RenderPipelineDesc {
            label: "forward_plus_pipeline_3d".to_owned(),
            shader: forward_shader,
            vertex_entry: "vs_forward".to_owned(),
            fragment_entry: Some("fs_forward".to_owned()),
            bind_group_layouts: vec![forward_bgl_scene, object_bgl],
            vertex_buffers: vec![Vertex3d::layout(), instance_idx_layout],
            color_targets: vec![ColorTargetState {
                format: hdr_format,
                blend: BlendMode::Opaque,
            }],
            depth: Some(DepthState {
                format: TextureFormat::Depth24Plus,
                depth_write: true,
                depth_compare: CompareOp::LessEqual,
                ..DepthState::default()
            }),
            topology: PrimitiveTopology::TriangleList,
            cull_mode: CullMode::Back,
            sample_count: 1,
        })?;

        // 8. Compute cluster culling resources (Tier1+ only)
        let compute_clusters = if use_compute_clusters {
            let cull_uniform_buf = gpu.create_buffer_init(
                "cluster_cull_uniform_3d",
                BufferUsage::UNIFORM,
                bytemuck::bytes_of(&ClusterCullUniform3d::default()),
            )?;
            let cull_bgl = gpu.create_bind_group_layout(&BindGroupLayoutDesc {
                label: "cluster_cull_bgl_3d".to_owned(),
                entries: vec![
                    BindGroupLayoutEntry {
                        binding: 0,
                        visibility: ShaderStages::COMPUTE,
                        kind: BindingKind::UniformBuffer,
                        array_count: None,
                    },
                    BindGroupLayoutEntry {
                        binding: 1,
                        visibility: ShaderStages::COMPUTE,
                        kind: BindingKind::UniformBuffer,
                        array_count: None,
                    },
                    BindGroupLayoutEntry {
                        binding: 2,
                        visibility: ShaderStages::COMPUTE,
                        kind: BindingKind::StorageBufferReadWrite,
                        array_count: None,
                    },
                ],
            })?;
            let cull_bg = gpu.create_bind_group(&BindGroupDesc {
                label: "cluster_cull_bg_3d".to_owned(),
                layout: cull_bgl,
                entries: vec![
                    BindGroupEntry {
                        binding: 0,
                        resource: BindingResource::Buffer {
                            buffer: cull_uniform_buf,
                            offset: 0,
                            size: None,
                        },
                    },
                    BindGroupEntry {
                        binding: 1,
                        resource: BindingResource::Buffer {
                            buffer: light_table_buf,
                            offset: 0,
                            size: None,
                        },
                    },
                    BindGroupEntry {
                        binding: 2,
                        resource: BindingResource::Buffer {
                            buffer: cluster_masks_buf,
                            offset: 0,
                            size: None,
                        },
                    },
                ],
            })?;
            let cull_shader = gpu.create_shader(&ShaderDesc {
                label: "cluster_cull_compute_3d".to_owned(),
                wgsl: CLUSTER_CULL_COMPUTE_WGSL.to_owned(),
            })?;
            let cull_pipeline = gpu.create_compute_pipeline(&ComputePipelineDesc {
                label: "cluster_cull_pipeline_3d".to_owned(),
                shader: cull_shader,
                entry_point: "cs_cluster_cull".to_owned(),
                bind_group_layouts: vec![cull_bgl],
            })?;
            Some(ComputeClusterResources {
                cull_uniform_buf,
                cull_bgl,
                cull_bg,
                cull_shader,
                cull_pipeline,
            })
        } else {
            None
        };

        // 9. Declared TonemapPass pipelines (HDR -> LDR offscreen + optional swapchain present)
        let tonemap_bgl = gpu.create_bind_group_layout(&BindGroupLayoutDesc {
            label: "tonemap_bgl_3d".to_owned(),
            entries: vec![
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::FRAGMENT,
                    kind: BindingKind::Texture2d,
                    array_count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    kind: BindingKind::Sampler,
                    array_count: None,
                },
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    kind: BindingKind::UniformBuffer,
                    array_count: None,
                },
            ],
        })?;
        let tonemap_bg = gpu.create_bind_group(&BindGroupDesc {
            label: "tonemap_bg_3d".to_owned(),
            layout: tonemap_bgl,
            entries: vec![
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::Texture(hdr_color_tex),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::Sampler(linear_sampler),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::Buffer {
                        buffer: tonemap_uniform_buf,
                        offset: 0,
                        size: None,
                    },
                },
            ],
        })?;
        let tonemap_shader = gpu.create_shader(&ShaderDesc {
            label: "tonemap_3d".to_owned(),
            wgsl: TONEMAP_WGSL.to_owned(),
        })?;
        let tonemap_ldr_pipeline = gpu.create_render_pipeline(&RenderPipelineDesc {
            label: "tonemap_ldr_pipeline_3d".to_owned(),
            shader: tonemap_shader,
            vertex_entry: "vs_tonemap".to_owned(),
            fragment_entry: Some("fs_tonemap".to_owned()),
            bind_group_layouts: vec![tonemap_bgl],
            vertex_buffers: Vec::new(),
            color_targets: vec![ColorTargetState {
                format: TextureFormat::Rgba8Unorm,
                blend: BlendMode::Opaque,
            }],
            depth: None,
            topology: PrimitiveTopology::TriangleList,
            cull_mode: CullMode::None,
            sample_count: 1,
        })?;
        let tonemap_present_pipeline = if let Some(surface_fmt) = config.present_format {
            Some(gpu.create_render_pipeline(&RenderPipelineDesc {
                label: "tonemap_present_pipeline_3d".to_owned(),
                shader: tonemap_shader,
                vertex_entry: "vs_tonemap".to_owned(),
                fragment_entry: Some("fs_tonemap".to_owned()),
                bind_group_layouts: vec![tonemap_bgl],
                vertex_buffers: Vec::new(),
                color_targets: vec![ColorTargetState {
                    format: surface_fmt,
                    blend: BlendMode::Opaque,
                }],
                depth: None,
                topology: PrimitiveTopology::TriangleList,
                cull_mode: CullMode::None,
                sample_count: 1,
            })?)
        } else {
            None
        };

        Ok(Self {
            config,
            registry,
            compiled_plan,
            use_compute_clusters,
            used_hdr_float,
            hdr_encode_scale,
            hdr_decode_scale,
            shadow_depth_tex,
            hdr_color_tex,
            scene_depth_tex,
            ldr_color_tex,
            shadow_sampler,
            linear_sampler,
            frame_uniform_buf,
            light_table_buf,
            cluster_masks_buf,
            object_table_buf,
            sky_uniform_buf,
            tonemap_uniform_buf,
            instance_ring,
            shadow_bgl_frame,
            shadow_bg_frame,
            object_bgl,
            object_bg,
            shadow_shader,
            shadow_pipeline,
            sky_bgl,
            sky_bg,
            sky_shader,
            sky_pipeline,
            forward_bgl_scene,
            forward_bg_scene,
            forward_shader,
            forward_pipeline,
            tonemap_bgl,
            tonemap_bg,
            tonemap_shader,
            tonemap_ldr_pipeline,
            tonemap_present_pipeline,
            compute_clusters,
            meshes: Vec::new(),
        })
    }

    /// Uploads a static 3D mesh and returns its [`MeshHandle3d`].
    pub fn upload_mesh(
        &mut self,
        gpu: &mut GpuDevice,
        label: &str,
        mesh: &MeshData3d,
    ) -> Result<MeshHandle3d, GpuError> {
        if mesh.vertices.is_empty() || mesh.indices.is_empty() {
            return Err(GpuError::InvalidDescriptor {
                field: "MeshData3d",
                detail: format!("mesh `{label}` must contain non-empty vertices and indices"),
            });
        }
        let vertex_buf = gpu.create_buffer_init(
            format!("{label}_vb"),
            BufferUsage::VERTEX,
            bytemuck::cast_slice(&mesh.vertices),
        )?;
        let index_buf = gpu.create_buffer_init(
            format!("{label}_ib"),
            BufferUsage::INDEX,
            bytemuck::cast_slice(&mesh.indices),
        )?;
        let index_count =
            u32::try_from(mesh.indices.len()).map_err(|_| GpuError::ArithmeticOverflow {
                context: "upload_mesh::index_count",
            })?;
        let slot = u32::try_from(self.meshes.len()).map_err(|_| GpuError::ArithmeticOverflow {
            context: "upload_mesh::mesh_slot",
        })?;
        self.meshes.push(UploadedMesh3d {
            vertex_buf,
            index_buf,
            index_count,
        });
        Ok(MeshHandle3d(slot))
    }

    /// Returns the registered [`RenderFeatureRegistry`].
    #[must_use]
    pub fn feature_registry(&self) -> &RenderFeatureRegistry {
        &self.registry
    }

    /// Returns the validated [`CompiledFeaturePlan`] built for the active device capabilities.
    #[must_use]
    pub fn compiled_feature_plan(&self) -> &CompiledFeaturePlan {
        &self.compiled_plan
    }

    /// Returns whether GPU `@compute` froxel culling is active.
    #[must_use]
    pub const fn uses_compute_clusters(&self) -> bool {
        self.use_compute_clusters
    }

    /// Returns the tonemapped LDR offscreen output texture (`Rgba8Unorm`).
    #[must_use]
    pub const fn ldr_output_texture(&self) -> TextureHandle {
        self.ldr_color_tex
    }

    /// Returns the GPU cluster mask buffer handle (readable on native `Tier1+` for bit-exact tests).
    #[must_use]
    pub const fn cluster_masks_buffer(&self) -> BufferHandle {
        self.cluster_masks_buf
    }

    /// Renders `scene` into the offscreen LDR texture and optionally presents to `surface`.
    ///
    /// Returns frame statistics plus optional [`FrameTimings`] (native GPU timestamps when
    /// `has_timestamps` is true, or CPU pass list otherwise).
    pub fn render_frame(
        &mut self,
        gpu: &mut GpuDevice,
        scene: &Scene3d,
        surface: Option<&SurfaceFrame>,
    ) -> Result<(Frame3dStats, Option<FrameTimings>), GpuError> {
        let width_f = f32::from(u16::try_from(self.config.width).unwrap_or(u16::MAX));
        let height_f = f32::from(u16::try_from(self.config.height).unwrap_or(u16::MAX));
        let aspect = width_f / height_f.max(1.0);
        let (near, far) = scene.camera.safe_clip_planes();
        let (tan_x, tan_y) = scene.camera.frustum_tangents(aspect);
        let view = scene.camera.view_matrix_camera_relative();
        let view_proj = scene.camera.view_proj_camera_relative(aspect);
        let light_view_proj = scene.sun.light_view_proj_camera_relative(&scene.camera);

        // 1. Pack local point lights in camera-relative world coordinates.
        let mut light_table = PointLightTable3d::default();
        let max_lights = usize::try_from(MAX_POINT_LIGHTS_3D).unwrap_or(32);
        let active_light_usize = scene.point_lights.len().min(max_lights);
        let active_point_lights = u32::try_from(active_light_usize).unwrap_or(0);
        for (i, pl) in scene.point_lights[..active_light_usize].iter().enumerate() {
            let rel = scene.camera.relative_position(pl.position_world);
            light_table.items[i] = PointLightGpu3d {
                rel_pos_radius: [rel.x, rel.y, rel.z, pl.radius.max(0.05)],
                color_intensity: [pl.color[0], pl.color[1], pl.color[2], pl.intensity.max(0.0)],
            };
        }
        gpu.write_buffer(self.light_table_buf, 0, bytemuck::bytes_of(&light_table))?;

        // 2. Pack camera-relative ObjectTable3d + DynamicBufferRing instance indices.
        let max_objs = usize::try_from(MAX_OBJECTS_3D).unwrap_or(64);
        let active_item_count = scene.items.len().min(max_objs);
        let mut object_table = ObjectTable3d::default();
        let mut instance_indices = Vec::with_capacity(active_item_count);
        for (i, item) in scene.items[..active_item_count].iter().enumerate() {
            let model: Mat4 = scene.camera.model_matrix_camera_relative(
                item.position_world,
                item.rotation_y_radians,
                item.scale,
            );
            let nmat = normal_matrix_from_model(model);
            let mat = item.material;
            let style_f = match mat.style {
                ShadingStyle3d::Pbr => 0.0,
                ShadingStyle3d::Cel => 1.0,
            };
            object_table.items[i] = ObjectUniform3d {
                model: model.to_cols_array_2d(),
                normal_c0_metallic: [nmat[0][0], nmat[0][1], nmat[0][2], mat.metallic],
                normal_c1_roughness: [nmat[1][0], nmat[1][1], nmat[1][2], mat.roughness],
                normal_c2_checker: [nmat[2][0], nmat[2][1], nmat[2][2], mat.checker_scale],
                base_color_tonemap: [
                    mat.base_color[0],
                    mat.base_color[1],
                    mat.base_color[2],
                    mat.tonemap_influence,
                ],
                emissive_style: [
                    mat.emissive_or_rim[0],
                    mat.emissive_or_rim[1],
                    mat.emissive_or_rim[2],
                    style_f,
                ],
                cel_params: [mat.rim_strength, 0.20, 0.86, 0.0],
            };
            instance_indices.push(u32::try_from(i).unwrap_or(0));
        }
        gpu.write_buffer(self.object_table_buf, 0, bytemuck::bytes_of(&object_table))?;

        self.instance_ring.begin_frame();
        let instance_slice = if !instance_indices.is_empty() {
            Some(
                self.instance_ring
                    .write_bytes(gpu, bytemuck::cast_slice(&instance_indices))?,
            )
        } else {
            None
        };

        // 3. Upload FrameUniform3d, SkyUniform3d, TonemapUniform3d
        let shadows_enabled = self.config.enable_shadows
            && matches!(
                self.compiled_plan
                    .feature_statuses
                    .get("directional_shadow_3d"),
                Some(FeatureStatus::Active)
            );
        let sun_dir: Vec3 = scene.sun.normalized_direction();
        let shadow_texel =
            1.0 / f32::from(u16::try_from(self.config.shadow_map_size).unwrap_or(512));
        let frame_u = FrameUniform3d {
            view_proj: view_proj.to_cols_array_2d(),
            view: view.to_cols_array_2d(),
            light_view_proj: light_view_proj.to_cols_array_2d(),
            sun_dir_intensity: [
                sun_dir.x,
                sun_dir.y,
                sun_dir.z,
                scene.sun.intensity.max(0.0),
            ],
            sun_color_shadow: [
                scene.sun.color[0],
                scene.sun.color[1],
                scene.sun.color[2],
                if shadows_enabled { 1.0 } else { 0.0 },
            ],
            sky_horizon_near: [
                scene.sky_horizon[0],
                scene.sky_horizon[1],
                scene.sky_horizon[2],
                near,
            ],
            sky_zenith_far: [
                scene.sky_zenith[0],
                scene.sky_zenith[1],
                scene.sky_zenith[2],
                far,
            ],
            ground_ambient_hdr_scale: [
                scene.ground_ambient[0],
                scene.ground_ambient[1],
                scene.ground_ambient[2],
                self.hdr_encode_scale,
            ],
            viewport_cluster: [width_f, height_f, (far / near).ln(), shadow_texel],
            counts: [active_point_lights, CLUSTER_X, CLUSTER_Y, CLUSTER_Z],
        };
        gpu.write_buffer(self.frame_uniform_buf, 0, bytemuck::bytes_of(&frame_u))?;

        let (cam_right, cam_up, cam_fwd) = scene.camera.basis_vectors();
        let sky_u = SkyUniform3d {
            cam_right_tan_x: [cam_right.x, cam_right.y, cam_right.z, tan_x],
            cam_up_tan_y: [cam_up.x, cam_up.y, cam_up.z, tan_y],
            cam_forward_hdr_scale: [cam_fwd.x, cam_fwd.y, cam_fwd.z, self.hdr_encode_scale],
            sun_dir_intensity: [
                sun_dir.x,
                sun_dir.y,
                sun_dir.z,
                scene.sun.intensity.max(0.0),
            ],
            sky_horizon: [
                scene.sky_horizon[0],
                scene.sky_horizon[1],
                scene.sky_horizon[2],
                0.0,
            ],
            sky_zenith: [
                scene.sky_zenith[0],
                scene.sky_zenith[1],
                scene.sky_zenith[2],
                0.0,
            ],
            ground_color: [
                scene.ground_ambient[0],
                scene.ground_ambient[1],
                scene.ground_ambient[2],
                0.0,
            ],
        };
        gpu.write_buffer(self.sky_uniform_buf, 0, bytemuck::bytes_of(&sky_u))?;

        let tm_u = TonemapUniform3d {
            exposure: scene.exposure.max(0.01),
            hdr_decode_scale: self.hdr_decode_scale,
            mode: scene.tonemap_mode.as_f32(),
            _pad: 0.0,
        };
        gpu.write_buffer(self.tonemap_uniform_buf, 0, bytemuck::bytes_of(&tm_u))?;

        // 4. Cluster culling inputs (Tier1+ upload cull uniform; Tier0 run CPU assignment & upload).
        if let Some(compute) = &self.compute_clusters {
            let cull_u = ClusterCullUniform3d {
                view: view.to_cols_array_2d(),
                frustum: [near, far, tan_x, tan_y],
                counts: [active_point_lights, CLUSTER_X, CLUSTER_Y, CLUSTER_Z],
            };
            gpu.write_buffer(compute.cull_uniform_buf, 0, bytemuck::bytes_of(&cull_u))?;
        } else {
            let masks = assign_clusters_cpu(
                view,
                near,
                far,
                tan_x,
                tan_y,
                &light_table.items[..active_light_usize],
            );
            gpu.write_buffer(self.cluster_masks_buf, 0, bytemuck::bytes_of(&masks))?;
        }

        // 5. Record GPU passes
        let mut enc = gpu.create_encoder("renderer3d_frame");
        let mut shadow_draws = 0u32;
        let mut forward_draws = 0u32;

        // Pass A: Removable directional shadow-map pass
        if shadows_enabled {
            let shadow_desc = RenderPassDesc {
                label: "shadow_depth_3d".to_owned(),
                color_attachments: Vec::new(),
                depth_attachment: Some(DepthAttachment::clear(self.shadow_depth_tex, 1.0)),
            };
            enc.render_pass(gpu, None, &shadow_desc, |pass| {
                pass.set_pipeline(self.shadow_pipeline)?;
                pass.set_bind_group(0, self.shadow_bg_frame)?;
                pass.set_bind_group(1, self.object_bg)?;
                if let Some(ring_slice) = instance_slice {
                    for (i, item) in scene.items[..active_item_count].iter().enumerate() {
                        if !item.casts_shadow {
                            continue;
                        }
                        let mesh = self
                            .meshes
                            .get(usize::try_from(item.mesh.0).unwrap_or(usize::MAX))
                            .ok_or_else(|| GpuError::InvalidDescriptor {
                                field: "DrawItem3d.mesh",
                                detail: format!("unknown MeshHandle3d({})", item.mesh.0),
                            })?;
                        let inst_off = ring_slice
                            .offset
                            .checked_add(u64::try_from(i).unwrap_or(0).saturating_mul(4))
                            .ok_or(GpuError::ArithmeticOverflow {
                                context: "shadow_pass::instance_offset",
                            })?;
                        pass.set_vertex_buffer(0, mesh.vertex_buf)?;
                        pass.set_vertex_buffer_slice(1, ring_slice.buffer, inst_off, Some(4))?;
                        pass.set_index_buffer(mesh.index_buf, IndexFormat::Uint32)?;
                        pass.draw_indexed(0..mesh.index_count, 0, 0..1);
                        shadow_draws += 1;
                    }
                }
                Ok(())
            })?;
        }

        // Pass B: Tier1+ @compute froxel cluster culling
        if let Some(compute) = &self.compute_clusters {
            enc.compute_pass(gpu, "cluster_cull_3d", |cpass| {
                cpass.set_pipeline(compute.cull_pipeline)?;
                cpass.set_bind_group(0, compute.cull_bg)?;
                cpass.dispatch(1, 1, 1)?;
                Ok(())
            })?;
        }

        // Pass C: Forward+ HDR pass (procedural sky + PBR & Cel meshes sharing clusters + shadow map)
        let forward_desc = RenderPassDesc {
            label: "forward_plus_hdr_3d".to_owned(),
            color_attachments: vec![ColorAttachment::clear_texture(
                self.hdr_color_tex,
                ClearColor::BLACK,
            )],
            depth_attachment: Some(DepthAttachment::clear(self.scene_depth_tex, 1.0)),
        };
        enc.render_pass(gpu, None, &forward_desc, |pass| {
            // Sky background
            pass.set_pipeline(self.sky_pipeline)?;
            pass.set_bind_group(0, self.sky_bg)?;
            pass.draw(0..3, 0..1);

            // Opaque PBR + Cel meshes
            pass.set_pipeline(self.forward_pipeline)?;
            pass.set_bind_group(0, self.forward_bg_scene)?;
            pass.set_bind_group(1, self.object_bg)?;
            if let Some(ring_slice) = instance_slice {
                for (i, item) in scene.items[..active_item_count].iter().enumerate() {
                    let mesh = self
                        .meshes
                        .get(usize::try_from(item.mesh.0).unwrap_or(usize::MAX))
                        .ok_or_else(|| GpuError::InvalidDescriptor {
                            field: "DrawItem3d.mesh",
                            detail: format!("unknown MeshHandle3d({})", item.mesh.0),
                        })?;
                    let inst_off = ring_slice
                        .offset
                        .checked_add(u64::try_from(i).unwrap_or(0).saturating_mul(4))
                        .ok_or(GpuError::ArithmeticOverflow {
                            context: "forward_pass::instance_offset",
                        })?;
                    pass.set_vertex_buffer(0, mesh.vertex_buf)?;
                    pass.set_vertex_buffer_slice(1, ring_slice.buffer, inst_off, Some(4))?;
                    pass.set_index_buffer(mesh.index_buf, IndexFormat::Uint32)?;
                    pass.draw_indexed(0..mesh.index_count, 0, 0..1);
                    forward_draws += 1;
                }
            }
            Ok(())
        })?;

        // Pass D: Declared TonemapPass -> offscreen LDR
        let tonemap_desc = RenderPassDesc {
            label: "tonemap_ldr_3d".to_owned(),
            color_attachments: vec![ColorAttachment::clear_texture(
                self.ldr_color_tex,
                ClearColor::BLACK,
            )],
            depth_attachment: None,
        };
        enc.render_pass(gpu, None, &tonemap_desc, |pass| {
            pass.set_pipeline(self.tonemap_ldr_pipeline)?;
            pass.set_bind_group(0, self.tonemap_bg)?;
            pass.draw(0..3, 0..1);
            Ok(())
        })?;

        // Optional swapchain present pass (browser/window canvas)
        if let (Some(frame), Some(present_pipe)) = (surface, self.tonemap_present_pipeline) {
            let present_desc = RenderPassDesc {
                label: "tonemap_present_3d".to_owned(),
                color_attachments: vec![ColorAttachment::clear_surface(ClearColor::BLACK)],
                depth_attachment: None,
            };
            enc.render_pass(gpu, Some(frame), &present_desc, |pass| {
                pass.set_pipeline(present_pipe)?;
                pass.set_bind_group(0, self.tonemap_bg)?;
                pass.draw(0..3, 0..1);
                Ok(())
            })?;
        }

        let ts_sub = enc.resolve_timestamps(gpu);
        gpu.try_submit(enc)?;

        #[cfg(not(target_family = "wasm"))]
        let timings = Some(gpu.readback_timings(&ts_sub)?);
        #[cfg(target_family = "wasm")]
        let timings = {
            let _ = ts_sub;
            None
        };

        let active_features = self
            .compiled_plan
            .feature_statuses
            .iter()
            .filter_map(|(name, status)| {
                matches!(status, FeatureStatus::Active).then_some(name.clone())
            })
            .collect();

        Ok((
            Frame3dStats {
                tier: gpu.capabilities().tier,
                used_compute_clusters: self.use_compute_clusters,
                shadows_enabled,
                used_hdr_float: self.used_hdr_float,
                cluster_count: CLUSTER_COUNT,
                active_point_lights,
                shadow_draws,
                forward_draws,
                active_features,
            },
            timings,
        ))
    }

    /// Destroys all GPU handles owned by this renderer cleanly.
    pub fn destroy(mut self, gpu: &mut GpuDevice) -> Result<(), GpuError> {
        for m in self.meshes.drain(..) {
            gpu.destroy_buffer(m.vertex_buf)?;
            gpu.destroy_buffer(m.index_buf)?;
        }
        if let Some(c) = self.compute_clusters.take() {
            gpu.destroy_compute_pipeline(c.cull_pipeline)?;
            gpu.destroy_shader(c.cull_shader)?;
            gpu.destroy_bind_group(c.cull_bg)?;
            gpu.destroy_bind_group_layout(c.cull_bgl)?;
            gpu.destroy_buffer(c.cull_uniform_buf)?;
        }
        if let Some(p) = self.tonemap_present_pipeline.take() {
            gpu.destroy_render_pipeline(p)?;
        }
        gpu.destroy_render_pipeline(self.tonemap_ldr_pipeline)?;
        gpu.destroy_shader(self.tonemap_shader)?;
        gpu.destroy_bind_group(self.tonemap_bg)?;
        gpu.destroy_bind_group_layout(self.tonemap_bgl)?;

        gpu.destroy_render_pipeline(self.forward_pipeline)?;
        gpu.destroy_shader(self.forward_shader)?;
        gpu.destroy_bind_group(self.forward_bg_scene)?;
        gpu.destroy_bind_group_layout(self.forward_bgl_scene)?;

        gpu.destroy_render_pipeline(self.sky_pipeline)?;
        gpu.destroy_shader(self.sky_shader)?;
        gpu.destroy_bind_group(self.sky_bg)?;
        gpu.destroy_bind_group_layout(self.sky_bgl)?;

        gpu.destroy_render_pipeline(self.shadow_pipeline)?;
        gpu.destroy_shader(self.shadow_shader)?;
        gpu.destroy_bind_group(self.shadow_bg_frame)?;
        gpu.destroy_bind_group_layout(self.shadow_bgl_frame)?;

        gpu.destroy_bind_group(self.object_bg)?;
        gpu.destroy_bind_group_layout(self.object_bgl)?;

        self.instance_ring.destroy(gpu)?;
        gpu.destroy_buffer(self.tonemap_uniform_buf)?;
        gpu.destroy_buffer(self.sky_uniform_buf)?;
        gpu.destroy_buffer(self.object_table_buf)?;
        gpu.destroy_buffer(self.cluster_masks_buf)?;
        gpu.destroy_buffer(self.light_table_buf)?;
        gpu.destroy_buffer(self.frame_uniform_buf)?;

        gpu.destroy_sampler(self.linear_sampler)?;
        gpu.destroy_sampler(self.shadow_sampler)?;

        gpu.destroy_texture(self.ldr_color_tex)?;
        gpu.destroy_texture(self.scene_depth_tex)?;
        gpu.destroy_texture(self.hdr_color_tex)?;
        gpu.destroy_texture(self.shadow_depth_tex)?;
        Ok(())
    }
}

#[cfg(all(test, feature = "naga-validate"))]
mod shader_contract_tests {
    use std::mem::offset_of;

    use engine_gpu::{EntryPointSpec, ShaderContract, ShaderStage, ShaderTier, validate_contract};

    use super::*;

    #[test]
    fn all_3d_wgsl_shaders_and_uniform_layouts_validate_with_naga() {
        let frame_fields: &[(&str, usize)] = &[
            ("view_proj", offset_of!(FrameUniform3d, view_proj)),
            ("view", offset_of!(FrameUniform3d, view)),
            (
                "light_view_proj",
                offset_of!(FrameUniform3d, light_view_proj),
            ),
            (
                "sun_dir_intensity",
                offset_of!(FrameUniform3d, sun_dir_intensity),
            ),
            (
                "sun_color_shadow",
                offset_of!(FrameUniform3d, sun_color_shadow),
            ),
            (
                "sky_horizon_near",
                offset_of!(FrameUniform3d, sky_horizon_near),
            ),
            ("sky_zenith_far", offset_of!(FrameUniform3d, sky_zenith_far)),
            (
                "ground_ambient_hdr_scale",
                offset_of!(FrameUniform3d, ground_ambient_hdr_scale),
            ),
            (
                "viewport_cluster",
                offset_of!(FrameUniform3d, viewport_cluster),
            ),
            ("counts", offset_of!(FrameUniform3d, counts)),
        ];
        let obj_fields: &[(&str, usize)] = &[
            ("model", offset_of!(ObjectUniform3d, model)),
            (
                "normal_c0_metallic",
                offset_of!(ObjectUniform3d, normal_c0_metallic),
            ),
            (
                "normal_c1_roughness",
                offset_of!(ObjectUniform3d, normal_c1_roughness),
            ),
            (
                "normal_c2_checker",
                offset_of!(ObjectUniform3d, normal_c2_checker),
            ),
            (
                "base_color_tonemap",
                offset_of!(ObjectUniform3d, base_color_tonemap),
            ),
            (
                "emissive_style",
                offset_of!(ObjectUniform3d, emissive_style),
            ),
            ("cel_params", offset_of!(ObjectUniform3d, cel_params)),
        ];
        let obj_table_fields: &[(&str, usize)] = &[("items", offset_of!(ObjectTable3d, items))];
        let light_fields: &[(&str, usize)] = &[
            (
                "rel_pos_radius",
                offset_of!(PointLightGpu3d, rel_pos_radius),
            ),
            (
                "color_intensity",
                offset_of!(PointLightGpu3d, color_intensity),
            ),
        ];
        let light_table_fields: &[(&str, usize)] =
            &[("items", offset_of!(PointLightTable3d, items))];
        let cluster_fields: &[(&str, usize)] = &[("packed", offset_of!(ClusterMasks3d, packed))];

        // 1. Tier0 WebGL2-compatible shaders (must compile cleanly to GLSL ES 3.00!)
        let shadow_val = validate_contract(&ShaderContract {
            name: "shadow_depth_3d".to_owned(),
            tier: ShaderTier::WebGl2Compat,
            wgsl: SHADOW_DEPTH_WGSL.to_owned(),
            entry_points: vec![
                EntryPointSpec::new(ShaderStage::Vertex, "vs_shadow"),
                EntryPointSpec::new(ShaderStage::Fragment, "fs_shadow"),
            ],
            ..ShaderContract::default()
        })
        .expect("shadow_depth_3d must validate for GLSL ES 3.00");
        shadow_val
            .assert_struct_layout::<FrameUniform3d>("FrameUniform3d", frame_fields)
            .unwrap();
        shadow_val
            .assert_struct_layout::<ObjectUniform3d>("ObjectUniform3d", obj_fields)
            .unwrap();
        shadow_val
            .assert_struct_layout::<ObjectTable3d>("ObjectTable3d", obj_table_fields)
            .unwrap();

        let sky_val = validate_contract(&ShaderContract {
            name: "sky_3d".to_owned(),
            tier: ShaderTier::WebGl2Compat,
            wgsl: SKY_WGSL.to_owned(),
            entry_points: vec![
                EntryPointSpec::new(ShaderStage::Vertex, "vs_sky"),
                EntryPointSpec::new(ShaderStage::Fragment, "fs_sky"),
            ],
            ..ShaderContract::default()
        })
        .expect("sky_3d must validate for GLSL ES 3.00");
        sky_val
            .assert_struct_layout::<SkyUniform3d>(
                "SkyUniform3d",
                &[
                    ("cam_right_tan_x", offset_of!(SkyUniform3d, cam_right_tan_x)),
                    ("cam_up_tan_y", offset_of!(SkyUniform3d, cam_up_tan_y)),
                    (
                        "cam_forward_hdr_scale",
                        offset_of!(SkyUniform3d, cam_forward_hdr_scale),
                    ),
                    (
                        "sun_dir_intensity",
                        offset_of!(SkyUniform3d, sun_dir_intensity),
                    ),
                    ("sky_horizon", offset_of!(SkyUniform3d, sky_horizon)),
                    ("sky_zenith", offset_of!(SkyUniform3d, sky_zenith)),
                    ("ground_color", offset_of!(SkyUniform3d, ground_color)),
                ],
            )
            .unwrap();

        let fwd_uniform_val = validate_contract(&ShaderContract {
            name: "forward_plus_uniform_3d".to_owned(),
            tier: ShaderTier::WebGl2Compat,
            wgsl: FORWARD_PLUS_UNIFORM_WGSL.to_owned(),
            entry_points: vec![
                EntryPointSpec::new(ShaderStage::Vertex, "vs_forward"),
                EntryPointSpec::new(ShaderStage::Fragment, "fs_forward"),
            ],
            ..ShaderContract::default()
        })
        .expect("forward_plus_uniform_3d must validate for GLSL ES 3.00");
        fwd_uniform_val
            .assert_struct_layout::<FrameUniform3d>("FrameUniform3d", frame_fields)
            .unwrap();
        fwd_uniform_val
            .assert_struct_layout::<PointLightGpu3d>("PointLightGpu3d", light_fields)
            .unwrap();
        fwd_uniform_val
            .assert_struct_layout::<PointLightTable3d>("PointLightTable3d", light_table_fields)
            .unwrap();
        fwd_uniform_val
            .assert_struct_layout::<ClusterMasks3d>("ClusterMasks3d", cluster_fields)
            .unwrap();
        fwd_uniform_val
            .assert_struct_layout::<ObjectUniform3d>("ObjectUniform3d", obj_fields)
            .unwrap();
        fwd_uniform_val
            .assert_struct_layout::<ObjectTable3d>("ObjectTable3d", obj_table_fields)
            .unwrap();

        let tonemap_val = validate_contract(&ShaderContract {
            name: "tonemap_3d".to_owned(),
            tier: ShaderTier::WebGl2Compat,
            wgsl: TONEMAP_WGSL.to_owned(),
            entry_points: vec![
                EntryPointSpec::new(ShaderStage::Vertex, "vs_tonemap"),
                EntryPointSpec::new(ShaderStage::Fragment, "fs_tonemap"),
            ],
            ..ShaderContract::default()
        })
        .expect("tonemap_3d must validate for GLSL ES 3.00");
        tonemap_val
            .assert_struct_layout::<TonemapUniform3d>(
                "TonemapUniform3d",
                &[
                    ("exposure", offset_of!(TonemapUniform3d, exposure)),
                    (
                        "hdr_decode_scale",
                        offset_of!(TonemapUniform3d, hdr_decode_scale),
                    ),
                    ("mode", offset_of!(TonemapUniform3d, mode)),
                    ("_pad", offset_of!(TonemapUniform3d, _pad)),
                ],
            )
            .unwrap();

        // 2. Tier1+ modern compute & storage shaders (must declare fallback_shader!)
        let cull_val = validate_contract(&ShaderContract {
            name: "cluster_cull_compute_3d".to_owned(),
            tier: ShaderTier::WebGpuCore,
            wgsl: CLUSTER_CULL_COMPUTE_WGSL.to_owned(),
            entry_points: vec![EntryPointSpec::new(ShaderStage::Compute, "cs_cluster_cull")],
            fallback_shader: Some("assign_clusters_cpu".to_owned()),
            ..ShaderContract::default()
        })
        .expect("cluster_cull_compute_3d must validate for Tier1+");
        cull_val
            .assert_struct_layout::<ClusterCullUniform3d>(
                "ClusterCullUniform3d",
                &[
                    ("view", offset_of!(ClusterCullUniform3d, view)),
                    ("frustum", offset_of!(ClusterCullUniform3d, frustum)),
                    ("counts", offset_of!(ClusterCullUniform3d, counts)),
                ],
            )
            .unwrap();
        cull_val
            .assert_struct_layout::<PointLightTable3d>("PointLightTable3d", light_table_fields)
            .unwrap();
        cull_val
            .assert_struct_layout::<ClusterMasks3d>("ClusterMasks3d", cluster_fields)
            .unwrap();

        let fwd_storage_val = validate_contract(&ShaderContract {
            name: "forward_plus_storage_3d".to_owned(),
            tier: ShaderTier::WebGpuCore,
            wgsl: FORWARD_PLUS_STORAGE_WGSL.to_owned(),
            entry_points: vec![
                EntryPointSpec::new(ShaderStage::Vertex, "vs_forward"),
                EntryPointSpec::new(ShaderStage::Fragment, "fs_forward"),
            ],
            fallback_shader: Some("forward_plus_uniform_3d".to_owned()),
            ..ShaderContract::default()
        })
        .expect("forward_plus_storage_3d must validate for Tier1+");
        fwd_storage_val
            .assert_struct_layout::<ClusterMasks3d>("ClusterMasks3d", cluster_fields)
            .unwrap();
    }
}
