//! Build one WebGL2-sized Aseprite-compatible sheet of named, unrotated sprites.
use engine_assets::ImageAsset;
use serde_json::json;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

const MAX: u32 = 2048;
// Two transparent pixels beyond the extruded texel on every edge.
const BORDER: u32 = 3;

#[derive(Clone, Copy, Debug)]
struct Rect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

struct Entry {
    name: String,
    source: [u32; 2],
    trim: Rect,
    pixels: Vec<u8>,
    pos: [u32; 2],
}

fn collect(dir: &Path, skip: &Path, paths: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let path = entry.path();
        if ty.is_dir() && path != skip {
            collect(&path, skip, paths)?;
        } else if ty.is_file()
            && path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("png"))
        {
            paths.push(path);
        }
    }
    Ok(())
}

fn trim(name: String, image: ImageAsset) -> Result<Entry, String> {
    let (mut left, mut top, mut right, mut bottom) = (image.width, image.height, 0, 0);
    for (i, pixel) in image.rgba8.as_chunks::<4>().0.iter().enumerate() {
        if pixel[3] != 0 {
            let x = (i % image.width as usize) as u32;
            let y = (i / image.width as usize) as u32;
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
        }
    }
    let rect = if right == 0 {
        Rect {
            x: 0,
            y: 0,
            w: 1,
            h: 1,
        }
    } else {
        Rect {
            x: left,
            y: top,
            w: right - left,
            h: bottom - top,
        }
    };
    if rect.w > MAX - 2 * BORDER || rect.h > MAX - 2 * BORDER {
        return Err(format!(
            "{name}: trimmed {}x{} plus borders exceeds {MAX}x{MAX}",
            rect.w, rect.h
        ));
    }
    let mut pixels = Vec::with_capacity((rect.w * rect.h * 4) as usize);
    for y in rect.y..rect.y + rect.h {
        let offset = (y as usize * image.width as usize + rect.x as usize) * 4;
        pixels.extend_from_slice(&image.rgba8[offset..offset + rect.w as usize * 4]);
    }
    Ok(Entry {
        name,
        source: [image.width, image.height],
        trim: rect,
        pixels,
        pos: [0; 2],
    })
}

// First fit, decreasing shelf height. Try all shelf widths on a 16px grid plus
// the minimum. Keep the smallest actual bounding rectangle, with stable tie breaks.
fn place(entries: &mut [Entry]) -> Result<[u32; 2], String> {
    let mut by_size: Vec<usize> = (0..entries.len()).collect();
    by_size.sort_by_key(|&i| {
        (
            std::cmp::Reverse(entries[i].trim.h),
            std::cmp::Reverse(entries[i].trim.w),
            i,
        )
    });
    let minimum = entries
        .iter()
        .map(|e| e.trim.w)
        .max()
        .expect("nonempty atlas")
        + 2 * BORDER;
    let mut best = None;
    let mut shelves: Vec<Rect> = Vec::new();
    let mut positions = vec![[0; 2]; entries.len()];
    for limit in std::iter::once(minimum).chain((minimum.div_ceil(16) * 16..=MAX).step_by(16)) {
        shelves.clear();
        let (mut used_w, mut used_h) = (0, 0);
        for &i in &by_size {
            let (w, h) = (
                entries[i].trim.w + 2 * BORDER,
                entries[i].trim.h + 2 * BORDER,
            );
            let shelf = match shelves.iter_mut().find(|s| s.w + w <= limit) {
                Some(s) => s,
                None => {
                    if used_h + h > MAX {
                        used_h = MAX + 1;
                        break;
                    }
                    shelves.push(Rect {
                        x: 0,
                        y: used_h,
                        w: 0,
                        h,
                    });
                    used_h += h;
                    shelves.last_mut().expect("new shelf")
                }
            };
            positions[i] = [shelf.w + BORDER, shelf.y + BORDER];
            shelf.w += w;
            used_w = used_w.max(shelf.w);
        }
        if used_h <= MAX && best.is_none_or(|score| (used_w * used_h, used_w, used_h) < score) {
            best = Some((used_w * used_h, used_w, used_h));
            for (entry, &pos) in entries.iter_mut().zip(&positions) {
                entry.pos = pos;
            }
        }
    }
    best.map(|(_, w, h)| [w, h])
        .ok_or_else(|| format!("Sprites and borders do not fit in a {MAX}x{MAX} atlas"))
}

fn write_png(w: u32, h: u32, pixels: &[u8]) -> Result<Vec<u8>, String> {
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(pixels).map_err(|e| e.to_string())?;
        writer.finish().map_err(|e| e.to_string())?;
    }
    Ok(png)
}

