//! Pixel art for the breaking wall: sky, ground, and the wall's bricks and mortar.
use super::pixel_canvas::PixelCanvas;
use engine::prelude::ImageAsset;

pub const SKY: [u8; 3] = [118, 160, 196];
pub const GROUND: [u8; 3] = [96, 78, 58];
pub const BRICK: [u8; 3] = [178, 74, 52];
pub const MORTAR: [u8; 3] = [214, 204, 180];

pub fn backdrop() -> ImageAsset {
    let mut c = PixelCanvas::new(320, 200, [SKY[0], SKY[1], SKY[2], 255]);
    c.rect(0, 160, 320, 40, GROUND);
    c.0
}

/// 128 by 64 pixels: the 4 m by 2 m wall at 32 px per metre, courses of 0.5 m by 0.25 m
/// bricks, every other course offset by half a brick, as the recipe lays them.
pub fn wall() -> ImageAsset {
    let mut c = PixelCanvas::new(128, 64, [MORTAR[0], MORTAR[1], MORTAR[2], 255]);
    for course in 0..8 {
        let y = 64 - (course + 1) * 8;
        let offset = if course % 2 == 1 { 8 } else { 0 };
        let mut x = -offset;
        while x < 128 {
            let x0 = x.max(0);
            let x1 = (x + 16).min(128);
            // One pixel of mortar on the right and top of each brick.
            c.rect(x0, y + 1, x1 - x0 - 1, 7, BRICK);
            x += 16;
        }
    }
    c.0
}
