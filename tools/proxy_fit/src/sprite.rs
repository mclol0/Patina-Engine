//! Sprites as the fit tool sees them: decoded straight-alpha RGBA8, the opaque bbox, the foot
//! pivot and the HD registration (ADR-0007 §4.1, L2a addendum §2.6).

use std::fmt;

use engine_assets::ImageAsset;
use engine_render::lighting::cpu::IRect;

use crate::sha256;

/// A texel is opaque iff its alpha byte is greater than this (the KIT convention).
pub const ALPHA_OPAQUE: u8 = 8;

/// A decoded sprite image: `width × height` straight-alpha RGBA8, row-major.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sprite {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Why a sprite could not be built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpriteError {
    /// The PNG did not decode.
    Decode(String),
    /// The byte count is not `width × height × 4`.
    BadSize { width: u32, height: u32, len: usize },
}

impl fmt::Display for SpriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Decode(e) => write!(f, "image does not decode: {e}"),
            Self::BadSize { width, height, len } => {
                write!(f, "{len} RGBA bytes do not make a {width}x{height} image")
            }
        }
    }
}

impl std::error::Error for SpriteError {}

impl Sprite {
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Result<Self, SpriteError> {
        if rgba.len() != width as usize * height as usize * 4 {
            return Err(SpriteError::BadSize {
                width,
                height,
                len: rgba.len(),
            });
        }
        Ok(Self {
            width,
            height,
            rgba,
        })
    }

    /// Decodes a PNG to straight-alpha RGBA8 with the engine's decoder: grey becomes
    /// `(g, g, g)`, RGB gets alpha 255, palettes and `tRNS` are expanded, 16-bit samples keep
    /// their high byte.
    pub fn from_png(bytes: &[u8]) -> Result<Self, SpriteError> {
        let img =
            ImageAsset::from_png_bytes(bytes).map_err(|e| SpriteError::Decode(e.to_string()))?;
        Self::new(img.width, img.height, img.rgba8)
    }

    /// The engine image with the same bytes.
    pub fn to_image(&self) -> ImageAsset {
        ImageAsset {
            width: self.width,
            height: self.height,
            rgba8: self.rgba.clone(),
        }
    }

    fn index(&self, x: u32, y: u32) -> usize {
        (y as usize * self.width as usize + x as usize) * 4
    }

    /// The RGBA bytes of texel `(x, y)`.
    pub fn texel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = self.index(x, y);
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }

    pub fn alpha(&self, x: u32, y: u32) -> u8 {
        self.rgba[self.index(x, y) + 3]
    }

    /// `alpha > 8` per texel, row-major.
    pub fn opaque_mask(&self) -> Vec<bool> {
        self.rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[3] > ALPHA_OPAQUE)
            .collect()
    }

    /// The opaque (`alpha > 8`) bbox, right and bottom exclusive; `None` without an opaque texel.
    pub fn opaque_bbox(&self) -> Option<IRect> {
        mask_bbox(&self.opaque_mask(), self.width, self.height)
    }

    /// The `alpha > 0` bbox (Pillow `getbbox` on an RGBA image).
    pub fn nonzero_bbox(&self) -> Option<IRect> {
        let m: Vec<bool> = self
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[3] > 0)
            .collect();
        mask_bbox(&m, self.width, self.height)
    }

    /// The sub-image `r` (clamped to the image).
    pub fn crop(&self, r: IRect) -> Sprite {
        let x0 = r.x0.clamp(0, self.width as i32) as u32;
        let y0 = r.y0.clamp(0, self.height as i32) as u32;
        let x1 = r.x1.clamp(x0 as i32, self.width as i32) as u32;
        let y1 = r.y1.clamp(y0 as i32, self.height as i32) as u32;
        let mut rgba = Vec::with_capacity(((x1 - x0) * (y1 - y0) * 4) as usize);
        for y in y0..y1 {
            let a = self.index(x0, y);
            let b = self.index(x1, y);
            rgba.extend_from_slice(&self.rgba[a..b]);
        }
        Sprite {
            width: x1 - x0,
            height: y1 - y0,
            rgba,
        }
    }

    /// `crop_to_bbox`: the image cropped to its `alpha > 0` bbox (unchanged when fully
    /// transparent, as Pillow's `crop(None)`).
    pub fn crop_to_bbox(&self) -> Sprite {
        match self.nonzero_bbox() {
            Some(r) => self.crop(r),
            None => self.clone(),
        }
    }

    /// The 1x foot pivot `((x0 + x1 + 1) div 2, y1)` of the opaque bbox (exclusive right and
    /// bottom): KIT `foot_anchor`, LP `pivot_px`.
    pub fn pivot_px(&self) -> Option<[i32; 2]> {
        self.opaque_bbox()
            .map(|b| [(b.x0 + b.x1 + 1).div_euclid(2), b.y1])
    }

    /// `sha256(u32le width ‖ u32le height ‖ RGBA)`: pins decoded pixels, never encoded bytes.
    pub fn decoded_sha256(&self) -> String {
        let mut h = sha256::Sha256::new();
        h.update(&self.width.to_le_bytes());
        h.update(&self.height.to_le_bytes());
        h.update(&self.rgba);
        sha256::hex(&h.finish())
    }
}

