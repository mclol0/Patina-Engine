//! The screen-fit check (ADR-0007 §4.2; L2a addendum §2.1, §2.2, §2.7), as the L0 reference
//! `lighting_proxies.screen_fit` defines it. Projected with `(X, Y − H)` on the sprite grid:
//!
//! - `a` = opaque art (`alpha > 8`); `U` = raw coverage of the uncarved parts, `Cr` of the
//!   carved parts (all parts, receiver-only ones included).
//! - **(i)** the bbox of `U ∪ (Cr ∧ a)` is within ±2 world px of the opaque bbox, per edge.
//! - **(ii)** `U ∧ ¬a` ≤ 1 % of the opaque px; it applies iff some part is uncarved.
//! - **(iii)** `a ∧ ¬(U ∪ Cr)` ≤ 10 % of the opaque px, on **every** caster, with raw coverage.
//! - **attachment** some casting part touches the ground, the largest ground front `|y| ≤ 0.5`,
//!   and the raw coverage ends at or above the foot row. An `attachment_exception` excuses only
//!   the 0.5 tolerance, never a part below the foot.
//! - **(iv)** buildings: the first gable's projected rows within ±2 rows of the author's rows.
//!
//! The report keeps the reference's keys and its rounding (`fraction` to 5 decimals,
//! `max_front_y` to 3, rows to 2, half to even on the exact binary value), so it compares with an
//! L0 `screenfit.json` key for key.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::project::screen_masks;
use crate::rows::{Gable, GableRows, gable_rows};
use crate::sidecar::{ArtRows, Class, Object, PartDesc, SidecarError};
use crate::sprite::{Sprite, mask_bbox};
use engine_render::lighting::ProxyPart;

/// (i) and (iv) tolerance in world px.
pub const EDGE_LIMIT_PX: f64 = 2.0;
/// (ii) limit as a fraction of the opaque px.
pub const OUTSIDE_LIMIT: f64 = 0.01;
/// (iii) limit as a fraction of the opaque px.
pub const UNCOVERED_LIMIT: f64 = 0.10;
/// Attachment front tolerance in world px.
pub const FRONT_LIMIT_PX: f64 = 0.5;

/// Python's `round(x, ndigits)` for `f64`: the exact binary value rounded half to even at
/// `ndigits` decimals, then correctly rounded back to `f64` (CPython `double_round`). Exact for
/// `|x| < 2^53 / 10^ndigits` and `ndigits <= 22`.
pub fn py_round(x: f64, ndigits: u32) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    let bits = x.to_bits();
    let neg = bits >> 63 == 1;
    let exp = ((bits >> 52) & 0x7ff) as i32;
    let frac = bits & ((1u64 << 52) - 1);
    let (m, e) = if exp == 0 {
        (frac, -1074)
    } else {
        (frac | (1u64 << 52), exp - 1075)
    };
    if e >= 0 {
        return x;
    }
    let p = 10u128.pow(ndigits);
    let n = u128::from(m) * p;
    let shift = (-e) as u32;
    let q = if shift >= 127 {
        0
    } else {
        let q = n >> shift;
        let r = n & ((1u128 << shift) - 1);
        let half = 1u128 << (shift - 1);
        if r > half || (r == half && q & 1 == 1) {
            q + 1
        } else {
            q
        }
    };
    let v = q as f64 / p as f64;
    if neg { -v } else { v }
}

/// (i): projected bbox against the opaque bbox, `[left, top, right, bottom]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BboxCheck {
    pub art_bbox_ltrb: [i32; 4],
    /// Bbox of `U ∪ (Cr ∧ a)`; `None` when it is empty.
    pub proxy_bbox_ltrb: Option<[i32; 4]>,
    /// Bbox of `U ∪ Cr`.
    pub raw_proxy_bbox_ltrb: Option<[i32; 4]>,
    pub edge_diffs: Option<[i32; 4]>,
    pub max_abs: Option<i32>,
    pub limit: f64,
    pub pass: bool,
}

