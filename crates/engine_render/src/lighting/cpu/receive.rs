//! Receivers: camera-ray reconstruction, the own-part exit, visibility, AO, emissive and the
//! tie flags (reference `raycast_camera`, `reconstruct`, `exit_height`, `light_ground`,
//! `light_sprite`, `emissive_mask`, `save_margins`; ADR-0007 §5 and §10).
//!
//! Every term is evaluated at the art-texel centre. Visibility per directional light:
//! - **Ground** (tiles, flat props): shadowed iff `zq(Q) > bias` (`Q = P`).
//! - **Card** (a texel no part covers): `zq(Q) > H + bias` and the map id is not the receiver's
//!   own group.
//! - **Proxy** (a texel on part `i`): `zq(Q) > max(H, exit) + bias`, where `exit` is the highest
//!   exit of the light ray through the centre of map texel `floor(Q)` from the parts of `i`'s
//!   exit group (a part without a group is its own group).

use glam::{IVec2, Vec2, Vec3};

use super::contact::ContactMaskCpu;
use super::occlusion::{OcclusionMapCpu, round_margin};
use super::shade::{CpuLamp, CpuRig, CpuShadeSettings, ShadeIn, ShadeOut, shade};
use super::shapes::part_interval;
use super::{CARD_NORMAL, TIE_EPS_BAND, TIE_EPS_GEOM_PX, UP, ZMAX_STEPS_PER_PX, np_max, np_min};
use super::{dot3, normalize_guarded};
use crate::lighting::components::SpriteEmissive;
use crate::lighting::proxy::{ExitGroup, ProxyPart};
use engine_core::world_space::shadow_ground_point;

/// Camera rays run along `+Y` and up: `(sx, sy + t, t)`.
const CAMERA_DIR: [f32; 3] = [0.0, 1.0, 1.0];

/// Per part, the indices of the parts sharing its exit group (receiver-only parts included); a
/// part without a group is alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitSets {
    sets: Vec<Vec<u8>>,
}

impl ExitSets {
    pub fn new(parts: &[ProxyPart]) -> Self {
        let sets = parts
            .iter()
            .enumerate()
            .map(|(i, p)| match p.exit_group {
                None => vec![i as u8],
                Some(g) => parts
                    .iter()
                    .enumerate()
                    .filter(|(_, q)| q.exit_group == Some(g))
                    .map(|(j, _)| j as u8)
                    .collect(),
            })
            .collect();
        Self { sets }
    }

    /// The exit set of `part`.
    pub fn of(&self, part: u8) -> &[u8] {
        &self.sets[part as usize]
    }
}

/// A receiver texel's reconstructed height, own part (`None` = card) and part normal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reconstruction {
    pub h: f32,
    pub part: Option<u8>,
    pub normal: [f32; 3],
}

/// Front-most part hit by the camera ray of screen point `(sx, sy)` relative to the foot, over
/// `subset` in order: `(t1, part, n1)` of the largest exit `t1 >= max(t0, 0)` (an equal later
/// exit keeps the earlier part). Carving is not applied (reference `raycast_camera`).
pub fn raycast_camera(
    parts: &[ProxyPart],
    subset: impl IntoIterator<Item = u8>,
    sx: f32,
    sy: f32,
) -> Option<(f32, u8, [f32; 3])> {
    let mut best = f32::NEG_INFINITY;
    let mut hit = None;
    for i in subset {
        let iv = part_interval(&parts[i as usize].shape, [sx, sy, 0.0], CAMERA_DIR);
        if iv.hit && iv.t1 >= np_max(iv.t0, 0.0) && iv.t1 > best {
            best = iv.t1;
            hit = Some((iv.t1, i, iv.n1));
        }
    }
    hit
}

