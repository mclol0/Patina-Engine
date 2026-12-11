use crate::{Grid, Layout, MAX_FRAMES, Recipe, SourceFrame};
use engine_assets::ImageAsset;

pub(super) fn enumerate<'a>(
    recipe: &Recipe,
    image: impl Fn(&str) -> Option<&'a ImageAsset>,
) -> Result<Vec<SourceFrame>, String> {
    enumerate_dims(recipe, |path| image(path).map(|i| [i.width, i.height]))
}

pub(super) fn enumerate_dims(
    recipe: &Recipe,
    dims: impl Fn(&str) -> Option<[u32; 2]>,
) -> Result<Vec<SourceFrame>, String> {
    let dimensions = |id: &str| {
        let src = recipe
            .sources
            .iter()
            .find(|src| src.id == id)
            .ok_or_else(|| format!("unknown source {id}"))?;
        dims(&src.path).ok_or_else(|| format!("missing source {}", src.path))
    };
    match &recipe.layout {
        Layout::Images => recipe
            .sources
            .iter()
            .map(|src| {
                let [w, h] = dimensions(&src.id)?;
                Ok(SourceFrame {
                    id: src.id.clone(),
                    source: src.id.clone(),
                    rect: [0, 0, w, h],
                })
            })
            .collect(),
        Layout::Rects { source, regions } => {
            let [width, height] = dimensions(source)?;
            regions
                .iter()
                .map(|r| {
                    let [x, y, w, h] = r.rect;
                    if x + w > width || y + h > height {
                        return Err(format!(
                            "region {} lies outside {}x{} PNG",
                            r.id, width, height
                        ));
                    }
                    Ok(SourceFrame {
                        id: r.id.clone(),
                        source: source.clone(),
                        rect: r.rect,
                    })
                })
                .collect()
        }
        Layout::Sheet {
            source,
            grid,
            margin,
            spacing,
            offset,
        } => {
            let size = dimensions(source)?;
            let axis = |i: usize| -> Result<(u32, u32, u32), String> {
                let origin = margin[i]
                    .checked_add(offset[i])
                    .ok_or("grid origin overflow")?;
                let span = size[i]
                    .checked_sub(margin[i])
                    .and_then(|n| n.checked_sub(origin))
                    .ok_or("margins/offset exceed image")?;
                match grid {
                    Grid::CellSize { size: cell } => {
                        let stride = cell[i]
                            .checked_add(spacing[i])
                            .ok_or("grid stride overflow")?;
                        let n = if span < cell[i] {
                            0
                        } else {
                            1 + (span - cell[i]) / stride
                        };
                        Ok((origin, cell[i], n))
                    }
                    Grid::Count { columns, rows } => {
                        let n = [*columns, *rows][i];
                        let gaps = spacing[i]
                            .checked_mul(n - 1)
                            .ok_or("grid spacing overflow")?;
                        let available =
                            span.checked_sub(gaps).ok_or("grid spacing exceeds image")?;
                        if available < n || !available.is_multiple_of(n) {
                            return Err(
                                "grid counts must divide the usable pixel area exactly".into()
                            );
                        }
                        Ok((origin, available / n, n))
                    }
                }
            };
            let (x, w, columns) = axis(0)?;
            let (y, h, rows) = axis(1)?;
            let count = u64::from(rows) * u64::from(columns);
            if count == 0 || count > MAX_FRAMES as u64 {
                return Err("sheet must contain 1..=4096 complete cells".into());
            }
            let mut frames = Vec::with_capacity(count as usize);
            for row in 0..rows {
                for col in 0..columns {
                    // Pixel positions cannot exceed the source dimensions. Widen the stride for
                    // valid single-cell grids whose unused spacing would overflow a u32.
                    let pos = |origin: u32, i: u32, cell: u32, gap: u32| {
                        (u64::from(origin) + u64::from(i) * (u64::from(cell) + u64::from(gap)))
                            as u32
                    };
                    frames.push(SourceFrame {
                        id: format!("{source}@{col},{row}"),
                        source: source.clone(),
                        rect: [pos(x, col, w, spacing[0]), pos(y, row, h, spacing[1]), w, h],
                    });
                }
            }
            Ok(frames)
        }
        Layout::PsdLayers { .. } => {
            Err("psd_layers layout requires decoded PSD source documents".into())
        }
    }
}
