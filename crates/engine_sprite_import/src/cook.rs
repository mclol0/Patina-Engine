use crate::{
    CookedClip, CookedFrame, CookedSprite, Direction, MAX_SIDE, MAX_SOURCE_BYTES, Recipe,
    SourceFrame, grid,
};
use engine_assets::{ImageAsset, validate_png_chunk_framing};
use std::collections::{BTreeMap, BTreeSet};

const MAX_SOURCE_PIXELS: u64 = 16 * 1024 * 1024;

/// Decodes one sprite source using the engine's bounded PNG framing and image policy.
pub fn decode_png(data: &[u8]) -> Result<ImageAsset, String> {
    if data.len() > MAX_SOURCE_BYTES {
        return Err("PNG exceeds 24 MiB".into());
    }
    let h = validate_png_chunk_framing(data).map_err(|e| e.to_string())?;
    if h.width > MAX_SIDE || h.height > MAX_SIDE {
        return Err("PNG exceeds 2048x2048".into());
    }
    ImageAsset::from_png_bytes(data).map_err(|e| e.to_string())
}

fn load(
    recipe: &Recipe,
    mut read: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<BTreeMap<String, ImageAsset>, String> {
    recipe.validate()?;
    let mut images = BTreeMap::new();
    let mut bytes = 0usize;
    let mut pixels = 0u64;
    for src in &recipe.sources {
        if images.contains_key(&src.path) {
            continue;
        }
        let data = read(&src.path).map_err(|e| format!("{}: {e}", src.path))?;
        if data.len() > MAX_SOURCE_BYTES {
            return Err(format!("PNG exceeds 24 MiB: {}", src.path));
        }
        bytes += data.len();
        if bytes > 64 * 1024 * 1024 {
            return Err("sprite PNG inputs exceed 64 MiB".into());
        }
        let header = validate_png_chunk_framing(&data).map_err(|e| format!("{}: {e}", src.path))?;
        pixels += u64::from(header.width) * u64::from(header.height);
        if header.width > MAX_SIDE || header.height > MAX_SIDE || pixels > MAX_SOURCE_PIXELS {
            return Err(format!("source {} exceeds image bounds", src.path));
        }
        let image = ImageAsset::from_png_bytes(&data).map_err(|e| format!("{}: {e}", src.path))?;
        images.insert(src.path.clone(), image);
    }
    Ok(images)
}

/// Inspects original source rectangles in authored order, before timeline picks. Useful while
/// repairing a stale pick after resizing a source image.
pub fn catalog(
    recipe: &Recipe,
    read: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Vec<SourceFrame>, String> {
    let images = load(recipe, read)?;
    grid::enumerate(recipe, |path| images.get(path))
}
/// Looks up source frames in pixel buffers the caller has already decoded and bounded.
pub fn catalog_with_images<'a>(
    recipe: &Recipe,
    image: impl Fn(&str) -> Option<&'a ImageAsset>,
) -> Result<Vec<SourceFrame>, String> {
    recipe.validate()?;
    for source in &recipe.sources {
        let im =
            image(&source.path).ok_or_else(|| format!("missing PNG source {}", source.path))?;
        if im.width == 0 || im.height == 0 || im.width > MAX_SIDE || im.height > MAX_SIDE {
            return Err(format!("invalid PNG dimensions {}", source.path));
        }
    }
    grid::enumerate(recipe, image)
}

pub fn cook(
    recipe: &Recipe,
    read: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<CookedSprite, String> {
    let images = load(recipe, read)?;
    cook_with_images(recipe, |path| images.get(path))
}
/// Uses the asset server's already-decoded PNGs so hot reload and browser loading share the
/// same layout and atlas compiler as Studio and MCP.
pub fn cook_with_images<'a>(
    recipe: &Recipe,
    image: impl Fn(&str) -> Option<&'a ImageAsset>,
) -> Result<CookedSprite, String> {
    recipe.validate()?;
    let mut pixels = 0u64;
    let mut sources = BTreeMap::new();
    for src in &recipe.sources {
        let im = image(&src.path).ok_or_else(|| format!("missing PNG source {}", src.path))?;
        if im.width == 0
            || im.height == 0
            || im.width > MAX_SIDE
            || im.height > MAX_SIDE
            || im.rgba8.len() as u64 != u64::from(im.width) * u64::from(im.height) * 4
        {
            return Err(format!("invalid RGBA image {}", src.path));
        }
        if !sources.contains_key(src.path.as_str()) {
            pixels += u64::from(im.width) * u64::from(im.height);
        }
        if pixels > MAX_SOURCE_PIXELS {
            return Err("decoded PNG inputs exceed 64 MiB".into());
        }
        sources.insert(src.path.as_str(), im);
    }
    let catalog = grid::enumerate(recipe, |path| sources.get(path).copied())?;
    let by_id: BTreeMap<_, _> = catalog.iter().map(|f| (f.id.as_str(), f)).collect();
    let mut frames = Vec::new();
    let mut clips = Vec::new();
    let frame = |f: &SourceFrame, duration_ms, pivot, events| CookedFrame {
        id: f.id.clone(),
        source: f.source.clone(),
        rect: f.rect,
        duration_ms,
        pivot,
        events,
    };
    if recipe.clips.is_empty() {
        frames.extend(
            catalog
                .iter()
                .map(|f| frame(f, recipe.default_duration_ms, recipe.pivot, Vec::new())),
        );
        clips.push(CookedClip {
            id: "default".into(),
            name: recipe.name.clone(),
            from: 0,
            to: frames.len() - 1,
            direction: Direction::Forward,
            repeat: None,
        });
    } else {
        for clip in &recipe.clips {
            let from = frames.len();
            for pick in &clip.frames {
                let f = by_id.get(pick.frame.as_str()).ok_or_else(|| {
                    format!(
                        "clip {:?} references missing frame {:?}",
                        clip.id, pick.frame
                    )
                })?;
                frames.push(frame(
                    f,
                    pick.duration_ms.unwrap_or(recipe.default_duration_ms),
                    pick.pivot.unwrap_or(recipe.pivot),
                    pick.events.clone(),
                ));
            }
            clips.push(CookedClip {
                id: clip.id.clone(),
                name: clip.name.clone(),
                from,
                to: frames.len() - 1,
                direction: clip.direction,
                repeat: clip.repeat.filter(|&r| r != 0),
            });
        }
    }
    // Each rectangle is packed once even if many clips use it. Compact cells, rather than
    // their original sheets, so unused margins and unselected atlas entries cost no GPU memory.
    let mut unique: BTreeMap<(&str, [u32; 4]), &ImageAsset> = BTreeMap::new();
    let paths: BTreeMap<_, _> = recipe
        .sources
        .iter()
        .map(|s| (s.id.as_str(), s.path.as_str()))
        .collect();
    for f in &frames {
        let p = paths[f.source.as_str()];
        unique.insert((p, f.rect), sources[p]);
    }
    let mut keys: Vec<_> = unique.keys().copied().collect();
    keys.sort_by_key(|&(p, r)| (std::cmp::Reverse(r[3]), std::cmp::Reverse(r[2]), p, r));
    let area: u64 = keys
        .iter()
        .map(|(_, r)| u64::from(r[2]) * u64::from(r[3]))
        .sum();
    if area > u64::from(MAX_SIDE).pow(2) {
        return Err("sprite frames exceed the 2048x2048 atlas budget".into());
    }
    let widths: BTreeSet<_> = keys
        .iter()
        .map(|k| k.1[2])
        .max()
        .into_iter()
        .chain([32, 64, 128, 256, 512, 1024, 2048])
        .collect();
    let mut best = None;
    for limit in widths {
        if let Some((w, h, positions)) = place(&keys, limit) {
            let score = (w * h, w.max(h), w);
            if best.as_ref().is_none_or(|b: &Best| score < b.score) {
                best = Some(Best {
                    width: w,
                    height: h,
                    positions,
                    score,
                });
            }
        }
    }
    let Best {
        width,
        height,
        positions,
        ..
    } = best.ok_or("sprites do not fit within the 2048x2048 atlas")?;
    let mut rgba = vec![0; (width * height * 4) as usize];
    let mut mapped = BTreeMap::new();
    for (key, [dx, dy]) in keys.into_iter().zip(positions) {
        let im = unique[&key];
        let [x, y, w, h] = key.1;
        for row in 0..h {
            let from = ((y + row) * im.width + x) as usize * 4;
            let to = ((dy + row) * width + dx) as usize * 4;
            rgba[to..to + w as usize * 4].copy_from_slice(&im.rgba8[from..from + w as usize * 4]);
        }
        mapped.insert(key, [dx, dy, w, h]);
    }
    for f in &mut frames {
        f.rect = mapped[&(paths[f.source.as_str()], f.rect)];
    }
    recipe.hitboxes.validate_targets(
        catalog.iter().map(|f| f.id.as_str()),
        clips.iter().map(|c| c.id.as_str()),
    )?;
    Ok(CookedSprite {
        hitboxes: recipe.hitboxes.clone(),
        id: recipe.id.clone(),
        name: recipe.name.clone(),
        width,
        height,
        rgba,
        frames,
        clips,
    })
}
struct Best {
    width: u32,
    height: u32,
    positions: Vec<[u32; 2]>,
    score: (u32, u32, u32),
}
/// First-fit shelves, ordered by decreasing height. All candidate widths stay within WebGL2.
fn place(keys: &[(&str, [u32; 4])], limit: u32) -> Option<(u32, u32, Vec<[u32; 2]>)> {
    let mut shelves: Vec<(u32, u32)> = Vec::new();
    let mut width = 0;
    let mut height = 0;
    let mut positions = Vec::with_capacity(keys.len());
    for (_, r) in keys {
        let [_, _, w, h] = *r;
        if w > limit {
            return None;
        }
        let row = if let Some(row) = shelves.iter_mut().find(|(used, _)| *used + w <= limit) {
            row
        } else {
            if height + h > MAX_SIDE {
                return None;
            }
            shelves.push((0, height));
            height += h;
            shelves.last_mut()?
        };
        positions.push([row.0, row.1]);
        row.0 += w;
        width = width.max(row.0);
    }
    Some((width, height, positions))
}
