//! Deterministic numeric helpers used by every rig stage (ADR-0009 §12).
//!
//! Everything here uses only IEEE-exact operations (`+ - * /`, `floor`, `ceil`, `round`,
//! `next_up`, `next_down`) plus `libm::expf` for the spring coefficient, so results are
//! bit-identical on every native target and on `wasm32`.

/// The `SubPixel` quantization grid: centres sit on multiples of `1 / SUBPIXEL_GRID` world px.
pub const SUBPIXEL_GRID: u32 = 256;

/// `k / g` corrected so that `q * g == k` holds exactly in `f32` whenever such a `q` exists
/// next to the rounded quotient (non-dyadic grids such as `g = 3`). Dyadic grids are exact
/// without the correction.
pub fn exact_div(k: f32, g: f32) -> f32 {
    let mut q = k / g;
    for _ in 0..2 {
        let p = q * g;
        if p < k {
            q = q.next_up();
        } else if p > k {
            q = q.next_down();
        } else {
            break;
        }
    }
    q
}

/// Rounds `v` to the nearest multiple of `1 / g` (`f32::round`: half away from zero).
pub fn grid_round(v: f32, g: f32) -> f32 {
    exact_div((v * g).round(), g)
}

/// Largest multiple of `1 / g` that is `<= v` (up to the rounding of `v * g`).
pub fn grid_floor(v: f32, g: f32) -> f32 {
    exact_div((v * g).floor(), g)
}

/// Smallest multiple of `1 / g` that is `>= v` (up to the rounding of `v * g`).
pub fn grid_ceil(v: f32, g: f32) -> f32 {
    exact_div((v * g).ceil(), g)
}

/// The sprite packer's snap, `floor(v * g + 0.5) / g` (ties toward +infinity), with the exact
/// division of [`exact_div`]. For dyadic `g` it equals `engine_render`'s quad-origin snap bit
/// for bit; the rig uses it for the Lock + interpolate target-phase snap.
pub fn packer_snap(v: f32, g: f32) -> f32 {
    exact_div((v * g + 0.5).floor(), g)
}

/// `x^p` by repeated multiplication (`p == 0` gives `1`). No `powi`/`powf`.
pub fn int_pow(x: f32, p: u8) -> f32 {
    if p == 0 {
        return 1.0;
    }
    let mut r = x;
    for _ in 1..p {
        r *= x;
    }
    r
}

/// Clamp without `f32::clamp`'s panic: `lo` wins ties in the same order as `f32::clamp`
/// (`if v < lo { lo }`, then `if v > hi { hi }`), and `hi` wins when `lo > hi`.
pub fn clamp_f(v: f32, lo: f32, hi: f32) -> f32 {
    let mut r = v;
    if r < lo {
        r = lo;
    }
    if r > hi {
        r = hi;
    }
    r
}

/// The critically damped spring decay `e = exp(-ω h)`, computed with `libm` on every target.
/// This is the only transcendental function the rig evaluates.
pub fn spring_decay(omega: f32, h: f32) -> f32 {
    libm::expf(-(omega * h))
}

/// Exact critically damped spring step coefficients for one `(ω, h)` pair.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SpringCoeffs {
    /// Angular frequency `ω` in s⁻¹.
    pub omega: f32,
    /// Step `h` in seconds.
    pub h: f32,
    /// `exp(-ω h)` ([`spring_decay`]).
    pub e: f32,
}

impl SpringCoeffs {
    /// Coefficients for `omega` and `h`.
    pub fn new(omega: f32, h: f32) -> Self {
        Self {
            omega,
            h,
            e: spring_decay(omega, h),
        }
    }
}

/// One exact critically damped step of `(x, v)` toward `target`:
/// `y1 = (y0 + (v + ω y0) h) e`, `v1 = (v − ω (v + ω y0) h) e` with `y = x − target`.
pub fn spring_step(x: f32, v: f32, target: f32, c: &SpringCoeffs) -> (f32, f32) {
    let w = c.omega;
    let y0 = x - target;
    let cc = v + w * y0;
    let ch = cc * c.h;
    let y1 = (y0 + ch) * c.e;
    let v1 = (v - w * ch) * c.e;
    (target + y1, v1)
}

/// SplitMix64 finaliser (wrapping arithmetic).
pub fn splitmix64(z: u64) -> u64 {
    let mut z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// PCG32 (XSH RR) output of one LCG step from `state`.
pub fn pcg32_output(state: u64) -> u32 {
    let s = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    let x = (((s >> 18) ^ s) >> 27) as u32;
    x.rotate_right((s >> 59) as u32)
}

/// Integer hash of `(seed, axis, knot)` used for rumble noise.
pub fn hash32(seed: u64, axis: u32, knot: u32) -> u32 {
    let key = (u64::from(axis) << 32) | u64::from(knot);
    pcg32_output(splitmix64(seed ^ splitmix64(key)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_div_is_exact_for_small_grids() {
        for g in [1.0f32, 2.0, 3.0, 5.0, 6.0, 256.0] {
            for k in -5000..=5000 {
                let k = k as f32;
                assert_eq!(exact_div(k, g) * g, k, "k {k} g {g}");
            }
        }
    }

    #[test]
    fn packer_snap_rounds_ties_up() {
        assert_eq!(packer_snap(-2.5, 1.0), -2.0);
        assert_eq!(grid_round(-2.5, 1.0), -3.0);
        assert_eq!(packer_snap(2.5, 1.0), 3.0);
        assert_eq!(packer_snap(1.25, 2.0), 1.5);
    }

    #[test]
    fn clamp_f_matches_f32_clamp_order() {
        assert_eq!(clamp_f(5.0, 0.0, 3.0), 3.0);
        assert_eq!(clamp_f(-1.0, 0.0, 3.0), 0.0);
        assert_eq!(clamp_f(1.0, 0.0, 3.0), 1.0);
        // Crossed bounds do not panic.
        assert_eq!(clamp_f(1.0, 3.0, 0.0), 0.0);
    }

    #[test]
    fn int_pow_multiplies() {
        assert_eq!(int_pow(0.5, 0), 1.0);
        assert_eq!(int_pow(0.5, 1), 0.5);
        assert_eq!(int_pow(0.5, 3), 0.125);
    }
}
