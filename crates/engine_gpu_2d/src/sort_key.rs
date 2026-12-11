//! Deterministic 64-bit bgfx-style 2D sort keys (painter order default for transparent art).

use engine_gpu::BlendMode;
use serde::{Deserialize, Serialize};

/// Named 2D render layers (`u8`, lower values draw behind higher values).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Layer2d(pub u8);

impl Layer2d {
    /// Background / terrain tiles.
    pub const GROUND: Self = Self(16);
    /// Static world props / decals.
    pub const PROPS: Self = Self(48);
    /// Y-sorted characters and interactive entities.
    pub const ACTORS: Self = Self(96);
    /// Emissive / additive light glows and particles.
    pub const FX: Self = Self(160);
    /// Screen-space / world-space UI overlays.
    pub const UI: Self = Self(224);
}

/// Packed 64-bit sort key for deterministic 2D draw ordering.
///
/// Bit layout (MSB -> LSB):
/// - `[63..56]` `layer: u8`
/// - `[55..53]` `blend_bucket: u8` (`0` = Opaque, `1` = AlphaBlend/Premultiplied, `2` = Additive)
/// - `[52..32]` `order_21: u32` (quantized Y / painter order; sequential mode preserves exact back-to-front art order)
/// - `[31..16]` `texture_bucket: u16` (batches identical textures when layer + blend + order match)
/// - `[15..0]`  `sequence: u16` (deterministic submission tie-breaker)
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SortKey2d(u64);

impl SortKey2d {
    const ORDER_MAX: u32 = (1u32 << 21) - 1;
    const ORDER_BIAS: f32 = 16_384.0;
    const ORDER_SCALE: f32 = 16.0;

    /// Builds a deterministic 64-bit sort key.
    #[must_use]
    pub fn new(
        layer: Layer2d,
        blend: BlendMode,
        sort_y: f32,
        texture_bucket: u16,
        sequence: u16,
    ) -> Self {
        let blend_bits: u64 = match blend {
            BlendMode::Opaque => 0,
            BlendMode::AlphaBlend | BlendMode::PremultipliedAlpha => 1,
            BlendMode::Additive => 2,
            _ => 1,
        };
        let quantized = quantize_sort_y(sort_y);
        let key = (u64::from(layer.0) << 56)
            | (blend_bits << 53)
            | (u64::from(quantized) << 32)
            | (u64::from(texture_bucket) << 16)
            | u64::from(sequence);
        Self(key)
    }

    /// Raw packed `u64` sort key.
    #[must_use]
    pub const fn raw(self) -> u64 {
        self.0
    }
}

fn quantize_sort_y(y: f32) -> u32 {
    if !y.is_finite() {
        return 0;
    }
    let shifted = ((y + SortKey2d::ORDER_BIAS) * SortKey2d::ORDER_SCALE).round();
    #[allow(clippy::cast_precision_loss)]
    let max_f = SortKey2d::ORDER_MAX as f32;
    let clamped = shifted.clamp(0.0, max_f);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let out = clamped as u32;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sort_keys_order_layer_then_blend_then_y_then_sequence() {
        let ground = SortKey2d::new(Layer2d::GROUND, BlendMode::Opaque, 100.0, 2, 0);
        let actor_back = SortKey2d::new(Layer2d::ACTORS, BlendMode::AlphaBlend, 20.0, 1, 5);
        let actor_front = SortKey2d::new(Layer2d::ACTORS, BlendMode::AlphaBlend, 30.0, 1, 1);
        let actor_tie_a = SortKey2d::new(Layer2d::ACTORS, BlendMode::AlphaBlend, 30.0, 1, 2);
        let fx_add = SortKey2d::new(Layer2d::FX, BlendMode::Additive, 0.0, 0, 0);

        assert!(ground < actor_back);
        assert!(actor_back < actor_front);
        assert!(actor_front < actor_tie_a);
        assert!(actor_tie_a < fx_add);
    }

    #[test]
    fn non_finite_sort_y_never_panics_or_produces_nan_order() {
        let nan = SortKey2d::new(Layer2d::ACTORS, BlendMode::Opaque, f32::NAN, 0, 0);
        let inf = SortKey2d::new(Layer2d::ACTORS, BlendMode::Opaque, f32::INFINITY, 0, 0);
        assert_eq!(
            nan,
            SortKey2d::new(Layer2d::ACTORS, BlendMode::Opaque, f32::NAN, 0, 0)
        );
        assert_eq!(inf, nan);
    }
}
