//! Exact sRGB tables (ADR-0007 §10; reference `DEC`, `THR`, `encode`, `encode_margin`,
//! `lum709`).
//!
//! `decode[i] = f32(srgb_to_linear(i / 255))` and 255 thresholds
//! `f32(srgb_to_linear((i + 0.5) / 255))`, computed in `f64` from `f64` inputs and rounded once.
//! Every entry is the correctly rounded `f32` of the exact curve and lies millions of `f64` ulps
//! from an `f32` rounding boundary, so any libm `pow` gives the same table on every platform.
//! (`Color::srgb_channel_to_linear` takes an `f32` input, whose `i / 255` differs from the
//! `f64` one; it is not used here.)

use std::sync::OnceLock;

use super::{LUMA709, np_max, np_min};

/// The 256 decoded values and the 255 encode thresholds.
#[derive(Debug, Clone, PartialEq)]
pub struct SrgbTables {
    pub decode: [f32; 256],
    pub thresholds: [f32; 255],
}

/// The sRGB transfer function, `f64` in and out.
pub fn srgb_decode_f64(v: f64) -> f64 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// The process-wide tables (built once).
pub fn srgb_tables() -> &'static SrgbTables {
    static TABLES: OnceLock<SrgbTables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut decode = [0.0f32; 256];
        let mut thresholds = [0.0f32; 255];
        for (i, d) in decode.iter_mut().enumerate() {
            *d = srgb_decode_f64(i as f64 / 255.0) as f32;
        }
        for (i, t) in thresholds.iter_mut().enumerate() {
            *t = srgb_decode_f64((i as f64 + 0.5) / 255.0) as f32;
        }
        SrgbTables { decode, thresholds }
    })
}

/// Linear value of an sRGB byte.
#[inline]
pub fn decode(b: u8) -> f32 {
    srgb_tables().decode[b as usize]
}

/// sRGB byte of a linear value: the number of thresholds `<= v` (NaN encodes to 255, as a
/// sorted search does).
#[inline]
pub fn encode(v: f32) -> u8 {
    if v.is_nan() {
        return 255;
    }
    srgb_tables().thresholds.partition_point(|t| *t <= v) as u8
}

/// Distance of `v` to the nearest encode threshold around its byte `b`, in units of the local
/// threshold spacing (reference `encode_margin`).
pub fn encode_margin(v: f32, b: u8) -> f32 {
    let thr = &srgb_tables().thresholds;
    let at = |i: i64| thr[i.clamp(0, 254) as usize];
    let bi = i64::from(b);
    let lo = at(bi - 1);
    let hi = at(bi);
    let sp_lo = if bi >= 2 { lo - at(bi - 2) } else { thr[0] };
    let sp_hi = if bi <= 253 { at(bi + 1) - hi } else { hi - lo };
    let m_lo = if bi > 0 {
        (v - lo) / np_max(sp_lo, 1e-12)
    } else {
        f32::INFINITY
    };
    let m_hi = if bi < 255 {
        (hi - v) / np_max(sp_hi, 1e-12)
    } else {
        f32::INFINITY
    };
    np_min(m_lo, m_hi)
}

/// Rec. 709 luma `((c0·0.2126) + (c1·0.7152)) + (c2·0.0722)`.
#[inline]
pub fn luma709(c: [f32; 3]) -> f32 {
    (c[0] * LUMA709[0] + c[1] * LUMA709[1]) + c[2] * LUMA709[2]
}

/// Unit-luma linear colour of sRGB bytes: `decode(c) / luma709(decode(c))` (the emissive tint).
pub fn unit_tint(rgb8: [u8; 3]) -> [f32; 3] {
    let tl = [decode(rgb8[0]), decode(rgb8[1]), decode(rgb8[2])];
    let l = luma709(tl);
    [tl[0] / l, tl[1] / l, tl[2] / l]
}

/// sRGB bytes of a [`Color`](engine_core::Color) channel triple: `round(c × 255)` clamped, the
/// byte the colour was authored as.
pub fn color_bytes(c: engine_core::Color) -> [u8; 3] {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    [b(c.r), b(c.g), b(c.b)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srgb_tables_bracket_every_byte() {
        let t = srgb_tables();
        for b in 0..=255u8 {
            assert_eq!(encode(decode(b)), b, "byte {b} must round-trip");
            if b < 255 {
                assert!(t.decode[b as usize] < t.thresholds[b as usize]);
                assert!(t.thresholds[b as usize] <= t.decode[b as usize + 1]);
            }
        }
        assert_eq!(encode(-1.0), 0);
        assert_eq!(encode(2.0), 255);
        assert_eq!(encode(f32::NAN), 255);
    }

    #[test]
    fn srgb_decode_f64_matches_core_color_curve() {
        for b in 0..=255u8 {
            let core = engine_core::Color::srgb_channel_to_linear(b as f32 / 255.0) as f32;
            let ours = decode(b);
            assert!((core - ours).abs() <= 2e-6, "byte {b}: {core} vs {ours}");
        }
    }

    #[test]
    fn encode_margin_is_distance_in_threshold_spacings() {
        let t = srgb_tables();
        let v = t.thresholds[100];
        assert_eq!(encode(v), 101);
        assert_eq!(encode_margin(v, 101), 0.0);
        assert!(encode_margin(decode(100), 100) > 0.3);
        let edge = t.thresholds[0] / (t.thresholds[1] - t.thresholds[0]);
        assert_eq!(encode_margin(0.0, 0), edge);
    }

    #[test]
    fn unit_tint_has_unit_luma() {
        let u = unit_tint([255, 190, 110]);
        assert!((luma709(u) - 1.0).abs() < 1e-6);
    }
}
