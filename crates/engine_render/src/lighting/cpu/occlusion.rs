//! Carved ground projection and the occlusion map (reference `carve_ok`, `ground_zmax`,
//! `part_shadow_bbox`, `map_rect`, `build_map`, `map_lookup`, `round_margin`,
//! `proxymask_mask`).
//!
//! The map stores, per world-px ground texel, the largest height `zmax` at which the light ray
//! through the texel centre is inside a casting part (carved parts: the largest opaque chord
//! sample), rounded to 1/16 px, plus the 16-bit id of the caster that set it.

use super::shapes::{part_aabb, part_cover_raw};
use super::{IRect, N_CHORD, ZMAX_STEPS_PER_PX, np_clip, np_max};
use crate::lighting::proxy::{PartShape, ProxyPart};

/// A sprite's alpha channel with its pivot (texel coordinates of the foot), row-major.
#[derive(Debug, Clone, Copy)]
pub struct SpriteAlpha<'a> {
    pub alpha: &'a [u8],
    pub width: u32,
    pub height: u32,
    pub pivot: [i32; 2],
}

/// Alpha test at screen point `(x, s)` relative to the foot: the texel
/// `floor(pivot + (x, s))` exists and `alpha / 255 > cutoff` (reference `carve_ok`).
pub fn carve_ok(a: &SpriteAlpha<'_>, x: f32, s: f32, cutoff: f32) -> bool {
    let ix = (a.pivot[0] as f32 + x).floor() as i64;
    let iy = (a.pivot[1] as f32 + s).floor() as i64;
    if ix < 0 || iy < 0 || ix >= i64::from(a.width) || iy >= i64::from(a.height) {
        return false;
    }
    let v = a.alpha[(iy * i64::from(a.width) + ix) as usize];
    f32::from(v) / 255.0 > cutoff
}

/// Carving cutoff of a part: a `Silhouette`'s own, else the proxy's.
pub fn part_cutoff(part: &ProxyPart, proxy_cutoff: f32) -> f32 {
    match part.shape {
        PartShape::Silhouette { alpha_cutoff, .. } => alpha_cutoff,
        _ => proxy_cutoff,
    }
}