/// Reconstruction of a receiver texel (reference `reconstruct`).
///
/// `ground` receivers have `H = 0` and no part. Otherwise the camera ray picks the part; with a
/// receiver mask (`mask = Some((inside, group))`) inside texels cast against the group's parts
/// first and then all parts, outside texels against the other parts only. A miss is a card
/// texel with `H = max(0, −sy)`. A mask group holding no part or every part is rejected by
/// `LightProxy::validate` (the reference raises on it); what this function returns for one
/// (all parts for inside texels, the card for outside ones) is not reference-defined.
pub fn reconstruct(
    parts: &[ProxyPart],
    ground: bool,
    mask: Option<(bool, ExitGroup)>,
    sx: f32,
    sy: f32,
) -> Reconstruction {
    let card = Reconstruction {
        h: np_max(0.0, 0.0 - sy),
        part: None,
        normal: [0.0; 3],
    };
    if ground {
        return Reconstruction { h: 0.0, ..card };
    }
    if parts.is_empty() {
        return card;
    }
    let all = || 0..parts.len() as u8;
    let found = match mask {
        None => raycast_camera(parts, all(), sx, sy),
        Some((true, g)) => raycast_camera(
            parts,
            all().filter(|&j| parts[j as usize].exit_group == Some(g)),
            sx,
            sy,
        )
        .or_else(|| raycast_camera(parts, all(), sx, sy)),
        Some((false, g)) => raycast_camera(
            parts,
            all().filter(|&j| parts[j as usize].exit_group != Some(g)),
            sx,
            sy,
        ),
    };
    match found {
        Some((t, part, n)) => Reconstruction {
            h: t,
            part: Some(part),
            normal: n,
        },
        None => card,
    }
}

/// Highest exit of the light ray through the centre of map texel `q` from the parts of `set`
/// (`−∞` when none is crossed); the ray is `((q + 0.5) − foot, 0) + t·(−d, 1)` (reference
/// `exit_height`).
pub fn exit_height(
    parts: &[ProxyPart],
    set: &[u8],
    q: [i64; 2],
    foot: [i32; 2],
    d: [f32; 2],
) -> f32 {
    let o = [
        (q[0] as f32 + 0.5) - foot[0] as f32,
        (q[1] as f32 + 0.5) - foot[1] as f32,
        0.0,
    ];
    let dir = [-d[0], -d[1], 1.0];
    let mut ex = f32::NEG_INFINITY;
    for &j in set {
        let iv = part_interval(&parts[j as usize].shape, o, dir);
        if iv.hit && iv.t1 >= np_max(iv.t0, 0.0) {
            ex = np_max(ex, iv.t1);
        }
    }
    ex
}

/// Per-texel decision margins and tie flags (ADR-0007 §10).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TexelMargins {
    /// Depth margin (px): ground `|raw − bias|`; sprites `|zq − threshold|`, or the raw zmax's
    /// distance to its 1/16 rounding boundary when one step can flip the test; the minimum over
    /// lights.
    pub geom: f32,
    /// The decision flips under a ±2^-10 px move of the map's sample points, or `Q` / the AO
    /// row lies within 2^-10 px of a texel edge whose neighbour decides differently.
    pub geom_flip: bool,
    pub band: f32,
    pub lamp: f32,
    pub ao: f32,
    pub encode: f32,
    /// The camera-ray part or hit changes when the texel centre moves by ±2^-10 px (an
    /// addition to the approved scope's tie list).
    pub reconstruction: bool,
}

impl TexelMargins {
    /// Tie categories as bits: 1 depth margin, 2 flip/edge, 4 sun band, 8 lamp band, 16 AO band,
    /// 32 encode, 64 reconstruction.
    pub fn tie_code(&self) -> u8 {
        u8::from(self.geom.abs() < TIE_EPS_GEOM_PX)
            | u8::from(self.geom_flip) << 1
            | u8::from(self.band < TIE_EPS_BAND) << 2
            | u8::from(self.lamp < TIE_EPS_BAND) << 3
            | u8::from(self.ao < TIE_EPS_BAND) << 4
            | u8::from(self.encode < TIE_EPS_BAND) << 5
            | u8::from(self.reconstruction) << 6
    }

    pub fn is_tie(&self) -> bool {
        self.tie_code() != 0
    }
}

/// One lit receiver texel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LitTexel {
    /// Grid texel (ground) or sprite texel (sprites).
    pub col: u32,
    pub row: u32,
    pub h: f32,
    pub part: Option<u8>,
    /// Shading normal.
    pub normal: [f32; 3],
    /// Bit `k`: rig light `k` is shadowed.
    pub shadowed: u8,
    /// Bit `k`: light `k`'s `Q` fell outside its map.
    pub q_outside: u8,
    pub ao_contact: bool,
    pub emissive_rect: bool,
    pub shade: ShadeOut,
    pub margins: TexelMargins,
}