/// (ii): uncarved proxy px outside the art.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutsideCheck {
    pub applies: bool,
    pub uncarved_px_outside_art: u32,
    pub fraction: f64,
    pub limit: f64,
    pub pass: bool,
}

/// (iii): opaque art px under no part (raw coverage).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UncoveredCheck {
    pub applies: bool,
    pub carved_parts: u32,
    #[serde(rename = "art_px_covered_by_no_part")]
    pub uncovered_px: u32,
    pub fraction: f64,
    pub limit: f64,
    pub note: String,
    pub pass: bool,
}

/// The attachment rule (ADR-0007 §4.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attachment {
    pub ground_casting_parts: u32,
    /// The largest ground front, rounded to 3 decimals.
    pub max_front_y: Option<f64>,
    /// Exclusive bottom row of the raw coverage.
    pub raw_lowest_row: Option<i32>,
    pub foot_row: i32,
    pub pass: bool,
    /// The object's exception, echoed when it excused the front tolerance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exception: Option<String>,
}

/// One building row: the author's row, the proxy's projected row and their difference.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RowCheck {
    pub art: i32,
    pub proxy: f64,
    pub diff: f64,
    pub how: String,
}

/// The four rows of (iv).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rows4 {
    pub wall_base: RowCheck,
    pub eave: RowCheck,
    pub apex: RowCheck,
    pub back_ridge: RowCheck,
}

/// (iv): building rows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RowsCheck {
    pub rows: Rows4,
    pub limit: f64,
    pub pass: bool,
}

/// One object's screen-fit report (the reference's `screen_fit` dict).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScreenFit {
    pub opaque_px: u32,
    pub pivot_px: [i32; 2],
    pub art_bbox: [i32; 4],
    pub caster: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub i_bbox: Option<BboxCheck>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ii_outside: Option<OutsideCheck>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iii_uncovered: Option<UncoveredCheck>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment: Option<Attachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iv_building_rows: Option<RowsCheck>,
    pub pass: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl ScreenFit {
    /// Names of the failed checks, in report order.
    pub fn failed_checks(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.i_bbox.as_ref().is_some_and(|c| !c.pass) {
            out.push("(i) bbox");
        }
        if self.ii_outside.as_ref().is_some_and(|c| !c.pass) {
            out.push("(ii) outside");
        }
        if self.iii_uncovered.as_ref().is_some_and(|c| !c.pass) {
            out.push("(iii) uncovered");
        }
        if self.attachment.as_ref().is_some_and(|c| !c.pass) {
            out.push("attachment");
        }
        if self.iv_building_rows.as_ref().is_some_and(|c| !c.pass) {
            out.push("(iv) rows");
        }
        out
    }
}

/// What the check needs beyond the image.
#[derive(Debug, Clone, Copy)]
pub struct FitInput<'a> {
    pub parts: &'a [PartDesc],
    pub class: Class,
    pub art_rows: Option<&'a ArtRows>,
    pub attachment_exception: Option<&'a str>,
    /// The foot in image texels.
    pub pivot: [i32; 2],
    /// World px per texel.
    pub texel_scale: f64,
}

impl<'a> FitInput<'a> {
    /// The inputs an object carries, with its `pivot_px`.
    pub fn of(obj: &'a Object) -> Self {
        Self {
            parts: &obj.proxy,
            class: obj.class,
            art_rows: obj.art_rows.as_ref(),
            attachment_exception: obj.attachment_exception.as_deref(),
            pivot: obj.pivot_px,
            texel_scale: obj.texel_scale,
        }
    }
}

