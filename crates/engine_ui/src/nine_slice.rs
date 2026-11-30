//! 9-slice geometry: corners stay 1:1, edges and the centre stretch or tile (request #20).

use engine_render::SpriteRect;
use glam::{IVec2, UVec2};
use serde::{Deserialize, Serialize};

use crate::geometry::{IRect, Insets};

/// How an edge or the centre fills its length.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SliceMode {
    /// One quad stretched with nearest sampling.
    #[default]
    Stretch,
    /// The source segment repeated 1:1; the last repeat is cropped (stitched borders, dashed
    /// lines and patterns keep their exact pixels).
    Tile,
    /// Not drawn (a hollow frame; only valid for the centre).
    Hidden,
}

/// One quad of a 9-slice: a source rectangle drawn into a destination rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SliceQuad {
    /// Region of the image.
    pub source: SpriteRect,
    /// Destination in UI pixels (its size differs from the source size only when stretching).
    pub dest: IRect,
}

/// Splits `length` into runs of `tile` pixels; the last run is shorter when `length` is not a
/// multiple. Returns `(offset, length)` pairs.
pub fn tile_runs(length: u32, tile: u32) -> Vec<(u32, u32)> {
    if tile == 0 {
        return Vec::new();
    }
    (0..length.div_ceil(tile))
        .map(|i| {
            let offset = i * tile;
            (offset, tile.min(length - offset))
        })
        .collect()
}

/// Splits a border pair `(a, b)` so it fits in `length`: unchanged when `a + b <= length`,
/// otherwise scaled down proportionally (whole pixels, `a' + b' = length`).
fn fit_borders(a: u32, b: u32, length: u32) -> (u32, u32) {
    if a + b <= length {
        (a, b)
    } else {
        let a2 = (u64::from(length) * u64::from(a) / u64::from(a + b)) as u32;
        (a2, length - a2)
    }
}