/// Everything one frame's receivers read.
#[derive(Debug, Clone, Copy)]
pub struct LitFrameCpu<'a> {
    pub rig: &'a CpuRig,
    /// One map per rig light (`None`: unshadowed light).
    pub maps: &'a [Option<&'a OcclusionMapCpu>],
    /// Per rig light, maps built with the sample points moved by (+e, 0), (−e, 0), (0, +e),
    /// (0, −e), `e = 2^-10` (tie flags only; empty = no perturbation ties).
    pub perturbed: &'a [&'a [OcclusionMapCpu]],
    pub contact: &'a ContactMaskCpu,
    pub lamps: &'a [CpuLamp],
    pub settings: &'a CpuShadeSettings,
}

impl LitFrameCpu<'_> {
    fn map(&self, k: usize) -> Option<&OcclusionMapCpu> {
        self.maps.get(k).copied().flatten()
    }

    fn perturbed(&self, k: usize) -> &[OcclusionMapCpu] {
        self.perturbed.get(k).copied().unwrap_or(&[])
    }
}

/// Self-lit texels of a sprite: the component and the unit-luma tint decoded from its bytes.
#[derive(Debug, Clone, Copy)]
pub struct CpuEmissive<'a> {
    pub emissive: &'a SpriteEmissive,
    pub tint_unit: Option<[f32; 3]>,
}

/// How a sprite receives (ADR-0007 §5): `Ground` for flat props, `Proxy` otherwise (with no
/// parts every texel is a card).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiverMode {
    Ground,
    Proxy,
}

/// A receiver mask sampled at the receiver's own texels (`inside[row × width + col]`).
#[derive(Debug, Clone, Copy)]
pub struct ReceiverMaskCpu<'a> {
    pub inside: &'a [bool],
    pub group: ExitGroup,
}

/// A sprite receiver (identity transform, one texel per world px).
#[derive(Debug, Clone, Copy)]
pub struct SpriteReceiver<'a> {
    pub foot: [i32; 2],
    /// Pivot in sprite texels.
    pub pivot: [i32; 2],
    pub width: u32,
    pub height: u32,
    /// The receiver's map id (its own group for the card rule).
    pub group: u16,
    pub mode: ReceiverMode,
    pub parts: &'a [ProxyPart],
    pub exits: &'a ExitSets,
    pub mask: Option<ReceiverMaskCpu<'a>>,
    pub normal_strength: f32,
    /// `LightProxy::wrap`, or `LightingSettings::wrap` for a sprite without a proxy.
    pub wrap: f32,
    pub readability_floor: f32,
    pub emissive: Option<CpuEmissive<'a>>,
}

