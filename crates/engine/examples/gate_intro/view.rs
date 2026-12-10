//! World art is sampled in fixed logical pixels. Rain and actor animation take their phase
//! from the timeline cursor, so scrubbing restores their exact presentation.
use super::{WIDTH, pixel_canvas::PixelCanvas};
use engine::prelude::ImageAsset;
const INK: [u8; 3] = [40, 46, 59];
const GOLD: [u8; 3] = [230, 187, 112];
const PALE: [u8; 3] = [236, 226, 197];
pub(super) const ORIGIN: [i32; 2] = [-160, -76];

fn scene_rect(img: &mut PixelCanvas, x: i32, y: i32, w: i32, h: i32, color: [u8; 3]) {
    img.rect(x - ORIGIN[0], y - ORIGIN[1], w, h, color);
}
fn brick(img: &mut PixelCanvas, x: i32, y: i32, w: i32, h: i32, l: [u8; 3], d: [u8; 3]) {
    scene_rect(img, x, y, w, h, l);
    for yy in 0..h {
        for xx in 0..w {
            if yy % 6 == 5 || (xx + 5 * (yy / 6)) % 13 == 0 {
                img.dot(x - ORIGIN[0] + xx, y - ORIGIN[1] + yy, d);
            }
        }
    }
}
pub(super) fn landscape() -> ImageAsset {
    let mut img = PixelCanvas::new(660, 350, [169, 183, 177, 255]);
    for (y, c) in [
        (-21, [181, 191, 181]),
        (3, [195, 200, 179]),
        (25, [211, 205, 176]),
    ] {
        scene_rect(&mut img, -160, y, 660, 28, c);
    }
    for x in -160_i32..500 {
        let hill = 41 + (x.rem_euclid(118) - 59).abs() / 5 + (x.rem_euclid(39) - 19).abs() / 9;
        scene_rect(&mut img, x, hill, 1, 96 - hill, [131, 151, 148]);
        let bank = 59 + (x.rem_euclid(76) - 38).abs() / 4;
        scene_rect(&mut img, x, bank, 1, 100 - bank, [102, 129, 129]);
    }
    scene_rect(&mut img, -160, 98, 660, 175, [87, 120, 123]);
    for y in 109..269 {
        for x in (-156_i32..492).step_by(9) {
            if (x * 37 + y * 53).rem_euclid(23) == 0 {
                scene_rect(&mut img, x, y, 5, 1, [143, 160, 147]);
            }
        }
    }
    brick(&mut img, 166, 42, 176, 59, [116, 125, 121], [91, 106, 105]);
    for col in (166..342).step_by(12) {
        scene_rect(&mut img, col, 36, 7, 7, [120, 131, 125]);
    }
    for x in [170, 296] {
        brick(&mut img, x, 26, 30, 82, [124, 134, 127], [91, 107, 105]);
        scene_rect(&mut img, x - 2, 23, 34, 5, [150, 151, 130]);
        for offset in [0, 10, 20] {
            scene_rect(&mut img, x + offset, 17, 8, 7, [129, 140, 131]);
        }
        for (yy, ww) in [(40, 4), (66, 3)] {
            scene_rect(&mut img, x + 12, yy, ww, 10, INK);
        }
    }
    // The rounded opening remains visible when the script raises the portcullis.
    for y in 48_i32..105 {
        let inset = if y < 66 { (66 - y).pow(2) / 25 } else { 0 };
        scene_rect(&mut img, 222 + inset, y, 56 - 2 * inset, 1, [51, 68, 77]);
    }
    for i in 0..10 {
        scene_rect(
            &mut img,
            225 + i * 5,
            44 + (5_i32 - i).abs(),
            4,
            4,
            [179, 171, 139],
        );
    }
    for x in [204, 278] {
        scene_rect(&mut img, x, 43, 10, 29, [152, 85, 76]);
        scene_rect(&mut img, x + 4, 44, 2, 27, [208, 163, 99]);
        for k in 0..5 {
            scene_rect(&mut img, x + k, 72, 1, 5 - k, [152, 85, 76]);
        }
    }
    scene_rect(&mut img, -160, 100, 660, 17, [174, 161, 130]);
    for y in 101..117 {
        for x in -160_i32..500 {
            if (x * 17 + y * 23).rem_euclid(71) < 4 {
                scene_rect(&mut img, x, y, 2, 1, [149, 145, 119]);
            }
        }
    }
    brick(&mut img, -160, 117, 660, 12, [107, 114, 108], [82, 95, 95]);
    for x in (-142..495).step_by(54) {
        brick(&mut img, x, 128, 11, 26, [91, 107, 106], [74, 94, 95]);
        scene_rect(&mut img, x - 2, 152, 15, 2, [141, 158, 145]);
    }
    for x in (-140..494).step_by(39) {
        if (150..333).contains(&x) {
            continue;
        }
        scene_rect(&mut img, x, 84, 3, 17, [86, 90, 83]);
        scene_rect(&mut img, x + 3, 91, 36, 2, [104, 101, 85]);
    }
    img.0
}

