//! Frustum-culled 2D tilemap chunks and exposed-edge wall shadow-occluder extraction.

use engine_gpu::{BlendMode, TextureSlotHandle};

use crate::camera::Camera2d;
use crate::lighting::ShadowSegment2d;
use crate::renderer::Sprite2d;
use crate::sort_key::Layer2d;

/// High-bit tile flag flipping a tile horizontally (`u0 <-> u1`).
pub const TILE_FLIP_X: u16 = 0x8000;
/// High-bit tile flag flipping a tile vertically (`v0 <-> v1`).
pub const TILE_FLIP_Y: u16 = 0x4000;
/// Mask extracting the 1-based tileset index (`0` = empty cell).
pub const TILE_ID_MASK: u16 = 0x3FFF;

/// A rectangular 2D tilemap chunk referencing a uniform grid tileset texture atlas.
#[derive(Debug, Clone, PartialEq)]
pub struct TilemapChunk2d {
    /// World-space top-left origin `(x, y)` in pixels.
    pub origin_px: [f32; 2],
    /// Rendered tile width and height in world pixels.
    pub tile_size_px: [f32; 2],
    /// Number of tile columns in this chunk.
    pub cols: u32,
    /// Number of tile rows in this chunk.
    pub rows: u32,
    /// Number of tile columns in the bound tileset texture atlas (`>= 1`).
    pub tileset_cols: u32,
    /// Number of tile rows in the bound tileset texture atlas (`>= 1`).
    pub tileset_rows: u32,
    /// Logical texture slot for the tileset atlas.
    pub texture: TextureSlotHandle,
    /// Render layer (default [`Layer2d::GROUND`]).
    pub layer: Layer2d,
    /// Blend pipeline (default [`BlendMode::Opaque`]).
    pub blend: BlendMode,
    /// Row-major packed tiles (`0` = empty; `1..` = 1-based atlas index | optional `TILE_FLIP_*`).
    pub tiles: Vec<u16>,
}

impl TilemapChunk2d {
    /// Creates an empty tilemap chunk of `cols x rows` cells initialized to `0`.
    #[must_use]
    pub fn new(
        origin_px: [f32; 2],
        tile_size_px: [f32; 2],
        cols: u32,
        rows: u32,
        tileset_cols: u32,
        tileset_rows: u32,
        texture: TextureSlotHandle,
    ) -> Self {
        let total = usize::try_from(u64::from(cols).saturating_mul(u64::from(rows))).unwrap_or(0);
        Self {
            origin_px,
            tile_size_px: [tile_size_px[0].max(1.0), tile_size_px[1].max(1.0)],
            cols,
            rows,
            tileset_cols: tileset_cols.max(1),
            tileset_rows: tileset_rows.max(1),
            texture,
            layer: Layer2d::GROUND,
            blend: BlendMode::Opaque,
            tiles: vec![0; total],
        }
    }

    /// Sets the raw tile cell at `(col, row)` (`0` = empty, `1..` = 1-based ID | optional flip bits).
    pub fn set_tile(&mut self, col: u32, row: u32, raw_tile: u16) {
        if col < self.cols
            && row < self.rows
            && let Ok(idx) = usize::try_from(u64::from(row) * u64::from(self.cols) + u64::from(col))
            && let Some(cell) = self.tiles.get_mut(idx)
        {
            *cell = raw_tile;
        }
    }

    /// Reads the raw tile cell at `(col, row)`, returning `0` when out of bounds.
    #[must_use]
    pub fn get_tile(&self, col: u32, row: u32) -> u16 {
        if col >= self.cols || row >= self.rows {
            return 0;
        }
        usize::try_from(u64::from(row) * u64::from(self.cols) + u64::from(col))
            .ok()
            .and_then(|idx| self.tiles.get(idx).copied())
            .unwrap_or(0)
    }