/// Ground receivers over `grid` (reference `light_ground`): `P` = texel centre, `H = 0`,
/// `N` = up, relative mode, the settings' ground wrap. Row-major.
pub fn light_ground(albedo: &[[u8; 3]], grid: super::IRect, f: &LitFrameCpu<'_>) -> Vec<LitTexel> {
    let s = f.settings;
    let bias = s.shadow_bias_px;
    let nl = f.rig.lights.len();
    let mut out = Vec::with_capacity(albedo.len());
    let mut vis = vec![1.0f32; nl];
    for y in grid.y0..grid.y1 {
        for x in grid.x0..grid.x1 {
            let i = ((y - grid.y0) as u32 * grid.width() + (x - grid.x0) as u32) as usize;
            let p = [x as f32 + 0.5, y as f32 + 0.5, 0.0];
            let mut gm = f32::INFINITY;
            let mut flip = false;
            let mut shadowed = 0u8;
            let mut q_outside = 0u8;
            for (k, v) in vis.iter_mut().enumerate() {
                *v = 1.0;
                let Some(m) = f.map(k) else { continue };
                let smp = m.lookup([p[0], p[1]]);
                let sh = smp.zq > 0.0 + bias;
                if sh {
                    *v = 0.0;
                    shadowed |= 1 << k;
                }
                if !smp.in_bounds {
                    q_outside |= 1 << k;
                }
                let g = if smp.raw.is_finite() {
                    (smp.raw - bias).abs()
                } else {
                    f32::INFINITY
                };
                gm = np_min(gm, g);
                for pm in f.perturbed(k) {
                    flip |= (pm.lookup([p[0], p[1]]).zq > bias) != sh;
                }
            }
            let ao_contact = f.contact.get(i64::from(x), i64::from(y)).unwrap_or(false);
            let sh = shade(
                &ShadeIn {
                    albedo: albedo[i],
                    n: UP,
                    p,
                    h: 0.0,
                    vis: &vis,
                    ao_contact,
                    wrap: s.ground_wrap,
                    emissive: 0.0,
                    floor: 0.0,
                    relative: true,
                    tint_unit: None,
                },
                f.rig,
                f.lamps,
                s,
            );
            out.push(LitTexel {
                col: (x - grid.x0) as u32,
                row: (y - grid.y0) as u32,
                h: 0.0,
                part: None,
                normal: UP,
                shadowed,
                q_outside,
                ao_contact,
                emissive_rect: false,
                margins: TexelMargins {
                    geom: gm,
                    geom_flip: flip,
                    band: sh.band_margin,
                    lamp: sh.lamp_margin,
                    ao: sh.ao_margin,
                    encode: sh.encode_margin,
                    reconstruction: false,
                },
                shade: sh,
            });
        }
    }
    out
}

/// Whether the reconstruction's part changes under a ±2^-10 px move of the texel centre.
pub fn reconstruction_tie(
    parts: &[ProxyPart],
    ground: bool,
    mask: Option<(bool, ExitGroup)>,
    sx: f32,
    sy: f32,
) -> bool {
    if ground || parts.is_empty() {
        return false;
    }
    let p0 = reconstruct(parts, ground, mask, sx, sy).part;
    let e = TIE_EPS_GEOM_PX;
    [(e, 0.0), (-e, 0.0), (0.0, e), (0.0, -e)]
        .iter()
        .any(|&(dx, dy)| reconstruct(parts, ground, mask, sx + dx, sy + dy).part != p0)
}

