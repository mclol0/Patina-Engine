// Phase 2 3D Milestone M4 Directional Shadow Depth-Prepass Shader (ADR-0010 §4.3):
// - Renders into a single-sampled (`sample_count: 1`) `Depth24Plus` 1-cascade (`S × S`) or
//   2-cascade (`2*S × S`, clamped to `<= max_texture_dimension_2d`, e.g. `2048 × 1024` on
//   spec-minimum WebGL2 `MAX_TEXTURE_SIZE = 2048`) 2D shadow atlas.
// - Supports both `FrontFace::Ccw` and mirrored `FrontFace::Cw` (`det(M_3x3) < 0`) caster pipelines,
//   zero non-zero `base_instance` / `base_vertex` draws, upstream vertex pancaking
//   `clip.z = max(clip.z, 0.0)` (clamping occluders completely upstream of `z_max_light` onto
//   `z_ndc = 0.0`; `depth_padding` keeps local geometry un-clamped so single large triangles do not
//   straddle `z_ndc = 0.0`), and `AlphaMode3d::Mask` alpha-cutout fragment discard.
// - 100% WebGL2 / GLSL ES 3.00 (`#version 300 es`) compatible.

struct ShadowCascadeUniform {
    view_proj: mat4x4<f32>,
};

struct MaterialUniform3d {
    base_color_linear: vec4<f32>,
    emissive_and_cutoff: vec4<f32>,
    pbr_params: vec4<f32>,
    uv_scale_offset: vec4<f32>,
    stylized_params: vec4<f32>,
    flags: vec4<u32>,
};

@group(0) @binding(0) var<uniform> shadow_cascade: ShadowCascadeUniform;

@group(1) @binding(0) var<uniform> material: MaterialUniform3d;
@group(1) @binding(1) var base_color_tex: texture_2d<f32>;
@group(1) @binding(2) var metallic_roughness_tex: texture_2d<f32>;
@group(1) @binding(3) var normal_tex: texture_2d<f32>;
@group(1) @binding(4) var occlusion_tex: texture_2d<f32>;
@group(1) @binding(5) var emissive_tex: texture_2d<f32>;
@group(1) @binding(6) var material_sampler: sampler;

struct ShadowVertexInput {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv0: vec2<f32>,
    @location(3) tangent: vec4<f32>,
    @location(4) color0: vec4<f32>,
    @location(5) model_col0: vec4<f32>,
    @location(6) model_col1: vec4<f32>,
    @location(7) model_col2: vec4<f32>,
    @location(8) model_col3: vec4<f32>,
    @location(9) normal_col0: vec4<f32>,
    @location(10) normal_col1: vec4<f32>,
    @location(11) normal_col2: vec4<f32>,
    @location(12) tint_rgba: vec4<f32>,
};

struct ShadowOpaqueOut {
    @builtin(position) clip_position: vec4<f32>,
};

struct ShadowMaskVaryings {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) alpha_mul: f32,
};

@vertex
fn vs_shadow_opaque(in: ShadowVertexInput) -> ShadowOpaqueOut {
    let model = mat4x4<f32>(in.model_col0, in.model_col1, in.model_col2, in.model_col3);
    let world_pos = (model * vec4<f32>(in.pos, 1.0)).xyz;
    var clip = shadow_cascade.view_proj * vec4<f32>(world_pos, 1.0);
    // Pancake upstream shadow casters (`clip.z < 0.0`) onto the near depth plane (`0.0` in WebGPU,
    // mapped by naga to `-w` in WebGL2) so tall out-of-frustum casters never near-clip.
    clip.z = max(clip.z, 0.0);
    var out: ShadowOpaqueOut;
    out.clip_position = clip;
    return out;
}

@fragment
fn fs_shadow_opaque(_in: ShadowOpaqueOut) {
}

@vertex
fn vs_shadow_mask(in: ShadowVertexInput) -> ShadowMaskVaryings {
    let model = mat4x4<f32>(in.model_col0, in.model_col1, in.model_col2, in.model_col3);
    let world_pos = (model * vec4<f32>(in.pos, 1.0)).xyz;
    var clip = shadow_cascade.view_proj * vec4<f32>(world_pos, 1.0);
    clip.z = max(clip.z, 0.0);
    var out: ShadowMaskVaryings;
    out.clip_position = clip;
    out.uv = in.uv0 * material.uv_scale_offset.xy + material.uv_scale_offset.zw;
    out.alpha_mul = in.color0.a * in.tint_rgba.a;
    return out;
}

@fragment
fn fs_shadow_mask(in: ShadowMaskVaryings) {
    let base_sample = textureSample(base_color_tex, material_sampler, in.uv);
    let raw_alpha = clamp(base_sample.a * material.base_color_linear.a * in.alpha_mul, 0.0, 1.0);
    if (raw_alpha < material.emissive_and_cutoff.w) {
        discard;
    }
}
