//! Lazy square-agent grid inflation, shared by all queries of a size and terrain class.
use crate::grid::{Cell, NavGrid, SIDE, Traversal, locate};
use std::{collections::BTreeMap, sync::RwLock};

#[derive(PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Class {
    chunk: Cell,
    radius: u8,
    forbidden: Vec<u16>,
}

#[derive(Debug, Default)]
pub(crate) struct Clearance(RwLock<BTreeMap<Class, [u16; SIDE as usize]>>);
impl Clone for Clearance {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl Clearance {
    pub(crate) fn contains(&self, grid: &NavGrid, cell: Cell, traversal: &Traversal) -> bool {
        let radius = i32::from(traversal.radius);
        if !cell
            .offset(-radius, -radius)
            .is_some_and(|p| grid.bounds().contains(p))
            || !cell
                .offset(radius, radius)
                .is_some_and(|p| grid.bounds().contains(p))
        {
            return false;
        }
        let (chunk, i) = locate(cell);
        let key = Class {
            chunk,
            radius: traversal.radius,
            forbidden: traversal
                .costs
                .0
                .iter()
                .filter_map(|(&k, &v)| (v == 0).then_some(k))
                .collect(),
        };
        let row = i / (SIDE as usize);
        let bit = 1u16 << (i % (SIDE as usize));
        if let Some(mask) = self.0.read().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return mask[row] & bit != 0;
        }
        let mask = inflate(grid, &key);
        let passable = mask[row] & bit != 0;
        let mut cache = self.0.write().unwrap_or_else(|e| e.into_inner());
        // Limit persistent mask memory in worlds traversed by many unrelated actor classes.
        if cache.len() >= 4096 {
            cache.clear();
        }
        cache.insert(key, mask);
        passable
    }
    pub(crate) fn invalidate(&mut self, chunk: Cell) {
        self.0
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|class, _| {
                let reach = u32::from(class.radius).div_ceil(SIDE as u32);
                class.chunk.0[0].abs_diff(chunk.0[0]) > reach
                    || class.chunk.0[1].abs_diff(chunk.0[1]) > reach
            });
    }
}

/// A summed-area table counts blocked cells in each footprint, including the chunk halo.
fn inflate(grid: &NavGrid, class: &Class) -> [u16; SIDE as usize] {
    let r = usize::from(class.radius);
    let width = SIDE as usize + r * 2;
    let stride = width + 1;
    let mut sums = vec![0u32; stride * stride];
    let origin = class
        .chunk
        .0
        .map(|c| i64::from(c) * i64::from(SIDE) - r as i64);
    for y in 0..width {
        let mut occupied = 0;
        for x in 0..width {
            let point = i32::try_from(origin[0] + x as i64)
                .ok()
                .zip(i32::try_from(origin[1] + y as i64).ok());
            let clear = point.is_some_and(|(x, y)| {
                let p = Cell::new(x, y);
                grid.tile(p).is_some_and(|tile| {
                    !tile.solid && class.forbidden.binary_search(&tile.terrain).is_err()
                }) && !grid.blocked(p)
            });
            occupied += u32::from(!clear);
            sums[(y + 1) * stride + x + 1] = sums[y * stride + x + 1] + occupied;
        }
    }
    let mut mask = [0u16; SIDE as usize];
    let span = 2 * r + 1;
    for (y, row) in mask.iter_mut().enumerate() {
        for x in 0..SIDE as usize {
            let end = sums[(y + span) * stride + x + span] + sums[y * stride + x];
            let sides = sums[(y + span) * stride + x] + sums[y * stride + x + span];
            if end == sides {
                *row |= 1 << x;
            }
        }
    }
    mask
}
