//! 2D Post-FX bloom glow, color grading, radial vignette, and screen flash/fade passes
//! (`ShaderTier::WebGl2Compat` — identical across Vulkan, GL, WebGPU, and WebGL2).

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

/// 2D post-processing controls for [`crate::Renderer2d::render_full`].
///
/// [`PostFx2dSettings::default`] is an exact identity (`is_identity() == true`) and skips every
/// post-FX render pass with zero runtime cost.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PostFx2dSettings {
    /// Bright-pass luminance threshold in `[0.0, 1.0]` for 2D bloom extraction (default `0.78`).
    pub bloom_threshold: f32,
    /// Additive 2D bloom glow intensity (`0.0` = off).
    pub bloom_intensity: f32,
    /// Rec.709 color saturation multiplier (`1.0` = neutral, `0.0` = grayscale).
    pub saturation: f32,
    /// Contrast multiplier pivoted around mid-gray `0.5` (`1.0` = neutral).
    pub contrast: f32,
    /// White-balance warmth/coolness shift in `[-1.0, 1.0]` (`0.0` = neutral).
    pub temperature: f32,
    /// White-balance green/magenta tint shift in `[-1.0, 1.0]` (`0.0` = neutral).
    pub tint: f32,
    /// Smooth radial corner vignette darkening strength in `[0.0, 1.0]` (`0.0` = off).
    pub vignette_intensity: f32,
    /// Radial vignette falloff smoothness in `[0.05, 1.0]` (default `0.45`).
    pub vignette_smoothness: f32,
    /// Full-screen color flash / cinematic fade overlay `[r, g, b, alpha]` (`alpha == 0.0` = off).
    pub screen_flash_rgba: [f32; 4],
    /// When `false` (default), `Layer2d::UI` sprites and SDF vector UI composite crisp & un-bloomed
    /// AFTER post-FX; when `true`, post-FX/fade applies over UI as well.
    pub affect_ui: bool,
}

impl Default for PostFx2dSettings {
    fn default() -> Self {
        Self {
            bloom_threshold: 0.78,
            bloom_intensity: 0.0,
            saturation: 1.0,
            contrast: 1.0,
            temperature: 0.0,
            tint: 0.0,
            vignette_intensity: 0.0,
            vignette_smoothness: 0.45,
            screen_flash_rgba: [0.0, 0.0, 0.0, 0.0],
            affect_ui: false,
        }
    }
}

impl PostFx2dSettings {
    /// Returns `true` when all post-FX parameters are neutral and every pass can be skipped.
    #[must_use]
    pub fn is_identity(&self) -> bool {
        self.bloom_intensity <= 0.0001
            && (self.saturation - 1.0).abs() <= 0.0001
            && (self.contrast - 1.0).abs() <= 0.0001
            && self.temperature.abs() <= 0.0001
            && self.tint.abs() <= 0.0001
            && self.vignette_intensity <= 0.0001
            && self.screen_flash_rgba[3] <= 0.0001
    }

    /// Returns `true` when half-res bloom extraction & separable Gaussian blur should execute.
    #[must_use]
    pub fn uses_bloom(&self) -> bool {
        self.bloom_intensity > 0.0001
    }

    /// Packs post-FX grading parameters into its 64-byte GPU uniform.
    #[must_use]
    pub fn to_uniform(&self) -> GpuPostFx2dUniform {
        GpuPostFx2dUniform {
            bloom_sat_contrast_temp: [
                self.bloom_intensity.max(0.0),
                self.saturation.max(0.0),
                self.contrast.max(0.0),
                self.temperature.clamp(-1.0, 1.0),
            ],
            tint_vig_smooth_pad: [
                self.tint.clamp(-1.0, 1.0),
                self.vignette_intensity.clamp(0.0, 1.0),
                self.vignette_smoothness.clamp(0.05, 1.0),
                0.0,
            ],
            flash_rgba: [
                self.screen_flash_rgba[0].clamp(0.0, 1.0),
                self.screen_flash_rgba[1].clamp(0.0, 1.0),
                self.screen_flash_rgba[2].clamp(0.0, 1.0),
                self.screen_flash_rgba[3].clamp(0.0, 1.0),
            ],
            _pad: [0.0; 4],
        }
    }
}

