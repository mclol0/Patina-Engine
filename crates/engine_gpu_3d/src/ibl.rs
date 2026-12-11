//! Physically-based Image-Based Lighting (IBL) for `engine_gpu_3d`:
//! - **Diffuse IBL (`ShIrradianceL2`):** Order-2 Spherical Harmonics pre-convolved irradiance
//!   (Ramamoorthi & Hanrahan 2001) stored in 9 `vec4<f32>` (`144` bytes `Pod + Zeroable`).
//! - **Specular IBL (`PrefilteredEnvMap3d` + `BrdfLut3d`):** Epic/Karis Split-Sum GGX IBL using a
//!   5-mip `64×64` octahedral prefiltered environment texture (`write_texture_2d_mip`, mips `0..=4`
//!   spanning `roughness = 0.0..=1.0`) with smooth Reinhard HDR-in-RGBA8 encoding plus a `64×64`
//!   split-sum GGX BRDF integration LUT (`Rgba8Unorm`). Both are standard 2D textures that work
//!   identically across Vulkan, Metal, DX12, WebGPU, and WebGL2 (`Tier0`) without requiring
//!   float-filterable cubemaps.

use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3};

/// Base width & height of the octahedral prefiltered specular environment map (`64×64`).
pub const PREFILTER_ENV_BASE_DIM: u32 = 64;
/// Number of roughness mip levels in [`PrefilteredEnvMap3d`] (`64, 32, 16, 8, 4`).
pub const PREFILTER_ENV_MIP_LEVELS: u32 = 5;
/// Width & height of the GGX split-sum BRDF integration LUT (`64×64`).
pub const BRDF_LUT_DIM: u32 = 64;

/// 9 pre-convolved Order-2 Spherical Harmonics RGB irradiance coefficients (`144` bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct ShIrradianceL2 {
    /// `coeffs[i].xyz` = pre-scaled linear RGB irradiance term for SH basis `i` (`0..9`), `w = 0`.
    pub coeffs: [[f32; 4]; 9],
}

impl Default for ShIrradianceL2 {
    fn default() -> Self {
        Self::from_sky(
            [0.08, 0.22, 0.60],
            [0.46, 0.68, 0.95],
            [0.12, 0.13, 0.17],
            [0.55, 0.92, 0.36],
            [1.0, 0.96, 0.88],
            0.35,
        )
    }
}

const _: () = {
    assert!(std::mem::size_of::<ShIrradianceL2>() == 144);
};

// Real orthonormal L0..L2 SH basis constants:
const Y0: f32 = 0.282_094_8;
const Y1: f32 = 0.488_602_52;
const Y2_XY: f32 = 1.092_548_5;
const Y2_Z2: f32 = 0.315_391_57;
const Y2_X2Y2: f32 = 0.546_274_24;

// Cosine irradiance lobe convolution weights divided by PI (for Lambertian diffuse `E(n)/pi`):
// A0/pi = 1.0, A1/pi = 2/3, A2/pi = 1/4.
const A0_OVER_PI: f32 = 1.0;
const A1_OVER_PI: f32 = 2.0 / 3.0;
const A2_OVER_PI: f32 = 0.25;

#[inline]
fn sh_basis_unscaled(n: Vec3) -> [f32; 9] {
    [
        Y0,
        Y1 * n.y,
        Y1 * n.z,
        Y1 * n.x,
        Y2_XY * n.x * n.y,
        Y2_XY * n.y * n.z,
        Y2_Z2 * (3.0 * n.z * n.z - 1.0),
        Y2_XY * n.x * n.z,
        Y2_X2Y2 * (n.x * n.x - n.y * n.y),
    ]
}

