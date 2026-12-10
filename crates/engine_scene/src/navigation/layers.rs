use crate::{SceneDocument, TILE_CHUNK_SIDE};
use engine_nav::{Bounds, Cell};

/// Nonempty tile in world pixels. Codes are raw IntGrid integers or 1-based atlas IDs.
#[derive(Clone, Copy)]
pub struct SourceCell {
    pub origin: [i64; 2],
    pub size: u32,
    pub code: i32,
}
impl SourceCell {
    pub(super) fn overlap(
        self,
        bounds: Bounds,
        nav_size: u32,
    ) -> Result<Option<(Cell, Cell)>, String> {
        if self.size == 0 {
            return Err("navigation source has zero cell size".into());
        }
        let mut lo = [0; 2];
        let mut hi = [0; 2];
        for axis in 0..2 {
            let end = self.origin[axis]
                .checked_add(i64::from(self.size) - 1)
                .ok_or("source coordinate overflow")?;
            let min = self.origin[axis]
                .div_euclid(i64::from(nav_size))
                .max(i64::from(bounds.min.0[axis]));
            let max = end
                .div_euclid(i64::from(nav_size))
                .min(i64::from(bounds.max.0[axis]));
            if min > max {
                return Ok(None);
            }
            lo[axis] = i32::try_from(min).map_err(|_| "navigation cell outside signed grid")?;
            hi[axis] = i32::try_from(max).map_err(|_| "navigation cell outside signed grid")?;
        }
        Ok(Some((Cell(lo), Cell(hi))))
    }
    pub(super) fn contains_center(self, p: Cell, size: u32) -> bool {
        // Doubled integer coordinates represent half-pixel centres without float rounding.
        (0..2).all(|axis| {
            let centre = (i128::from(p.0[axis]) * 2 + 1) * i128::from(size);
            let origin = i128::from(self.origin[axis]) * 2;
            centre >= origin && centre < origin + 2 * i128::from(self.size)
        })
    }
}

pub trait NavigationLayers {
    fn visit_layer(
        &self,
        name: &str,
        visit: &mut dyn FnMut(SourceCell) -> Result<(), String>,
    ) -> Result<(), String>;
}

impl NavigationLayers for SceneDocument {
    fn visit_layer(
        &self,
        name: &str,
        visit: &mut dyn FnMut(SourceCell) -> Result<(), String>,
    ) -> Result<(), String> {
        visit_scene(self, name, None, visit)
    }
}

pub(super) struct Window<'a> {
    pub doc: &'a SceneDocument,
    pub bounds: Bounds,
}
impl NavigationLayers for Window<'_> {
    fn visit_layer(
        &self,
        name: &str,
        visit: &mut dyn FnMut(SourceCell) -> Result<(), String>,
    ) -> Result<(), String> {
        visit_scene(self.doc, name, Some(self.bounds), visit)
    }
}

fn visit_scene(
    doc: &SceneDocument,
    name: &str,
    window: Option<Bounds>,
    visit: &mut dyn FnMut(SourceCell) -> Result<(), String>,
) -> Result<(), String> {
    let layer = doc
        .layer(name)
        .ok_or_else(|| format!("missing navigation layer {name}"))?;
    let size = layer.int_grid_size.unwrap_or(doc.tile_size);
    if size == 0 {
        return Err(format!("layer {name} has zero cell size"));
    }
    let mut read = |cx: i32, cy: i32, values: &[i32]| {
        let x = cx
            .checked_mul(TILE_CHUNK_SIDE)
            .ok_or("invalid tile chunk coordinate")?;
        let y = cy
            .checked_mul(TILE_CHUNK_SIDE)
            .ok_or("invalid tile chunk coordinate")?;
        if values.len() != 256 {
            return Err(format!("layer {name} has an invalid tile chunk length"));
        }
        for (i, &code) in values.iter().enumerate().filter(|(_, v)| **v != 0) {
            let i = i32::try_from(i).expect("16x16 chunk");
            let cell = [x + i % TILE_CHUNK_SIDE, y + i / TILE_CHUNK_SIDE];
            // Any i32 cell times u32 size plus i32 remainder fits i64.
            let origin = std::array::from_fn(|k| {
                i64::from(cell[k]) * i64::from(size) + i64::from(layer.px_offset[k])
            });
            visit(SourceCell { origin, size, code })?;
        }
        Ok(())
    };
    // The target's world-pixel rectangle can overlap a different number of source chunks
    // on each layer. Directly look up small windows; a highly mismatched scale benefits
    // from scanning the sparse chunk directory instead of iterating empty coordinates.
    let mut range = None;
    if let Some(window) = window {
        let mut lo = [0; 2];
        let mut hi = [0; 2];
        for axis in 0..2 {
            let chunk_size = i128::from(size) * i128::from(TILE_CHUNK_SIDE);
            let a = (i128::from(window.min.0[axis]) * i128::from(doc.tile_size)
                - i128::from(layer.px_offset[axis]))
            .div_euclid(chunk_size);
            let b = ((i128::from(window.max.0[axis]) + 1) * i128::from(doc.tile_size)
                - 1
                - i128::from(layer.px_offset[axis]))
            .div_euclid(chunk_size);
            let a = a.max(i128::from(i32::MIN.div_euclid(TILE_CHUNK_SIDE)));
            let b = b.min(i128::from(i32::MAX.div_euclid(TILE_CHUNK_SIDE)));
            if a > b {
                return Ok(());
            }
            lo[axis] = i32::try_from(a).expect("clipped chunk");
            hi[axis] = i32::try_from(b).expect("clipped chunk");
        }
        let count =
            (i64::from(hi[0]) - i64::from(lo[0]) + 1) * (i64::from(hi[1]) - i64::from(lo[1]) + 1);
        if u64::try_from(count).expect("positive bounded chunk area")
            <= u64::try_from(layer.chunks.len()).unwrap_or(u64::MAX)
        {
            for y in lo[1]..=hi[1] {
                for x in lo[0]..=hi[0] {
                    if let Some(cells) = layer.chunks.get(&format!("{x},{y}")) {
                        read(x, y, cells)?;
                    }
                }
            }
            return Ok(());
        }
        range = Some((lo, hi));
    }
    for (key, values) in &layer.chunks {
        let (x, y) = key.split_once(',').ok_or("bad tile chunk key")?;
        let x = x.parse().map_err(|_| "invalid tile chunk coordinate")?;
        let y = y.parse().map_err(|_| "invalid tile chunk coordinate")?;
        if *key != format!("{x},{y}") {
            return Err("expected a canonical tile chunk coordinate".into());
        }
        if range.is_some_and(|(lo, hi)| x < lo[0] || x > hi[0] || y < lo[1] || y > hi[1]) {
            continue;
        }
        read(x, y, values)?;
    }
    Ok(())
}