    fn visible_cell_bounds(&self, camera: &Camera2d) -> Option<(u32, u32, u32, u32)> {
        if self.cols == 0 || self.rows == 0 {
            return None;
        }
        let resolved = camera.resolve();
        let view_min_x = resolved.origin[0];
        let view_min_y = resolved.origin[1];
        #[allow(clippy::cast_precision_loss)]
        let view_max_x = view_min_x + (camera.viewport_px[0].max(1) as f32);
        #[allow(clippy::cast_precision_loss)]
        let view_max_y = view_min_y + (camera.viewport_px[1].max(1) as f32);

        let tw = self.tile_size_px[0].max(1.0);
        let th = self.tile_size_px[1].max(1.0);
        let c_start_i = ((view_min_x - self.origin_px[0]) / tw).floor();
        let c_end_i = ((view_max_x - self.origin_px[0]) / tw).ceil();
        let r_start_i = ((view_min_y - self.origin_px[1]) / th).floor();
        let r_end_i = ((view_max_y - self.origin_px[1]) / th).ceil();

        #[allow(clippy::cast_precision_loss)]
        let max_cols_f = self.cols as f32;
        #[allow(clippy::cast_precision_loss)]
        let max_rows_f = self.rows as f32;

        if c_end_i <= 0.0 || r_end_i <= 0.0 || c_start_i >= max_cols_f || r_start_i >= max_rows_f {
            return None;
        }

        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let c0 = (c_start_i.max(0.0) as u32).min(self.cols);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let c1 = (c_end_i.max(0.0) as u32).min(self.cols);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let r0 = (r_start_i.max(0.0) as u32).min(self.rows);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let r1 = (r_end_i.max(0.0) as u32).min(self.rows);
        if c0 >= c1 || r0 >= r1 {
            return None;
        }
        Some((c0, c1, r0, r1))
    }

    /// Emits frustum-culled [`Sprite2d`] instances for every non-empty tile intersecting `camera`.
    ///
    /// Returns the number of sprites appended to `out`.
    pub fn emit_visible_sprites(&self, camera: &Camera2d, out: &mut Vec<Sprite2d>) -> u32 {
        let Some((c0, c1, r0, r1)) = self.visible_cell_bounds(camera) else {
            return 0;
        };
        let tw = self.tile_size_px[0];
        let th = self.tile_size_px[1];
        #[allow(clippy::cast_precision_loss)]
        let inv_atlas_w = 1.0 / (self.tileset_cols.max(1) as f32);
        #[allow(clippy::cast_precision_loss)]
        let inv_atlas_h = 1.0 / (self.tileset_rows.max(1) as f32);
        let mut emitted = 0u32;

        for row in r0..r1 {
            #[allow(clippy::cast_precision_loss)]
            let py = self.origin_px[1] + (row as f32) * th;
            for col in c0..c1 {
                let raw = self.get_tile(col, row);
                let id = raw & TILE_ID_MASK;
                if id == 0 {
                    continue;
                }
                let zero_idx = u32::from(id - 1);
                let atlas_col = zero_idx % self.tileset_cols;
                let atlas_row = (zero_idx / self.tileset_cols) % self.tileset_rows;
                #[allow(clippy::cast_precision_loss)]
                let u0 = (atlas_col as f32) * inv_atlas_w;
                #[allow(clippy::cast_precision_loss)]
                let v0 = (atlas_row as f32) * inv_atlas_h;
                let u1 = u0 + inv_atlas_w;
                let v1 = v0 + inv_atlas_h;

                #[allow(clippy::cast_precision_loss)]
                let px = self.origin_px[0] + (col as f32) * tw;
                let mut sp = Sprite2d::new(self.texture, [px, py], [tw, th]);
                sp.uv_rect = [u0, v0, u1, v1];
                sp.flip_x = (raw & TILE_FLIP_X) != 0;
                sp.flip_y = (raw & TILE_FLIP_Y) != 0;
                sp.layer = self.layer;
                sp.blend = self.blend;
                sp.sort_y = py + th;
                sp.stable_id = (u64::from(row) << 32) | u64::from(col);
                out.push(sp);
                emitted = emitted.saturating_add(1);
            }
        }
        emitted
    }