/// Sprite receivers: every texel with alpha > 0, row-major (reference `light_sprite`).
pub fn light_sprite(r: &SpriteReceiver<'_>, rgba: &[u8], f: &LitFrameCpu<'_>) -> Vec<LitTexel> {
    let s = f.settings;
    let bias = s.shadow_bias_px;
    let eps = TIE_EPS_GEOM_PX;
    let step = 1.0 / ZMAX_STEPS_PER_PX;
    let ground = r.mode == ReceiverMode::Ground;
    let nb = if ground { UP } else { CARD_NORMAL };
    let ns = r.normal_strength;
    let w_keep = (1.0 - f64::from(ns)) as f32;
    let nl = f.rig.lights.len();
    let emis_value = r
        .emissive
        .map(|e| (f64::from(e.emissive.strength) * f64::from(f.rig.lamp_scale) * 1.0) as f32);
    let mut out = Vec::new();
    let mut vis = vec![1.0f32; nl];
    for row in 0..r.height {
        for col in 0..r.width {
            let ti = (row * r.width + col) as usize;
            if rgba[ti * 4 + 3] == 0 {
                continue;
            }
            let sx = (col as f32 + 0.5) - r.pivot[0] as f32;
            let sy = (row as f32 + 0.5) - r.pivot[1] as f32;
            let mask = r.mask.map(|m| (m.inside[ti], m.group));
            let rec = reconstruct(r.parts, ground, mask, sx, sy);
            let hit = rec.part.is_some();
            let h = rec.h;
            let n = if hit && ns > 0.0 {
                let m = [
                    nb[0] * w_keep + rec.normal[0] * ns,
                    nb[1] * w_keep + rec.normal[1] * ns,
                    nb[2] * w_keep + rec.normal[2] * ns,
                ];
                normalize_guarded(m, 1e-9)
            } else {
                nb
            };
            let p = [r.foot[0] as f32 + sx, r.foot[1] as f32 + (sy + h), h];
            let card = !hit;
            let decide = |zq: f32, id: u16, thr: f32| {
                if ground {
                    zq > thr
                } else if card {
                    zq > thr && id != r.group
                } else {
                    zq > thr
                }
            };
            let thr_of = |q: [i64; 2], d: [f32; 2]| -> f32 {
                if ground {
                    return 0.0 + bias;
                }
                match rec.part {
                    None => h + bias,
                    Some(i) => np_max(h, exit_height(r.parts, r.exits.of(i), q, r.foot, d)) + bias,
                }
            };
            let mut gm = f32::INFINITY;
            let mut flip = false;
            let mut shadowed = 0u8;
            let mut q_outside = 0u8;
            for (k, v) in vis.iter_mut().enumerate() {
                *v = 1.0;
                let Some(m) = f.map(k) else { continue };
                let d = f.rig.lights[k].d;
                let q = shadow_ground_point(Vec3::from_array(p), Vec2::from_array(d)).to_array();
                let smp = m.lookup(q);
                if !smp.in_bounds {
                    q_outside |= 1 << k;
                }
                let thr = thr_of(smp.texel, d);
                let sh = decide(smp.zq, smp.id, thr);
                if sh {
                    *v = 0.0;
                    shadowed |= 1 << k;
                }
                let m1 = if smp.zq > 0.0 {
                    (smp.zq - thr).abs()
                } else {
                    f32::INFINITY
                };
                let g = if m1 <= step + eps {
                    np_min(m1, round_margin(smp.raw))
                } else {
                    m1
                };
                gm = np_min(gm, g);
                // floor(Q) edges: a tie only if the neighbour across the edge decides differently
                for ax in 0..2 {
                    let fr = q[ax] - q[ax].round_ties_even();
                    if fr.abs() < eps {
                        let nudge = if fr >= 0.0 { -2.0 * eps } else { 2.0 * eps };
                        let mut q2 = q;
                        q2[ax] = q[ax].round_ties_even() + nudge;
                        let s2 = m.lookup(q2);
                        if decide(s2.zq, s2.id, thr_of(s2.texel, d)) != sh {
                            flip = true;
                        }
                    }
                }
                for pm in f.perturbed(k) {
                    let s3 = pm.lookup(q);
                    if decide(s3.zq, s3.id, thr) != sh {
                        flip = true;
                    }
                }
            }
            let gx = p[0].floor() as i64;
            let gy = p[1].floor() as i64;
            let ao_here = f.contact.get(gx, gy);
            let ao_contact = ao_here.unwrap_or(false);
            let fpy = p[1] - p[1].round_ties_even();
            if fpy.abs() < eps && ao_here.is_some() {
                let ry = p[1].round_ties_even();
                let g2y = (if fpy >= 0.0 { ry - 0.5 } else { ry + 0.5 }).floor() as i64;
                if let Some(v2) = f.contact.get(gx, g2y)
                    && v2 != ao_contact
                {
                    flip = true;
                }
            }
            let emissive_rect = r.emissive.is_some_and(|e| {
                e.emissive
                    .contains_texel(IVec2::new(col as i32 - r.pivot[0], row as i32 - r.pivot[1]))
            });
            let emissive = if emissive_rect {
                emis_value.unwrap_or(0.0)
            } else {
                0.0
            };
            let albedo = [rgba[ti * 4], rgba[ti * 4 + 1], rgba[ti * 4 + 2]];
            let sh = shade(
                &ShadeIn {
                    albedo,
                    n,
                    p,
                    h,
                    vis: &vis,
                    ao_contact,
                    wrap: r.wrap,
                    emissive,
                    floor: r.readability_floor,
                    relative: true,
                    tint_unit: r.emissive.and_then(|e| e.tint_unit),
                },
                f.rig,
                f.lamps,
                s,
            );
            out.push(LitTexel {
                col,
                row,
                h,
                part: rec.part,
                normal: n,
                shadowed,
                q_outside,
                ao_contact,
                emissive_rect,
                margins: TexelMargins {
                    geom: gm,
                    geom_flip: flip,
                    band: sh.band_margin,
                    lamp: sh.lamp_margin,
                    ao: sh.ao_margin,
                    encode: sh.encode_margin,
                    reconstruction: reconstruction_tie(r.parts, ground, mask, sx, sy),
                },
                shade: sh,
            });
        }
    }
    out
}

