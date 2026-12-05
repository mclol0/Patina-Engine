//! The per-texel lighting equation (ADR-0007 §2; reference `wrapf`, `bandf`, `band_margin`,
//! `light_band`, `sky_term`, `e_ref`, `shade`).
//!
//! ```text
//! E     = Σ_k C_k I_k max(vis_k, floor) Band_s(wrap(N·L_k))              (E_dir)
//!       + Sky(N) (1 − strength·AO(G)·Band_b(max(0, 1 − H/reach)))       (E_env = E_dir + …)
//!       + Σ_j g C_j I_j light_band(|P_j − P|, r_j, b_j) Band_s(wrap(N·l_j))
//! E_ref = Sky_ref(N) + Σ C_ref I_ref Band_s(wrap(N·L_ref))                (sky first)
//! ratio = min(E / (E_ref · exposure), max_gain)
//! lin   = a · max(ratio, e)                                   (untinted emissive floor)
//!       | (a · ratio)(1 − e_t) + (G_t · luma(a) · tint) e_t,  e_t = clamp(e, 0, 1)  (tinted)
//! out   = passthrough ? albedo bytes : encode(lin)
//! ```

use super::srgb::{decode, encode, encode_margin, luma709};
use super::{UP, dot3, np_clip, np_max, np_min};
use crate::lighting::settings::{AoSettings, LightingSettings};
use crate::lights::light_band;

/// `clamp((x + w) / (1 + w), 0, 1)` (reference `wrapf`).
#[inline]
pub fn wrap(x: f32, w: f32) -> f32 {
    np_clip((x + w) / (1.0 + w), 0.0, 1.0)
}

/// `ceil(x·s) / s` (reference `bandf`).
#[inline]
pub fn band(x: f32, s: u32) -> f32 {
    let sf = s as f32;
    (x * sf).ceil() / sf
}

/// Distance of the unclamped `u·s` to the nearest ceiling step `k = 0..s−1`, in band steps
/// (reference `band_margin`).
#[inline]
pub fn band_margin(u: f32, s: u32) -> f32 {
    let y = u * s as f32;
    let k = np_clip(y.round_ties_even(), 0.0, (s.max(1) - 1) as f32);
    (y - k).abs()
}

/// Margin of [`light_band`]'s ceiling: `|yb − kb|` with `yb = (1 − dist / max(r, 1e-4))·bands`
/// unclamped and `kb` its nearest step in `0..bands−1` (0 is the reach edge).
#[inline]
pub fn light_band_margin(dist: f32, radius: f32, bands: u32) -> f32 {
    let b = bands.max(1);
    let yb = (1.0 - dist / np_max(radius, 1e-4)) * b as f32;
    let kb = np_clip(yb.round_ties_even(), 0.0, (b - 1) as f32);
    (yb - kb).abs()
}

/// A directional light as the mirror reads it: `l` toward the light (unit), `d` the shadow
/// offset per height, `ci` = colour × intensity (linear, after the rig normalisation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CpuDirectional {
    pub l: [f32; 3],
    pub d: [f32; 2],
    pub ci: [f32; 3],
}

/// Hemispherical sky with its intensity folded in: `Sky(N) = mix(bounce, sky, 0.5 + 0.5 N.h)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CpuSky {
    pub sky: [f32; 3],
    pub bounce: [f32; 3],
}

/// The reference rig (the hour the art reads as painted).
#[derive(Debug, Clone, PartialEq)]
pub struct CpuReference {
    pub lights: Vec<CpuDirectional>,
    pub sky: CpuSky,
}

/// The current rig.
#[derive(Debug, Clone, PartialEq)]
pub struct CpuRig {
    pub lights: Vec<CpuDirectional>,
    pub sky: CpuSky,
    /// Global light scale `g` (lamps and emissive); 0 at the reference hour.
    pub lamp_scale: f32,
    pub exposure: f32,
    /// The rig equals the reference rig and exposure is 1 (enables structural passthrough).
    pub is_reference: bool,
    pub reference: CpuReference,
}