/// Height of the part's ground projection at ground point `(x, y)` (relative to the foot) along
/// the shadow offset `d`: the light ray is `(x, y, 0) + t·(−d.x, −d.y, 1)`. Uncarved: the exit
/// `t1`; carved: the largest of [`N_CHORD`] uniform chord samples whose screen point is opaque.
/// `−∞` when nothing is hit (reference `ground_zmax`).
pub fn ground_zmax(
    shape: &PartShape,
    d: [f32; 2],
    x: f32,
    y: f32,
    carve: Option<(&SpriteAlpha<'_>, f32)>,
) -> f32 {
    let dir = [-d[0], -d[1], 1.0];
    let (ok, t0, t1) = part_cover_raw(shape, [x, y, 0.0], dir);
    let Some((sprite, cutoff)) = carve else {
        return if ok { t1 } else { f32::NEG_INFINITY };
    };
    let mut z = f32::NEG_INFINITY;
    if !ok {
        return z;
    }
    for i in 0..N_CHORD {
        let frac = ((f64::from(i) + 0.5) / f64::from(N_CHORD)) as f32;
        let ti = t0 + (t1 - t0) * frac;
        let px = x + ti * dir[0];
        let py = y + ti * dir[1];
        if carve_ok(sprite, px, py - ti, cutoff) {
            z = np_max(z, ti);
        }
    }
    z
}

/// Conservative ground box `(x0, y0, x1, y1)` relative to the foot of the part's projection
/// along `d` (reference `part_shadow_bbox`; `f64`, floor − 1 / ceil + 2).
pub fn part_shadow_bbox(shape: &PartShape, d: [f32; 2]) -> [i32; 4] {
    let (mn, mx) = part_aabb(shape);
    let (dx, dy) = (f64::from(d[0]), f64::from(d[1]));
    let xs = [
        mn[0] + mn[2] * dx,
        mn[0] + mx[2] * dx,
        mx[0] + mn[2] * dx,
        mx[0] + mx[2] * dx,
    ];
    let ys = [
        mn[1] + mn[2] * dy,
        mn[1] + mx[2] * dy,
        mx[1] + mn[2] * dy,
        mx[1] + mx[2] * dy,
    ];
    let min = |v: &[f64; 4]| v.iter().copied().fold(f64::INFINITY, f64::min);
    let max = |v: &[f64; 4]| v.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    [
        min(&xs).floor() as i32 - 1,
        min(&ys).floor() as i32 - 1,
        max(&xs).ceil() as i32 + 2,
        max(&ys).ceil() as i32 + 2,
    ]
}

/// The asymmetric map region for a view and the tallest receiver height above its foot
/// `h_max` (reference `map_rect`, ADR-0007 §4).
pub fn map_rect(d: [f32; 2], h_max: f64, view: IRect) -> IRect {
    let (dx, dy) = (f64::from(d[0]), f64::from(d[1]));
    let x0 = f64::from(view.x0) + 0f64.min(h_max * dx);
    let x1 = f64::from(view.x1) + 0f64.max(h_max * dx);
    let y0 = f64::from(view.y0) + 0f64.min(h_max * dy);
    let y1 = f64::from(view.y1) + h_max * (1.0 + 0f64.max(dy));
    IRect::new(
        x0.floor() as i32,
        y0.floor() as i32,
        x1.ceil() as i32,
        y1.ceil() as i32,
    )
}

/// One caster instance for the CPU map.
#[derive(Debug, Clone, Copy)]
pub struct CpuCaster<'a> {
    /// Foot (pivot) position, whole world px.
    pub foot: [i32; 2],
    /// Map id written where this caster sets the texel (`1..=0xFFFE`).
    pub group: u16,
    /// Every part; parts with `casts == false` are skipped.
    pub parts: &'a [ProxyPart],
    /// The sprite's alpha, for carved parts.
    pub alpha: SpriteAlpha<'a>,
    /// The proxy's alpha cutoff (a `Silhouette` uses its own).
    pub alpha_cutoff: f32,
}

/// Build options of [`OcclusionMapCpu::build`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapBuild {
    /// Carve parts that are carved (`false`: every part uncarved, connectivity check (d)).
    pub carve: bool,
    /// Round zmax to 1/16 px (the GPU map); `false` keeps the raw `f32`.
    pub quantise: bool,
    /// Sample-point offset from the texel centre (tie perturbation only; `[0, 0]` for the map).
    pub offset: [f32; 2],
}

impl Default for MapBuild {
    fn default() -> Self {
        Self {
            carve: true,
            quantise: true,
            offset: [0.0, 0.0],
        }
    }
}

/// The occlusion map on the CPU: `zq` (quantised or raw), `id`, and the raw zmax.
#[derive(Debug, Clone, PartialEq)]
pub struct OcclusionMapCpu {
    pub rect: IRect,
    pub zq: Vec<f32>,
    pub id: Vec<u16>,
    /// Unquantised zmax, `−∞` where no part covers the texel.
    pub raw: Vec<f32>,
}

/// A map read at a ground point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapSample {
    pub zq: f32,
    pub id: u16,
    pub raw: f32,
    /// `floor(Q)`, the map texel read (also outside the map).
    pub texel: [i64; 2],
    pub in_bounds: bool,
}

