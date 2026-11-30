//! RGBA colour representation with linear and sRGB helpers.

use glam::Vec4;
use serde::{Deserialize, Serialize};

/// Straight-alpha RGBA colour stored as normalized `[0.0, 1.0]` floats in artist sRGB space.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Color {
    /// Red channel `[0.0, 1.0]`.
    pub r: f32,
    /// Green channel `[0.0, 1.0]`.
    pub g: f32,
    /// Blue channel `[0.0, 1.0]`.
    pub b: f32,
    /// Alpha channel `[0.0, 1.0]`.
    pub a: f32,
}

impl Color {
    /// Opaque black.
    pub const BLACK: Self = Self::rgb(0.0, 0.0, 0.0);
    /// Opaque white.
    pub const WHITE: Self = Self::rgb(1.0, 1.0, 1.0);
    /// Fully transparent black.
    pub const TRANSPARENT: Self = Self::rgba(0.0, 0.0, 0.0, 0.0);

    /// Creates an opaque colour from `[0.0, 1.0]` channels.
    #[inline]
    pub const fn rgb(r: f32, g: f32, b: f32) -> Self {
        Self { r, g, b, a: 1.0 }
    }

    /// Creates an RGBA colour from `[0.0, 1.0]` channels.
    #[inline]
    pub const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// Creates an RGBA colour from 8-bit integer channels (`0..=255`).
    #[inline]
    pub fn from_rgba8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self {
            r: f32::from(r) / 255.0,
            g: f32::from(g) / 255.0,
            b: f32::from(b) / 255.0,
            a: f32::from(a) / 255.0,
        }
    }

    /// Parses a `#RRGGBB` or `#RRGGBBAA` (with or without leading `#`) hex string.
    pub fn from_hex(hex: &str) -> Option<Self> {
        let s = hex.strip_prefix('#').unwrap_or(hex);
        match s.len() {
            6 => {
                let r = u8::from_str_radix(&s[0..2], 16).ok()?;
                let g = u8::from_str_radix(&s[2..4], 16).ok()?;
                let b = u8::from_str_radix(&s[4..6], 16).ok()?;
                Some(Self::from_rgba8(r, g, b, 255))
            }
            8 => {
                let r = u8::from_str_radix(&s[0..2], 16).ok()?;
                let g = u8::from_str_radix(&s[2..4], 16).ok()?;
                let b = u8::from_str_radix(&s[4..6], 16).ok()?;
                let a = u8::from_str_radix(&s[6..8], 16).ok()?;
                Some(Self::from_rgba8(r, g, b, a))
            }
            _ => None,
        }
    }

    /// Converts an sRGB channel value in `[0.0, 1.0]` to linear light for `wgpu::Color` clears
    /// on sRGB surfaces so hardware re-encoding produces the exact sRGB byte value.
    #[inline]
    pub fn srgb_channel_to_linear(c: f32) -> f64 {
        let c = f64::from(c.clamp(0.0, 1.0));
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    /// Returns linear-light `[r, g, b, a]` as `f64` for `wgpu::Color` on sRGB targets.
    #[inline]
    pub fn to_linear_f64(self) -> [f64; 4] {
        [
            Self::srgb_channel_to_linear(self.r),
            Self::srgb_channel_to_linear(self.g),
            Self::srgb_channel_to_linear(self.b),
            f64::from(self.a),
        ]
    }

    /// Returns raw `[r, g, b, a]` as `f32` array.
    #[inline]
    pub const fn to_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }

    /// Returns raw `Vec4`.
    #[inline]
    pub const fn to_vec4(self) -> Vec4 {
        Vec4::new(self.r, self.g, self.b, self.a)
    }
}

impl Default for Color {
    fn default() -> Self {
        Self::WHITE
    }
}
