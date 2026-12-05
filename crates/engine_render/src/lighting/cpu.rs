//! Float32 CPU mirror of the lighting reference (ADR-0007 §10).
//!
//! The mirror reproduces the reference implementation's decisions — part coverage, carve
//! samples, depth rounding and comparison, band and light-band steps, sRGB encode thresholds —
//! and its continuous values in IEEE `f32`, in the reference's operation order, so the chain of
//! trust "reference → CPU mirror → GPU" can be checked texel by texel on fixtures
//! (`tests/lighting_mirror.rs`). It is deterministic, allocation-light, GPU-free and never
//! touches `wgpu`; later milestones compare the GPU passes against it.
//!
//! **No API stability promise.** This module is a test oracle for the lighting passes. Its types
//! follow the reference and change with each milestone (flip, scale, density and lamp snapping
//! arrive at L3-L6); they are public only so the engine's GPU goldens in `tests/` can use them.
//!
//! # Exactness rules
//!
//! Every function in this module follows these rules; a change that breaks one silently moves
//! bits, so the fixture test is the arbiter.
//!
//! - **R1.** Decisions use only IEEE `f32` `+ − × ÷ sqrt floor ceil` and the numpy-compatible
//!   [`np_max`] / [`np_min`] / [`np_clip`]. No `mul_add`, no glam `dot`/`length`/`normalize`:
//!   vectors are `[f32; N]` and products are summed by explicit helpers ([`dot3`], [`sum3`]).
//!   Rust never contracts to fused multiply-add.
//! - **R2.** Three-term sums and dot products are `((+0 + a0) + a1) + a2`, left to right from a
//!   `+0` accumulator, as the reference's numpy reductions and N ≥ 2 matmuls are (probed by the
//!   fixture exporter). The `+0` start changes only an all-`−0` row, which sums to `+0`. The
//!   reference is bit-defined only for sprite receivers with at least two texels: numpy's
//!   single-row (N = 1) matmul in `shade`/`e_ref` does not sum left to right, so a one-texel
//!   receiver with a three-component normal may differ in its last bit (the exporter refuses one).
//! - **R3.** Values the reference computes in `f64` (gable plane constants, capsule split
//!   height, silhouette depth, conservative boxes and map regions, emissive scale, normal-mix
//!   weights, sRGB tables) are computed in `f64` from the `f32` fields and rounded once.
//! - **R4.** The shading order is the reference's (see [`shade::shade`]); the reference
//!   irradiance adds the sky term first.
//! - **R5.** Geometry order: `sx = (col + 0.5) − px`, `P = (fx + sx, fy + (sy + H), H)`,
//!   `Q = P.xy + H·d` per component, map texel `floor(Q)`, exit-ray origin `(q + 0.5) − foot`.
//! - **R6.** Intersections follow the reference's closed forms ([`shapes`]); a plane constant of
//!   zero is `+0`, as the reference's negated **integer** table values are. (A float-typed `0.0`
//!   in a reference table would negate to `−0`; the fixture exporter refuses one.)
//! - **R7.** numpy `round` is [`f32::round_ties_even`].
//! - **R8.** Depth rounding: `zq = clip(floor(z·16 + 0.5), 0, 65535) / 16` where `z` is finite
//!   and `> 0`; otherwise `zq = 0` and id 0.
//! - **R9.** Strict comparisons as the reference: a map texel updates on `z > current` (the
//!   earlier part keeps ties and its id), a camera ray on `t1 > best`, shadows on `zq > thr`,
//!   carving on `alpha > cutoff`.
//! - **R10.** sRGB encode is the number of thresholds `<= v`.
//! - **R11.** The shadow offset `d` and the light vector `L` are inputs (the same `f32` values the
//!   GPU reads); decision code never recomputes them.
//! - **R12.** numpy `maximum`/`minimum` propagate NaN and return the **second** operand when the
//!   operands compare equal (signed zeros); [`np_max`]/[`np_min`] copy that.
//!
//! The mirror covers identity sprites (no flip, unit scale, `texel_scale` 1) at one texel per
//! world px, as the reference does; flip, scale and density land with the passes (ADR-0007
//! milestones L3-L5).

pub mod contact;
pub mod occlusion;
pub mod receive;
pub mod rig;
pub mod shade;
pub mod shapes;
pub mod srgb;

pub use super::components::{EmissiveRect, LitMode, SpriteEmissive};
pub use super::proxy::{
    DEFAULT_PROXY_ALPHA_CUTOFF, ExitGroup, GableAxis, LightProxy, MAX_PROXY_PARTS, PartShape,
    ProxyPart,
};
pub use super::settings::{AoSettings, LightingSettings, LightingTier};

/// A geometry decision within this distance (world px) of flipping is a tie (ADR-0007 §10).
pub const TIE_EPS_GEOM_PX: f32 = 1.0 / 1024.0;
/// A band, light-band, AO-band or encode decision within this many steps of flipping is a tie.
pub const TIE_EPS_BAND: f32 = 1.0 / 4096.0;
/// Occlusion-map depth steps per world px (16-bit depth in 1/16 px).
pub const ZMAX_STEPS_PER_PX: f32 = 16.0;
/// Chord samples per carved part and ground texel.
pub const N_CHORD: u32 = 8;
/// Shading normal of a card texel (a texel no proxy part covers).
pub const CARD_NORMAL: [f32; 3] = [0.0, 0.6, 0.8];
/// Rec. 709 luma weights, linear RGB.
pub const LUMA709: [f32; 3] = [0.2126, 0.7152, 0.0722];
/// The up normal, `+H`.
pub const UP: [f32; 3] = [0.0, 0.0, 1.0];

