//! A bookplate printed on the lending counter's green blotter.
use engine::prelude::ImageAsset;

pub(super) fn counter() -> ImageAsset {
    const W: usize = 560;
    const H: usize = 400;
    let mut img = ImageAsset {
        width: W as u32,
        height: H as u32,
        rgba8: Vec::with_capacity(W * H * 4),
    };
    for y in 0..H {
        for x in 0..W {
            let inset = x.min(W - 1 - x).min(y.min(H - 1 - y));
            let mut rgb = match inset {
                0..=9 => [25, 48, 43],
                10 | 13 => [99, 124, 105],
                11..=19 => [44, 75, 65],
                20..=22 => [20, 42, 37],
                _ => [246, 239, 216],
            };
            if inset >= 23 && ((y == 116 || y == 119 || y == 309) && (44..516).contains(&x)) {
                rgb = if y == 116 {
                    [126, 105, 66]
                } else {
                    [203, 188, 154]
                };
            }
            img.rgba8.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
    }
    img
}
/// A small woodcut of an open book. Transparent outer pixels keep it on the game paper.
pub(super) fn book() -> ImageAsset {
    let (w, h) = (72, 54);
    let mut img = ImageAsset {
        width: w,
        height: h,
        rgba8: vec![0; (w * h * 4) as usize],
    };
    for y in 0..h {
        for x in 0..w {
            let dx = (x as i32 - 35).abs();
            let a = if dx <= 32 {
                let upper = 5 + (32 - dx) / 6;
                let bottom = 37 + (32 - dx) / 5;
                let v = y as i32;
                if v >= upper && v <= bottom + 5 {
                    if dx <= 1 || dx >= 30 || v == upper || v >= bottom {
                        Some([49, 78, 64])
                    } else if v > upper + 4
                        && v < bottom - 2
                        && dx > 5
                        && dx < 27
                        && (v - upper) % 6 == 0
                    {
                        Some([145, 145, 105])
                    } else {
                        Some([231, 218, 174])
                    }
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(c) = a {
                let p = ((y * w + x) * 4) as usize;
                img.rgba8[p..p + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
    }
    img
}