/// A point light in lighting space; `color` is linear (decoded sRGB bytes).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CpuLamp {
    pub pos: [f32; 3],
    pub color: [f32; 3],
    pub intensity: f32,
    pub radius: f32,
    pub bands: u32,
}

/// The settings the equation reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CpuShadeSettings {
    pub sun_bands: u32,
    pub max_gain: f32,
    pub ao: AoSettings,
    pub emissive_tint_gain: f32,
    /// Shadow bias (world px) of every visibility test.
    pub shadow_bias_px: f32,
    /// `LightingSettings::wrap`: the wrap of every receiver without a `LightProxy` (ground tiles
    /// here; a proxy-less `Ground`- or `Card`-mode sprite passes the same value as its
    /// [`SpriteReceiver::wrap`](super::receive::SpriteReceiver::wrap)). Proxy receivers use
    /// `LightProxy::wrap` (ADR-0007 §2).
    pub ground_wrap: f32,
}

impl CpuShadeSettings {
    pub fn from_settings(s: &LightingSettings) -> Self {
        Self {
            sun_bands: s.sun_bands.max(1),
            max_gain: s.max_gain,
            ao: s.ao,
            emissive_tint_gain: s.emissive_tint_gain,
            shadow_bias_px: s.shadow_bias_px,
            ground_wrap: s.wrap,
        }
    }
}

impl Default for CpuShadeSettings {
    fn default() -> Self {
        Self::from_settings(&LightingSettings::default())
    }
}

/// `mix(bounce, sky, 0.5 + 0.5 N.h)` per channel (reference `sky_term`).
#[inline]
pub fn sky_term(s: &CpuSky, n: [f32; 3]) -> [f32; 3] {
    let w = 0.5 + 0.5 * n[2];
    let f = |c: usize| s.bounce[c] * (1.0 - w) + s.sky[c] * w;
    [f(0), f(1), f(2)]
}

/// Reference irradiance for normal `n`: the sky term first, then every reference light with no
/// visibility factor (reference `e_ref`).
pub fn e_ref(r: &CpuReference, n: [f32; 3], wrap_w: f32, sun_bands: u32) -> [f32; 3] {
    let mut e = sky_term(&r.sky, n);
    for l in &r.lights {
        let b = band(wrap(dot3(n, l.l), wrap_w), sun_bands);
        for (ec, ci) in e.iter_mut().zip(l.ci) {
            *ec += ci * b;
        }
    }
    e
}

/// Inputs of [`shade`] for one receiver texel.
#[derive(Debug, Clone, Copy)]
pub struct ShadeIn<'a> {
    pub albedo: [u8; 3],
    /// Shading normal (unit).
    pub n: [f32; 3],
    /// Lighting-space point `(X, Y, H)`.
    pub p: [f32; 3],
    pub h: f32,
    /// Binary visibility per rig light (1 lit, 0 shadowed).
    pub vis: &'a [f32],
    /// The texel's ground point lies in a contact ellipse.
    pub ao_contact: bool,
    pub wrap: f32,
    /// Emissive scale `e = strength × g` on emissive texels, else 0.
    pub emissive: f32,
    /// Readability floor of the directional term (0 = none).
    pub floor: f32,
    /// Relative mode (`E_ref` at the texel's normal); `false` = Absolute (`E_ref` at up; no
    /// reference fixture yet).
    pub relative: bool,
    /// Unit-luma tint of tinted emissive texels.
    pub tint_unit: Option<[f32; 3]>,
}

/// Outputs of [`shade`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadeOut {
    pub out: [u8; 3],
    pub passthrough: bool,
    /// The AO term `strength × AO × band`.
    pub ao_t: f32,
    /// Some lamp reaches the texel (`light_band > 0`).
    pub lamp_reach: bool,
    /// The ratio after the untinted emissive floor.
    pub ratio: [f32; 3],
    /// The linear value encoded.
    pub lin: [f32; 3],
    /// Lamp share byte (0 on passthrough).
    pub share: u8,
    pub band_margin: f32,
    pub lamp_margin: f32,
    pub ao_margin: f32,
    pub encode_margin: f32,
}

