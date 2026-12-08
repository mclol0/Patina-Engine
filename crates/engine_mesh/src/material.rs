//! 3D surface materials ([`StandardMaterial3d`]) supporting both metallic-roughness PBR and
//! stylized cel-banded shading (`ADR-0010` / `ADR-0007` §2).

use bytemuck::{Pod, Zeroable};
use engine_assets::{Asset, Handle, ImageAsset};
use engine_core::Color;
use glam::Vec2;
use serde::{Deserialize, Serialize};

/// Texture presence bitflag in [`MaterialUniform3d::flags`]`[0]`: base-colour texture bound.
pub const MAT_TEX_BASE_COLOR: u32 = 1 << 0;
/// Metallic-roughness texture bound (glTF `G = roughness`, `B = metallic`).
pub const MAT_TEX_METALLIC_ROUGHNESS: u32 = 1 << 1;
/// Tangent-space normal map bound (`RGB` linear `[0, 1]` -> `[-1, 1]`, `+X` right, `+Y` up).
pub const MAT_TEX_NORMAL: u32 = 1 << 2;
/// Ambient occlusion map bound (`R = occlusion`).
pub const MAT_TEX_OCCLUSION: u32 = 1 << 3;
/// Emissive map bound (`RGBA8` sRGB).
pub const MAT_TEX_EMISSIVE: u32 = 1 << 4;

/// Alpha coverage mode for a [`StandardMaterial3d`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum AlphaMode3d {
    /// Fully opaque (`alpha = 1.0`, writes depth).
    #[default]
    Opaque,
    /// Binary alpha test (`discard` when `alpha < cutoff`, writes depth).
    Mask(f32),
    /// Back-to-front sorted alpha blend (tests depth, does not write depth).
    Blend,
}

/// Surface lighting evaluation model (`ADR-0010` dual PBR + Stylized Banded support).
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ShadingModel3d {
    /// Physically grounded metallic-roughness Cook-Torrance GGX + hemispherical `SkyLight`.
    #[default]
    Pbr,
    /// Stylized cel-banded shading defined by `ADR-0007` §2:
    /// `wrap(x) = clamp((x + w) / (1 + w), 0, 1)` and `Band_s(x) = ceil(x * s) / s` (`s = bands`),
    /// with optional view-grazing rim highlight.
    StylizedBanded {
        /// Number of discrete ceiling-quantised bands `s >= 1` (`Band_s(x) = ceil(x * s) / s`).
        bands: u8,
        /// Diffuse wrap factor `w` in `[0.0, 1.0]` (`wrap(x) = clamp((x + w)/(1 + w), 0, 1)`).
        wrap: f32,
        /// Rim-light highlight multiplier (`>= 0.0`).
        rim_strength: f32,
    },
}

/// Exact IEC 61966-2-1 sRGB channel `[0, 1]` to linear light `[0, 1]` (`NaN`/`-Inf` -> `0.0`, `+Inf` -> `1.0`).
#[inline]
pub fn srgb_channel_to_linear(c: f32) -> f32 {
    if !c.is_finite() {
        return if c > 0.0 { 1.0 } else { 0.0 };
    }
    let x = c.clamp(0.0, 1.0);
    if x <= 0.04045 {
        x / 12.92
    } else {
        libm::powf((x + 0.055) / 1.055, 2.4)
    }
}

/// Exact IEC 61966-2-1 linear light `[0, 1]` to sRGB channel `[0, 1]` (`NaN`/`-Inf` -> `0.0`, `+Inf` -> `1.0`).
#[inline]
pub fn linear_channel_to_srgb(c: f32) -> f32 {
    if !c.is_finite() {
        return if c > 0.0 { 1.0 } else { 0.0 };
    }
    let x = c.clamp(0.0, 1.0);
    if x <= 0.003_130_8 {
        x * 12.92
    } else {
        1.055 * libm::powf(x, 1.0 / 2.4) - 0.055
    }
}

/// Converts an sRGB [`Color`] into finite linear `[r, g, b, a]`.
#[inline]
pub fn srgb_color_to_linear_rgba(c: Color) -> [f32; 4] {
    let alpha = if c.a.is_finite() {
        c.a.clamp(0.0, 1.0)
    } else if c.a > 0.0 {
        1.0
    } else {
        0.0
    };
    [
        srgb_channel_to_linear(c.r),
        srgb_channel_to_linear(c.g),
        srgb_channel_to_linear(c.b),
        alpha,
    ]
}

#[inline]
fn sanitize_clamped(v: f32, lo: f32, hi: f32, default: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        default
    }
}