fn paint(entries: &[Entry], [w, h]: [u32; 2]) -> Vec<u8> {
    let mut pixels = vec![0; (w * h * 4) as usize];
    for e in entries {
        let [x, y] = e.pos;
        let t = e.trim;
        for dy in 0..t.h + 2 {
            for dx in 0..t.w + 2 {
                let sx = dx.saturating_sub(1).min(t.w - 1);
                let sy = dy.saturating_sub(1).min(t.h - 1);
                let src = ((sy * t.w + sx) * 4) as usize;
                let dst = (((y + dy - 1) * w + x + dx - 1) * 4) as usize;
                pixels[dst..dst + 4].copy_from_slice(&e.pixels[src..src + 4]);
            }
        }
    }
    pixels
}

fn descriptor(entries: &[Entry], size: [u32; 2], page: &str) -> serde_json::Value {
    let mut frames = Vec::new();
    let mut tags = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        let t = e.trim;
        frames.push(
            json!({"filename": e.name, "frame":{"x":e.pos[0],"y":e.pos[1],"w":t.w,"h":t.h},
            "rotated":false,"trimmed":e.source!=[t.w,t.h],
            "spriteSourceSize":{"x":t.x,"y":t.y,"w":t.w,"h":t.h},
            "sourceSize":{"w":e.source[0],"h":e.source[1]}, "duration":100}),
        );
        tags.push(json!({"name":e.name, "from":i, "to":i, "direction":"forward"}));
    }
    json!({"frames":frames,"meta":{"app":"patina-atlas","image":page,"size":{"w":size[0],"h":size[1]},"frameTags":tags}})
}

fn publish(path: &Path, bytes: &[u8], immutable: bool) -> io::Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    tmp.write_all(bytes)?;
    tmp.flush()?;
    if immutable {
        match tmp.persist_noclobber(path) {
            Ok(_) => Ok(()),
            Err(e)
                if e.error.kind() == io::ErrorKind::AlreadyExists && fs::read(path)? == bytes =>
            {
                Ok(())
            }
            Err(e) => Err(e.error),
        }
    } else {
        tmp.persist(path).map(|_| ()).map_err(|e| e.error)
    }
}

