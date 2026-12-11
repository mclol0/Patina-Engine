//! Order-2 Spherical Harmonics (`ShIrradianceL2`) diffuse environment IBL.
//!
//! Pre-convolves a procedural sky/sun/ground radiance environment into 9 RGB L2 spherical
//! harmonics coefficients (Ramamoorthi & Hanrahan 2001), baking cosine irradiance lobe factors
//! and SH basis normalization directly into `coeffs[0..9]` (`144` bytes `Pod + Zeroable`)
//! so fragment shaders evaluate smooth multi-directional diffuse IBL in 9 multiply-adds.

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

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
}
