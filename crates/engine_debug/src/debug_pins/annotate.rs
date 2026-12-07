//! Pure-Rust RGBA8 software frame annotator & PNG codec (`#![forbid(unsafe_code)]`, `ADR-0011` `S1`).
//!
//! Renders high-contrast pin crosshairs (`Point`) or `2 px` selection boxes (`RegionBox`),
//! hit-entity AABB outlines + foot-contact markers, and a clamped `DBG-YYYYMMDD-<base32>`
//! coordinate badge onto a copy of `frame_clean` to produce `frame_annotated.png`.

use std::io::Cursor;

use crate::debug_pins::unproject::PinKind;

/// Tightly-packed straight-alpha `RGBA8` image buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaImage {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Row-major `width * height * 4` RGBA8 bytes.
    pub rgba8: Vec<u8>,
}

impl RgbaImage {
    /// Creates a solid-filled `width × height` RGBA8 image.
    pub fn solid(width: u32, height: u32, rgba: [u8; 4]) -> Self {
        let mut rgba8 = Vec::with_capacity((width as usize) * (height as usize) * 4);
        for _ in 0..(width as usize * height as usize) {
            rgba8.extend_from_slice(&rgba);
        }
        Self {
            width,
            height,
            rgba8,
        }
    }

    /// Wraps raw RGBA8 bytes after verifying exact `width * height * 4` byte length.
    pub fn from_raw(width: u32, height: u32, rgba8: Vec<u8>) -> Result<Self, String> {
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| "image dimension overflow".to_owned())?;
        if width == 0 || height == 0 || rgba8.len() != expected {
            return Err(format!(
                "invalid RGBA8 buffer length {} for {}x{} image (expected {})",
                rgba8.len(),
                width,
                height,
                expected
            ));
        }
        Ok(Self {
            width,
            height,
            rgba8,
        })
    }

    /// Reads the `[R, G, B, A]` pixel at `(x, y)`.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = ((y * self.width + x) as usize) * 4;
        Some([
            self.rgba8[i],
            self.rgba8[i + 1],
            self.rgba8[i + 2],
            self.rgba8[i + 3],
        ])
    }

    /// Alpha-blends `src` (`[R, G, B, A]`) onto `(x, y)` if inside image bounds.
    #[inline]
    pub fn blend_pixel(&mut self, x: i32, y: i32, src: [u8; 4]) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let idx = ((y as u32 * self.width + x as u32) as usize) * 4;
        let sa = u32::from(src[3]);
        if sa == 255 {
            self.rgba8[idx..idx + 4].copy_from_slice(&src);
        } else if sa > 0 {
            let inv = 255 - sa;
            for (c, &sc) in src.iter().enumerate().take(3) {
                let blended =
                    (u32::from(sc) * sa + u32::from(self.rgba8[idx + c]) * inv + 127) / 255;
                self.rgba8[idx + c] = blended.min(255) as u8;
            }
            let out_a = sa + (u32::from(self.rgba8[idx + 3]) * inv + 127) / 255;
            self.rgba8[idx + 3] = out_a.min(255) as u8;
        }
    }

    /// Encodes this image into standard 8-bit RGBA PNG bytes.
    pub fn encode_png(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, self.width, self.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder
                .write_header()
                .map_err(|e| format!("PNG header encode failed: {e}"))?;
            writer
                .write_image_data(&self.rgba8)
                .map_err(|e| format!("PNG data encode failed: {e}"))?;
        }
        Ok(out)
    }

    /// Decodes an 8-bit RGBA or RGB PNG byte slice back into an [`RgbaImage`].
    pub fn decode_png(bytes: &[u8]) -> Result<Self, String> {
        let decoder = png::Decoder::new(Cursor::new(bytes));
        let mut reader = decoder
            .read_info()
            .map_err(|e| format!("PNG decode header failed: {e}"))?;
        let buf_len = reader
            .output_buffer_size()
            .ok_or_else(|| "PNG output buffer size overflow".to_owned())?;
        let mut raw = vec![0u8; buf_len];
        let info = reader
            .next_frame(&mut raw)
            .map_err(|e| format!("PNG decode frame failed: {e}"))?;
        let slice = &raw[..info.buffer_size()];
        let rgba8 = match info.color_type {
            png::ColorType::Rgba => slice.to_vec(),
            png::ColorType::Rgb => {
                let mut out =
                    Vec::with_capacity((info.width as usize) * (info.height as usize) * 4);
                for &[r, g, b] in slice.as_chunks::<3>().0 {
                    out.extend_from_slice(&[r, g, b, 255]);
                }
                out
            }
            other => {
                return Err(format!("unsupported PNG color type {other:?}"));
            }
        };
        Self::from_raw(info.width, info.height, rgba8)
    }
}

