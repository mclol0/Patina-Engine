//! `PostFog`: world-locked value-noise / flat fog state and CPU mirrors (ADR-0006 §7).

use engine_assets::{AssetServer, ImageAsset};
use glam::{UVec2, Vec2};

use crate::gpu::GpuContext;
use crate::look::FogSettings;
use crate::post::next_generation;
use crate::sprite_batch::{GpuTexture, upload_texture};

#[derive(Debug, Default)]
pub(crate) struct FogState {
    offset: Vec2,
    noise: Option<(u64, u64, GpuTexture)>,
}

impl FogState {
    /// Accumulates drift (frame-rate independent, no jump when `FrameGlobals::time` wraps at 4096 s).
    pub(crate) fn advance(
        &mut self,
        s: &FogSettings,
        noise_size: UVec2,
        delta: f32,
        reduced_motion: bool,
    ) {
        if reduced_motion || !s.enabled {
            return;
        }
        let period =
            (noise_size.max(UVec2::ONE).as_vec2() * s.noise_world_px.max(1e-4)).max(Vec2::ONE);
        self.offset = (self.offset + s.drift * delta).rem_euclid(period);
    }

    /// Whole scene texels: the fog moves texel by texel like the art.
    pub(crate) fn snapped_offset(&self, zoom: u32) -> Vec2 {
        let z = zoom.max(1) as f32;
        (self.offset * z).round() / z
    }

    pub(crate) fn noise_view(
        &mut self,
        gpu: &GpuContext,
        s: &FogSettings,
        assets: &AssetServer,
    ) -> Option<&wgpu::TextureView> {
        let handle = s.noise.as_ref()?;
        let id = handle.id().raw();
        if self
            .noise
            .as_ref()
            .is_none_or(|(cached, _, _)| *cached != id)
        {
            let image = assets.get(handle)?;
            let texture = upload_texture(
                gpu,
                "fog_noise",
                UVec2::new(image.width, image.height),
                wgpu::TextureFormat::Rgba8Unorm,
                &image.rgba8,
            )?;
            self.noise = Some((id, next_generation(), texture));
        }
        self.noise.as_ref().map(|(_, _, t)| &t.view)
    }

    pub(crate) fn noise_size(&self) -> Option<UVec2> {
        self.noise.as_ref().map(|(_, _, t)| t.size)
    }

    /// The cached noise view for the resolve bind group (`noise_view` only refreshes the cache).
    pub(crate) fn cached_view(&self) -> Option<&wgpu::TextureView> {
        self.noise.as_ref().map(|(_, _, t)| &t.view)
    }

    /// `0` when no noise texture is cached (the dummy is bound).
    pub(crate) fn noise_generation(&self) -> u64 {
        self.noise.as_ref().map_or(0, |(_, g, _)| *g)
    }

    pub(crate) fn invalidate_image(&mut self, id: u64) {
        if self
            .noise
            .as_ref()
            .is_some_and(|(cached, _, _)| *cached == id)
        {
            self.noise = None;
        }
    }
}

/// Deterministic tileable value noise (`R = G = B`), `cells` lattice cells per tile, smoothstep blend.
pub fn fog_noise_value(size: u32, cells: u32, seed: u32) -> ImageAsset {
    let size = size.max(1);
    let cells = cells.clamp(1, size);
    let hash = |x: u32, y: u32| -> f32 {
        let mut h = x.wrapping_mul(0x8da6_b343)
            ^ y.wrapping_mul(0xd816_3841)
            ^ seed.wrapping_mul(0xcb1a_b31f);
        h ^= h >> 13;
        h = h.wrapping_mul(0x5bd1_e995);
        h ^= h >> 15;
        (h & 0xffff) as f32 / 65535.0
    };
    let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
    let cell = size as f32 / cells as f32;
    let mut rgba8 = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (fx, fy) = ((x as f32 + 0.5) / cell, (y as f32 + 0.5) / cell);
            let (x0, y0) = (fx.floor() as u32 % cells, fy.floor() as u32 % cells);
            let (x1, y1) = ((x0 + 1) % cells, (y0 + 1) % cells);
            let (tx, ty) = (smooth(fx.fract()), smooth(fy.fract()));
            let top = hash(x0, y0) * (1.0 - tx) + hash(x1, y0) * tx;
            let bottom = hash(x0, y1) * (1.0 - tx) + hash(x1, y1) * tx;
            let v = ((top * (1.0 - ty) + bottom * ty) * 255.0).round() as u8;
            rgba8.extend_from_slice(&[v, v, v, 255]);
        }
    }
    ImageAsset {
        width: size,
        height: size,
        rgba8,
    }
}

/// Mirror of `fog_density` (red channel, wrapped manual bilinear).
#[doc(hidden)]
pub fn fog_density_cpu(noise: &ImageAsset, world: Vec2, noise_world_px: f32) -> f32 {
    let (w, h) = (noise.width.max(1), noise.height.max(1));
    let size = Vec2::new(w as f32, h as f32);
    let n = world / noise_world_px - Vec2::splat(0.5);
    let wrapped = (n - size * (n / size).floor()).max(Vec2::ZERO);
    let base = wrapped.floor();
    let f = wrapped - base;
    let (x0, y0) = ((base.x as u32).min(w - 1), (base.y as u32).min(h - 1));
    let (x1, y1) = ((x0 + 1) % w, (y0 + 1) % h);
    let at = |x: u32, y: u32| f32::from(noise.rgba8[((y * w + x) * 4) as usize]) / 255.0;
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    lerp(
        lerp(at(x0, y0), at(x1, y0), f.x),
        lerp(at(x0, y1), at(x1, y1), f.x),
        f.y,
    )
}

