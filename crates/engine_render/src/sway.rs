//! Foliage sway as a whole-texel CPU shear of `ExtractedSprite::linear`, applied by
//! `extract_sprites`. The top frame row moves `dx` whole SceneTarget texels, the pivot row stays
//! put, rows between move `dx * (1 - row / pivot_rows)`, and nearest sampling makes that a
//! whole-texel staircase. `SpriteInstance`, `sprite.wgsl` and batching are unchanged: the shear
//! reaches the GPU through the instance `origin` and `axis_y` built by `pack_sprite_instance_for_zoom`.

use engine_assets::AssetServer;
use glam::{Mat2, Vec2};

use crate::extract::ExtractedSprite;

/// Wind inputs captured once per extract.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SwayClock {
    /// `FrameGlobals::time` (seconds; wraps at 4096).
    pub time: f32,
    /// `WindSettings::frequency`, rad/s.
    pub frequency: f32,
    /// `WindSettings::spatial_frequency`, rad per world px.
    pub spatial_frequency: f32,
    /// SceneTarget texels per world px: `camera.zoom * scene_density`, the same factor the
    /// renderer passes to `SceneView::new` and the sprite packer.
    pub texel_zoom: f32,
}

/// CPU mirror of the sway formula: the top row's displacement in world px,
/// `round(amplitude * sin(time*frequency + world_x*spatial_frequency) * zt) / zt`.
pub fn sway_offset(amplitude: f32, world_x: f32, clock: &SwayClock) -> f32 {
    let zt = clock.texel_zoom.max(1.0);
    let phase = clock.time * clock.frequency + world_x * clock.spatial_frequency;
    let dx = (amplitude * phase.sin() * zt).round() / zt;
    if dx == 0.0 || !dx.is_finite() {
        0.0
    } else {
        dx
    }
}

/// `linear` sheared so frame row 0 moves `dx` world px relative to the pivot row. Returns `None`
/// (leave the sprite alone) for `dx == 0`, `flip_y`, a pivot on row 0, or a rotated,
/// already-sheared, vertically mirrored or degenerate `linear`.
pub fn apply_sway_shear(linear: Mat2, pivot: Vec2, flip_y: bool, dx: f32) -> Option<Mat2> {
    let (ax, ay) = (linear.x_axis, linear.y_axis);
    let upright = ax.y == 0.0 && ay.x == 0.0 && ax.x != 0.0 && ay.y > 0.0;
    if dx == 0.0 || !dx.is_finite() || flip_y || pivot.y.is_nan() || pivot.y <= 0.0 || !upright {
        return None;
    }
    // L' = L * [1 s; 0 1]  =>  origin.x = t.x - ax.x*pivot.x - ax.x*s*pivot.y = unswayed + dx.
    let s = -dx / (pivot.y * ax.x);
    Some(linear * Mat2::from_cols(Vec2::X, Vec2::new(s, 1.0)))
}

/// The unsheared `linear` (shadow casters ignore sway); `None` when rotated.
pub fn strip_sway_shear(linear: Mat2) -> Option<Mat2> {
    (linear.x_axis.y == 0.0)
        .then(|| Mat2::from_cols(linear.x_axis, Vec2::new(0.0, linear.y_axis.y)))
}

/// CPU mirror of the rasterised result: how many whole texels frame row `row` lands right of its
/// unswayed column, for a top displacement of `dx_texels` and `pivot_rows` rows above the foot.
/// Exact unless a row hits a rasterisation tie (a shift fraction of exactly .5); tests avoid ties.
#[doc(hidden)]
pub fn sway_row_shift_texels(row: u32, pivot_rows: u32, dx_texels: i32) -> i32 {
    let shift = dx_texels as f32 * (1.0 - (row as f32 + 0.5) / pivot_rows.max(1) as f32);
    debug_assert!(
        (shift.fract().abs() - 0.5).abs() > 1e-4,
        "rasterisation tie"
    );
    (shift - 0.5).ceil() as i32
}