/// Publish the immutable pixel page first, then atomically swap its descriptor.
/// Existing readers can finish using the prior page during a rebuild.
pub fn run(output: &Path, input: &Path) -> Result<(), String> {
    if output.extension().and_then(|s| s.to_str()) != Some("json") {
        return Err("Atlas descriptor must have a .json extension".into());
    }
    let stem = output
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .ok_or("Atlas output must have a UTF-8 file stem")?;
    let input = fs::canonicalize(input).map_err(|e| format!("{}: {e}", input.display()))?;
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let parent = fs::canonicalize(parent).map_err(|e| e.to_string())?;
    let page_dir = format!("{stem}.pages");
    let pages = parent.join(&page_dir);
    let mut paths = Vec::new();
    collect(&input, &pages, &mut paths).map_err(|e| e.to_string())?;
    paths.sort();
    if paths.is_empty() {
        return Err("No input PNG files found".into());
    }
    let mut entries = Vec::new();
    let mut area = 0u64;
    for path in paths {
        let relative = path.strip_prefix(&input).expect("collected inside input");
        let name = relative
            .with_extension("")
            .to_str()
            .ok_or("Sprite names must be UTF-8")?
            .replace(std::path::MAIN_SEPARATOR, "/");
        let data = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let image =
            ImageAsset::from_png_bytes(&data).map_err(|e| format!("{}: {e}", path.display()))?;
        let entry = trim(name, image)?;
        area += u64::from(entry.trim.w + 2 * BORDER) * u64::from(entry.trim.h + 2 * BORDER);
        if area > u64::from(MAX) * u64::from(MAX) {
            return Err(format!(
                "Sprites and borders exceed the area of a {MAX}x{MAX} atlas"
            ));
        }
        entries.push(entry);
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    if let Some(pair) = entries.windows(2).find(|pair| pair[0].name == pair[1].name) {
        return Err(format!("Duplicate sprite name {}", pair[0].name));
    }
    let size = place(&mut entries)?;
    let png = write_png(size[0], size[1], &paint(&entries, size))?;
    // FNV-1a names identify page revisions. Always verify bytes on an existing key.
    let fingerprint = png.iter().fold(0xcbf29ce484222325u64, |hash, b| {
        (hash ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    });
    let filename = format!("{fingerprint:016x}.png");
    let manifest = serde_json::to_vec_pretty(&descriptor(
        &entries,
        size,
        &format!("{page_dir}/{filename}"),
    ))
    .map_err(|e| e.to_string())?;
    fs::create_dir_all(&pages).map_err(|e| e.to_string())?;
    publish(&pages.join(filename), &png, true).map_err(|e| e.to_string())?;
    publish(&parent.join(output.file_name().unwrap()), &manifest, false)
        .map_err(|e| e.to_string())?;
    println!(
        "Packed {} sprites into {}x{} at {}",
        entries.len(),
        size[0],
        size[1],
        output.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_assets::{AnimationSetAsset, AssetServer};
    use engine_sprite::{AnimationSet, AsepriteImportOptions};

    #[test]
    fn packed_atlas_roundtrips_through_animation_set_preserving_art_and_pivots() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("props")).unwrap();
        let colors = [
            [70, 81, 94, 255],
            [1, 2, 3, 128],
            [25, 62, 2, 1],
            [45, 92, 7, 150],
        ];
        let mut art = vec![0; 5 * 6 * 4];
        for (i, c) in colors.iter().enumerate() {
            let at = ((2 + i / 2) * 5 + 1 + i % 2) * 4;
            art[at..at + 4].copy_from_slice(c);
        }
        fs::write(root.join("props/tree.png"), write_png(5, 6, &art).unwrap()).unwrap();
        fs::write(root.join("empty.png"), write_png(2, 2, &[0; 16]).unwrap()).unwrap();
        let output = root.join("scene.json");
        run(&output, root).unwrap();
        let first = fs::read(&output).unwrap();
        run(&output, root).unwrap();
        assert_eq!(first, fs::read(&output).unwrap());
        let raw = AnimationSetAsset {
            path: "assets/scene.json".into(),
            json: String::from_utf8(first).unwrap(),
        };
        let relative = AnimationSet::image_path(&raw).unwrap().unwrap();
        let sheet = ImageAsset::from_png_bytes(
            &fs::read(root.join(relative.strip_prefix("assets/").unwrap())).unwrap(),
        )
        .unwrap();
        let mut server = AssetServer::new("");
        let handle = server.insert(sheet.clone());
        let set = AnimationSet::from_asset(&raw, handle.clone(), &AsepriteImportOptions::default())
            .unwrap();
        let sprite = set.sprite_for_clip("props/tree").unwrap();
        assert_eq!(sprite.image.id(), handle.id());
        assert_eq!(sprite.pivot.to_array(), [-1., -2.]);
        assert_eq!(
            set.frame(set.clip("props/tree").unwrap().from)
                .unwrap()
                .source_size
                .to_array(),
            [5, 6]
        );
        assert!(set.sprite_for_clip("absent").is_none());
        let rect = sprite.source_rect.unwrap();
        assert_eq!((rect.width, rect.height), (2, 2));
        let get = |x: u32, y: u32| &sheet.rgba8[((y * sheet.width + x) * 4) as usize..][..4];
        for dy in -3i32..5 {
            for dx in -3i32..5 {
                let want = if (-1..=2).contains(&dx) && (-1..=2).contains(&dy) {
                    colors[(dy.clamp(0, 1) * 2 + dx.clamp(0, 1)) as usize]
                } else {
                    [0; 4]
                };
                assert_eq!(
                    get(
                        rect.x.checked_add_signed(dx).unwrap(),
                        rect.y.checked_add_signed(dy).unwrap()
                    ),
                    want,
                    "at ({dx},{dy})"
                );
            }
        }
        let empty = set.sprite_for_clip("empty").unwrap().source_rect.unwrap();
        assert_eq!((empty.width, empty.height), (1, 1));
        assert_eq!(get(empty.x, empty.y), [0; 4]);
        fs::write(
            root.join("props/tree.png"),
            write_png(1, 1, &[33; 4]).unwrap(),
        )
        .unwrap();
        run(&output, root).unwrap();
        assert_ne!(fs::read_to_string(output).unwrap(), raw.json);
        assert!(
            root.join(relative.strip_prefix("assets/").unwrap())
                .exists(),
            "old page still serves the prior descriptor"
        );
    }

    #[test]
    fn cap_includes_borders_and_failed_repack_keeps_published_descriptor() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let output = root.join("atlas.json");
        assert!(run(&output, root).is_err());
        let png = root.join("wide.png");
        fs::write(
            &png,
            write_png(
                MAX - 2 * BORDER,
                1,
                &vec![255; ((MAX - 2 * BORDER) * 4) as usize],
            )
            .unwrap(),
        )
        .unwrap();
        run(&output, root).unwrap();
        let previous = fs::read(&output).unwrap();
        fs::write(
            png,
            write_png(
                MAX - 2 * BORDER + 1,
                1,
                &vec![255; ((MAX - 2 * BORDER + 1) * 4) as usize],
            )
            .unwrap(),
        )
        .unwrap();
        assert!(run(&output, root).unwrap_err().contains("2048x2048"));
        assert_eq!(fs::read(output).unwrap(), previous);
    }
}