impl ShIrradianceL2 {
    /// Projects an arbitrary directional radiance function `radiance(dir)` over the unit sphere
    /// using deterministic 256-point Fibonacci-sphere quadrature into pre-convolved L2 SH.
    #[must_use]
    pub fn project<F>(radiance: F) -> Self
    where
        F: Fn(Vec3) -> Vec3,
    {
        const SAMPLES: u32 = 256;
        let golden_angle = std::f64::consts::PI * (3.0 - 5.0_f64.sqrt());
        let d_omega =
            (4.0 * std::f32::consts::PI) / f32::from(u16::try_from(SAMPLES).unwrap_or(256));

        let mut raw = [Vec3::ZERO; 9];
        for i in 0..SAMPLES {
            let fi = f64::from(i) + 0.5;
            let y = 1.0 - 2.0 * (fi / f64::from(SAMPLES));
            let r = (1.0 - y * y).max(0.0).sqrt();
            let theta = golden_angle * fi;
            let dir = Vec3::new(
                crate::camera3d::f64_to_f32_camera_rel(r * theta.cos()),
                crate::camera3d::f64_to_f32_camera_rel(y),
                crate::camera3d::f64_to_f32_camera_rel(r * theta.sin()),
            )
            .normalize_or(Vec3::Y);

            let rad = radiance(dir);
            let b = sh_basis_unscaled(dir);
            for k in 0..9 {
                raw[k] += rad * (b[k] * d_omega);
            }
        }

        // Pre-bake `(A_l / pi) * Y_const` so shader evaluation uses raw polynomial terms directly:
        // [1, y, z, x, x*y, y*z, 3*z*z - 1, x*z, x*x - y*y]
        let scales = [
            A0_OVER_PI * Y0,
            A1_OVER_PI * Y1,
            A1_OVER_PI * Y1,
            A1_OVER_PI * Y1,
            A2_OVER_PI * Y2_XY,
            A2_OVER_PI * Y2_XY,
            A2_OVER_PI * Y2_Z2,
            A2_OVER_PI * Y2_XY,
            A2_OVER_PI * Y2_X2Y2,
        ];
        let mut coeffs = [[0.0f32; 4]; 9];
        for k in 0..9 {
            let c = raw[k] * scales[k];
            coeffs[k] = [c.x, c.y, c.z, 0.0];
        }
        Self { coeffs }
    }

    /// Generates an analytical sky + horizon + ground bounce + solar atmospheric scatter L2 SH probe.
    #[must_use]
    pub fn from_sky(
        zenith: [f32; 3],
        horizon: [f32; 3],
        ground: [f32; 3],
        sun_dir: [f32; 3],
        sun_color: [f32; 3],
        sun_scatter_strength: f32,
    ) -> Self {
        let z_col = Vec3::from_array(zenith);
        let h_col = Vec3::from_array(horizon);
        let g_col = Vec3::from_array(ground);
        let s_dir = Vec3::from_array(sun_dir).normalize_or(Vec3::Y);
        let s_col = Vec3::from_array(sun_color);
        let s_str = sun_scatter_strength.max(0.0);

        Self::project(|dir| {
            let up_t = dir.y.clamp(0.0, 1.0);
            let sky = h_col.lerp(z_col, up_t.powf(0.58));
            let below_t = (-dir.y * 4.0).clamp(0.0, 1.0);
            let base = sky.lerp(g_col, below_t);
            let sun_glow = dir.dot(s_dir).max(0.0).powf(4.0) * s_str;
            base * 0.42 + s_col * sun_glow
        })
    }

    /// Evaluates pre-convolved diffuse irradiance `E(n) / pi` in linear RGB (matches WGSL identically).
    #[must_use]
    pub fn evaluate(&self, normal: Vec3) -> Vec3 {
        let n = normal.normalize_or(Vec3::Y);
        let c = |i: usize| Vec3::new(self.coeffs[i][0], self.coeffs[i][1], self.coeffs[i][2]);
        let res = c(0)
            + c(1) * n.y
            + c(2) * n.z
            + c(3) * n.x
            + c(4) * (n.x * n.y)
            + c(5) * (n.y * n.z)
            + c(6) * (3.0 * n.z * n.z - 1.0)
            + c(7) * (n.x * n.z)
            + c(8) * (n.x * n.x - n.y * n.y);
        res.max(Vec3::ZERO)
    }
}