#[inline]
fn sanitize_nonneg(v: f32, default: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { default }
}

#[inline]
fn sanitize_finite(v: f32, default: f32) -> f32 {
    if v.is_finite() { v } else { default }
}

/// Unified 3D surface material asset managed by [`engine_assets::AssetServer`].
#[derive(Debug, Clone)]
pub struct StandardMaterial3d {
    /// Base albedo tint (authored in sRGB, converted to linear for shading).
    pub base_color: Color,
    /// Optional base-colour texture (`RGBA8` sRGB).
    pub base_color_texture: Option<Handle<ImageAsset>>,
    /// Metallic factor in `[0.0, 1.0]` (`0.0` dielectric, `1.0` metal).
    pub metallic: f32,
    /// Perceptual roughness factor in `[0.04, 1.0]`.
    pub roughness: f32,
    /// Optional glTF metallic-roughness map (`G = roughness`, `B = metallic`).
    pub metallic_roughness_texture: Option<Handle<ImageAsset>>,
    /// Optional tangent-space normal map (`RGB` linear `[0, 1]` -> `[-1, 1]`).
    pub normal_texture: Option<Handle<ImageAsset>>,
    /// Scale applied to XY components of the normal map (`1.0` default).
    pub normal_scale: f32,
    /// Optional ambient-occlusion texture (`R` channel).
    pub occlusion_texture: Option<Handle<ImageAsset>>,
    /// Strength of the occlusion texture in `[0.0, 1.0]`.
    pub occlusion_strength: f32,
    /// Emissive colour (sRGB) multiplied by [`Self::emissive_intensity`].
    pub emissive: Color,
    /// Linear HDR emissive intensity multiplier (`>= 0.0`).
    pub emissive_intensity: f32,
    /// Optional emissive texture (`RGB` sRGB).
    pub emissive_texture: Option<Handle<ImageAsset>>,
    /// UV tiling multiplier (`Vec2::ONE` default).
    pub uv_scale: Vec2,
    /// UV translation offset (`Vec2::ZERO` default).
    pub uv_offset: Vec2,
    /// Opaque, alpha-cutout, or alpha-blended mode.
    pub alpha_mode: AlphaMode3d,
    /// Disables backface culling when `true`.
    pub double_sided: bool,
    /// Bypasses lighting (`KHR_materials_unlit`) when `true`.
    pub unlit: bool,
    /// PBR vs Stylized Banded lighting model.
    pub shading_model: ShadingModel3d,
    /// Optional debug / glTF material name.
    pub label: Option<String>,
}

impl Asset for StandardMaterial3d {}

impl Default for StandardMaterial3d {
    fn default() -> Self {
        Self {
            base_color: Color::WHITE,
            base_color_texture: None,
            metallic: 0.0,
            roughness: 0.65,
            metallic_roughness_texture: None,
            normal_texture: None,
            normal_scale: 1.0,
            occlusion_texture: None,
            occlusion_strength: 1.0,
            emissive: Color::BLACK,
            emissive_intensity: 1.0,
            emissive_texture: None,
            uv_scale: Vec2::ONE,
            uv_offset: Vec2::ZERO,
            alpha_mode: AlphaMode3d::Opaque,
            double_sided: false,
            unlit: false,
            shading_model: ShadingModel3d::Pbr,
            label: None,
        }
    }
}

impl StandardMaterial3d {
    /// Creates an opaque dielectric PBR material with the given sRGB base colour and roughness.
    pub fn pbr(base_color: Color, roughness: f32) -> Self {
        Self {
            base_color,
            roughness: roughness.clamp(0.04, 1.0),
            ..Self::default()
        }
    }

    /// Creates a metallic PBR material.
    pub fn metal(base_color: Color, metallic: f32, roughness: f32) -> Self {
        Self {
            base_color,
            metallic: metallic.clamp(0.0, 1.0),
            roughness: roughness.clamp(0.04, 1.0),
            ..Self::default()
        }
    }

    /// Creates a stylized cel-banded material matching `ADR-0007`'s `wrap` + discrete band look.
    pub fn stylized_banded(base_color: Color, bands: u8, wrap: f32, rim_strength: f32) -> Self {
        Self {
            base_color,
            roughness: 0.55,
            shading_model: ShadingModel3d::StylizedBanded {
                bands: bands.max(1),
                wrap: wrap.clamp(0.0, 1.0),
                rim_strength: rim_strength.max(0.0),
            },
            ..Self::default()
        }
    }

