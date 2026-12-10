use super::{SIZE, STATES, pixel_canvas::PixelCanvas};
use engine::{glam::Vec2, prelude::ImageAsset};
pub(super) fn draw(
    p: Vec2,
    state: usize,
    storm: bool,
    blocked: bool,
    room: f32,
    beat: Option<u8>,
) -> ImageAsset {
    let mut c = PixelCanvas::new(SIZE.x as i32, SIZE.y as i32, [24, 31, 36, 255]);
    let ivory = [238, 224, 196];
    let fern = [112, 135, 98];
    let shale = [86, 101, 99];
    let ochre = [215, 158, 74];
    c.text(9, 6, "Echo Quarry", 2, ivory);
    c.text(271, 11, STATES[state], 1, ochre);
    if let Some(b) = beat {
        for i in 0..4 {
            c.rect(
                272 + i * 7,
                23,
                4,
                2,
                if i == i32::from(b) { ivory } else { shale },
            )
        }
    }
    c.rect(5, 31, 350, 115, shale);
    c.rect(8, 35, 344, 108, fern);
    for y in 0..9 {
        for x in 0..48 {
            if (x * 11 + y * 5) % 7 == 0 {
                c.rect(10 + x * 7, 38 + y * 12, 3, 1, [142, 145, 115])
            }
        }
    }
    c.rect(172, 35, 58, 108, [126, 91, 62]);
    for x in (173..228).step_by(7) {
        c.rect(x, 35, 1, 108, [163, 124, 78])
    }
    for y in 0..9 {
        let inset = (y - 4i32).abs() * 3;
        c.rect(231 + inset, 47 + y * 11, 116 - inset * 2, 11, [60, 69, 73]);
        c.rect(243 + inset, 49 + y * 10, 93 - inset * 2, 10, [43, 51, 56]);
    }
    for y in 9..15 {
        c.rect(144, 8 * y, 8, 8, [49, 58, 61]);
        c.rect(145, 8 * y, 6, 5, [147, 153, 141]);
    }
    c.rect(60, 96, 9, 5, [53, 54, 45]);
    c.rect(63, 82, 3, 15, [104, 72, 45]);
    c.rect(60, 84, 9, 6, ochre);
    c.rect(62, 85, 5, 3, [255, 224, 142]);
    c.text(18, 40, "Beacon", 1, ivory);
    c.text(244, 39, "Cave", 1, ivory);
    if storm {
        for i in 0..64 {
            let x = 8 + (i * 79) % 344;
            let y = 36 + (i * 17) % 103;
            c.rect(x, y, 1, 3, [147, 169, 176]);
        }
    }
    let (x, y) = (p.x.round() as i32, p.y.round() as i32);
    c.rect(x - 3, y - 2, 7, 6, [33, 39, 46]);
    c.rect(x - 3, y - 8, 6, 6, [206, 104, 79]);
    c.rect(x - 2, y - 12, 4, 4, ivory);
    c.text(
        8,
        150,
        if blocked {
            "Beacon muffled"
        } else {
            "Beacon clear"
        },
        1,
        ivory,
    );
    c.text(
        143,
        150,
        if room > 0. { "Cave echo" } else { "Open air" },
        1,
        ivory,
    );
    c.text(251, 150, if storm { "Storm" } else { "Calm" }, 1, ivory);
    c.text(
        8,
        169,
        "Arrows walk  Space ring  1-3 music  R storm",
        1,
        ochre,
    );
    c.0
}