/// Why the check could not run (input errors, CLI exit 2).
#[derive(Debug, Clone, PartialEq)]
pub enum FitError {
    /// The image has no opaque texel.
    NoOpaqueTexel,
    /// A building needs a gable part for (iv).
    BuildingWithoutGable,
    /// A building needs `art_rows` for (iv).
    BuildingWithoutRows,
    /// `texel_scale` is not finite and positive.
    BadTexelScale(f64),
    /// The parts do not convert.
    Sidecar(SidecarError),
}

impl fmt::Display for FitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoOpaqueTexel => write!(f, "the image has no opaque (alpha > 8) texel"),
            Self::BuildingWithoutGable => write!(f, "a building needs a gable part for check (iv)"),
            Self::BuildingWithoutRows => write!(f, "a building needs art_rows for check (iv)"),
            Self::BadTexelScale(s) => write!(f, "texel_scale {s} must be finite and > 0"),
            Self::Sidecar(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for FitError {}

fn ltrb(r: engine_render::lighting::cpu::IRect) -> [i32; 4] {
    [r.x0, r.y0, r.x1, r.y1]
}

/// The engine parts for projection, without the part cap (the report is still made for an
/// object over the cap; the cap is its own failure).
fn engine_parts(parts: &[PartDesc]) -> Vec<ProxyPart> {
    parts
        .iter()
        .map(|p| {
            let fl = p.flags();
            ProxyPart {
                shape: p.shape(),
                carve: fl.carve,
                casts: fl.casts,
                exit_group: None,
            }
        })
        .collect()
}

/// Runs (i)-(iv) and attachment on `sprite` (already cropped when the object crops).
pub fn screen_fit(sprite: &Sprite, input: &FitInput<'_>) -> Result<ScreenFit, FitError> {
    let s = input.texel_scale;
    if !(s.is_finite() && s > 0.0) {
        return Err(FitError::BadTexelScale(s));
    }
    let (w, h) = (sprite.width, sprite.height);
    let a = sprite.opaque_mask();
    let n_op = a.iter().filter(|&&v| v).count() as u32;
    let ab = mask_bbox(&a, w, h).ok_or(FitError::NoOpaqueTexel)?;
    let mut res = ScreenFit {
        opaque_px: n_op,
        pivot_px: input.pivot,
        art_bbox: ltrb(ab),
        caster: false,
        i_bbox: None,
        ii_outside: None,
        iii_uncovered: None,
        attachment: None,
        iv_building_rows: None,
        pass: true,
        note: None,
    };
    if input.parts.is_empty() {
        res.note = Some("flat object: no caster, contact occlusion only (scope 4.2 'Flat')".into());
        return Ok(res);
    }
    res.caster = true;
    let parts = engine_parts(input.parts);
    let masks = screen_masks(&parts, w, h, input.pivot, s as f32);
    let carved: Vec<bool> = input.parts.iter().map(PartDesc::is_carved).collect();
    let n = (w * h) as usize;
    let mut u = vec![false; n];
    let mut cr = vec![false; n];
    for (m, &c) in masks.parts.iter().zip(&carved) {
        let dst = if c { &mut cr } else { &mut u };
        for (d, &v) in dst.iter_mut().zip(m) {
            *d |= v;
        }
    }
    let raw: Vec<bool> = u.iter().zip(&cr).map(|(&x, &y)| x | y).collect();
    let eff: Vec<bool> = (0..n).map(|i| u[i] | (cr[i] & a[i])).collect();
    let op = f64::from(n_op);

    // (i)
    let eb = mask_bbox(&eff, w, h).map(ltrb);
    let rb = mask_bbox(&raw, w, h).map(ltrb);
    let diffs = eb.map(|e| {
        let a4 = ltrb(ab);
        [e[0] - a4[0], e[1] - a4[1], e[2] - a4[2], e[3] - a4[3]]
    });
    let max_abs = diffs.map(|d| d.iter().map(|v| v.abs()).max().unwrap_or(0));
    let c1 = BboxCheck {
        art_bbox_ltrb: ltrb(ab),
        proxy_bbox_ltrb: eb,
        raw_proxy_bbox_ltrb: rb,
        edge_diffs: diffs,
        max_abs,
        limit: EDGE_LIMIT_PX,
        pass: max_abs.is_some_and(|m| f64::from(m) * s <= EDGE_LIMIT_PX),
    };

    // (ii)
    let outside = (0..n).filter(|&i| u[i] && !a[i]).count() as u32;
    let applies = carved.iter().any(|&c| !c);
    let c2 = OutsideCheck {
        applies,
        uncarved_px_outside_art: outside,
        fraction: py_round(f64::from(outside) / op, 5),
        limit: OUTSIDE_LIMIT,
        pass: !applies || f64::from(outside) <= OUTSIDE_LIMIT * op,
    };

    // (iii)
    let unc = (0..n).filter(|&i| a[i] && !raw[i]).count() as u32;
    let c3 = UncoveredCheck {
        applies: true,
        carved_parts: carved.iter().filter(|&&c| c).count() as u32,
        uncovered_px: unc,
        fraction: py_round(f64::from(unc) / op, 5),
        limit: UNCOVERED_LIMIT,
        note: "applied to every caster (scope requires it for carved parts)".into(),
        pass: f64::from(unc) <= UNCOVERED_LIMIT * op,
    };

    // attachment
    let fronts: Vec<f64> = input
        .parts
        .iter()
        .filter(|p| p.flags().casts)
        .filter_map(PartDesc::ground_front)
        .collect();
    let max_front = fronts.iter().copied().reduce(f64::max);
    let lowest = rb.map(|r| r[3]);
    let foot = input.pivot[1];
    let not_below = lowest.is_none_or(|l| l <= foot);
    let mut att = Attachment {
        ground_casting_parts: fronts.len() as u32,
        max_front_y: max_front.map(|m| py_round(m, 3)),
        raw_lowest_row: lowest,
        foot_row: foot,
        pass: max_front.is_some_and(|m| m.abs() <= FRONT_LIMIT_PX) && not_below,
        exception: None,
    };
    if !att.pass
        && max_front.is_some()
        && not_below
        && let Some(e) = input.attachment_exception.filter(|e| !e.is_empty())
    {
        att.pass = true;
        att.exception = Some(e.to_string());
    }

    let mut ok = c1.pass && c2.pass && c3.pass && att.pass;
    res.i_bbox = Some(c1);
    res.ii_outside = Some(c2);
    res.iii_uncovered = Some(c3);
    res.attachment = Some(att);

    // (iv)
    if input.class == Class::Building {
        let g = input
            .parts
            .iter()
            .find_map(Gable::of)
            .ok_or(FitError::BuildingWithoutGable)?;
        let art = input.art_rows.ok_or(FitError::BuildingWithoutRows)?;
        let proj = gable_rows_texels(&g, foot, s);
        let row = |p: f64, r: &crate::sidecar::ArtRow| RowCheck {
            art: r.row,
            proxy: py_round(p, 2),
            diff: py_round(p - f64::from(r.row), 2),
            how: r.how.clone(),
        };
        let rows = Rows4 {
            wall_base: row(proj.wall_base, &art.wall_base),
            eave: row(proj.eave, &art.eave),
            apex: row(proj.apex, &art.apex),
            back_ridge: row(proj.back_ridge, &art.back_ridge),
        };
        let pass = [&rows.wall_base, &rows.eave, &rows.apex, &rows.back_ridge]
            .iter()
            .all(|r| r.diff.abs() * s <= EDGE_LIMIT_PX);
        ok = ok && pass;
        res.iv_building_rows = Some(RowsCheck {
            rows,
            limit: EDGE_LIMIT_PX,
            pass,
        });
    }
    res.pass = ok;
    Ok(res)
}

/// `gable_rows` in image texel rows: world px offsets divided by `texel_scale` (exactly the
/// reference's at `s = 1`).
fn gable_rows_texels(g: &Gable, py: i32, s: f64) -> GableRows {
    let py = f64::from(py);
    if s == 1.0 {
        return gable_rows(g, py);
    }
    let r = gable_rows(g, 0.0);
    GableRows {
        wall_base: py + r.wall_base / s,
        eave: py + r.eave / s,
        apex: py + r.apex / s,
        back_ridge: py + r.back_ridge / s,
    }
}

/// Keys a comparison with an L0 report skips: informational, prose, or constants.
pub const COMPARE_SKIP: [&str; 4] = ["sun_attachment_option_a", "note", "how", "limit"];

/// Differences between a tool report and an expected (L0) report for one object, as paths:
/// every key of `expected` except [`COMPARE_SKIP`] must be present and equal; `fraction` within
/// `1e-5`, `max_front_y` within `5e-4`, every other number exactly.
pub fn compare_expected(ours: &serde_json::Value, expected: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    cmp(ours, expected, "", None, &mut out);
    out
}

fn cmp(
    ours: &serde_json::Value,
    want: &serde_json::Value,
    path: &str,
    key: Option<&str>,
    out: &mut Vec<String>,
) {
    use serde_json::Value;
    match (ours, want) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in b {
                if COMPARE_SKIP.contains(&k.as_str()) {
                    continue;
                }
                let p = format!("{path}/{k}");
                match a.get(k) {
                    Some(x) => cmp(x, v, &p, Some(k), out),
                    None => out.push(format!("{p}: missing (expected {v})")),
                }
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            if a.len() != b.len() {
                out.push(format!("{path}: length {} vs {}", a.len(), b.len()));
                return;
            }
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                cmp(x, y, &format!("{path}/{i}"), key, out);
            }
        }
        (Value::Number(a), Value::Number(b)) => {
            let (x, y) = (
                a.as_f64().unwrap_or(f64::NAN),
                b.as_f64().unwrap_or(f64::NAN),
            );
            let tol = match key {
                Some("fraction") => 1e-5,
                Some("max_front_y") => 5e-4,
                _ => 0.0,
            };
            let close = (x - y).abs() <= tol;
            if !close {
                out.push(format!("{path}: {x} vs expected {y}"));
            }
        }
        (a, b) => {
            if a != b {
                out.push(format!("{path}: {a} vs expected {b}"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn py_round_is_half_even_on_the_exact_binary_value() {
        assert_eq!(py_round(0.125, 2), 0.12);
        assert_eq!(py_round(0.375, 2), 0.38);
        assert_eq!(py_round(2.675, 2), 2.67); // 2.67499999... in binary
        assert_eq!(py_round(1.0 / 3.0, 5), 0.33333);
        assert_eq!(py_round(-0.0004, 3).to_bits(), (-0.0f64).to_bits());
        assert_eq!(py_round(34.0 / 40060.0, 5), 0.00085);
        assert_eq!(py_round(1068.0 / 40060.0, 5), 0.02666);
        assert_eq!(py_round(210.0, 2), 210.0);
        assert_eq!(py_round(-14.0, 3), -14.0);
        assert_eq!(py_round(0.5, 0), 0.0);
        assert_eq!(py_round(1.5, 0), 2.0);
    }

    #[test]
    fn compare_skips_prose_and_uses_tolerances() {
        let ours = serde_json::json!({"a": {"fraction": 0.123456, "how": "x", "limit": 3},
                                      "max_front_y": 0.0004, "b": [1, 2], "extra": 1});
        let want = serde_json::json!({"a": {"fraction": 0.12346, "how": "y", "limit": 2},
                                      "max_front_y": 0, "b": [1, 2], "note": "n"});
        assert!(compare_expected(&ours, &want).is_empty());
        let want2 = serde_json::json!({"b": [1, 3], "c": true});
        assert_eq!(compare_expected(&ours, &want2).len(), 2);
    }
}