#[cfg(test)]
mod tests {
    use engine_core::{ScalingMode, ViewportConfig};
    use glam::IVec2;

    use super::*;
    use crate::look::FrameGlobals;
    use crate::math::{SceneView, ViewportLayout, sub_pixel_shift};
    use crate::post::{PostViewUniform, post_scene_texel, post_texel_to_world};

    #[test]
    fn fog_offset_advances_wraps_and_freezes() {
        let mut state = FogState::default();
        let s = FogSettings {
            enabled: true,
            opacity: 0.25,
            drift: Vec2::new(10.0, -5.0),
            noise_world_px: 4.0,
            ..FogSettings::default()
        };
        let nsz = UVec2::new(8, 8); // period = 32 x 32 world px
        state.advance(&s, nsz, 0.5, false);
        assert_eq!(state.snapped_offset(1), Vec2::new(5.0, 30.0));
        // Reduced motion freezes:
        state.advance(&s, nsz, 1.0, true);
        assert_eq!(state.snapped_offset(1), Vec2::new(5.0, 30.0));
        // Disabled freezes:
        let off = FogSettings {
            enabled: false,
            ..s.clone()
        };
        state.advance(&off, nsz, 1.0, false);
        assert_eq!(state.snapped_offset(1), Vec2::new(5.0, 30.0));
        // Wraps modulo 32:
        state.advance(&s, nsz, 3.0, false);
        assert_eq!(state.snapped_offset(1), Vec2::new(3.0, 15.0));
        // Density 2 snaps to half-px:
        state.offset = Vec2::new(1.49, 2.51);
        assert_eq!(state.snapped_offset(2), Vec2::new(1.5, 2.5));
    }

    #[test]
    fn fog_noise_value_is_tileable_and_deterministic() {
        let a = fog_noise_value(32, 4, 7);
        let b = fog_noise_value(32, 4, 7);
        assert_eq!(a.rgba8, b.rgba8);
        assert_ne!(a.rgba8, fog_noise_value(32, 4, 8).rgba8);

        // Wrapped bilinear across all four seam edges is continuous (`|d| < 0.08` for 0.1-texel step).
        for i in 0..32 {
            let y = (i as f32 + 0.5) * 4.0;
            let left = fog_density_cpu(&a, Vec2::new(0.05, y), 4.0);
            let right = fog_density_cpu(&a, Vec2::new(32.0 * 4.0 - 0.05, y), 4.0);
            assert!(
                (left - right).abs() < 0.08,
                "x seam at {i}: {left} vs {right}"
            );

            let x = (i as f32 + 0.5) * 4.0;
            let top = fog_density_cpu(&a, Vec2::new(x, 0.05), 4.0);
            let bot = fog_density_cpu(&a, Vec2::new(x, 32.0 * 4.0 - 0.05), 4.0);
            assert!((top - bot).abs() < 0.08, "y seam at {i}: {top} vs {bot}");
        }
        // Negative world coordinates wrap identically to +period:
        let neg = fog_density_cpu(&a, Vec2::new(-13.25, -27.5), 4.0);
        let pos = fog_density_cpu(&a, Vec2::new(128.0 - 13.25, 128.0 - 27.5), 4.0);
        assert!((neg - pos).abs() < 1e-5);
    }

    #[test]
    fn fog_density_is_constant_per_art_texel() {
        let cfg = ViewportConfig {
            internal_size: UVec2::new(64, 36),
            scaling_mode: ScalingMode::Letterbox,
            ..ViewportConfig::default()
        };
        let layout = ViewportLayout::compute(&cfg, UVec2::new(192, 108)); // x3 exact
        let view = SceneView::new(Vec2::new(32.0, 18.0), 1, layout.scene_size());
        let shift = sub_pixel_shift(view.snap.frac, layout.scale);
        let u = PostViewUniform::new(&layout, &view, shift, &FrameGlobals::default());
        let noise = fog_noise_value(16, 4, 3);
        for bx in 0..10 {
            for by in 0..6 {
                let mut block = Vec::new();
                for dy in 0..3 {
                    for dx in 0..3 {
                        let p = IVec2::new(bx * 3 + dx, by * 3 + dy);
                        let s = post_scene_texel(&u, p);
                        let w = post_texel_to_world(&u, s.floor() + Vec2::splat(0.5));
                        block.push(fog_density_cpu(&noise, w, 4.0).to_bits());
                    }
                }
                assert!(block.windows(2).all(|w| w[0] == w[1]));
            }
        }
    }

    #[test]
    fn noise_generation_changes_on_reupload() {
        let g1 = next_generation();
        let g2 = next_generation();
        assert!(g2 > g1);
        let mut state = FogState::default();
        assert_eq!(state.noise_generation(), 0);
        state.invalidate_image(42);
        assert_eq!(state.noise_generation(), 0);
    }
}