    /// Extracts exposed exterior wall [`ShadowSegment2d`]s in camera-local scene pixels for solid
    /// tiles (skipping shared interior edges between adjacent solid tiles).
    #[must_use]
    pub fn extract_wall_occluders<F>(&self, camera: &Camera2d, is_solid: F) -> Vec<ShadowSegment2d>
    where
        F: Fn(u16) -> bool,
    {
        let Some((c0, c1, r0, r1)) = self.visible_cell_bounds(camera) else {
            return Vec::new();
        };
        let resolved = camera.resolve();
        let ox = self.origin_px[0] - resolved.origin[0];
        let oy = self.origin_px[1] - resolved.origin[1];
        let tw = self.tile_size_px[0];
        let th = self.tile_size_px[1];

        let cell_solid = |col: i64, row: i64| -> bool {
            if col < 0 || row < 0 {
                return false;
            }
            let (Ok(cu), Ok(ru)) = (u32::try_from(col), u32::try_from(row)) else {
                return false;
            };
            let id = self.get_tile(cu, ru) & TILE_ID_MASK;
            id != 0 && is_solid(id)
        };

        let mut segs = Vec::new();
        for row in r0..r1 {
            for col in c0..c1 {
                let ci = i64::from(col);
                let ri = i64::from(row);
                if !cell_solid(ci, ri) {
                    continue;
                }
                #[allow(clippy::cast_precision_loss)]
                let x0 = ox + (col as f32) * tw;
                #[allow(clippy::cast_precision_loss)]
                let y0 = oy + (row as f32) * th;
                let x1 = x0 + tw;
                let y1 = y0 + th;
                if !cell_solid(ci, ri - 1) {
                    segs.push(ShadowSegment2d::new([x0, y0], [x1, y0]));
                }
                if !cell_solid(ci + 1, ri) {
                    segs.push(ShadowSegment2d::new([x1, y0], [x1, y1]));
                }
                if !cell_solid(ci, ri + 1) {
                    segs.push(ShadowSegment2d::new([x1, y1], [x0, y1]));
                }
                if !cell_solid(ci - 1, ri) {
                    segs.push(ShadowSegment2d::new([x0, y1], [x0, y0]));
                }
            }
        }
        segs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilemap_chunk_culls_offscreen_tiles_computes_atlas_uvs_and_extracts_exposed_occluders() {
        let mut chunk = TilemapChunk2d::new(
            [0.0, 0.0],
            [16.0, 16.0],
            20,
            10,
            2,
            2,
            TextureSlotHandle::invalid(),
        );
        // Visible floor tile at (1, 1) -> tile ID 2 (top-right atlas cell, flipped X)
        chunk.set_tile(1, 1, 2 | TILE_FLIP_X);
        // Two adjacent solid wall tiles at (3, 2) and (4, 2) -> 6 exposed perimeter edges (not 8!)
        chunk.set_tile(3, 2, 4);
        chunk.set_tile(4, 2, 4);
        // Offscreen tile at (18, 8) -> x=288..304 (outside 160x90 camera)
        chunk.set_tile(18, 8, 1);

        let cam = Camera2d {
            center: [80.0, 45.0],
            viewport_px: [160, 90],
            snap_to_texels: true,
        };
        let mut sprites = Vec::new();
        let count = chunk.emit_visible_sprites(&cam, &mut sprites);
        assert_eq!(count, 3, "offscreen tile (18, 8) must be frustum-culled");
        assert_eq!(sprites[0].pos_px, [16.0, 16.0]);
        assert_eq!(sprites[0].uv_rect, [0.5, 0.0, 1.0, 0.5]);
        assert!(sprites[0].flip_x);
        assert!(!sprites[0].flip_y);

        let occluders = chunk.extract_wall_occluders(&cam, |id| id == 4);
        assert_eq!(
            occluders.len(),
            6,
            "two adjacent solid wall tiles share 1 internal edge -> exactly 6 exposed shadow segments"
        );
    }
}