/// Encodes a unit 3D direction (`Y`-up) into `[0, 1]²` octahedral UV coordinates.
///
/// The upper hemisphere (`dir.y >= 0`) maps seamlessly into the central diamond so the sky zenith
/// has no pole pinch or seam; matches WGSL `oct_encode_env` identically.
#[must_use]
pub fn oct_encode_dir(dir: Vec3) -> [f32; 2] {
    let n = dir.normalize_or(Vec3::Y);
    let denom = (n.x.abs() + n.y.abs() + n.z.abs()).max(1e-6);
    let mut p = Vec2::new(n.x / denom, n.z / denom);
    if n.y < 0.0 {
        let sx = if p.x >= 0.0 { 1.0 } else { -1.0 };
        let sz = if p.y >= 0.0 { 1.0 } else { -1.0 };
        p = Vec2::new((1.0 - p.y.abs()) * sx, (1.0 - p.x.abs()) * sz);
    }
    [p.x * 0.5 + 0.5, p.y * 0.5 + 0.5]
}

/// Decodes `[0, 1]²` octahedral UV coordinates back to a unit 3D direction (`Y`-up).
#[must_use]
pub fn oct_decode_dir(uv: [f32; 2]) -> Vec3 {
    let fx = uv[0] * 2.0 - 1.0;
    let fz = uv[1] * 2.0 - 1.0;
    let y = 1.0 - fx.abs() - fz.abs();
    let (x, z) = if y < 0.0 {
        let sx = if fx >= 0.0 { 1.0 } else { -1.0 };
        let sz = if fz >= 0.0 { 1.0 } else { -1.0 };
        ((1.0 - fz.abs()) * sx, (1.0 - fx.abs()) * sz)
    } else {
        (fx, fz)
    };
    Vec3::new(x, y, z).normalize_or(Vec3::Y)
}

#[inline]
fn quantize_unorm8(v: f32) -> u8 {
    let clamped = (v.clamp(0.0, 1.0) * 255.0 + 0.5).floor();
    // SAFETY OF CAST: `clamped` is in `[0.0, 255.0]` after clamp+floor.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    {
        clamped as u8
    }
}

/// Smooth hardware-filterable Reinhard HDR-to-UNORM8 encoding (`c / (1 + c)`).
///
/// Monotonically maps `[0, 49]` linear HDR radiance into `[0.0, 0.98]` without RGBM seam
/// discontinuities under trilinear mip interpolation across WebGL2/WebGPU/Vulkan.
#[inline]
#[must_use]
pub fn encode_hdr_reinhard_u8(linear_hdr: f32) -> u8 {
    let v = linear_hdr.max(0.0);
    let enc = (v / (1.0 + v)).clamp(0.0, 0.98);
    quantize_unorm8(enc)
}

/// Inverse of [`encode_hdr_reinhard_u8`] matching WGSL `decode_env_hdr`.
#[inline]
#[must_use]
pub fn decode_hdr_reinhard_f32(encoded_01: f32) -> f32 {
    let c = encoded_01.clamp(0.0, 0.98);
    c / (1.0 - c).max(0.02)
}

#[inline]
fn radical_inverse_vdc(mut bits: u32) -> f32 {
    bits = bits.rotate_right(16);
    bits = ((bits & 0x5555_5555) << 1) | ((bits & 0xAAAA_AAAA) >> 1);
    bits = ((bits & 0x3333_3333) << 2) | ((bits & 0xCCCC_CCCC) >> 2);
    bits = ((bits & 0x0F0F_0F0F) << 4) | ((bits & 0xF0F0_F0F0) >> 4);
    bits = ((bits & 0x00FF_00FF) << 8) | ((bits & 0xFF00_FF00) >> 8);
    let denom = f64::from(1u32 << 16) * f64::from(1u32 << 16);
    crate::camera3d::f64_to_f32_camera_rel(f64::from(bits) / denom)
}

#[inline]
fn hammersley_2d(i: u32, n: u32) -> [f32; 2] {
    let u = crate::camera3d::f64_to_f32_camera_rel(f64::from(i) / f64::from(n.max(1)));
    [u, radical_inverse_vdc(i)]
}

#[inline]
fn importance_sample_ggx(xi: [f32; 2], n: Vec3, roughness: f32) -> Vec3 {
    let a = roughness * roughness;
    let phi = 2.0 * std::f32::consts::PI * xi[0];
    let cos_theta = ((1.0 - xi[1]) / (1.0 + (a * a - 1.0) * xi[1]).max(1e-6))
        .max(0.0)
        .sqrt();
    let sin_theta = (1.0 - cos_theta * cos_theta).max(0.0).sqrt();

    let h_local = Vec3::new(phi.cos() * sin_theta, phi.sin() * sin_theta, cos_theta);
    let up = if n.z.abs() < 0.999 { Vec3::Z } else { Vec3::X };
    let tangent = up.cross(n).normalize_or(Vec3::X);
    let bitangent = n.cross(tangent);
    (tangent * h_local.x + bitangent * h_local.y + n * h_local.z).normalize_or(n)
}