/// Extract hook: computes `dx` from the sprite's pivot x and shears it. Returns whether it swayed.
pub(crate) fn sway_sprite(
    sprite: &mut ExtractedSprite,
    amplitude: f32,
    clock: &SwayClock,
    assets: Option<&AssetServer>,
) -> bool {
    let dx = sway_offset(amplitude, sprite.translation.x, clock);
    shear_sprite(sprite, dx, clock.texel_zoom, assets)
}

pub(crate) fn shear_sprite(
    sprite: &mut ExtractedSprite,
    dx: f32,
    texel_zoom: f32,
    assets: Option<&AssetServer>,
) -> bool {
    let Some(linear) = apply_sway_shear(sprite.linear, sprite.pivot, sprite.flip_y, dx) else {
        return false;
    };
    let Some(pivot_x) = quad_pivot_x(sprite, assets) else {
        return false;
    };
    // Pre-snap: move the unswayed top-left onto the 1/zt grid exactly where
    // `pack_sprite_instance_for_zoom` would snap it. Without this, a half-texel origin (odd
    // width, centred pivot) can round the other way once the shear's float error is added, and
    // the whole sprite, foot included, jumps one texel.
    let zt = texel_zoom.max(1.0);
    let ox = sprite.translation.x - sprite.linear.x_axis.x * pivot_x;
    sprite.translation.x += (ox * zt + 0.5).floor() / zt - ox;
    sprite.linear = linear;
    true
}

/// Pivot x after `flip_x`, mirrored the same way `pack_sprite_instance_for_zoom` mirrors it.
fn quad_pivot_x(sprite: &ExtractedSprite, assets: Option<&AssetServer>) -> Option<f32> {
    if !sprite.flip_x {
        return Some(sprite.pivot.x);
    }
    let width = match sprite.source_rect {
        Some(rect) => rect.width,
        None => assets?.get(&sprite.image)?.width,
    };
    Some(width as f32 - sprite.pivot.x)
}

#[cfg(test)]
mod tests {
    use engine_assets::ImageAsset;
    use engine_core::{Color, RenderLayer};
    use glam::{UVec2, Vec3};

    use super::*;
    use crate::instance::pack_sprite_instance_for_zoom;
    use crate::math::SpriteSortKey;

    #[test]
    fn offset_matches_the_spec_formula_in_whole_texels() {
        for amp in [1.0f32, 1.5, 2.0] {
            for i in 0..2000u32 {
                let t = (i as f32) * 0.37;
                let x = (i as f32) * 1.73 - 500.0;
                let clock1 = SwayClock {
                    time: t,
                    frequency: 1.3,
                    spatial_frequency: 0.05,
                    texel_zoom: 1.0,
                };
                let got1 = sway_offset(amp, x, &clock1);
                let want1 = (amp * (t * 1.3 + x * 0.05).sin()).round();
                assert_eq!(got1, if want1 == 0.0 { 0.0 } else { want1 });

                let clock2 = SwayClock {
                    texel_zoom: 2.0,
                    ..clock1
                };
                let got2 = sway_offset(amp, x, &clock2);
                assert_eq!((got2 * 2.0).fract(), 0.0);
                assert!(got2.abs() <= amp + 0.25);
            }
        }
        let clock = SwayClock {
            time: 1.2,
            frequency: 1.3,
            spatial_frequency: 0.05,
            texel_zoom: 1.0,
        };
        assert_eq!(sway_offset(0.0, 42.0, &clock).to_bits(), 0.0f32.to_bits());
    }

