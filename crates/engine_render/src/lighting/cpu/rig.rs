//! Rig helpers (reference `ground_ratio`, `make_rigs` exposure and normalisation, the closing
//! formulas of `calibrate`; ADR-0007 §9).
//!
//! The rig values themselves (directions, colours, the calibrated reference sky) are game data;
//! these are the engine-side rules that turn them into a rig.

use super::shade::{CpuRig, band, e_ref, sky_term, wrap};
use super::srgb::luma709;
use super::{UP, dot3, np_max};

/// `k_p`: the unshadowed up-facing ground ratio `E / E_ref` of a rig (no AO, no lamps), per
/// channel, with the given wrap (reference `ground_ratio`).
pub fn ground_ratio(rig: &CpuRig, wrap_w: f32, sun_bands: u32) -> [f32; 3] {
    let mut e = sky_term(&rig.sky, UP);
    for l in &rig.lights {
        let b = band(wrap(dot3(UP, l.l), wrap_w), sun_bands);
        for (ec, ci) in e.iter_mut().zip(l.ci) {
            *ec += ci * b;
        }
    }
    let er = e_ref(&rig.reference, UP, wrap_w, sun_bands);
    [e[0] / er[0], e[1] / er[1], e[2] / er[2]]
}

/// The exposure rule: the largest channel of `k_p` (the reference rig uses 1).
pub fn exposure_from_ratio(k: [f32; 3]) -> f32 {
    np_max(np_max(k[0], k[1]), k[2])
}

/// The reference sky derived from a calibrated shadow ratio `r` (reference `calibrate`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReferenceFromRatio {
    /// `r · sun_up / (1 − r)`, un-normalised.
    pub sky_raw: [f32; 3],
    /// `sky_raw × bounce_over_sky`.
    pub bounce_raw: [f32; 3],
    /// `sun_up + sky_raw`, the reference irradiance on up-facing ground.
    pub e_ref_up: [f32; 3],
    /// `luma709(e_ref_up)`: every rig term is divided by it so that `E_ref(up)` has luma 1.
    pub normalisation: f32,
}

/// Solves `encode(decode(a)·r)` for the sky that makes a fully shadowed up-facing texel read
/// `r` of its lit value: with `sun_up = sun × Band_s(wrap(L_ref.z))`,
/// `sky = r·sun_up / (1 − r)`.
pub fn reference_from_ratio(
    r: [f32; 3],
    sun: [f32; 3],
    l_ref_z: f32,
    wrap_w: f32,
    sun_bands: u32,
    bounce_over_sky: f32,
) -> ReferenceFromRatio {
    let band_up = band(wrap(l_ref_z, wrap_w), sun_bands);
    let sun_up = [sun[0] * band_up, sun[1] * band_up, sun[2] * band_up];
    let sky = |c: usize| (r[c] * sun_up[c]) / (1.0 - r[c]);
    let sky_raw = [sky(0), sky(1), sky(2)];
    let bounce_raw = [
        sky_raw[0] * bounce_over_sky,
        sky_raw[1] * bounce_over_sky,
        sky_raw[2] * bounce_over_sky,
    ];
    let e_ref_up = [
        sun_up[0] + sky_raw[0],
        sun_up[1] + sky_raw[1],
        sun_up[2] + sky_raw[2],
    ];
    ReferenceFromRatio {
        sky_raw,
        bounce_raw,
        e_ref_up,
        normalisation: luma709(e_ref_up),
    }
}

/// A light intensity authored in "reference sun = 1" units, divided by the normalisation in
/// `f64` and rounded once.
pub fn normalise_intensity(raw: f64, norm: f32) -> f32 {
    (raw / f64::from(norm)) as f32
}

/// Sky or bounce terms divided by the normalisation (`f32`).
pub fn normalise_terms(v: [f32; 3], norm: f32) -> [f32; 3] {
    [v[0] / norm, v[1] / norm, v[2] / norm]
}

#[cfg(test)]
mod tests {
    use super::super::shade::{CpuDirectional, CpuReference, CpuSky};
    use super::*;

    #[test]
    fn reference_rig_has_unit_ratio_and_exposure() {
        let l = CpuDirectional {
            l: [-0.48, -0.12, 0.87],
            d: [0.56, 0.14],
            ci: [0.47, 0.46, 0.44],
        };
        let sky = CpuSky {
            sky: [0.41, 0.47, 1.5],
            bounce: [0.25, 0.28, 0.9],
        };
        let rig = CpuRig {
            lights: vec![l],
            sky,
            lamp_scale: 0.0,
            exposure: 1.0,
            is_reference: true,
            reference: CpuReference {
                lights: vec![l],
                sky,
            },
        };
        let k = ground_ratio(&rig, 0.5, 3);
        assert_eq!(k, [1.0, 1.0, 1.0]);
        assert_eq!(exposure_from_ratio([0.2, 0.7, 0.5]), 0.7);
    }

    #[test]
    fn reference_from_ratio_inverts_the_shadow_ratio() {
        let r = [0.5, 0.25, 0.75];
        let out = reference_from_ratio(r, [1.0, 1.0, 1.0], 0.9, 0.5, 3, 0.5);
        // band(wrap(0.9)) = 1: a shadowed texel sees sky / (sun + sky) = r
        for (c, rc) in r.iter().enumerate() {
            let ratio = out.sky_raw[c] / out.e_ref_up[c];
            assert!((ratio - rc).abs() < 1e-6);
            assert_eq!(out.bounce_raw[c], out.sky_raw[c] * 0.5);
        }
        assert_eq!(out.normalisation, luma709(out.e_ref_up));
        assert_eq!(normalise_intensity(1.0, 2.0), 0.5);
        assert_eq!(normalise_terms([2.0, 4.0, 8.0], 2.0), [1.0, 2.0, 4.0]);
    }
}
