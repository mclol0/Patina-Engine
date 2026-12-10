//! Raster drawing for the World2d sample HUDs, using the shared 5 by 9 bitmap face.
use super::pixel_glyphs::GLYPHS;
use engine::prelude::ImageAsset;

#[derive(Clone)]
pub struct PixelCanvas(pub ImageAsset);

impl PixelCanvas {
    pub fn new(width: i32, height: i32, background: [u8; 4]) -> Self {
        Self(ImageAsset {
            width: width as u32,
            height: height as u32,
            rgba8: background.repeat((width * height) as usize),
        })
    }
    pub fn dot(&mut self, x: i32, y: i32, ink: [u8; 3]) {
        if x < 0 || y < 0 || x >= self.0.width as i32 || y >= self.0.height as i32 {
            return;
        }
        let index = ((y as u32 * self.0.width + x as u32) * 4) as usize;
        self.0.rgba8[index..index + 4].copy_from_slice(&[ink[0], ink[1], ink[2], 255]);
    }
    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, ink: [u8; 3]) {
        for yy in y..y + h {
            for xx in x..x + w {
                self.dot(xx, yy, ink);
            }
        }
    }
    pub fn text(&mut self, mut x: i32, y: i32, text: &str, scale: i32, ink: [u8; 3]) {
        for byte in text.bytes() {
            if (b'!'..=b'~').contains(&byte) {
                for (row, mask) in GLYPHS[(byte - b'!') as usize].iter().enumerate() {
                    for col in 0..5 {
                        if mask & (16 >> col) != 0 {
                            self.rect(x + col * scale, y + row as i32 * scale, scale, scale, ink);
                        }
                    }
                }
            }
            x += 6 * scale;
        }
    }
}