pub(super) fn actor(warden: bool, tag: &str, frame: u32) -> ImageAsset {
    let mut img = PixelCanvas::new(24, 30, [0, 0, 0, 0]);
    let moving = matches!(tag, "emerge" | "walk");
    let stride = if moving { (frame / 8 % 2) as i32 } else { 0 };
    if warden {
        img.rect(5, 23, 4, 7, INK);
        img.rect(14, 23, 4, 7 - stride, INK);
        img.rect(4, 11, 15, 15, [76, 97, 98]);
        img.rect(5, 12, 5, 12, [149, 105, 76]);
        img.rect(7, 5, 10, 7, [176, 145, 113]);
        img.rect(5, 2, 13, 5, [92, 112, 115]);
        img.rect(5, 6, 14, 2, [157, 161, 140]);
        img.rect(13, 8, 3, 2, INK);
        img.rect(1, 13, 4, 6, [138, 147, 135]);
        img.rect(18, 12, 4, 7, [134, 145, 137]);
        img.rect(17, 16, 4, 4, GOLD);
        img.rect(19, 19, 2, 8, GOLD);
        img.rect(16, 24, 4, 2, GOLD);
        img.rect(9, 2, 2, 5, GOLD);
    } else {
        img.rect(7, 25, 3, 5 - stride, INK);
        img.rect(12, 25, 3, 4 + stride, INK);
        img.rect(6, 18, 10, 9, [128, 83, 65]);
        img.rect(7, 18, 3, 8, [186, 127, 82]);
        img.rect(8, 12, 7, 6, [222, 167, 119]);
        img.rect(6, 11, 11, 3, [64, 99, 94]);
        img.rect(7, 8, 6, 4, [76, 115, 104]);
        img.rect(12, 14, 2, 1, INK);
    }
    img.0
}
pub(super) fn gate() -> ImageAsset {
    let mut img = PixelCanvas::new(56, 39, [0, 0, 0, 0]);
    for x in (1..56).step_by(6) {
        img.rect(x, 0, 3, 36, [62, 62, 61]);
        img.rect(x, 0, 1, 36, [151, 134, 102]);
        img.rect(x + 1, 34, 1, 5, [97, 88, 72]);
    }
    for y in [5, 18, 29] {
        img.rect(0, y, 56, 2, [114, 103, 84]);
    }
    img.0
}
pub(super) fn raindrop() -> ImageAsset {
    let mut image = PixelCanvas::new(2, 3, [0, 0, 0, 0]);
    image.dot(1, 0, [174, 191, 183]);
    image.dot(0, 2, [174, 191, 183]);
    image.0
}
pub(super) fn hud(
    tick: u32,
    duration: u32,
    playing: bool,
    finished: bool,
    lang: &str,
    subtitle: &str,
) -> ImageAsset {
    let mut img = PixelCanvas::new(WIDTH, 46, [32, 44, 52, 255]);
    let state = if finished {
        "Passage open"
    } else if playing {
        "Playing"
    } else {
        "Paused"
    };
    let progress = ((WIDTH - 12) as u32 * tick / duration.max(1)) as i32;
    img.text(
        6,
        1,
        &format!(
            "The Floodgate    {:02}:{:02} / 00:30    {state}   {lang}",
            tick / 3600,
            tick / 60 % 60
        ),
        1,
        [170, 190, 180],
    );
    img.text(6, 13, subtitle, 1, PALE);
    img.rect(6, 27, WIDTH - 12, 3, [77, 90, 89]);
    img.rect(6, 27, progress, 3, GOLD);
    img.text(
        6,
        34,
        "Space Play   Click to scrub   S Skip   R Replay   L Language",
        1,
        [175, 193, 179],
    );
    img.0
}
