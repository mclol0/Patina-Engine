//! Feed live atlas deltas into the regular culling, animation, sort and sprite-batch path.
use super::*;
use engine_scene::{
    SceneDocument,
    terrain::{Changes, display_for},
};
use std::collections::BTreeMap;

impl Tilemap {
    /// Update only the changed atlas cells in the scene's derived visual layer.
    /// Unchanged tiles retain their draw IDs, texture handles and animation phases.
    pub fn apply_terrain_changes(
        &mut self,
        doc: &SceneDocument,
        source: &str,
        changes: &Changes,
    ) -> Result<(), String> {
        if changes.tiles.is_empty()
            || self
                .config
                .levels
                .as_ref()
                .is_some_and(|v| !v.contains(&doc.name))
        {
            return Ok(());
        }
        let name = display_for(doc, source).ok_or("unknown terrain binding")?;
        let level = self
            .project
            .level(&doc.name)
            .ok_or("terrain scene missing from drawable tilemap")?;
        let index = level
            .layers
            .iter()
            .position(|l| l.identifier == name)
            .ok_or("terrain display missing from drawable tilemap")?;
        let raw = &level.layers[index];
        let settings = self.config.layer_settings(name).clone();
        if !settings.visible || self.config.respect_editor_visibility && !raw.visible {
            return Ok(());
        }
        let atlas = raw
            .tileset_uid
            .and_then(|id| self.project.tileset(id))
            .ok_or("missing terrain atlas")?;
        if raw.grid_size != doc.tile_size
            || raw.origin != Vec2::ZERO
            || raw.grid_size != atlas.tile_grid_size
        {
            return Err("terrain render layer needs the scene grid and origin".into());
        }
        let n = i32::try_from(self.config.chunk_size.max(1))
            .map_err(|_| "render chunk size exceeds signed range")?;
        let tile_size = Vec2::splat(raw.grid_size as f32);
        let mut edits = BTreeMap::new();
        for (&p, &tile) in &changes.tiles {
            let cell = IVec2::from(p);
            let coord = (p[1].div_euclid(n), p[0].div_euclid(n));
            let value = if tile == 0 {
                None
            } else {
                let i = u32::try_from(tile)
                    .ok()
                    .and_then(|v| v.checked_sub(1))
                    .ok_or("negative atlas tile")?;
                let stride = u64::from(atlas.tile_grid_size) + u64::from(atlas.spacing);
                let extent = |axis: u32, max: u32| -> Result<u32, String> {
                    let px = u64::from(axis)
                        .checked_mul(stride)
                        .and_then(|v| v.checked_add(u64::from(atlas.padding)))
                        .ok_or("terrain atlas coordinate overflow")?;
                    if px
                        .checked_add(u64::from(atlas.tile_grid_size))
                        .is_none_or(|end| end > u64::from(max))
                    {
                        return Err(format!("tile {tile} outside terrain atlas {name}"));
                    }
                    Ok(px as u32)
                };
                let cols = atlas.columns.max(1);
                let rect = SpriteRect::new(
                    extent(i % cols, atlas.px_size.x)?,
                    extent(i / cols, atlas.px_size.y)?,
                    raw.grid_size,
                    raw.grid_size,
                );
                Some(ChunkTile {
                    #[cfg(feature = "materials")]
                    tile_id: tile - 1,
                    cell,
                    position: cell.as_vec2() * tile_size,
                    rect,
                    flip_x: false,
                    flip_y: false,
                    alpha: raw.opacity,
                    animation: self.animation_index.get(&(atlas.uid, tile - 1)).copied(),
                    phase: tile_phase_hash(cell.x, cell.y, raw.layer_def_uid as u32),
                    order: 0,
                })
            };
            edits
                .entry(coord)
                .or_insert_with(Vec::new)
                .push((cell, value));
        }
        let layer_index = self
            .layers
            .iter()
            .position(|l| l.level == level.identifier && l.identifier == name);
        let next = layer_index.map_or(0, |i| self.layers[i].next_order);
        if next
            .checked_add(u64::try_from(changes.tiles.len()).map_err(|_| "draw order exceeds u64")?)
            .is_none_or(|v| v > u64::from(u32::MAX) + 1)
        {
            return Err("terrain draw order exhausted".into());
        }
        let i = if let Some(i) = layer_index {
            i
        } else {
            let seq = u32::try_from(self.layers.len()).map_err(|_| "too many drawable layers")?;
            let draw_index = u32::try_from(level.layers.len() - 1 - index)
                .map_err(|_| "too many level layers")?;
            self.layers.push(TilemapLayer {
                level: level.identifier.clone(),
                identifier: name.into(),
                tileset_uid: atlas.uid,
                settings,
                draw_index,
                chunks: Vec::new(),
                sequence: seq,
                next_order: 0,
            });
            self.layers.len() - 1
        };
        let l = &mut self.layers[i];
        for ((cy, cx), cells) in edits {
            let i = match l
                .chunks
                .binary_search_by_key(&(cy, cx), |c| (c.coord.y, c.coord.x))
            {
                Ok(i) => i,
                Err(i) => {
                    l.chunks.insert(
                        i,
                        TileChunk {
                            coord: IVec2::new(cx, cy),
                            min: Vec2::ZERO,
                            max: Vec2::ZERO,
                            tiles: Vec::new(),
                        },
                    );
                    i
                }
            };
            let c = &mut l.chunks[i];
            for (cell, new) in cells {
                let old = c.tiles.iter().position(|t| t.cell == cell);
                match (old, new) {
                    (Some(at), Some(mut t)) => {
                        t.order = c.tiles[at].order;
                        c.tiles[at] = t;
                    }
                    (Some(at), None) => {
                        c.tiles.remove(at);
                    }
                    (None, Some(mut t)) => {
                        t.order = u32::try_from(l.next_order).expect("preflighted order");
                        l.next_order += 1;
                        c.tiles.push(t);
                    }
                    (None, None) => {}
                }
            }
            if c.tiles.is_empty() {
                l.chunks.remove(i);
            } else {
                c.min = c
                    .tiles
                    .iter()
                    .fold(Vec2::splat(f32::INFINITY), |m, t| m.min(t.position));
                c.max = c.tiles.iter().fold(Vec2::splat(f32::NEG_INFINITY), |m, t| {
                    m.max(t.position + tile_size)
                });
            }
        }
        Ok(())
    }
}
