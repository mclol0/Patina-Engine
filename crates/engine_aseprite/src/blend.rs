//! Aseprite's 8-bit straight-alpha blend modes. Non-separable modes use the
//! luminosity/saturation definitions in W3C Compositing and Blending Level 1.
pub(super) fn opacity(x: u8, y: u8) -> u8 {
    ((u32::from(x) * u32::from(y) + 127) / 255) as u8
}

fn over(back: [u8; 4], front: [u8; 4], alpha: u8) -> [u8; 4] {
    if alpha == 0 {
        return back;
    }
    if back[3] == 0 || alpha == 255 {
        return [front[0], front[1], front[2], alpha];
    }
    let a = i32::from(alpha) + i32::from(back[3]) - i32::from(opacity(alpha, back[3]));
    let mut out = [0; 4];
    for i in 0..3 {
        let b = i32::from(back[i]);
        let delta = i32::from(front[i]) - b;
        out[i] = (b + delta * i32::from(alpha) / a) as u8;
    }
    out[3] = a as u8;
    out
}
fn mix(back: [u8; 4], front: [u8; 4], t: u8) -> [u8; 4] {
    std::array::from_fn(|i| {
        let delta = i32::from(front[i]) - i32::from(back[i]);
        let weighted = delta * i32::from(t) + 128;
        (i32::from(back[i]) + ((weighted + (weighted >> 8)) >> 8)) as u8
    })
}

fn screen(b: u8, s: u8) -> u8 {
    (u16::from(b) + u16::from(s) - u16::from(opacity(b, s))) as u8
}
fn hard_light(b: u8, s: u8) -> u8 {
    if s < 128 {
        opacity(b, 2 * s)
    } else {
        screen(b, 2 * (s - 128) + 1)
    }
}
fn divide(b: u8, s: u8) -> u8 {
    if b == 0 {
        0
    } else if b >= s {
        255
    } else {
        ((u32::from(b) * 255 + u32::from(s) / 2) / u32::from(s)) as u8
    }
}
fn channel(mode: u16, b: u8, s: u8) -> u8 {
    match mode {
        1 => opacity(b, s),
        2 => screen(b, s),
        3 => hard_light(s, b),
        4 => b.min(s),
        5 => b.max(s),
        6 => divide(b, 255 - s),
        7 => 255 - divide(255 - b, s),
        8 => hard_light(b, s),
        9 => {
            let b = f64::from(b) / 255.;
            let s = f64::from(s) / 255.;
            let d = if b <= 0.25 {
                ((16. * b - 12.) * b + 4.) * b
            } else {
                b.sqrt()
            };
            let result = if s <= 0.5 {
                b - (1. - 2. * s) * b * (1. - b)
            } else {
                b + (2. * s - 1.) * (d - b)
            };
            (result * 255.).round() as u8
        }
        10 => b.abs_diff(s),
        11 => (u16::from(b) + u16::from(s) - 2 * u16::from(opacity(b, s))) as u8,
        16 => b.saturating_add(s),
        17 => b.saturating_sub(s),
        18 => divide(b, s),
        _ => s,
    }
}
type Rgb = [f64; 3];
fn min_max(rgb: Rgb) -> (f64, f64) {
    (
        rgb[0].min(rgb[1]).min(rgb[2]),
        rgb[0].max(rgb[1]).max(rgb[2]),
    )
}
fn lum(rgb: Rgb) -> f64 {
    0.3 * rgb[0] + 0.59 * rgb[1] + 0.11 * rgb[2]
}
fn saturation(rgb: Rgb) -> f64 {
    let (min, max) = min_max(rgb);
    max - min
}
fn set_saturation(rgb: Rgb, s: f64) -> Rgb {
    let (min, max) = min_max(rgb);
    if max == min {
        [0.; 3]
    } else {
        rgb.map(|c| (c - min) * s / (max - min))
    }
}
fn set_lum(rgb: Rgb, l: f64) -> Rgb {
    let delta = l - lum(rgb);
    let mut result = rgb.map(|c| c + delta);
    let l = lum(result);
    let (min, max) = min_max(result);
    if min < 0. {
        result = result.map(|c| l + (c - l) * l / (l - min));
    }
    if max > 1. {
        result = result.map(|c| l + (c - l) * (1. - l) / (max - l));
    }
    result
}
pub(super) fn compose(back: [u8; 4], front: [u8; 4], weight: u8, mode: u16) -> [u8; 4] {
    let alpha = opacity(front[3], weight);
    let normal = over(back, front, alpha);
    if mode == 0 || back[3] == 0 || alpha == 0 {
        return normal;
    }
    let mut blended = front;
    if (12..=15).contains(&mode) {
        let b = std::array::from_fn(|i| f64::from(back[i]) / 255.);
        let s = std::array::from_fn(|i| f64::from(front[i]) / 255.);
        let result = match mode {
            12 => set_lum(set_saturation(s, saturation(b)), lum(b)),
            13 => set_lum(set_saturation(b, saturation(s)), lum(b)),
            14 => set_lum(s, lum(b)),
            _ => set_lum(b, lum(s)),
        };
        for i in 0..3 {
            blended[i] = (255. * result[i]) as u8;
        }
    } else {
        for i in 0..3 {
            blended[i] = channel(mode, back[i], front[i]);
        }
    }
    let mixed = over(back, blended, alpha);
    if back[3] == 255 {
        mixed
    } else {
        mix(mix(normal, mixed, back[3]), mixed, opacity(back[3], alpha))
    }
}