/// Overlay specification rendered onto `frame_clean` to produce `frame_annotated.png`.
#[derive(Debug, Clone)]
pub struct AnnotationSpec {
    /// `Point` or `RegionBox`.
    pub kind: PinKind,
    /// Anchor physical window pixel `[x, y]`.
    pub anchor_px: [f32; 2],
    /// Optional `[min_px, max_px]` physical coordinates for `RegionBox`.
    pub region_box_px: Option<[[f32; 2]; 2]>,
    /// Optional hit-entity physical-pixel AABB `[min_x, min_y, max_x, max_y]`.
    pub hit_aabb_px: Option<[f32; 4]>,
    /// Optional foot-contact physical pixel `[x, y]`.
    pub foot_contact_px: Option<[f32; 2]>,
    /// Compact ASCII badge text (`"DBG-20261207-9K4M2P | (142.0, 88.0)"`).
    pub badge_text: String,
}

const DARK_HALO: [u8; 4] = [14, 17, 24, 245];
const PIN_CORAL: [u8; 4] = [255, 78, 82, 255];
const HIT_EMERALD: [u8; 4] = [48, 232, 160, 245];
const FOOT_GOLD: [u8; 4] = [255, 212, 96, 255];
const BADGE_BG: [u8; 4] = [16, 20, 29, 232];
const BADGE_TEXT: [u8; 4] = [246, 248, 252, 255];

/// Renders `spec` onto a cloned copy of `clean` without mutating `clean`.
pub fn annotate_clean_frame(clean: &RgbaImage, spec: &AnnotationSpec) -> RgbaImage {
    let mut img = clean.clone();

    // 1. Hit-entity AABB outline (2px emerald with 1px outer dark halo).
    if let Some(aabb) = spec.hit_aabb_px {
        let x0 = aabb[0].round() as i32;
        let y0 = aabb[1].round() as i32;
        let x1 = aabb[2].round() as i32;
        let y1 = aabb[3].round() as i32;
        draw_rect_outline(&mut img, x0 - 1, y0 - 1, x1 + 1, y1 + 1, 1, DARK_HALO);
        draw_rect_outline(&mut img, x0, y0, x1, y1, 2, HIT_EMERALD);
    }

    // 2. Foot-contact tick (small golden diamond/horizontal bar).
    if let Some(foot) = spec.foot_contact_px {
        let fx = foot[0].round() as i32;
        let fy = foot[1].round() as i32;
        fill_rect(&mut img, fx - 5, fy - 2, fx + 5, fy + 2, DARK_HALO);
        fill_rect(&mut img, fx - 4, fy - 1, fx + 4, fy + 1, FOOT_GOLD);
    }

    // 3. Primary pin marker (Point crosshair or 2px RegionBox).
    let (badge_anchor_x, badge_anchor_y) = match (spec.kind, spec.region_box_px) {
        (PinKind::RegionBox, Some([lo, hi])) => {
            let x0 = lo[0].round() as i32;
            let y0 = lo[1].round() as i32;
            let x1 = hi[0].round() as i32;
            let y1 = hi[1].round() as i32;
            draw_rect_outline(&mut img, x0 - 1, y0 - 1, x1 + 1, y1 + 1, 1, DARK_HALO);
            draw_rect_outline(&mut img, x0 + 2, y0 + 2, x1 - 2, y1 - 2, 1, DARK_HALO);
            draw_rect_outline(&mut img, x0, y0, x1, y1, 2, PIN_CORAL);
            (x0, y0)
        }
        _ => {
            let cx = spec.anchor_px[0].round() as i32;
            let cy = spec.anchor_px[1].round() as i32;
            draw_crosshair(&mut img, cx, cy);
            (cx, cy)
        }
    };

    // 4. Clamped ID & coordinate pill badge.
    if !spec.badge_text.is_empty() {
        let font_scale = if img.height >= 600 { 2 } else { 1 };
        draw_badge(
            &mut img,
            badge_anchor_x,
            badge_anchor_y,
            &spec.badge_text,
            font_scale,
        );
    }

    img
}

fn fill_rect(img: &mut RgbaImage, x0: i32, y0: i32, x1: i32, y1: i32, color: [u8; 4]) {
    let min_x = x0.min(x1).max(0);
    let max_x = x0.max(x1).min(img.width as i32 - 1);
    let min_y = y0.min(y1).max(0);
    let max_y = y0.max(y1).min(img.height as i32 - 1);
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            img.blend_pixel(x, y, color);
        }
    }
}

fn draw_rect_outline(
    img: &mut RgbaImage,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    thickness: i32,
    color: [u8; 4],
) {
    let lx = x0.min(x1);
    let rx = x0.max(x1);
    let ty = y0.min(y1);
    let by = y0.max(y1);
    let t = thickness.max(1) - 1;
    fill_rect(img, lx, ty, rx, ty + t, color);
    fill_rect(img, lx, by - t, rx, by, color);
    fill_rect(img, lx, ty, lx + t, by, color);
    fill_rect(img, rx - t, ty, rx, by, color);
}

