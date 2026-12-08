//! Screen projection of proxy parts (ADR-0007 §4.2): the camera ray of a sprite texel centre,
//! `(sx, sy + t, t)`, against every part, with the L1 CPU mirror's closed forms
//! (`engine_render::lighting::cpu`). A point `(X, Y, H)` is drawn at screen `(X, Y − H)`
//! relative to the foot. Coverage is raw: carving is applied by the checks, not here.

use engine_render::lighting::ProxyPart;
use engine_render::lighting::cpu::receive::raycast_camera;
use engine_render::lighting::cpu::shapes::part_cover;

/// Camera rays run along `+Y` and up.
pub const CAMERA_DIR: [f32; 3] = [0.0, 1.0, 1.0];

/// Screen sample of texel `(col, row)` relative to the foot, in world px:
/// `((col + ½)·s − px·s, (row + ½)·s − py·s)` with `s = texel_scale` (L2a addendum §2.6). At
/// `s = 1` this is the reference's `(col + 0.5 − px, row + 0.5 − py)` bit for bit.
pub fn screen_sample(col: u32, row: u32, pivot: [i32; 2], texel_scale: f32) -> [f32; 2] {
    let s = texel_scale;
    [
        (col as f32 + 0.5) * s - pivot[0] as f32 * s,
        (row as f32 + 0.5) * s - pivot[1] as f32 * s,
    ]
}

/// Per-part raw screen coverage on a `width × height` sprite grid (reference `screen_masks`):
/// `masks[i][row × width + col]` iff the camera ray of the texel centre meets part `i` with
/// `t1 >= max(t0, 0)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenMasks {
    pub width: u32,
    pub height: u32,
    pub parts: Vec<Vec<bool>>,
}

pub fn screen_masks(
    parts: &[ProxyPart],
    width: u32,
    height: u32,
    pivot: [i32; 2],
    texel_scale: f32,
) -> ScreenMasks {
    let n = width as usize * height as usize;
    let mut masks = vec![vec![false; n]; parts.len()];
    for row in 0..height {
        for col in 0..width {
            let [sx, sy] = screen_sample(col, row, pivot, texel_scale);
            let i = row as usize * width as usize + col as usize;
            for (m, p) in masks.iter_mut().zip(parts) {
                m[i] = part_cover(&p.shape, [sx, sy, 0.0], CAMERA_DIR).is_some();
            }
        }
    }
    ScreenMasks {
        width,
        height,
        parts: masks,
    }
}

/// The front-most part under texel `(col, row)` (reference `raycast_camera`), `None` for a card
/// texel.
pub fn front_part(
    parts: &[ProxyPart],
    col: u32,
    row: u32,
    pivot: [i32; 2],
    texel_scale: f32,
) -> Option<u8> {
    let [sx, sy] = screen_sample(col, row, pivot, texel_scale);
    raycast_camera(parts, 0..parts.len() as u8, sx, sy).map(|(_, i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_render::lighting::PartShape;
    use glam::Vec3;

    #[test]
    fn box_projects_to_y_minus_h() {
        // a box 4 wide, 2 deep, 3 tall standing on the foot line: screen rows py-5 .. py
        let b = ProxyPart::new(PartShape::Box {
            min: Vec3::new(-2.0, -2.0, 0.0),
            max: Vec3::new(2.0, 0.0, 3.0),
        });
        let m = screen_masks(&[b], 8, 8, [4, 7], 1.0);
        let rows: Vec<u32> = (0..8)
            .filter(|&r| (0..8).any(|c| m.parts[0][(r * 8 + c) as usize]))
            .collect();
        assert_eq!(rows, vec![2, 3, 4, 5, 6]);
        let cols: Vec<u32> = (0..8)
            .filter(|&c| (0..8).any(|r| m.parts[0][(r * 8 + c) as usize]))
            .collect();
        assert_eq!(cols, vec![2, 3, 4, 5]);
        assert_eq!(front_part(&[b], 3, 4, [4, 7], 1.0), Some(0));
        assert_eq!(front_part(&[b], 0, 4, [4, 7], 1.0), None);
        assert_eq!(screen_sample(3, 4, [4, 7], 1.0), [-0.5, -2.5]);
        assert_eq!(screen_sample(3, 4, [8, 14], 0.5), [-2.25, -4.75]);
    }
}