/// Uniform for 2D bloom extract & separable Gaussian blur (`16` bytes).
#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct GpuBloom2dUniform {
    /// Extract: `[threshold, knee, 0, 0]`; Blur: `[dir_x, dir_y, texel_x, texel_y]`.
    pub params: [f32; 4],
}

/// Uniform for 2D post-FX composite pass (`64` bytes).
#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct GpuPostFx2dUniform {
    /// `[bloom_intensity, saturation, contrast, temperature]`.
    pub bloom_sat_contrast_temp: [f32; 4],
    /// `[tint, vignette_intensity, vignette_smoothness, 0.0]`.
    pub tint_vig_smooth_pad: [f32; 4],
    /// `[flash_r, flash_g, flash_b, flash_a]`.
    pub flash_rgba: [f32; 4],
    /// Explicit alignment padding.
    pub _pad: [f32; 4],
}

const _: () = {
    assert!(std::mem::size_of::<GpuBloom2dUniform>() == 16);
    assert!(std::mem::size_of::<GpuPostFx2dUniform>() == 64);
};

/// Half-res bright-pass extraction shader (`ShaderTier::WebGl2Compat`).
pub const POSTFX_2D_EXTRACT_WGSL: &str = r#"
struct GpuBloom2dUniform {
    params: vec4<f32>,
};

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_samp: sampler;
@group(0) @binding(2) var<uniform> u: GpuBloom2dUniform;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_fullscreen(@builtin(vertex_index) vid: u32) -> VsOut {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0)
    );
    let p = pos[vid];
    var out: VsOut;
    out.clip_pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