impl OcclusionMapCpu {
    /// Rasterises every casting part of every caster, in order (reference `build_map`). A texel
    /// updates only on a strictly larger zmax, so the earlier part keeps ties and its id.
    pub fn build(casters: &[CpuCaster<'_>], d: [f32; 2], rect: IRect, opts: &MapBuild) -> Self {
        let n = rect.width() as usize * rect.height() as usize;
        let mut raw = vec![f32::NEG_INFINITY; n];
        let mut id = vec![0u16; n];
        let w = rect.width() as usize;
        for c in casters {
            for p in c.parts.iter().filter(|p| p.casts) {
                let bb = part_shadow_bbox(&p.shape, d);
                let gx0 = rect.x0.max(c.foot[0] + bb[0]);
                let gy0 = rect.y0.max(c.foot[1] + bb[1]);
                let gx1 = rect.x1.min(c.foot[0] + bb[2]);
                let gy1 = rect.y1.min(c.foot[1] + bb[3]);
                if gx1 <= gx0 || gy1 <= gy0 {
                    continue;
                }
                let carve = (opts.carve && p.is_carved())
                    .then_some((&c.alpha, part_cutoff(p, c.alpha_cutoff)));
                for gy in gy0..gy1 {
                    let y = ((gy as f32 + 0.5) + opts.offset[1]) - c.foot[1] as f32;
                    let row = (gy - rect.y0) as usize * w;
                    for gx in gx0..gx1 {
                        let x = ((gx as f32 + 0.5) + opts.offset[0]) - c.foot[0] as f32;
                        let z = ground_zmax(&p.shape, d, x, y, carve);
                        let i = row + (gx - rect.x0) as usize;
                        if z > raw[i] {
                            raw[i] = z;
                            id[i] = c.group;
                        }
                    }
                }
            }
        }
        let mut zq = vec![0.0f32; n];
        for i in 0..n {
            let z = raw[i];
            if z.is_finite() && z > 0.0 {
                zq[i] = if opts.quantise { quantise_zmax(z) } else { z };
            } else {
                id[i] = 0;
            }
        }
        Self { rect, zq, id, raw }
    }

    /// The texel at `floor(q)`; outside the map `(0, 0, −∞)` (reference `map_lookup`).
    pub fn lookup(&self, q: [f32; 2]) -> MapSample {
        let tx = q[0].floor() as i64;
        let ty = q[1].floor() as i64;
        match self.rect.index(tx, ty) {
            Some(i) => MapSample {
                zq: self.zq[i],
                id: self.id[i],
                raw: self.raw[i],
                texel: [tx, ty],
                in_bounds: true,
            },
            None => MapSample {
                zq: 0.0,
                id: 0,
                raw: f32::NEG_INFINITY,
                texel: [tx, ty],
                in_bounds: false,
            },
        }
    }

    /// The 16-bit depth word of texel `i` (`zq × 16`).
    pub fn zq_bits(&self, i: usize) -> u16 {
        (self.zq[i] * ZMAX_STEPS_PER_PX) as u16
    }
}

/// `clip(floor(z·16 + 0.5), 0, 65535) / 16` (R8).
#[inline]
pub fn quantise_zmax(z: f32) -> f32 {
    np_clip((z * ZMAX_STEPS_PER_PX + 0.5).floor(), 0.0, 65535.0) / ZMAX_STEPS_PER_PX
}

/// Distance (px) of a raw zmax to the nearest 1/16 rounding boundary; `∞` when there is no
/// positive zmax (reference `round_margin`).
pub fn round_margin(raw: f32) -> f32 {
    let ok = raw.is_finite() && raw > 0.0;
    let v = if ok { raw } else { 0.0 } * ZMAX_STEPS_PER_PX;
    let fr = v - v.floor();
    if ok {
        (fr - 0.5).abs() / ZMAX_STEPS_PER_PX
    } else {
        f32::INFINITY
    }
}

/// The ProxyMask ground mask (reference `proxymask_mask`): a texel is cast when some casting
/// part's carved ground zmax is `> bias`. With `bias = 15/32` this equals the Lit ground test
/// on the quantised map except where raw zmax equals the bias exactly.
pub fn proxy_mask(
    casters: &[CpuCaster<'_>],
    d: [f32; 2],
    rect: IRect,
    bias: f32,
    offset: [f32; 2],
) -> Vec<bool> {
    let m = OcclusionMapCpu::build(
        casters,
        d,
        rect,
        &MapBuild {
            carve: true,
            quantise: false,
            offset,
        },
    );
    m.zq.iter().map(|&z| z > bias).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    fn crate_box() -> ProxyPart {
        ProxyPart::new(PartShape::Box {
            min: Vec3::new(-4.0, -3.0, 0.0),
            max: Vec3::new(4.0, 0.0, 6.0),
        })
    }

    #[test]
    fn ground_zmax_uncarved_equals_cover_t1() {
        let p = crate_box();
        let d = [0.5, 0.25];
        // ground point (1, -1): the ray (1 - 0.5t, -1 - 0.25t, t) leaves the box through y = -3 at t = 8
        // or the top at t = 6
        assert_eq!(ground_zmax(&p.shape, d, 1.0, -1.0, None), 6.0);
        assert_eq!(
            ground_zmax(&p.shape, d, 30.0, 30.0, None),
            f32::NEG_INFINITY
        );
    }

    #[test]
    fn carving_takes_largest_opaque_chord_sample() {
        let p = crate_box().carved();
        // 8 x 8 sprite, pivot (4, 8): only the bottom row is opaque
        let mut alpha = vec![0u8; 64];
        for x in 0..8 {
            alpha[7 * 8 + x] = 255;
        }
        let a = SpriteAlpha {
            alpha: &alpha,
            width: 8,
            height: 8,
            pivot: [4, 8],
        };
        let z = ground_zmax(&p.shape, [0.0, 0.0], 0.5, -0.5, Some((&a, 0.03)));
        // vertical light: screen row of sample t is floor(8 - 0.5 - t); only t < 0.5 lands on row 7
        assert_eq!(z, 6.0 * (0.5 / 8.0));
        let all = vec![255u8; 64];
        let a = SpriteAlpha { alpha: &all, ..a };
        let z = ground_zmax(&p.shape, [0.0, 0.0], 0.5, -0.5, Some((&a, 0.03)));
        assert_eq!(z, 6.0 * (7.5 / 8.0));
    }

    #[test]
    fn quantised_ground_test_equals_raw_at_bias_15_32() {
        let bias = 15.0f32 / 32.0;
        let mut z = 0.0f32;
        while z < 2.0 {
            let zq = quantise_zmax(z);
            assert_eq!(zq > bias, z >= bias, "z = {z}");
            z += 1.0 / 512.0;
        }
    }

    #[test]
    fn occlusion_map_earlier_part_keeps_ties() {
        let p = crate_box();
        let parts = [p, p];
        let alpha = [255u8];
        let a = SpriteAlpha {
            alpha: &alpha,
            width: 1,
            height: 1,
            pivot: [0, 0],
        };
        let c1 = CpuCaster {
            foot: [10, 10],
            group: 1,
            parts: &parts,
            alpha: a,
            alpha_cutoff: 0.03,
        };
        let c2 = CpuCaster { group: 2, ..c1 };
        let rect = IRect::new(0, 0, 24, 24);
        let m = OcclusionMapCpu::build(&[c1, c2], [0.0, 0.0], rect, &MapBuild::default());
        let s = m.lookup([10.5, 9.5]);
        assert!(s.in_bounds);
        assert_eq!((s.zq, s.id), (6.0, 1));
        let out = m.lookup([-1.0, 3.0]);
        assert_eq!((out.zq, out.id, out.in_bounds), (0.0, 0, false));
        assert_eq!(out.raw, f32::NEG_INFINITY);
    }

    #[test]
    fn map_rect_is_asymmetric_region() {
        let view = IRect::new(0, 0, 640, 360);
        let r = map_rect([0.5, 0.25], 100.0, view);
        assert_eq!(r, IRect::new(0, 0, 690, 485));
        let r = map_rect([-0.5, -0.25], 100.0, view);
        assert_eq!(r, IRect::new(-50, -25, 640, 460));
    }

    #[test]
    fn round_margin_measures_distance_to_rounding_boundary() {
        assert_eq!(round_margin(1.0), 0.5 / 16.0);
        assert_eq!(round_margin(1.0 + 1.0 / 32.0), 0.0);
        assert_eq!(round_margin(0.0), f32::INFINITY);
        assert_eq!(round_margin(f32::NEG_INFINITY), f32::INFINITY);
    }
}