    /// Builder: attaches a tangent-space normal map (`RGB` linear `[0, 1]` -> `[-1, 1]`) and XY scale (`>= 0.0`).
    #[must_use]
    pub fn with_normal_map(mut self, texture: Handle<ImageAsset>, scale: f32) -> Self {
        self.normal_texture = Some(texture);
        self.normal_scale = if scale.is_finite() {
            scale.max(0.0)
        } else {
            0.0
        };
        self
    }

    /// Builder: sets linear HDR emissive output (`sRGB emissive * intensity`, driving `PostBloom`).
    #[must_use]
    pub fn with_emissive(mut self, emissive: Color, intensity: f32) -> Self {
        self.emissive = emissive;
        self.emissive_intensity = if intensity.is_finite() {
            intensity.max(0.0)
        } else {
            0.0
        };
        self
    }

    /// Builder: attaches an sRGB emissive texture modulated by `emissive * intensity`.
    #[must_use]
    pub fn with_emissive_texture(
        mut self,
        texture: Handle<ImageAsset>,
        emissive: Color,
        intensity: f32,
    ) -> Self {
        self.emissive_texture = Some(texture);
        self.with_emissive(emissive, intensity)
    }

    /// Packs this material's scalar parameters into a 96-byte 16-byte-aligned [`MaterialUniform3d`].
    pub fn to_uniform(&self) -> MaterialUniform3d {
        let mut tex_mask = 0u32;
        if self.base_color_texture.is_some() {
            tex_mask |= MAT_TEX_BASE_COLOR;
        }
        if self.metallic_roughness_texture.is_some() {
            tex_mask |= MAT_TEX_METALLIC_ROUGHNESS;
        }
        if self.normal_texture.is_some() {
            tex_mask |= MAT_TEX_NORMAL;
        }
        if self.occlusion_texture.is_some() {
            tex_mask |= MAT_TEX_OCCLUSION;
        }
        if self.emissive_texture.is_some() {
            tex_mask |= MAT_TEX_EMISSIVE;
        }

        let (alpha_mode_id, alpha_cutoff) = match self.alpha_mode {
            AlphaMode3d::Opaque => (0u32, 0.0f32),
            AlphaMode3d::Mask(c) => (1u32, sanitize_clamped(c, 0.0, 1.0, 0.5)),
            AlphaMode3d::Blend => (2u32, 0.0f32),
        };

        let (shading_model_id, bands_f, wrap, rim_strength) = match self.shading_model {
            ShadingModel3d::Pbr => (0u32, 0.0f32, 0.0f32, 0.0f32),
            ShadingModel3d::StylizedBanded {
                bands,
                wrap,
                rim_strength,
            } => (
                1u32,
                f32::from(bands.max(1)),
                sanitize_clamped(wrap, 0.0, 1.0, 0.0),
                sanitize_nonneg(rim_strength, 0.0),
            ),
        };

        let emissive_lin = srgb_color_to_linear_rgba(self.emissive);
        let ei = sanitize_nonneg(self.emissive_intensity, 0.0);
        let em_r = sanitize_nonneg(emissive_lin[0] * ei, 0.0);
        let em_g = sanitize_nonneg(emissive_lin[1] * ei, 0.0);
        let em_b = sanitize_nonneg(emissive_lin[2] * ei, 0.0);

        MaterialUniform3d {
            base_color_linear: srgb_color_to_linear_rgba(self.base_color),
            emissive_and_cutoff: [em_r, em_g, em_b, alpha_cutoff],
            pbr_params: [
                sanitize_clamped(self.metallic, 0.0, 1.0, 0.0),
                sanitize_clamped(self.roughness, 0.04, 1.0, 0.65),
                sanitize_nonneg(self.normal_scale, 0.0),
                sanitize_clamped(self.occlusion_strength, 0.0, 1.0, 1.0),
            ],
            uv_scale_offset: [
                sanitize_finite(self.uv_scale.x, 1.0),
                sanitize_finite(self.uv_scale.y, 1.0),
                sanitize_finite(self.uv_offset.x, 0.0),
                sanitize_finite(self.uv_offset.y, 0.0),
            ],
            stylized_params: [wrap, rim_strength, 0.0, 0.0],
            flags: [
                tex_mask,
                alpha_mode_id,
                shading_model_id | (u32::from(self.unlit) << 8),
                bands_f.to_bits(),
            ],
        }
    }
}

