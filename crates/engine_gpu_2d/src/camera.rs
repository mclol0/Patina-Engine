//! GPU-free pixel-perfect 2D camera policy and texel snapping.

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

/// Pixel-perfect 2D orthographic camera operating in world pixels (origin top-left, `+Y` down).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Camera2d {
    /// Camera center in world pixel coordinates.
    pub center: [f32; 2],
    /// Logical render target dimensions in pixels `(width, height)`.
    pub viewport_px: [u32; 2],
    /// Snap camera origin to integer texels to eliminate pixel shimmer.
    pub snap_to_texels: bool,
}

impl Default for Camera2d {
    fn default() -> Self {
        Self {
            center: [80.0, 45.0],
            viewport_px: [160, 90],
            snap_to_texels: true,
        }
    }
}

/// Resolved camera projection parameters for one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedCamera2d {
    /// Effective top-left world coordinate after optional texel snapping.
    pub origin: [f32; 2],
    /// Sub-texel remainder in `[0, 1)` when `snap_to_texels` is enabled (`[0, 0]` otherwise).
    pub sub_texel_frac: [f32; 2],
    /// Viewport size in pixels as floats.
    pub size: [f32; 2],
}

/// GPU uniform layout for `Camera2d` (`16` bytes, std140-aligned).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct Camera2dUniform {
    /// `(origin_x, origin_y, inv_width, inv_height)`.
    pub origin_inv_size: [f32; 4],
}

const _: () = {
    assert!(std::mem::size_of::<Camera2dUniform>() == 16);
};

impl Camera2d {
    /// Resolves world-space top-left origin and sub-texel remainder cleanly without a GPU.
    #[must_use]
    pub fn resolve(&self) -> ResolvedCamera2d {
        let w = self.viewport_px[0].max(1);
        let h = self.viewport_px[1].max(1);
        #[allow(clippy::cast_precision_loss)]
        let size = [w as f32, h as f32];
        let raw_x = self.center[0] - size[0] * 0.5;
        let raw_y = self.center[1] - size[1] * 0.5;

        if self.snap_to_texels {
            let snapped_x = raw_x.floor();
            let snapped_y = raw_y.floor();
            ResolvedCamera2d {
                origin: [snapped_x, snapped_y],
                sub_texel_frac: [raw_x - snapped_x, raw_y - snapped_y],
                size,
            }
        } else {
            ResolvedCamera2d {
                origin: [raw_x, raw_y],
                sub_texel_frac: [0.0, 0.0],
                size,
            }
        }
    }

    /// Packs the camera into a 16-byte GPU uniform.
    #[must_use]
    pub fn to_uniform(&self) -> Camera2dUniform {
        let r = self.resolve();
        Camera2dUniform {
            origin_inv_size: [r.origin[0], r.origin[1], 1.0 / r.size[0], 1.0 / r.size[1]],
        }
    }

    /// Returns the visible world-space bounding rectangle `[min_x, min_y, max_x, max_y]`.
    #[must_use]
    pub fn visible_world_rect(&self) -> [f32; 4] {
        let r = self.resolve();
        [
            r.origin[0],
            r.origin[1],
            r.origin[0] + r.size[0],
            r.origin[1] + r.size[1],
        ]
    }

    /// Unprojects a screen/canvas coordinate `screen_px` (origin top-left, `+Y` down) within a
    /// display surface of `screen_size_px` into exact world-pixel coordinates matching the GPU shader.
    #[must_use]
    pub fn screen_to_world(&self, screen_px: [f32; 2], screen_size_px: [u32; 2]) -> [f32; 2] {
        let r = self.resolve();
        #[allow(clippy::cast_precision_loss)]
        let sw = screen_size_px[0].max(1) as f32;
        #[allow(clippy::cast_precision_loss)]
        let sh = screen_size_px[1].max(1) as f32;
        let u = screen_px[0] / sw;
        let v = screen_px[1] / sh;
        [r.origin[0] + u * r.size[0], r.origin[1] + v * r.size[1]]
    }

    /// Projects a world-pixel coordinate into screen/canvas pixel coordinates `(x, y)` for a
    /// display surface of `screen_size_px`.
    #[must_use]
    pub fn world_to_screen(&self, world_px: [f32; 2], screen_size_px: [u32; 2]) -> [f32; 2] {
        let r = self.resolve();
        #[allow(clippy::cast_precision_loss)]
        let sw = screen_size_px[0].max(1) as f32;
        #[allow(clippy::cast_precision_loss)]
        let sh = screen_size_px[1].max(1) as f32;
        let u = (world_px[0] - r.origin[0]) / r.size[0];
        let v = (world_px[1] - r.origin[1]) / r.size[1];
        [u * sw, v * sh]
    }

    /// Converts an integer logical framebuffer pixel coordinate `(x, y)` (sampling at pixel center
    /// `(x + 0.5, y + 0.5)`) into the exact world-pixel position evaluated by the GPU fragment shader.
    #[must_use]
    pub fn pixel_to_world(&self, pixel_xy: [u32; 2]) -> [f32; 2] {
        let r = self.resolve();
        #[allow(clippy::cast_precision_loss)]
        let px = pixel_xy[0] as f32 + 0.5;
        #[allow(clippy::cast_precision_loss)]
        let py = pixel_xy[1] as f32 + 0.5;
        [r.origin[0] + px, r.origin[1] + py]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_perfect_camera_snaps_origin_and_extracts_fractional_remainder() {
        let cam = Camera2d {
            center: [80.25, 45.75],
            viewport_px: [160, 90],
            snap_to_texels: true,
        };
        let resolved = cam.resolve();
        assert_eq!(resolved.origin, [0.0, 0.0]);
        assert!((resolved.sub_texel_frac[0] - 0.25).abs() < 1e-6);
        assert!((resolved.sub_texel_frac[1] - 0.75).abs() < 1e-6);

        let unsnapped = Camera2d {
            snap_to_texels: false,
            ..cam
        }
        .resolve();
        assert_eq!(unsnapped.origin, [0.25, 0.75]);
        assert_eq!(unsnapped.sub_texel_frac, [0.0, 0.0]);
    }

    #[test]
    fn screen_world_projection_round_trips_on_native_and_scaled_canvas() {
        let cam = Camera2d {
            center: [210.4, -34.6],
            viewport_px: [160, 90],
            snap_to_texels: true,
        };
        let rect = cam.visible_world_rect();
        assert_eq!(rect, [130.0, -80.0, 290.0, 10.0]);

        // 4x upscaled display canvas (640x360) maps center (320, 180) cleanly to snapped center (210, -35).
        let world_mid = cam.screen_to_world([320.0, 180.0], [640, 360]);
        assert!((world_mid[0] - 210.0).abs() < 1e-5);
        assert!((world_mid[1] - (-35.0)).abs() < 1e-5);

        let back = cam.world_to_screen(world_mid, [640, 360]);
        assert!((back[0] - 320.0).abs() < 1e-4);
        assert!((back[1] - 180.0).abs() < 1e-4);

        let px_center = cam.pixel_to_world([0, 0]);
        assert!((px_center[0] - 130.5).abs() < 1e-6);
        assert!((px_center[1] - (-79.5)).abs() < 1e-6);
    }
}