    #[test]
    fn shear_moves_the_top_by_dx_and_pins_the_pivot_row() {
        for (w, h) in [(4u32, 8u32), (5, 7), (9, 49), (64, 200)] {
            let mut assets = AssetServer::new("");
            let img = assets.insert(ImageAsset::solid(w, h, [255; 4]));
            let size = UVec2::new(w, h);
            for (scale, zt) in [(1.0f32, 1u32), (1.0, 2), (0.5, 2)] {
                for dx_texels in [-2i32, -1, 1, 2] {
                    let dx = dx_texels as f32 / zt as f32;
                    for pivot in [
                        Vec2::new(w as f32 * 0.5, h as f32),
                        Vec2::new(w as f32 * 0.5, (h - 2) as f32),
                        Vec2::new(1.0, h as f32),
                    ] {
                        for flip_x in [false, true] {
                            let base = ExtractedSprite {
                                image: img.clone(),
                                source_rect: None,
                                flip_x,
                                flip_y: false,
                                tint: Color::WHITE,
                                pivot,
                                palette: None,
                                translation: Vec3::new(10.25, 30.0, 0.0),
                                linear: Mat2::from_diagonal(Vec2::splat(scale)),
                                sort_key: SpriteSortKey::new(RenderLayer::ACTORS, None, 30.0),
                                stable_id: 1,
                                mask_interaction: Default::default(),
                            };
                            let mut swayed = base.clone();
                            assert!(shear_sprite(&mut swayed, dx, zt as f32, Some(&assets)));
                            let still = pack_sprite_instance_for_zoom(&base, size, zt).unwrap();
                            let moved = pack_sprite_instance_for_zoom(&swayed, size, zt).unwrap();
                            assert_eq!(
                                moved.origin[0],
                                still.origin[0] + dx,
                                "({w}x{h}) scale={scale} zt={zt} dx={dx} pivot={pivot:?} flip_x={flip_x}"
                            );
                            assert_eq!(moved.origin[1], still.origin[1]);
                            assert_eq!(moved.axis_x, still.axis_x);
                            let v_piv = pivot.y / h as f32;
                            let foot_still = still.origin[0] + still.axis_y[0] * v_piv;
                            let foot_moved = moved.origin[0] + moved.axis_y[0] * v_piv;
                            assert!(
                                (foot_moved - foot_still).abs() < 1e-3,
                                "foot drifted: {foot_moved} vs {foot_still}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn shear_skips_what_it_cannot_pin() {
        let p = Vec2::new(2.0, 8.0);
        assert_eq!(apply_sway_shear(Mat2::IDENTITY, p, false, 0.0), None);
        assert_eq!(apply_sway_shear(Mat2::IDENTITY, p, false, -0.0), None);
        assert_eq!(apply_sway_shear(Mat2::IDENTITY, p, false, f32::NAN), None);
        assert_eq!(apply_sway_shear(Mat2::IDENTITY, p, true, 1.0), None);
        assert_eq!(
            apply_sway_shear(Mat2::IDENTITY, Vec2::new(2.0, 0.0), false, 1.0),
            None
        );
        assert_eq!(
            apply_sway_shear(Mat2::IDENTITY, Vec2::new(2.0, -1.0), false, 1.0),
            None
        );
        assert_eq!(
            apply_sway_shear(Mat2::from_angle(0.25), p, false, 1.0),
            None
        );
        assert_eq!(
            apply_sway_shear(Mat2::from_cols(Vec2::X, Vec2::new(0.2, 1.0)), p, false, 1.0),
            None
        );
        assert_eq!(
            apply_sway_shear(Mat2::from_diagonal(Vec2::new(1.0, -1.0)), p, false, 1.0),
            None
        );
        assert_eq!(apply_sway_shear(Mat2::ZERO, p, false, 1.0), None);
    }

    #[test]
    fn strip_undoes_the_shear() {
        for base in [
            Mat2::IDENTITY,
            Mat2::from_diagonal(Vec2::new(0.5, 0.5)),
            Mat2::from_diagonal(Vec2::new(-2.0, 1.5)),
        ] {
            let sheared = apply_sway_shear(base, Vec2::new(4.0, 16.0), false, 2.0).unwrap();
            assert_eq!(strip_sway_shear(sheared), Some(base));
        }
        assert_eq!(strip_sway_shear(Mat2::from_angle(0.4)), None);
    }

    #[test]
    fn row_shift_table() {
        let rows = |d| {
            (0..8)
                .map(|r| sway_row_shift_texels(r, 8, d))
                .collect::<Vec<_>>()
        };
        assert_eq!(rows(1), vec![1, 1, 1, 1, 0, 0, 0, 0]);
        assert_eq!(rows(2), vec![2, 2, 1, 1, 1, 1, 0, 0]);
        assert_eq!(rows(-1), vec![-1, -1, -1, -1, 0, 0, 0, 0]);
        assert_eq!(rows(-2), vec![-2, -2, -1, -1, -1, -1, 0, 0]);
    }
}
