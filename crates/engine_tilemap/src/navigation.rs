//! Bake raw LDtk levels directly with the same rules used by imported Studio scenes.
use crate::{LayerKind, Level};
use engine_scene::navigation::{NavigationLayers, SourceCell};

impl NavigationLayers for Level {
    fn visit_layer(
        &self,
        name: &str,
        visit: &mut dyn FnMut(SourceCell) -> Result<(), String>,
    ) -> Result<(), String> {
        // Studio imports an IntGrid's optional visual tiles under this companion name.
        let (layer, visual) = if let Some(layer) = self.layer(name) {
            (layer, layer.kind != LayerKind::IntGrid)
        } else if let Some(layer) = name
            .strip_suffix("_AutoTiles")
            .and_then(|s| self.layer(s))
            .filter(|l| l.kind == LayerKind::IntGrid && !l.tiles.is_empty())
        {
            (layer, true)
        } else {
            return Err(format!("missing navigation layer {name}"));
        };
        if layer.grid_size == 0 || layer.kind == LayerKind::Entities {
            return Err(format!(
                "expected a tile or IntGrid navigation layer: {name}"
            ));
        }
        let origin = self.world_position.as_i64vec2() + layer.px_total_offset.as_i64vec2();
        if visual {
            // Studio stores the topmost visual tile at each snapped source cell. Auto-layer
            // stacks and tiles with a local pixel offset must resolve to the same paint.
            let size = i64::from(layer.grid_size);
            let mut occupied = std::collections::BTreeSet::new();
            for tile in layer.tiles.iter().rev().filter(|tile| tile.tile_id >= 0) {
                let pixel = origin + tile.px.as_i64vec2();
                let cell = [pixel.x.div_euclid(size), pixel.y.div_euclid(size)];
                if !occupied.insert(cell) {
                    continue;
                }
                visit(SourceCell {
                    origin: [
                        cell[0] * size + origin.x.rem_euclid(size),
                        cell[1] * size + origin.y.rem_euclid(size),
                    ],
                    size: layer.grid_size,
                    code: tile.tile_id.saturating_add(1),
                })?;
            }
        } else {
            let w = u64::from(layer.size_cells.x);
            if Some(w * u64::from(layer.size_cells.y)) != u64::try_from(layer.int_grid.len()).ok() {
                return Err(format!("invalid IntGrid dimensions for {name}"));
            }
            for (i, &code) in layer.int_grid.iter().enumerate().filter(|(_, v)| **v != 0) {
                let i = u64::try_from(i).map_err(|_| "IntGrid index out of range")?;
                let pixel = |p: u64, offset: i64| {
                    p.checked_mul(u64::from(layer.grid_size))
                        .and_then(|n| i64::try_from(n).ok())
                        .and_then(|v| v.checked_add(offset))
                        .ok_or("IntGrid coordinate overflow")
                };
                visit(SourceCell {
                    origin: [pixel(i % w, origin.x)?, pixel(i / w, origin.y)?],
                    size: layer.grid_size,
                    code,
                })?;
            }
        }
        Ok(())
    }
}
