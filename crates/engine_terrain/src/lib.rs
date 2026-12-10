#![forbid(unsafe_code)]
//! Terrain IDs describe gameplay ground. Each atlas cell is derived from nearby terrain
//! IDs, an authored mask table and a fixed seed. Zero is empty for both IDs and atlas tiles.

mod layer;
pub use layer::{AutotileLayer, Changes, affected_cells};

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub type Cell = [i32; 2];
const RING: [Cell; 8] = [
    [0, -1],
    [1, -1],
    [1, 0],
    [1, 1],
    [0, 1],
    [-1, 1],
    [-1, 0],
    [-1, -1],
];
const CORNERS: [Cell; 4] = [[0, 0], [1, 0], [1, 1], [0, 1]];

fn offset([x, y]: Cell, [dx, dy]: Cell) -> Option<Cell> {
    Some([x.checked_add(dx)?, y.checked_add(dy)?])
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    /// Clockwise N, NE, E, SE, S, SW, W, NW. Diagonals require both adjoining sides.
    Blob47,
    /// Four terrain samples at the NW, NE, SE and SW corners of an atlas cell.
    WangCorners,
}

impl Layout {
    pub fn normalize(self, raw: u8) -> u8 {
        if self == Self::WangCorners {
            return raw & 15;
        }
        let mut normalized = raw;
        for bit in [1, 3, 5, 7] {
            let sides = (1 << (bit - 1)) | (1 << ((bit + 1) % 8));
            if raw & sides != sides {
                normalized &= !(1 << bit);
            }
        }
        normalized
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    /// One-based atlas ID, shared with scene tile layers.
    pub tile: i32,
    pub weight: u16,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Ground {
    pub solid: bool,
    pub nav_cost: u16,
    pub surface: String,
    pub footstep: Option<String>,
    pub flammable: bool,
}

impl Default for Ground {
    fn default() -> Self {
        Self {
            solid: false,
            nav_cost: 1,
            surface: String::new(),
            footstep: None,
            flammable: false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Terrain {
    pub name: String,
    /// Higher priority wins mixed dual-grid corners. Equal priority uses the larger terrain ID.
    #[serde(default)]
    pub priority: i16,
    pub layout: Layout,
    #[serde(default)]
    pub ground: Ground,
    pub masks: BTreeMap<u8, Vec<Variant>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TerrainDef {
    pub terrains: BTreeMap<u16, Terrain>,
}

#[derive(Clone, Debug)]
pub struct TerrainSet(TerrainDef);

impl TerrainDef {
    pub fn compile(self) -> Result<TerrainSet, String> {
        if self.terrains.is_empty() {
            return Err("a terrain set needs at least one terrain".into());
        }
        for (&id, terrain) in &self.terrains {
            if id == 0 || terrain.name.trim().is_empty() {
                return Err(format!("terrain {id} needs a nonzero ID and a name"));
            }
            let masks: BTreeSet<u8> = (0..=255)
                .map(|mask| terrain.layout.normalize(mask))
                .filter(|mask| *mask != 0 || terrain.layout == Layout::Blob47)
                .collect();
            if terrain.masks.keys().copied().collect::<BTreeSet<_>>() != masks {
                return Err(format!(
                    "terrain {id} has missing or unexpected masks for {:?}",
                    terrain.layout
                ));
            }
            for (mask, variants) in &terrain.masks {
                if variants.is_empty()
                    || variants.len() > 256
                    || variants.iter().any(|v| v.tile <= 0 || v.weight == 0)
                {
                    return Err(format!(
                        "terrain {id} mask {mask} requires 1–256 positively weighted atlas tiles"
                    ));
                }
            }
        }
        Ok(TerrainSet(self))
    }
}

impl TerrainSet {
    pub fn definition(&self) -> &TerrainDef {
        &self.0
    }
    pub fn terrain(&self, id: u16) -> Option<&Terrain> {
        self.0.terrains.get(&id)
    }

    /// An absent corner never paints a Wang tile. Blob centres must themselves be painted.
    pub fn resolve(&self, seed: u64, cell: Cell, at: impl Fn(Cell) -> u16) -> i32 {
        let sample = |d| offset(cell, d).map_or(0, &at);
        let corners = CORNERS.map(sample);
        let centre = corners[0];
        let winner = corners
            .into_iter()
            .filter_map(|id| {
                let t = self.terrain(id)?;
                (t.layout == Layout::WangCorners || id == centre).then_some((t.priority, id))
            })
            .max();
        let Some((_, id)) = winner else { return 0 };
        let terrain = &self.0.terrains[&id];
        let raw = match terrain.layout {
            Layout::WangCorners => mask(corners, id),
            Layout::Blob47 => mask(RING.map(sample), id),
        };
        let variants = &terrain.masks[&terrain.layout.normalize(raw)];
        let weight: u32 = variants.iter().map(|v| u32::from(v.weight)).sum();
        let mut draw = variant_hash(seed, cell, id) % u64::from(weight);
        for v in variants {
            if draw < u64::from(v.weight) {
                return v.tile;
            }
            draw -= u64::from(v.weight);
        }
        unreachable!("draw is strictly below the total weight")
    }
}

fn mask<const N: usize>(samples: [u16; N], id: u16) -> u8 {
    samples
        .into_iter()
        .enumerate()
        .fold(0, |v, (i, n)| v | (u8::from(n == id) << i))
}

fn variant_hash(seed: u64, [x, y]: Cell, id: u16) -> u64 {
    let coords = (u64::from(x.cast_unsigned()) << 32) | u64::from(y.cast_unsigned());
    let mut v = (seed ^ coords).wrapping_add(u64::from(id).wrapping_mul(0x9e3779b97f4a7c15));
    v = (v ^ (v >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    v = (v ^ (v >> 27)).wrapping_mul(0x94d049bb133111eb);
    v ^ (v >> 31)
}
