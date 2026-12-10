//! Pixel artwork for the working dock. Each physics prop uses a centered sprite pivot.
use super::pixel_canvas::PixelCanvas;
use engine::prelude::ImageAsset;

pub const FORKLIFT: [u8; 3] = [245, 181, 56];
pub const CARGO: [u8; 3] = [200, 119, 75];
pub const LOADED: [u8; 3] = [92, 225, 161];
const INK: [u8; 3] = [25, 37, 43];

pub fn backdrop() -> ImageAsset {
    let mut c = PixelCanvas::new(320, 200, [59, 85, 103, 255]);
    for (y, tint) in [
        (56, [78, 103, 116]),
        (85, [110, 134, 136]),
        (111, [153, 158, 141]),
    ] {
        c.rect(0, y, 320, 150 - y, tint);
    }
    for (x, y, w) in [
        (0, 94, 38),
        (32, 102, 24),
        (43, 78, 32),
        (67, 90, 54),
        (125, 100, 50),
        (168, 83, 41),
        (203, 69, 27),
        (225, 90, 47),
        (273, 86, 48),
    ] {
        c.rect(x, y, w, 148 - y, [64, 85, 94]);
        for col in (x + 3..x + w - 2).step_by(6) {
            for row in (y + 6..139).step_by(9) {
                c.rect(col, row, 2, 3, [118, 133, 127]);
            }
        }
    }
    // The truss and hoist silhouette leave the mobile cargo legible.
    c.rect(17, 67, 4, 80, [43, 66, 76]);
    c.rect(18, 65, 74, 3, [43, 66, 76]);
    for x in 18..88 {
        c.dot(x, 67 - (x - 18) / 13, [43, 66, 76]);
    }
    c.rect(80, 67, 1, 24, [43, 66, 76]);
    c.rect(78, 90, 4, 2, [43, 66, 76]);
    c.rect(0, 157, 320, 31, [38, 68, 81]);
    for i in 0..59 {
        c.rect(
            (i * 67) % 320,
            159 + (i * 11) % 24,
            2 + i % 7,
            1,
            [66, 100, 107],
        );
    }
    c.rect(0, 0, 320, 37, INK);
    c.text(10, 8, "Drawbridge depot", 2, [238, 227, 191]);
    c.text(11, 26, "Move cargo to the green scale", 1, [167, 194, 189]);
    c.rect(0, 184, 320, 16, INK);
    c.text(
        9,
        189,
        "Arrows Drive    Space Shove    W Wind    I Ice",
        1,
        [214, 223, 204],
    );
    c.0
}

pub fn prop(id: &str, w: i32, h: i32) -> ImageAsset {
    let mut c = PixelCanvas::new(w, h, [0; 4]);
    if id.starts_with("crate-") {
        c.rect(0, 0, w, h, INK);
        c.rect(1, 1, w - 2, h - 2, CARGO);
        c.rect(1, 1, w - 2, 1, [248, 173, 96]);
        c.rect(1, h - 3, w - 2, 2, [120, 72, 55]);
        for i in 1..w - 1 {
            c.dot(i, h - 1 - i, [143, 81, 55]);
            c.dot(i, h - i, [239, 155, 85]);
        }
        c.dot(2, 2, INK);
        c.dot(w - 3, h - 3, INK);
    } else if id.starts_with("plank-") {
        c.rect(0, 0, w, h, [92, 71, 62]);
        c.rect(1, 0, w - 2, 1, [228, 180, 117]);
        c.rect(1, 1, w - 2, 1, [165, 124, 82]);
        c.dot(1, h - 2, [192, 200, 183]);
    } else {
        match id {
            "forklift" => {
                c.rect(1, 1, 8, 1, INK);
                c.rect(1, 2, 2, 7, INK);
                c.rect(7, 2, 2, 6, INK);
                c.rect(3, 3, 3, 3, [105, 157, 162]);
                c.rect(0, 7, 13, 5, FORKLIFT);
                c.rect(0, 9, 4, 2, [220, 117, 51]);
                c.rect(11, 2, 2, 9, INK);
                c.rect(12, 10, w - 12, 2, [191, 199, 187]);
                c.rect(1, 11, 4, 3, INK);
                c.rect(9, 11, 4, 3, INK);
                c.dot(2, 12, [142, 151, 144]);
                c.dot(10, 12, [142, 151, 144]);
            }
            "dock" | "ice" => {
                c.rect(0, 0, w, h, [45, 58, 58]);
                c.rect(0, 0, w, 3, [187, 166, 121]);
                c.rect(0, 4, w, 8, [109, 100, 76]);
                for x in (0..w).step_by(12) {
                    c.rect(x, 4, 2, 8, [71, 72, 63]);
                }
                if id == "ice" {
                    c.rect(0, 0, w, 2, [168, 218, 226]);
                }
            }
            "scale" => {
                c.rect(0, h - 2, w, 2, LOADED);
                c.rect(w - 2, 3, 2, h - 3, [143, 175, 162]);
                c.rect(w - 5, 0, 5, 4, [46, 70, 67]);
                c.rect(w - 4, 1, 3, 2, LOADED);
            }
            _ => {}
        }
    }
    c.0
}
pub fn status(icy: bool, gust: bool, delivered: usize) -> ImageAsset {
    let mut c = PixelCanvas::new(320, 15, [35, 53, 61, 255]);
    c.text(
        11,
        4,
        if icy { "Deck: ice" } else { "Deck: dry" },
        1,
        [174, 216, 217],
    );
    c.text(
        114,
        4,
        if gust { "Wind: east" } else { "Wind: calm" },
        1,
        [222, 197, 144],
    );
    let ink = if delivered > 0 {
        LOADED
    } else {
        [202, 210, 191]
    };
    c.text(220, 4, &format!("Weighed: {delivered}/6"), 1, ink);
    c.0
}