/// The equation for one texel (reference `shade`).
pub fn shade(i: &ShadeIn<'_>, rig: &CpuRig, lamps: &[CpuLamp], s: &CpuShadeSettings) -> ShadeOut {
    let sb = s.sun_bands;
    let mut e_dir = [0.0f32; 3];
    let mut bmarg = f32::INFINITY;
    for (k, l) in rig.lights.iter().enumerate() {
        let v = i.vis[k];
        let ve = if i.floor > 0.0 { np_max(v, i.floor) } else { v };
        let ndl = dot3(i.n, l.l);
        let vb = ve * band(wrap(ndl, i.wrap), sb);
        for (ec, ci) in e_dir.iter_mut().zip(l.ci) {
            *ec += ci * vb;
        }
        bmarg = np_min(bmarg, band_margin((ndl + i.wrap) / (1.0 + i.wrap), sb));
    }
    let ao = s.ao;
    let hu = 1.0 - i.h / ao.reach;
    let hf = np_max(0.0, hu);
    let aog = if i.ao_contact { 1.0 } else { 0.0 };
    let ao_t = (ao.strength * aog) * band(hf, ao.bands);
    let ao_margin = if i.ao_contact {
        band_margin(hu, ao.bands)
    } else {
        f32::INFINITY
    };
    let sky = sky_term(&rig.sky, i.n);
    let one_minus_ao = 1.0 - ao_t;
    let e_env = [
        e_dir[0] + sky[0] * one_minus_ao,
        e_dir[1] + sky[1] * one_minus_ao,
        e_dir[2] + sky[2] * one_minus_ao,
    ];

    let mut e_l = [0.0f32; 3];
    let mut reach = false;
    let mut lamp_margin = f32::INFINITY;
    let g = rig.lamp_scale;
    if g > 0.0 {
        for lt in lamps {
            let dv = [lt.pos[0] - i.p[0], lt.pos[1] - i.p[1], lt.pos[2] - i.p[2]];
            let dist = dot3(dv, dv).sqrt();
            let lb = light_band(dist, lt.radius, lt.bands);
            // the light-band margin is taken for every lamp (the reach edge included)
            lamp_margin = np_min(lamp_margin, light_band_margin(dist, lt.radius, lt.bands));
            if lb <= 0.0 {
                continue;
            }
            let dm = np_max(dist, 1e-6);
            let l = [dv[0] / dm, dv[1] / dm, dv[2] / dm];
            let ndl = dot3(i.n, l);
            lamp_margin = np_min(
                lamp_margin,
                band_margin((ndl + i.wrap) / (1.0 + i.wrap), sb),
            );
            let lbb = lb * band(wrap(ndl, i.wrap), sb);
            for (ec, col) in e_l.iter_mut().zip(lt.color) {
                *ec += ((g * col) * lt.intensity) * lbb;
            }
            reach = true;
        }
    }
    let e = [e_env[0] + e_l[0], e_env[1] + e_l[1], e_env[2] + e_l[2]];
    let er = e_ref(
        &rig.reference,
        if i.relative { i.n } else { UP },
        i.wrap,
        sb,
    );
    let den = [
        er[0] * rig.exposure,
        er[1] * rig.exposure,
        er[2] * rig.exposure,
    ];
    let r0 = [
        np_min(e[0] / den[0], s.max_gain),
        np_min(e[1] / den[1], s.max_gain),
        np_min(e[2] / den[2], s.max_gain),
    ];
    let a = [
        decode(i.albedo[0]),
        decode(i.albedo[1]),
        decode(i.albedo[2]),
    ];
    let (ratio, lin, e_mix, emis_ok) = match i.tint_unit {
        None => {
            let ratio = [
                np_max(r0[0], i.emissive),
                np_max(r0[1], i.emissive),
                np_max(r0[2], i.emissive),
            ];
            (
                ratio,
                [a[0] * ratio[0], a[1] * ratio[1], a[2] * ratio[2]],
                0.0,
                i.emissive <= 1.0,
            )
        }
        Some(t) => {
            let e_mix = np_clip(i.emissive, 0.0, 1.0);
            let la = s.emissive_tint_gain * luma709(a);
            let keep = 1.0 - e_mix;
            let f = |c: usize| (a[c] * r0[c]) * keep + (la * t[c]) * e_mix;
            (r0, [f(0), f(1), f(2)], e_mix, i.emissive == 0.0)
        }
    };
    let all_vis = i.vis.iter().all(|&v| v == 1.0);
    let passthrough = rig.is_reference && i.relative && all_vis && ao_t == 0.0 && !reach && emis_ok;
    let enc = [encode(lin[0]), encode(lin[1]), encode(lin[2])];
    let out = if passthrough { i.albedo } else { enc };
    let env_r = [
        np_min(e_env[0] / den[0], s.max_gain),
        np_min(e_env[1] / den[1], s.max_gain),
        np_min(e_env[2] / den[2], s.max_gain),
    ];
    let mut share = np_clip(
        1.0 - luma709(env_r) / np_max(luma709(ratio), 1e-6),
        0.0,
        1.0,
    );
    if i.tint_unit.is_some() && e_mix > 0.0 {
        let lum_env = luma709([a[0] * env_r[0], a[1] * env_r[1], a[2] * env_r[2]]) * (1.0 - e_mix);
        share = np_clip(1.0 - lum_env / np_max(luma709(lin), 1e-6), 0.0, 1.0);
    }
    if passthrough {
        share = 0.0;
    }
    let share8 = (share * 255.0 + 0.5).floor() as u8;
    let encode_margin = if passthrough {
        f32::INFINITY
    } else {
        np_min(
            np_min(encode_margin(lin[0], enc[0]), encode_margin(lin[1], enc[1])),
            encode_margin(lin[2], enc[2]),
        )
    };
    ShadeOut {
        out,
        passthrough,
        ao_t,
        lamp_reach: reach,
        ratio,
        lin,
        share: share8,
        band_margin: bmarg,
        lamp_margin,
        ao_margin,
        encode_margin,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rig(reference: bool, g: f32) -> CpuRig {
        let l = CpuDirectional {
            l: [-0.5, -0.1, 0.86],
            d: [0.58, 0.12],
            ci: [0.5, 0.5, 0.5],
        };
        let sky = CpuSky {
            sky: [0.4, 0.45, 0.6],
            bounce: [0.2, 0.2, 0.25],
        };
        CpuRig {
            lights: vec![l],
            sky,
            lamp_scale: g,
            exposure: 1.0,
            is_reference: reference,
            reference: CpuReference {
                lights: vec![l],
                sky,
            },
        }
    }

    fn texel<'a>(vis: &'a [f32]) -> ShadeIn<'a> {
        ShadeIn {
            albedo: [120, 140, 90],
            n: UP,
            p: [10.5, 20.5, 0.0],
            h: 0.0,
            vis,
            ao_contact: false,
            wrap: 0.5,
            emissive: 0.0,
            floor: 0.0,
            relative: true,
            tint_unit: None,
        }
    }

    #[test]
    fn wrap_band_and_margins_match_definitions() {
        assert_eq!(wrap(1.0, 0.5), 1.0);
        assert_eq!(wrap(-1.0, 0.5), 0.0);
        assert_eq!(wrap(0.25, 0.5), 0.5);
        assert_eq!(band(0.5, 3), 2.0 / 3.0);
        assert_eq!(band(0.0, 3), 0.0);
        let u = 1.0f32 / 3.0 + 0.01;
        assert_eq!(band_margin(u, 3), u * 3.0 - 1.0);
        assert_eq!(band_margin(-0.2, 3), (-0.2f32 * 3.0).abs());
        assert_eq!(light_band_margin(14.0, 28.0, 4), 0.0);
        assert_eq!(light_band(14.0, 28.0, 4), 0.5);
    }

    #[test]
    fn structural_passthrough_at_reference_without_casters_cpu() {
        let r = rig(true, 0.0);
        let s = CpuShadeSettings::default();
        let o = shade(&texel(&[1.0]), &r, &[], &s);
        assert!(o.passthrough);
        assert_eq!((o.out, o.share), ([120, 140, 90], 0));
        assert_eq!(o.ratio, [1.0, 1.0, 1.0]);
        // shadowed: not passthrough and darker
        let o = shade(&texel(&[0.0]), &r, &[], &s);
        assert!(!o.passthrough && o.out[1] < 140);
    }

    #[test]
    fn readability_floor_lifts_sun_term_only() {
        let r = rig(false, 0.0);
        let s = CpuShadeSettings::default();
        let dark = shade(&texel(&[0.0]), &r, &[], &s);
        let floored = shade(
            &ShadeIn {
                floor: 0.15,
                ..texel(&[0.0])
            },
            &r,
            &[],
            &s,
        );
        let lit = shade(&texel(&[1.0]), &r, &[], &s);
        assert!(dark.lin[1] < floored.lin[1] && floored.lin[1] < lit.lin[1]);
        // the floor does not unlock passthrough
        let rr = rig(true, 0.0);
        assert!(
            !shade(
                &ShadeIn {
                    floor: 0.15,
                    ..texel(&[0.0])
                },
                &rr,
                &[],
                &s
            )
            .passthrough
        );
    }

    #[test]
    fn emissive_tint_is_identity_at_reference_cpu() {
        let r = rig(true, 0.0);
        let s = CpuShadeSettings::default();
        let tint = Some(super::super::srgb::unit_tint([255, 190, 110]));
        // e = strength × g = 0 at the reference hour
        let o = shade(
            &ShadeIn {
                tint_unit: tint,
                ..texel(&[1.0])
            },
            &r,
            &[],
            &s,
        );
        assert!(o.passthrough);
        assert_eq!(o.out, [120, 140, 90]);
        // at night the tinted texel moves toward the tint
        let night = rig(false, 1.0);
        let o = shade(
            &ShadeIn {
                tint_unit: tint,
                emissive: 1.0,
                ..texel(&[1.0])
            },
            &night,
            &[],
            &s,
        );
        assert!(o.out[0] > o.out[2]);
    }

    #[test]
    fn absolute_mode_uses_up_reference_normal() {
        let r = rig(true, 0.0);
        let s = CpuShadeSettings::default();
        let n = [0.0, 0.6, 0.8];
        let rel = shade(&ShadeIn { n, ..texel(&[1.0]) }, &r, &[], &s);
        let abs = shade(
            &ShadeIn {
                n,
                relative: false,
                ..texel(&[1.0])
            },
            &r,
            &[],
            &s,
        );
        assert!(rel.passthrough && !abs.passthrough);
        let er_up = e_ref(&r.reference, UP, 0.5, 3);
        let e = abs.ratio[0] * er_up[0];
        let er_n = e_ref(&r.reference, n, 0.5, 3);
        assert!((e - er_n[0]).abs() < 1e-6);
    }

    #[test]
    fn lamps_light_within_radius_and_set_share() {
        let r = rig(false, 1.0);
        let s = CpuShadeSettings::default();
        let lamp = CpuLamp {
            pos: [10.5, 20.5, 12.0],
            color: [1.0, 0.8, 0.5],
            intensity: 0.7,
            radius: 48.0,
            bands: 4,
        };
        let o = shade(&texel(&[1.0]), &r, &[lamp], &s);
        assert!(o.lamp_reach && o.share > 0);
        let far = CpuLamp {
            pos: [200.0, 20.5, 12.0],
            ..lamp
        };
        let o = shade(&texel(&[1.0]), &r, &[far], &s);
        assert!(!o.lamp_reach && o.share == 0);
    }
}