#[inline]
fn geometry_schlick_ggx_ibl(n_dot_v: f32, roughness: f32) -> f32 {
    let a = roughness;
    let k = (a * a) * 0.5;
    let denom = n_dot_v * (1.0 - k) + k;
    n_dot_v / denom.max(1e-5)
}

#[inline]
fn geometry_smith_ibl(n_dot_v: f32, n_dot_l: f32, roughness: f32) -> f32 {
    geometry_schlick_ggx_ibl(n_dot_v, roughness) * geometry_schlick_ggx_ibl(n_dot_l, roughness)
}

fn fnv1a_64_slices(slices: &[&[u8]]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for slice in slices {
        let len_u64 = u64::try_from(slice.len()).unwrap_or(u64::MAX);
        for b in len_u64.to_le_bytes() {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        for &b in *slice {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

/// 5-mip octahedral GGX prefiltered specular environment map (`64×64` down to `4×4`, `Rgba8Unorm`).
///
/// Uploaded into `Renderer3d` via `GpuDevice::write_texture_2d_mip` so mip `0` encodes mirror-sharp
/// reflections (`roughness = 0.0`) and mips `1..=4` encode progressively wider GGX lobes up to
/// `roughness = 1.0`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrefilteredEnvMap3d {
    /// Base mip width (`PREFILTER_ENV_BASE_DIM`).
    pub width: u32,
    /// Base mip height (`PREFILTER_ENV_BASE_DIM`).
    pub height: u32,
    /// `PREFILTER_ENV_MIP_LEVELS` tightly packed `Rgba8Unorm` mip payloads (`[0]` = `64×64`, `[4]` = `4×4`).
    pub mips: Vec<Vec<u8>>,
}

impl Default for PrefilteredEnvMap3d {
    fn default() -> Self {
        Self::from_sky(
            [0.08, 0.22, 0.60],
            [0.46, 0.68, 0.95],
            [0.12, 0.13, 0.17],
            [0.55, 0.92, 0.36],
            [1.0, 0.96, 0.88],
            1.0,
        )
    }
}

impl PrefilteredEnvMap3d {
    /// Generates all 5 GGX roughness mip levels (`0.0, 0.25, 0.5, 0.75, 1.0`) from an arbitrary
    /// linear HDR radiance function `radiance(dir)`.
    #[must_use]
    pub fn from_radiance<F>(radiance: F) -> Self
    where
        F: Fn(Vec3) -> Vec3,
    {
        let mut mips = Vec::with_capacity(usize::try_from(PREFILTER_ENV_MIP_LEVELS).unwrap_or(5));
        for mip in 0..PREFILTER_ENV_MIP_LEVELS {
            let dim = (PREFILTER_ENV_BASE_DIM >> mip).max(1);
            let dim_f = f32::from(u16::try_from(dim).unwrap_or(1));
            let roughness = f32::from(u8::try_from(mip).unwrap_or(0))
                / f32::from(u8::try_from(PREFILTER_ENV_MIP_LEVELS - 1).unwrap_or(4));
            let sample_count: u32 = match mip {
                0 => 1,
                1 => 32,
                2 => 48,
                _ => 64,
            };

            let byte_len = usize::try_from(dim)
                .unwrap_or(1)
                .saturating_mul(usize::try_from(dim).unwrap_or(1))
                .saturating_mul(4);
            let mut data = Vec::with_capacity(byte_len);

            for y in 0..dim {
                let v = (f32::from(u16::try_from(y).unwrap_or(0)) + 0.5) / dim_f;
                for x in 0..dim {
                    let u = (f32::from(u16::try_from(x).unwrap_or(0)) + 0.5) / dim_f;
                    let r_dir = oct_decode_dir([u, v]);

                    let rad = if mip == 0 {
                        radiance(r_dir).max(Vec3::ZERO)
                    } else {
                        let mut acc = Vec3::ZERO;
                        let mut total_weight = 0.0f32;
                        for s in 0..sample_count {
                            let xi = hammersley_2d(s, sample_count);
                            let h = importance_sample_ggx(xi, r_dir, roughness);
                            let l = (2.0 * r_dir.dot(h) * h - r_dir).normalize_or(r_dir);
                            let n_dot_l = r_dir.dot(l).max(0.0);
                            if n_dot_l > 0.0 {
                                acc += radiance(l).max(Vec3::ZERO) * n_dot_l;
                                total_weight += n_dot_l;
                            }
                        }
                        if total_weight > 1e-5 {
                            acc / total_weight
                        } else {
                            radiance(r_dir).max(Vec3::ZERO)
                        }
                    };

                    data.push(encode_hdr_reinhard_u8(rad.x));
                    data.push(encode_hdr_reinhard_u8(rad.y));
                    data.push(encode_hdr_reinhard_u8(rad.z));
                    data.push(255);
                }
            }
            mips.push(data);
        }

        Self {
            width: PREFILTER_ENV_BASE_DIM,
            height: PREFILTER_ENV_BASE_DIM,
            mips,
        }
    }

    /// Generates an analytical sky + crisp solar disk + ground bounce specular environment map
    /// matching `SKY_WGSL` so glossy metals reflect the visible sky and sun direction.
    #[must_use]
    pub fn from_sky(
        zenith: [f32; 3],
        horizon: [f32; 3],
        ground: [f32; 3],
        sun_dir: [f32; 3],
        sun_color: [f32; 3],
        intensity_scale: f32,
    ) -> Self {
        let z_col = Vec3::from_array(zenith);
        let h_col = Vec3::from_array(horizon);
        let g_col = Vec3::from_array(ground);
        let s_dir = Vec3::from_array(sun_dir).normalize_or(Vec3::Y);
        let s_col = Vec3::from_array(sun_color);
        let scale = intensity_scale.max(0.0);

        Self::from_radiance(|dir| {
            let up_t = dir.y.clamp(0.0, 1.0);
            let sky = h_col.lerp(z_col, up_t.powf(0.58));
            let below_t = (-dir.y * 4.0).clamp(0.0, 1.0);
            let base = sky.lerp(g_col, below_t);
            let sun_dot = dir.dot(s_dir).max(0.0);
            let sun_halo = sun_dot.powf(40.0) * 0.55 + sun_dot.powf(256.0) * 3.5;
            (base * 0.55 + s_col * sun_halo) * scale
        })
    }

    /// Deterministic fixed-width 64-bit content digest over all 5 mip payloads.
    #[must_use]
    pub fn content_digest_u64(&self) -> u64 {
        let refs: Vec<&[u8]> = self.mips.iter().map(Vec::as_slice).collect();
        fnv1a_64_slices(&refs)
    }
}

/// Split-sum GGX BRDF integration LUT (`64×64`, `Rgba8Unorm`: `R = scale`, `G = bias`).
///
/// Evaluated at `(u = NdotV, v = roughness)` so fragment shaders compute physically based
/// specular IBL via `prefiltered * (F0 * lut.r + lut.g)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrdfLut3d {
    /// Width (`BRDF_LUT_DIM`).
    pub width: u32,
    /// Height (`BRDF_LUT_DIM`).
    pub height: u32,
    /// Tightly packed `64×64×4` `Rgba8Unorm` bytes (`R = scale`, `G = bias`, `B = 0`, `A = 255`).
    pub rgba8: Vec<u8>,
}

impl Default for BrdfLut3d {
    fn default() -> Self {
        Self::generate()
    }
}

impl BrdfLut3d {
    /// Deterministically integrates the Karis/UE4 GGX split-sum BRDF LUT across `64×64`.
    #[must_use]
    pub fn generate() -> Self {
        const SAMPLES: u32 = 32;
        let dim = BRDF_LUT_DIM;
        let dim_f = f32::from(u16::try_from(dim).unwrap_or(64));
        let samples_f = f32::from(u16::try_from(SAMPLES).unwrap_or(32));

        let byte_len = usize::try_from(dim)
            .unwrap_or(64)
            .saturating_mul(usize::try_from(dim).unwrap_or(64))
            .saturating_mul(4);
        let mut rgba8 = Vec::with_capacity(byte_len);

        for y in 0..dim {
            let roughness = ((f32::from(u16::try_from(y).unwrap_or(0)) + 0.5) / dim_f).max(0.04);
            for x in 0..dim {
                let n_dot_v = ((f32::from(u16::try_from(x).unwrap_or(0)) + 0.5) / dim_f).max(1e-3);
                let v = Vec3::new((1.0 - n_dot_v * n_dot_v).max(0.0).sqrt(), 0.0, n_dot_v);

                let mut a_sum = 0.0f32;
                let mut b_sum = 0.0f32;
                for i in 0..SAMPLES {
                    let xi = hammersley_2d(i, SAMPLES);
                    let h = importance_sample_ggx(xi, Vec3::Z, roughness);
                    let l = (2.0 * v.dot(h) * h - v).normalize_or(Vec3::Z);

                    let n_dot_l = l.z.max(0.0);
                    let n_dot_h = h.z.max(0.0);
                    let v_dot_h = v.dot(h).max(0.0);
                    if n_dot_l > 0.0 {
                        let g = geometry_smith_ibl(n_dot_v, n_dot_l, roughness);
                        let g_vis = (g * v_dot_h) / (n_dot_h * n_dot_v).max(1e-5);
                        let fc = (1.0 - v_dot_h).clamp(0.0, 1.0).powi(5);
                        a_sum += (1.0 - fc) * g_vis;
                        b_sum += fc * g_vis;
                    }
                }

                let scale = (a_sum / samples_f).clamp(0.0, 1.0);
                let bias = (b_sum / samples_f).clamp(0.0, 1.0);
                rgba8.push(quantize_unorm8(scale));
                rgba8.push(quantize_unorm8(bias));
                rgba8.push(0);
                rgba8.push(255);
            }
        }

        Self {
            width: dim,
            height: dim,
            rgba8,
        }
    }

    /// Deterministic fixed-width 64-bit content digest of the LUT bytes.
    #[must_use]
    pub fn content_digest_u64(&self) -> u64 {
        fnv1a_64_slices(&[&self.rgba8])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uniform_white_sky_conserves_unit_irradiance_in_all_directions() {
        let sh = ShIrradianceL2::project(|_| Vec3::ONE);
        for dir in [
            Vec3::X,
            Vec3::NEG_X,
            Vec3::Y,
            Vec3::NEG_Y,
            Vec3::Z,
            Vec3::NEG_Z,
        ] {
            let e = sh.evaluate(dir);
            assert!(
                (e - Vec3::ONE).length() < 0.015,
                "uniform sky must conserve unit irradiance along {dir:?}, got {e:?}"
            );
        }
    }

    #[test]
    fn sky_probe_is_brighter_upward_and_toward_sun_than_downward() {
        let sh = ShIrradianceL2::default();
        let up = sh.evaluate(Vec3::Y);
        let down = sh.evaluate(Vec3::NEG_Y);
        let sun_side = sh.evaluate(Vec3::new(0.6, 0.7, 0.4).normalize());
        let opp_side = sh.evaluate(Vec3::new(-0.6, 0.2, -0.4).normalize());
        assert!(
            up.z > down.z * 2.0,
            "expected blue sky brighter upward: up={up:?} down={down:?}"
        );
        assert!(
            sun_side.x > opp_side.x * 1.2,
            "expected directional solar scatter on sun side: sun={sun_side:?} opp={opp_side:?}"
        );
    }

    #[test]
    fn octahedral_encode_decode_roundtrips_directions_across_sphere() {
        let dirs = [
            Vec3::Y,
            Vec3::NEG_Y,
            Vec3::X,
            Vec3::NEG_X,
            Vec3::Z,
            Vec3::NEG_Z,
            Vec3::new(0.55, 0.92, 0.36).normalize(),
            Vec3::new(-0.4, -0.7, 0.5).normalize(),
            Vec3::new(0.8, -0.1, -0.6).normalize(),
        ];
        for dir in dirs {
            let uv = oct_encode_dir(dir);
            assert!(
                (0.0..=1.0).contains(&uv[0]) && (0.0..=1.0).contains(&uv[1]),
                "UV out of range for {dir:?}: {uv:?}"
            );
            let decoded = oct_decode_dir(uv);
            assert!(
                decoded.dot(dir) > 0.9999,
                "octahedral roundtrip drifted: in={dir:?} uv={uv:?} out={decoded:?}"
            );
        }
    }

    #[test]
    fn hdr_reinhard_encoding_preserves_monotonic_dynamic_range() {
        let inputs = [0.0f32, 0.25, 0.75, 1.5, 4.0, 12.0];
        let mut prev_u8 = 0u8;
        let mut prev_dec = -1.0f32;
        for &v in &inputs {
            let enc = encode_hdr_reinhard_u8(v);
            let dec = decode_hdr_reinhard_f32(f32::from(enc) / 255.0);
            assert!(enc >= prev_u8);
            assert!(dec > prev_dec);
            prev_u8 = enc;
            prev_dec = dec;
        }
        assert!(
            decode_hdr_reinhard_f32(f32::from(encode_hdr_reinhard_u8(4.0)) / 255.0) > 3.5,
            "HDR peak 4.0 must decode cleanly above 3.5"
        );
    }

    #[test]
    fn prefiltered_env_map_blurs_peak_sun_energy_monotonically_with_roughness() {
        let env = PrefilteredEnvMap3d::default();
        assert_eq!(env.mips.len(), 5);
        assert_eq!(env.mips[0].len(), 64 * 64 * 4);
        assert_eq!(env.mips[1].len(), 32 * 32 * 4);
        assert_eq!(env.mips[2].len(), 16 * 16 * 4);
        assert_eq!(env.mips[3].len(), 8 * 8 * 4);
        assert_eq!(env.mips[4].len(), 4 * 4 * 4);

        let peak_luma = |mip: &[u8]| -> f32 {
            mip.as_chunks::<4>()
                .0
                .iter()
                .map(|px| {
                    let r = decode_hdr_reinhard_f32(f32::from(px[0]) / 255.0);
                    let g = decode_hdr_reinhard_f32(f32::from(px[1]) / 255.0);
                    let b = decode_hdr_reinhard_f32(f32::from(px[2]) / 255.0);
                    0.2126 * r + 0.7152 * g + 0.0722 * b
                })
                .fold(0.0f32, f32::max)
        };
        let p0 = peak_luma(&env.mips[0]);
        let p2 = peak_luma(&env.mips[2]);
        let p4 = peak_luma(&env.mips[4]);
        assert!(
            p0 > p2 * 1.5 && p2 > p4,
            "GGX prefilter must soften sharp sun peak across roughness mips: p0={p0} p2={p2} p4={p4}"
        );

        // Determinism check
        let env_b = PrefilteredEnvMap3d::default();
        assert_eq!(env.content_digest_u64(), env_b.content_digest_u64());
    }

    #[test]
    fn brdf_lut_conserves_energy_and_exhibits_grazing_fresnel_lift() {
        let lut = BrdfLut3d::generate();
        assert_eq!(lut.rgba8.len(), 64 * 64 * 4);

        let sample = |x: usize, y: usize| -> (f32, f32) {
            let idx = (y * 64 + x) * 4;
            (
                f32::from(lut.rgba8[idx]) / 255.0,
                f32::from(lut.rgba8[idx + 1]) / 255.0,
            )
        };

        // Energy conservation: white furnace (`F0 = 1`) -> `scale + bias <= 1.05` everywhere.
        for y in 0..64 {
            for x in 0..64 {
                let (s, b) = sample(x, y);
                assert!(
                    s + b <= 1.05,
                    "BRDF LUT violated energy conservation at ({x},{y}): scale={s} bias={b}"
                );
            }
        }

        // Smooth surface (`y = 6`, roughness ~ 0.1): grazing angle (`x = 2`) has much higher Fresnel
        // bias than head-on (`x = 60`), while head-on has high scale (~1.0).
        let (scale_head_on, bias_head_on) = sample(60, 6);
        let (_scale_grazing, bias_grazing) = sample(2, 6);
        assert!(
            scale_head_on > 0.85,
            "smooth head-on scale should approach 1.0, got {scale_head_on}"
        );
        assert!(
            bias_grazing > bias_head_on * 4.0,
            "grazing Fresnel bias should strongly exceed head-on: grazing={bias_grazing} head_on={bias_head_on}"
        );
    }
}