/// `true` when `n` is unit length within `f32` rounding (debug aid for callers building
/// normals).
pub fn is_unit(n: [f32; 3]) -> bool {
    (dot3(n, n) - 1.0).abs() < 1e-5
}

#[cfg(test)]
mod tests {
    use super::super::IRect;
    use super::super::contact::ContactMaskCpu;
    use super::super::occlusion::{CpuCaster, MapBuild, SpriteAlpha};
    use super::super::shade::{CpuDirectional, CpuReference, CpuSky};
    use super::*;
    use crate::lighting::proxy::PartShape;

    fn rig(reference: bool) -> CpuRig {
        let l = CpuDirectional {
            l: [-0.4, -0.1, 0.91],
            d: [0.44, 0.11],
            ci: [0.6, 0.6, 0.6],
        };
        let sky = CpuSky {
            sky: [0.3, 0.3, 0.4],
            bounce: [0.2, 0.2, 0.2],
        };
        CpuRig {
            lights: vec![l],
            sky,
            lamp_scale: 0.0,
            exposure: 1.0,
            is_reference: reference,
            reference: CpuReference {
                lights: vec![l],
                sky,
            },
        }
    }

    fn post() -> ProxyPart {
        ProxyPart::new(PartShape::Box {
            min: Vec3::new(-3.0, -4.0, 0.0),
            max: Vec3::new(3.0, 0.0, 20.0),
        })
        .in_exit_group(ExitGroup(0))
    }

    fn cap() -> ProxyPart {
        ProxyPart::new(PartShape::Box {
            min: Vec3::new(-6.0, -6.0, 20.0),
            max: Vec3::new(6.0, 2.0, 24.0),
        })
        .in_exit_group(ExitGroup(0))
    }

    #[test]
    fn exit_sets_default_to_own_part_and_include_receiver_only_parts() {
        let parts = [
            post(),
            ProxyPart::new(PartShape::Box {
                min: Vec3::ZERO,
                max: Vec3::ONE,
            }),
            cap().receiver_only(),
        ];
        let e = ExitSets::new(&parts);
        assert_eq!(e.of(0), &[0, 2]);
        assert_eq!(e.of(1), &[1]);
        assert_eq!(e.of(2), &[0, 2]);
    }

    #[test]
    fn receiver_mask_reconstructs_on_group_first_cpu() {
        // part 0 (group 1) behind part 1 (group 0): the camera ray hits part 1 first
        let back = ProxyPart::new(PartShape::Box {
            min: Vec3::new(-2.0, -10.0, 0.0),
            max: Vec3::new(2.0, -8.0, 30.0),
        })
        .in_exit_group(ExitGroup(1));
        let front = ProxyPart::new(PartShape::Box {
            min: Vec3::new(-6.0, -4.0, 0.0),
            max: Vec3::new(6.0, 0.0, 30.0),
        })
        .in_exit_group(ExitGroup(0));
        let parts = [back, front];
        let (sx, sy) = (0.5, -20.5);
        assert_eq!(reconstruct(&parts, false, None, sx, sy).part, Some(1));
        assert_eq!(
            reconstruct(&parts, false, Some((true, ExitGroup(1))), sx, sy).part,
            Some(0)
        );
        // outside the mask only the other parts count; inside, a miss on the group falls back
        assert_eq!(
            reconstruct(&parts, false, Some((false, ExitGroup(0))), sx, sy).part,
            Some(0)
        );
        assert_eq!(
            reconstruct(&parts, false, Some((true, ExitGroup(1))), 4.5, sy).part,
            Some(1)
        );
        // a miss outside the mask is a card texel
        let rec = reconstruct(&parts, false, Some((false, ExitGroup(1))), 9.5, sy);
        assert_eq!((rec.part, rec.h), (None, 20.5));
    }

    fn receiver<'a>(parts: &'a [ProxyPart], exits: &'a ExitSets, group: u16) -> SpriteReceiver<'a> {
        SpriteReceiver {
            foot: [50, 60],
            pivot: [20, 36],
            width: 40,
            height: 40,
            group,
            mode: ReceiverMode::Proxy,
            parts,
            exits,
            mask: None,
            normal_strength: 0.0,
            wrap: 0.5,
            readability_floor: 0.0,
            emissive: None,
        }
    }