fn draw_crosshair(img: &mut RgbaImage, cx: i32, cy: i32) {
    // Keep a 3px inner gap around `(cx, cy)` so the pinned pixel itself stays inspectable!
    let gap = 4;
    let arm = 14;
    // Outer dark halo
    fill_rect(img, cx - arm - 1, cy - 2, cx - gap + 1, cy + 2, DARK_HALO);
    fill_rect(img, cx + gap - 1, cy - 2, cx + arm + 1, cy + 2, DARK_HALO);
    fill_rect(img, cx - 2, cy - arm - 1, cx + 2, cy - gap + 1, DARK_HALO);
    fill_rect(img, cx - 2, cy + gap - 1, cx + 2, cy + arm + 1, DARK_HALO);
    draw_rect_outline(img, cx - 7, cy - 7, cx + 7, cy + 7, 1, DARK_HALO);

    // Inner bright coral 2px arms
    fill_rect(img, cx - arm, cy - 1, cx - gap, cy, PIN_CORAL);
    fill_rect(img, cx + gap, cy - 1, cx + arm, cy, PIN_CORAL);
    fill_rect(img, cx - 1, cy - arm, cx, cy - gap, PIN_CORAL);
    fill_rect(img, cx - 1, cy + gap, cx, cy + arm, PIN_CORAL);
    draw_rect_outline(img, cx - 6, cy - 6, cx + 6, cy + 6, 1, PIN_CORAL);
}

fn draw_badge(img: &mut RgbaImage, anchor_x: i32, anchor_y: i32, text: &str, scale: i32) {
    let s = scale.max(1);
    let chars: Vec<char> = text.chars().take(68).collect();
    let glyph_advance = 6 * s;
    let text_w = (chars.len() as i32) * glyph_advance - s;
    let text_h = 7 * s;
    let pad_x = 5 * s;
    let pad_y = 4 * s;
    let box_w = text_w + pad_x * 2;
    let box_h = text_h + pad_y * 2;

    let mut bx = anchor_x + 12;
    let mut by = anchor_y - box_h - 12;
    if by < 4 {
        by = anchor_y + 16;
    }
    let max_x = (img.width as i32 - box_w - 4).max(2);
    let max_y = (img.height as i32 - box_h - 4).max(2);
    bx = bx.clamp(2, max_x);
    by = by.clamp(2, max_y);

    fill_rect(img, bx, by, bx + box_w, by + box_h, BADGE_BG);
    draw_rect_outline(img, bx, by, bx + box_w, by + box_h, 1, PIN_CORAL);

    let mut cursor_x = bx + pad_x;
    let cursor_y = by + pad_y;
    for ch in chars {
        let rows = glyph_5x7(ch);
        for (ry, &row_bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if (row_bits >> (4 - rx)) & 1 != 0 {
                    fill_rect(
                        img,
                        cursor_x + rx * s,
                        cursor_y + (ry as i32) * s,
                        cursor_x + (rx + 1) * s - 1,
                        cursor_y + (ry as i32 + 1) * s - 1,
                        BADGE_TEXT,
                    );
                }
            }
        }
        cursor_x += glyph_advance;
    }
}

fn glyph_5x7(c: char) -> [u8; 7] {
    match c.to_ascii_uppercase() {
        '0' => [
            0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
        '1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        '2' => [
            0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111,
        ],
        '3' => [
            0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        '4' => [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        '5' => [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
        '6' => [
            0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
        '7' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        '8' => [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        '9' => [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
        ],
        'A' => [
            0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'B' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110,
        ],
        'C' => [
            0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110,
        ],
        'D' => [
            0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100,
        ],
        'E' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
        ],
        'F' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'G' => [
            0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110,
        ],
        'H' => [
            0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'I' => [
            0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        'J' => [
            0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100,
        ],
        'K' => [
            0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001,
        ],
        'L' => [
            0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111,
        ],
        'M' => [
            0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001,
        ],
        'N' => [
            0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001,
        ],
        'O' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'P' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'Q' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101,
        ],
        'R' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001,
        ],
        'S' => [
            0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        'T' => [
            0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'U' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'V' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100,
        ],
        'W' => [
            0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001,
        ],
        'X' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001,
        ],
        'Y' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'Z' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111,
        ],
        '-' => [
            0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000,
        ],
        '.' => [
            0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100,
        ],
        ',' => [
            0b00000, 0b00000, 0b00000, 0b00000, 0b00100, 0b00100, 0b01000,
        ],
        ':' => [
            0b00000, 0b00100, 0b00100, 0b00000, 0b00100, 0b00100, 0b00000,
        ],
        '|' => [
            0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        '(' => [
            0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010,
        ],
        ')' => [
            0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000,
        ],
        '=' => [
            0b00000, 0b00000, 0b11111, 0b00000, 0b11111, 0b00000, 0b00000,
        ],
        '/' => [
            0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000,
        ],
        '_' => [
            0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b11111,
        ],
        '@' => [
            0b01110, 0b10001, 0b10111, 0b10101, 0b10110, 0b10000, 0b01111,
        ],
        ' ' => [0; 7],
        _ => [
            0b11111, 0b10001, 0b00010, 0b00100, 0b00000, 0b00100, 0b00000,
        ],
    }
}