/// 96-byte, 16-byte-aligned WebGL2-safe UBO representation of [`StandardMaterial3d`].
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct MaterialUniform3d {
    /// Linear RGBA base colour factor.
    pub base_color_linear: [f32; 4],
    /// `.xyz` = linear HDR emissive RGB (`emissive * intensity`), `.w` = `alpha_cutoff`.
    pub emissive_and_cutoff: [f32; 4],
    /// `[metallic, roughness, normal_scale, occlusion_strength]`.
    pub pbr_params: [f32; 4],
    /// `[uv_scale.x, uv_scale.y, uv_offset.x, uv_offset.y]`.
    pub uv_scale_offset: [f32; 4],
    /// `[stylized_wrap, rim_strength, reserved_0, reserved_1]` (weather deferred to `M8` / `P5`).
    pub stylized_params: [f32; 4],
    /// `[tex_presence_mask, alpha_mode_id, shading_model_id | (unlit << 8), f32::to_bits(bands)]`.
    pub flags: [u32; 4],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn material_uniform_layout_is_96_bytes_and_webgl2_aligned() {
        assert_eq!(std::mem::size_of::<MaterialUniform3d>(), 96);
        assert_eq!(std::mem::size_of::<MaterialUniform3d>() % 16, 0);
    }

    #[test]
    fn srgb_to_linear_and_back_round_trips_accurately() {
        assert_eq!(srgb_channel_to_linear(0.0), 0.0);
        assert_eq!(linear_channel_to_srgb(0.0), 0.0);
        assert!((srgb_channel_to_linear(1.0) - 1.0).abs() < 1e-6);
        assert!((linear_channel_to_srgb(1.0) - 1.0).abs() < 1e-6);
        // Mid-grey 0.5 sRGB ~= 0.21404114 linear.
        assert!((srgb_channel_to_linear(0.5) - 0.214_041_14).abs() < 1e-5);
        for step in 0..=255 {
            let s = step as f32 / 255.0;
            let lin = srgb_channel_to_linear(s);
            let back = linear_channel_to_srgb(lin);
            assert!(
                (back - s).abs() < 1e-5,
                "step {step}: {s} -> {lin} -> {back}"
            );
        }
    }

    #[test]
    fn stylized_banded_and_alpha_mask_pack_into_uniform() {
        let mut mat =
            StandardMaterial3d::stylized_banded(Color::rgba(0.8, 0.4, 0.2, 1.0), 4, 0.35, 0.6);
        mat.alpha_mode = AlphaMode3d::Mask(0.42);
        mat.roughness = 0.0; // must clamp to 0.04
        let u = mat.to_uniform();
        assert_eq!(u.flags[1], 1); // AlphaMode3d::Mask
        assert!((u.emissive_and_cutoff[3] - 0.42).abs() < 1e-6);
        assert_eq!(u.flags[2] & 0xFF, 1); // StylizedBanded
        assert_eq!(f32::from_bits(u.flags[3]), 4.0);
        assert!((u.stylized_params[0] - 0.35).abs() < 1e-6);
        assert!((u.stylized_params[1] - 0.6).abs() < 1e-6);
        assert_eq!(u.stylized_params[2], 0.0);
        assert_eq!(u.stylized_params[3], 0.0);
        assert!((u.pbr_params[1] - 0.04).abs() < 1e-6);
    }

    #[test]
    fn to_uniform_sanitizes_all_nan_and_infinite_public_fields_to_finite_values() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX] {
            let mat = StandardMaterial3d {
                base_color: Color::rgba(bad, -bad, f32::NAN, bad),
                base_color_texture: None,
                metallic: bad,
                roughness: bad,
                metallic_roughness_texture: None,
                normal_texture: None,
                normal_scale: bad,
                occlusion_texture: None,
                occlusion_strength: bad,
                emissive: Color::rgba(bad, 1.0, 0.0, bad),
                emissive_intensity: bad,
                emissive_texture: None,
                uv_scale: Vec2::new(bad, -bad),
                uv_offset: Vec2::new(bad, -bad),
                alpha_mode: AlphaMode3d::Mask(bad),
                double_sided: true,
                unlit: false,
                shading_model: ShadingModel3d::StylizedBanded {
                    bands: 0,
                    wrap: bad,
                    rim_strength: bad,
                },
                label: None,
            };
            let u = mat.to_uniform();
            for &v in u
                .base_color_linear
                .iter()
                .chain(u.emissive_and_cutoff.iter())
                .chain(u.pbr_params.iter())
                .chain(u.uv_scale_offset.iter())
                .chain(u.stylized_params.iter())
            {
                assert!(
                    v.is_finite(),
                    "MaterialUniform3d produced non-finite float {v} for bad={bad}"
                );
            }
            let bands_unpacked = f32::from_bits(u.flags[3]);
            assert!(bands_unpacked.is_finite() && bands_unpacked >= 1.0);
        }
    }
}