    /// Lights `recv` with `casters` cast into one map (opaque 40 x 40 art, pivot (20, 36)).
    fn light(
        recv: &SpriteReceiver<'_>,
        cast_parts: &[ProxyPart],
        cast_group: u16,
        r: &CpuRig,
    ) -> Vec<LitTexel> {
        let rgba = vec![255u8; 40 * 40 * 4];
        let alpha = vec![255u8; 40 * 40];
        let caster = CpuCaster {
            foot: [50, 60],
            group: cast_group,
            parts: cast_parts,
            alpha: SpriteAlpha {
                alpha: &alpha,
                width: 40,
                height: 40,
                pivot: [20, 36],
            },
            alpha_cutoff: 0.03,
        };
        let rect = IRect::new(0, 0, 120, 120);
        let map = OcclusionMapCpu::build(&[caster], r.lights[0].d, rect, &MapBuild::default());
        let contact = ContactMaskCpu::new(&[], rect);
        let settings = CpuShadeSettings::default();
        let maps = [Some(&map)];
        let f = LitFrameCpu {
            rig: r,
            maps: &maps,
            perturbed: &[],
            contact: &contact,
            lamps: &[],
            settings: &settings,
        };
        light_sprite(recv, &rgba, &f)
    }

    #[test]
    fn exit_group_shares_exit_cpu() {
        // texels on the post under the cap: the cap shadows them unless the exit runs through
        // the whole group
        let shared_parts = [post(), cap()];
        let mut lone_parts = shared_parts;
        lone_parts[0].exit_group = None;
        lone_parts[1].exit_group = None;
        let shared = ExitSets::new(&shared_parts);
        let lone = ExitSets::new(&lone_parts);
        let r = rig(false);
        let a = light(&receiver(&shared_parts, &shared, 1), &shared_parts, 1, &r);
        let b = light(&receiver(&lone_parts, &lone, 1), &lone_parts, 1, &r);
        let on_post = |v: &[LitTexel]| {
            v.iter()
                .filter(|t| t.part == Some(0) && t.h > 10.0 && t.h < 19.0 && t.shadowed & 1 != 0)
                .count()
        };
        assert_eq!(on_post(&a), 0, "the group's exit hides the cap");
        assert!(
            on_post(&b) > 0,
            "strict own-part rule: the cap shadows the post"
        );
    }

    #[test]
    fn own_part_never_self_shadows_cpu() {
        let parts = [post()];
        let exits = ExitSets::new(&parts);
        let lit = light(&receiver(&parts, &exits, 1), &parts, 1, &rig(true));
        let on_part: Vec<_> = lit.iter().filter(|t| t.part.is_some()).collect();
        assert!(!on_part.is_empty());
        assert!(
            on_part
                .iter()
                .all(|t| t.shadowed == 0 && t.shade.passthrough)
        );
    }

    #[test]
    fn card_fallback_ignores_own_group_id() {
        let parts = [post(), cap()];
        let no_parts: [ProxyPart; 0] = [];
        let exits = ExitSets::new(&no_parts);
        let r = rig(false);
        let own = light(&receiver(&no_parts, &exits, 7), &parts, 7, &r);
        let other = light(&receiver(&no_parts, &exits, 8), &parts, 7, &r);
        assert!(own.iter().all(|t| t.part.is_none() && t.shadowed == 0));
        assert!(other.iter().any(|t| t.shadowed != 0));
    }

    #[test]
    fn texel_margins_tie_code_bits() {
        let m = TexelMargins {
            geom: f32::INFINITY,
            geom_flip: false,
            band: 1.0,
            lamp: f32::INFINITY,
            ao: f32::INFINITY,
            encode: 0.4,
            reconstruction: false,
        };
        assert!(!m.is_tie());
        assert_eq!(TexelMargins { encode: 1e-5, ..m }.tie_code(), 32);
        assert_eq!(TexelMargins { geom: -1e-4, ..m }.tie_code(), 1);
        assert_eq!(
            TexelMargins {
                reconstruction: true,
                ..m
            }
            .tie_code(),
            64
        );
        assert!(is_unit(CARD_NORMAL));
    }
}