/// numpy `maximum`: NaN propagates; when `a == b` (signed zeros) the result is `b`.
#[inline]
pub fn np_max(a: f32, b: f32) -> f32 {
    if a.is_nan() || b.is_nan() {
        f32::NAN
    } else if a > b {
        a
    } else {
        b
    }
}

/// numpy `minimum`: NaN propagates; when `a == b` (signed zeros) the result is `b`.
#[inline]
pub fn np_min(a: f32, b: f32) -> f32 {
    if a.is_nan() || b.is_nan() {
        f32::NAN
    } else if a < b {
        a
    } else {
        b
    }
}

/// numpy `clip(x, lo, hi)` = `minimum(maximum(x, lo), hi)` with NaN passing through.
#[inline]
pub fn np_clip(x: f32, lo: f32, hi: f32) -> f32 {
    np_min(np_max(x, lo), hi)
}

/// `((+0 + a0) + a1) + a2`: numpy's `sum(axis=1)` on a row (R2). The `+0` start only turns
/// an all-`−0` row's `−0` into `+0`; every other result is the plain left-to-right sum.
#[inline]
pub fn sum3(a: [f32; 3]) -> f32 {
    ((0.0 + a[0]) + a[1]) + a[2]
}

/// `((+0 + a0·b0) + a1·b1) + a2·b2`, never fused: numpy's N ≥ 2 matmul on a row (R2).
#[inline]
pub fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((0.0 + a[0] * b[0]) + a[1] * b[1]) + a[2] * b[2]
}

/// `v / max(sqrt(v·v), floor)` per component (the reference's guarded normalisation).
#[inline]
pub(crate) fn normalize_guarded(v: [f32; 3], floor: f32) -> [f32; 3] {
    let len = dot3(v, v).sqrt();
    let m = np_max(len, floor);
    [v[0] / m, v[1] / m, v[2] / m]
}

/// Half-open integer rectangle `x0..x1 × y0..y1` in world px (texel `(x, y)` covers
/// `[x, x + 1) × [y, y + 1)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IRect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl IRect {
    pub fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        Self { x0, y0, x1, y1 }
    }

    pub fn width(&self) -> u32 {
        (self.x1 - self.x0).max(0) as u32
    }

    pub fn height(&self) -> u32 {
        (self.y1 - self.y0).max(0) as u32
    }

    /// Row-major index of texel `(x, y)`, `None` outside.
    pub fn index(&self, x: i64, y: i64) -> Option<usize> {
        if x < i64::from(self.x0)
            || y < i64::from(self.y0)
            || x >= i64::from(self.x1)
            || y >= i64::from(self.y1)
        {
            return None;
        }
        let w = i64::from(self.x1 - self.x0);
        Some(((y - i64::from(self.y0)) * w + (x - i64::from(self.x0))) as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn np_max_min_follow_numpy_on_signed_zeros_and_nan() {
        assert_eq!(np_max(-0.0, 0.0).to_bits(), 0.0f32.to_bits());
        assert_eq!(np_max(0.0, -0.0).to_bits(), (-0.0f32).to_bits());
        assert_eq!(np_min(-0.0, 0.0).to_bits(), 0.0f32.to_bits());
        assert_eq!(np_min(0.0, -0.0).to_bits(), (-0.0f32).to_bits());
        assert!(np_max(f32::NAN, 1.0).is_nan() && np_max(1.0, f32::NAN).is_nan());
        assert!(np_min(f32::NAN, 1.0).is_nan());
        assert_eq!(np_clip(-0.0, 0.0, 1.0).to_bits(), 0.0f32.to_bits());
        assert_eq!(np_clip(2.0, 0.0, 1.0), 1.0);
    }

    #[test]
    fn sums_are_left_to_right() {
        let (a, b, c) = (1.0e8f32, -1.0e8f32, 1.0f32);
        assert_eq!(sum3([a, b, c]), 1.0);
        assert_eq!(sum3([c, a, b]), 0.0);
        assert_eq!(dot3([1.0, 2.0, 3.0], [4.0, 5.0, 6.0]), 32.0);
    }

    #[test]
    fn sums_start_from_positive_zero_like_numpy() {
        // numpy reductions and matmuls start at +0: a row of -0 terms sums to +0.
        assert_eq!(sum3([-0.0; 3]).to_bits(), 0.0f32.to_bits());
        assert_eq!(dot3([-1.0, 0.0, -2.0], [0.0, -1.0, 0.0]).to_bits(), 0);
        // Any other signed zero is unchanged: +0 terms, and x + (-x) = +0.
        assert_eq!(sum3([-0.0, 0.0, -0.0]).to_bits(), 0);
        assert_eq!(sum3([1.5, -1.5, -0.0]).to_bits(), 0);
        assert_eq!(sum3([-0.0, -0.0, -2.0]), -2.0);
    }

    #[test]
    fn irect_index_is_row_major_and_half_open() {
        let r = IRect::new(-2, 3, 2, 5);
        assert_eq!((r.width(), r.height()), (4, 2));
        assert_eq!(r.index(-2, 3), Some(0));
        assert_eq!(r.index(1, 4), Some(7));
        assert_eq!(r.index(2, 4), None);
        assert_eq!(r.index(-3, 4), None);
    }
}