/// Computes the quads of a 9-slice drawing `source` (with `border` pixels of corners on each
/// side) into `dest`.
///
/// Corners are drawn 1:1. When `dest` is smaller than the corners, the borders shrink
/// proportionally and the corners are cropped (never scaled). Edges use `edges`; the centre
/// uses `center`. Every destination rectangle is in whole pixels and the quads tile `dest`
/// exactly (except a `Hidden` centre).
pub fn nine_slice(
    source: SpriteRect,
    border: Insets,
    dest: IRect,
    edges: SliceMode,
    center: SliceMode,
) -> Vec<SliceQuad> {
    let mut out = Vec::new();
    if dest.is_empty() || source.width == 0 || source.height == 0 {
        return out;
    }
    let clamp = |v: i32| v.max(0) as u32;
    let (l, r) = fit_borders(clamp(border.left), clamp(border.right), source.width);
    let (t, b) = fit_borders(clamp(border.top), clamp(border.bottom), source.height);
    let (dl, dr) = fit_borders(l, r, dest.size.x);
    let (dt, db) = fit_borders(t, b, dest.size.y);
    let src_mid = UVec2::new(source.width - l - r, source.height - t - b);
    let dst_mid = UVec2::new(dest.size.x - dl - dr, dest.size.y - dt - db);

    // Column / row descriptors: (source offset, source length, dest offset, dest length).
    let cols = [
        (0, dl, 0, dl),
        (l, src_mid.x, dl, dst_mid.x),
        (source.width - dr, dr, dest.size.x - dr, dr),
    ];
    let rows = [
        (0, dt, 0, dt),
        (t, src_mid.y, dt, dst_mid.y),
        (source.height - db, db, dest.size.y - db, db),
    ];
    for (ri, &(sy, sh, dy, dh)) in rows.iter().enumerate() {
        for (ci, &(sx, sw, dx, dw)) in cols.iter().enumerate() {
            if dw == 0 || dh == 0 || sw == 0 || sh == 0 {
                continue;
            }
            let mode = match (ri == 1, ci == 1) {
                (false, false) => SliceMode::Tile, // corners: 1:1 (dw <= sw, dh <= sh)
                (true, true) => center,
                _ => edges,
            };
            let origin = dest.min + IVec2::new(dx as i32, dy as i32);
            match mode {
                SliceMode::Hidden => {}
                SliceMode::Stretch => {
                    // Border columns / rows already use dest-sized source runs, so edges
                    // stretch along their length only and keep their thickness 1:1.
                    out.push(SliceQuad {
                        source: SpriteRect::new(source.x + sx, source.y + sy, sw, sh),
                        dest: IRect::from_pos_size(origin, UVec2::new(dw, dh)),
                    });
                }
                SliceMode::Tile => {
                    for (oy, h) in tile_runs(dh, sh) {
                        for (ox, w) in tile_runs(dw, sw) {
                            // Right and bottom borders crop from their outer side.
                            let src_x = if ci == 2 { sx + sw - w } else { sx };
                            let src_y = if ri == 2 { sy + sh - h } else { sy };
                            out.push(SliceQuad {
                                source: SpriteRect::new(source.x + src_x, source.y + src_y, w, h),
                                dest: IRect::from_pos_size(
                                    origin + IVec2::new(ox as i32, oy as i32),
                                    UVec2::new(w, h),
                                ),
                            });
                        }
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(quads: &[SliceQuad]) -> u32 {
        quads.iter().map(|q| q.dest.size.x * q.dest.size.y).sum()
    }

    #[test]
    fn stretch_produces_nine_exact_quads() {
        // 12x12 source at (4, 8) in its atlas, 3 px borders, drawn into 20x10 at (100, 50).
        let src = SpriteRect::new(4, 8, 12, 12);
        let quads = nine_slice(
            src,
            Insets::all(3),
            IRect::new(100, 50, 20, 10),
            SliceMode::Stretch,
            SliceMode::Stretch,
        );
        assert_eq!(quads.len(), 9);
        let q = |sx, sy, sw, sh, dx, dy, dw, dh| SliceQuad {
            source: SpriteRect::new(sx, sy, sw, sh),
            dest: IRect::new(dx, dy, dw, dh),
        };
        assert_eq!(quads[0], q(4, 8, 3, 3, 100, 50, 3, 3)); // top-left corner
        assert_eq!(quads[1], q(7, 8, 6, 3, 103, 50, 14, 3)); // top edge stretched
        assert_eq!(quads[2], q(13, 8, 3, 3, 117, 50, 3, 3)); // top-right corner
        assert_eq!(quads[3], q(4, 11, 3, 6, 100, 53, 3, 4)); // left edge
        assert_eq!(quads[4], q(7, 11, 6, 6, 103, 53, 14, 4)); // centre
        assert_eq!(quads[8], q(13, 17, 3, 3, 117, 57, 3, 3)); // bottom-right corner
        assert_eq!(area(&quads), 200);
    }

    #[test]
    fn tile_repeats_edges_one_to_one_and_crops_the_last_run() {
        let src = SpriteRect::new(0, 0, 8, 8); // 2 px borders, 4 px middle
        let quads = nine_slice(
            src,
            Insets::all(2),
            IRect::new(0, 0, 14, 8),
            SliceMode::Tile,
            SliceMode::Hidden,
        );
        let top: Vec<_> = quads
            .iter()
            .filter(|q| q.dest.min.y == 0 && q.dest.min.x >= 2 && q.dest.min.x < 12)
            .collect();
        // Middle 10 px = 4 + 4 + 2 (cropped).
        assert_eq!(
            top.iter()
                .map(|q| (q.dest.min.x, q.dest.size.x))
                .collect::<Vec<_>>(),
            vec![(2, 4), (6, 4), (10, 2)]
        );
        assert!(
            top.iter()
                .all(|q| q.source.x == 2 && q.source.size() == q.dest.size)
        );
        // Hidden centre: frame only (14*8 - 10*4 = 72 px).
        assert_eq!(area(&quads), 72);
        assert_eq!(tile_runs(10, 4), vec![(0, 4), (4, 4), (8, 2)]);
        assert!(tile_runs(5, 0).is_empty());
    }

    #[test]
    fn tiled_centre_and_small_destinations_crop_corners() {
        let src = SpriteRect::new(0, 0, 10, 10);
        let tiled = nine_slice(
            src,
            Insets::all(3),
            IRect::new(0, 0, 13, 13),
            SliceMode::Tile,
            SliceMode::Tile,
        );
        assert_eq!(area(&tiled), 169);
        assert!(tiled.iter().all(|q| q.source.size() == q.dest.size));

        // 4x4 destination with 3 px borders: borders shrink to 2 + 2, corners cropped 1:1.
        let small = nine_slice(
            src,
            Insets::all(3),
            IRect::new(0, 0, 4, 4),
            SliceMode::Stretch,
            SliceMode::Stretch,
        );
        assert_eq!(small.len(), 4);
        assert_eq!(small[0].source, SpriteRect::new(0, 0, 2, 2));
        assert_eq!(small[1].source, SpriteRect::new(8, 0, 2, 2)); // right side crops from outside
        assert_eq!(small[3].dest, IRect::new(2, 2, 2, 2));
        assert_eq!(area(&small), 16);
        assert!(
            nine_slice(
                src,
                Insets::all(3),
                IRect::new(0, 0, 0, 5),
                SliceMode::Tile,
                SliceMode::Tile
            )
            .is_empty()
        );
    }
}