@fragment
fn fs_extract(in: VsOut) -> @location(0) vec4<f32> {
    let c = textureSample(src_tex, src_samp, in.uv).rgb;
    let peak = max(c.r, max(c.g, c.b));
    let thresh = clamp(u.params.x, 0.0, 0.99);
    let knee = max(u.params.y, 0.05);
    let soft = clamp((peak - thresh + knee) / (2.0 * knee), 0.0, 1.0);
    let contrib = max(peak - thresh, 0.0) + soft * soft * knee * 0.5;
    let scale = contrib / max(peak, 1e-4);
    return vec4<f32>(clamp(c * scale, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
"#;

/// 5-tap separable Gaussian blur shader for 2D bloom glow (`ShaderTier::WebGl2Compat`).
pub const POSTFX_2D_BLUR_WGSL: &str = r#"
struct GpuBloom2dUniform {
    params: vec4<f32>,
};

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_samp: sampler;
@group(0) @binding(2) var<uniform> u: GpuBloom2dUniform;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_fullscreen(@builtin(vertex_index) vid: u32) -> VsOut {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0)
    );
    let p = pos[vid];
    var out: VsOut;
    out.clip_pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

@fragment
fn fs_blur(in: VsOut) -> @location(0) vec4<f32> {
    let step = u.params.xy * u.params.zw;
    let w0 = 0.227027;
    let w1 = 0.1945946;
    let w2 = 0.1216216;
    let w3 = 0.054054;
    let w4 = 0.016216;
    var acc = textureSample(src_tex, src_samp, in.uv).rgb * w0;
    acc = acc + textureSample(src_tex, src_samp, clamp(in.uv + step * 1.0, vec2<f32>(0.0), vec2<f32>(1.0))).rgb * w1;
    acc = acc + textureSample(src_tex, src_samp, clamp(in.uv - step * 1.0, vec2<f32>(0.0), vec2<f32>(1.0))).rgb * w1;
    acc = acc + textureSample(src_tex, src_samp, clamp(in.uv + step * 2.0, vec2<f32>(0.0), vec2<f32>(1.0))).rgb * w2;
    acc = acc + textureSample(src_tex, src_samp, clamp(in.uv - step * 2.0, vec2<f32>(0.0), vec2<f32>(1.0))).rgb * w2;
    acc = acc + textureSample(src_tex, src_samp, clamp(in.uv + step * 3.0, vec2<f32>(0.0), vec2<f32>(1.0))).rgb * w3;
    acc = acc + textureSample(src_tex, src_samp, clamp(in.uv - step * 3.0, vec2<f32>(0.0), vec2<f32>(1.0))).rgb * w3;
    acc = acc + textureSample(src_tex, src_samp, clamp(in.uv + step * 4.0, vec2<f32>(0.0), vec2<f32>(1.0))).rgb * w4;
    acc = acc + textureSample(src_tex, src_samp, clamp(in.uv - step * 4.0, vec2<f32>(0.0), vec2<f32>(1.0))).rgb * w4;
    return vec4<f32>(clamp(acc, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
"#;

/// 2D post-FX composite shader: additive bloom + white balance + contrast + saturation + vignette + flash (`ShaderTier::WebGl2Compat`).
pub const POSTFX_2D_COMPOSITE_WGSL: &str = r#"
struct GpuPostFx2dUniform {
    bloom_sat_contrast_temp: vec4<f32>,
    tint_vig_smooth_pad: vec4<f32>,
    flash_rgba: vec4<f32>,
    _pad: vec4<f32>,
};

@group(0) @binding(0) var scene_tex: texture_2d<f32>;
@group(0) @binding(1) var bloom_tex: texture_2d<f32>;
@group(0) @binding(2) var linear_samp: sampler;
@group(0) @binding(3) var<uniform> pfx: GpuPostFx2dUniform;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_fullscreen(@builtin(vertex_index) vid: u32) -> VsOut {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0)
    );
    let p = pos[vid];
    var out: VsOut;
    out.clip_pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

@fragment
fn fs_composite(in: VsOut) -> @location(0) vec4<f32> {
    let base = textureSample(scene_tex, linear_samp, in.uv);
    let bloom = textureSample(bloom_tex, linear_samp, in.uv).rgb;
    var color = clamp(base.rgb + bloom * pfx.bloom_sat_contrast_temp.x, vec3<f32>(0.0), vec3<f32>(1.0));

    let temp = pfx.bloom_sat_contrast_temp.w;
    let tint = pfx.tint_vig_smooth_pad.x;
    if (abs(temp) > 0.0001 || abs(tint) > 0.0001) {
        let wb = vec3<f32>(
            max(1.0 + temp * 0.22 + tint * 0.08, 0.2),
            max(1.0 - tint * 0.14, 0.2),
            max(1.0 - temp * 0.22 + tint * 0.08, 0.2),
        );
        color = clamp(color * wb, vec3<f32>(0.0), vec3<f32>(1.0));
    }

    let contrast = pfx.bloom_sat_contrast_temp.z;
    if (abs(contrast - 1.0) > 0.0001) {
        color = clamp((color - vec3<f32>(0.5)) * contrast + vec3<f32>(0.5), vec3<f32>(0.0), vec3<f32>(1.0));
    }

    let sat = pfx.bloom_sat_contrast_temp.y;
    if (abs(sat - 1.0) > 0.0001) {
        let luma = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
        color = clamp(mix(vec3<f32>(luma), color, sat), vec3<f32>(0.0), vec3<f32>(1.0));
    }

    let vig_i = pfx.tint_vig_smooth_pad.y;
    if (vig_i > 0.0001) {
        let v_uv = (in.uv - vec2<f32>(0.5, 0.5)) * 2.0;
        let r = length(v_uv);
        let smooth_w = max(pfx.tint_vig_smooth_pad.z, 0.05);
        let vig = 1.0 - vig_i * smoothstep(1.0 - smooth_w, 1.0 + smooth_w * 0.45, r);
        color = color * clamp(vig, 0.0, 1.0);
    }

    let flash_a = clamp(pfx.flash_rgba.a, 0.0, 1.0);
    if (flash_a > 0.0001) {
        color = mix(color, pfx.flash_rgba.rgb, flash_a);
    }
    return vec4<f32>(clamp(color, vec3<f32>(0.0), vec3<f32>(1.0)), base.a);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_postfx_2d_is_exact_identity_and_packs_clamped_uniforms() {
        let def = PostFx2dSettings::default();
        assert!(def.is_identity());
        assert!(!def.uses_bloom());

        let fx = PostFx2dSettings {
            bloom_intensity: 0.75,
            saturation: 0.0,
            vignette_intensity: 0.6,
            screen_flash_rgba: [1.0, 0.2, 0.2, 0.5],
            ..PostFx2dSettings::default()
        };
        assert!(!fx.is_identity());
        assert!(fx.uses_bloom());
        let u = fx.to_uniform();
        assert_eq!(u.bloom_sat_contrast_temp[0], 0.75);
        assert_eq!(u.bloom_sat_contrast_temp[1], 0.0);
        assert_eq!(u.tint_vig_smooth_pad[1], 0.6);
        assert_eq!(u.flash_rgba[3], 0.5);
    }
}
