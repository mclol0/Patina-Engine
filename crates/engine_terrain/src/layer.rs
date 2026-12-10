use super::{Cell, TerrainSet, offset};
use std::collections::{BTreeMap, BTreeSet};
/// Logical cells consumed by physics/navigation and changed atlas cells consumed by the renderer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    pub terrain: BTreeMap<Cell, u16>,
    pub tiles: BTreeMap<Cell, i32>,
}

impl Changes {
    pub fn dirty_chunks(&self, side: std::num::NonZeroU16) -> BTreeSet<Cell> {
        let side = i32::from(side.get());
        self.terrain
            .keys()
            .chain(self.tiles.keys())
            .map(|[x, y]| [x.div_euclid(side), y.div_euclid(side)])
            .collect()
    }
}

/// Both layouts depend on at most the eight adjacent samples. Coordinates outside the
/// signed lattice are empty. The sorted result makes multi-cell strokes order independent.
pub fn affected_cells(cells: impl IntoIterator<Item = Cell>) -> BTreeSet<Cell> {
    let mut affected = BTreeSet::new();
    for p in cells {
        for dy in -1..=1 {
            for dx in -1..=1 {
                if let Some(q) = offset(p, [dx, dy]) {
                    affected.insert(q);
                }
            }
        }
    }
    affected
}

#[derive(Clone, Debug)]
pub struct AutotileLayer {
    set: TerrainSet,
    seed: u64,
    source: BTreeMap<Cell, u16>,
    tiles: BTreeMap<Cell, i32>,
}

impl AutotileLayer {
    pub fn new(set: TerrainSet, seed: u64) -> Self {
        Self {
            set,
            seed,
            source: BTreeMap::new(),
            tiles: BTreeMap::new(),
        }
    }
    pub fn terrain_set(&self) -> &TerrainSet {
        &self.set
    }
    pub fn terrain_at(&self, p: Cell) -> u16 {
        self.source.get(&p).copied().unwrap_or(0)
    }
    pub fn tile_at(&self, p: Cell) -> i32 {
        self.tiles.get(&p).copied().unwrap_or(0)
    }
    /// The seed, set and these sparse source cells are sufficient to restore the layer.
    pub fn cells(&self) -> impl Iterator<Item = (Cell, u16)> + '_ {
        self.source.iter().map(|(&p, &id)| (p, id))
    }
    /// Apply a stroke atomically. A zero ID erases. Repeated cells take the final value.
    pub fn paint(
        &mut self,
        edits: impl IntoIterator<Item = (Cell, u16)>,
    ) -> Result<Changes, String> {
        let mut changes = Changes::default();
        for (p, id) in edits {
            if id != 0 && self.set.terrain(id).is_none() {
                return Err(format!("unknown terrain {id}"));
            }
            changes.terrain.insert(p, id);
        }
        changes.terrain.retain(|p, id| self.terrain_at(*p) != *id);
        for (&p, &id) in &changes.terrain {
            if id == 0 {
                self.source.remove(&p);
            } else {
                self.source.insert(p, id);
            }
        }
        for p in affected_cells(changes.terrain.keys().copied()) {
            let tile = self.set.resolve(self.seed, p, |q| self.terrain_at(q));
            if self.tile_at(p) == tile {
                continue;
            }
            if tile == 0 {
                self.tiles.remove(&p);
            } else {
                self.tiles.insert(p, tile);
            }
            changes.tiles.insert(p, tile);
        }
        Ok(changes)
    }
}