/// The bbox of the `true` texels of a row-major `width × height` mask (exclusive right and
/// bottom), `None` when there is none.
pub fn mask_bbox(mask: &[bool], width: u32, height: u32) -> Option<IRect> {
    let w = width as usize;
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
    let mut any = false;
    for y in 0..height as usize {
        for x in 0..w {
            if mask[y * w + x] {
                any = true;
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    any.then(|| IRect::new(x0 as i32, y0 as i32, x1 as i32, y1 as i32))
}

/// HD registration (ADR-0007 §4.1): HD art never derives its own pivot; it is the 1x
/// `foot_anchor` divided by `texel_scale`, in the HD image's texels. `None` unless that lands on
/// whole texels.
pub fn registered_pivot(foot_anchor_1x: [i32; 2], texel_scale: f64) -> Option<[i32; 2]> {
    if !(texel_scale.is_finite() && texel_scale > 0.0) {
        return None;
    }
    let p = [
        f64::from(foot_anchor_1x[0]) / texel_scale,
        f64::from(foot_anchor_1x[1]) / texel_scale,
    ];
    (p[0].fract() == 0.0 && p[1].fract() == 0.0).then_some([p[0] as i32, p[1] as i32])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sprite(w: u32, h: u32, alpha: &[u8]) -> Sprite {
        let rgba = alpha.iter().flat_map(|&a| [10, 20, 30, a]).collect();
        Sprite::new(w, h, rgba).unwrap()
    }

    #[test]
    fn pivot_is_bottom_centre_of_the_alpha_gt_8_bbox() {
        // opaque columns 1..4 (exclusive 4) on rows 0..2; a byte of 8 is not opaque
        #[rustfmt::skip]
        let a = [
            0, 255, 255, 255, 8,
            0, 9,   0,   255, 0,
            0, 0,   0,   0,   8,
        ];
        let s = sprite(5, 3, &a);
        let b = s.opaque_bbox().unwrap();
        assert_eq!((b.x0, b.y0, b.x1, b.y1), (1, 0, 4, 2));
        // (1 + 4 + 1) div 2 = 3: the odd sum rounds up
        assert_eq!(s.pivot_px(), Some([3, 2]));
        let nz = s.nonzero_bbox().unwrap();
        assert_eq!((nz.x0, nz.y0, nz.x1, nz.y1), (1, 0, 5, 3));
        let c = s.crop_to_bbox();
        assert_eq!((c.width, c.height), (4, 3));
        assert_eq!(c.alpha(0, 0), 255);
        assert!(sprite(2, 1, &[0, 8]).pivot_px().is_none());
    }

    #[test]
    fn decoded_hash_covers_size_and_bytes() {
        let a = sprite(2, 1, &[1, 2]);
        let b = sprite(1, 2, &[1, 2]);
        assert_ne!(a.decoded_sha256(), b.decoded_sha256());
        assert_eq!(registered_pivot([19, 58], 0.5), Some([38, 116]));
        assert_eq!(registered_pivot([19, 58], 1.0), Some([19, 58]));
        assert_eq!(registered_pivot([19, 58], 2.0), None);
    }
}
