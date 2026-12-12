//! Prepared project imports for the authoring viewport and Play-In-Editor capture.
use super::{AtlasUv, ExternalTextureGpu, WgpuViewportRenderer};
use engine_assets::ImageAsset;
use engine_scene::sprite_source::{COMPONENT, SpriteSource, TILE_COMPONENT, TileSource};
use engine_sprite::project::{Playback, SpriteDocument};
use glam::Vec2;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

pub(super) enum Reference {
    Sprite(SpriteSource),
    Tile(TileSource),
}
impl Reference {
    pub fn from_components(components: &BTreeMap<String, Value>) -> Option<Self> {
        if let Some(t) = components.get(TILE_COMPONENT) {
            return serde_json::from_value(t.clone()).ok().map(Self::Tile);
        }
        serde_json::from_value(components.get(COMPONENT)?.clone())
            .ok()
            .map(Self::Sprite)
    }
    fn source(&self) -> &str {
        match self {
            Self::Sprite(s) => &s.source,
            Self::Tile(t) => &t.source,
        }
    }
    pub fn tiles(&self) -> bool {
        matches!(self, Self::Tile(_))
    }
    fn key(&self, root: &Path) -> Key {
        (
            root.into(),
            self.source().into(),
            match self {
                Self::Tile(t) => Some((t.frame, t.include_hidden)),
                _ => None,
            },
        )
    }
}
type Key = (PathBuf, String, Option<(u32, bool)>);
pub(super) type Stamp = Option<(SystemTime, u64)>;
pub(super) fn stamp(file: &Path) -> Stamp {
    let m = fs::metadata(file).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// A file changed this recently may change again within its timestamp's resolution without
/// its size changing, or may have been written while it was being read, so a stamp taken
/// then cannot prove the file unchanged later.
pub(super) const SETTLE: Duration = Duration::from_secs(2);

/// Whether every stamp in `files` is old enough, at `read_at`, to detect the next change.
pub(super) fn settled(files: &[(PathBuf, Stamp)], read_at: SystemTime) -> bool {
    files.iter().all(|(_, t)| match t {
        Some((modified, _)) => read_at
            .duration_since(*modified)
            .is_ok_and(|age| age >= SETTLE),
        None => true,
    })
}

/// The files whose change could fix a failed import: the source, its import settings and the
/// folder holding them (which changes when a missing file appears).
fn failure_watch(root: &Path, source: &str) -> Vec<(PathBuf, Stamp)> {
    let source = root.join(source);
    let mut sidecar = source.clone().into_os_string();
    sidecar.push(".import.json");
    let mut watch = vec![source.clone(), PathBuf::from(sidecar)];
    if let Some(parent) = source.parent() {
        watch.push(parent.to_path_buf());
    }
    watch
        .into_iter()
        .map(|p| {
            let t = stamp(&p);
            (p, t)
        })
        .collect()
}
pub(super) struct Piece {
    pub texture: String,
    pub uv: AtlasUv,
    pub offset: Vec2,
    pub density_scale: f32,
    pub alpha: f32,
}
struct Sheet {
    pieces: Vec<Piece>,
    clips: BTreeMap<(String, String), Playback>,
}
struct Cached {
    sheet: Option<Sheet>,
    textures: Vec<String>,
    /// Files whose change means preparing again: what the last success read, or after a
    /// failure, what could fix it.
    files: Vec<(PathBuf, Stamp)>,
    /// Whether `files` can be trusted to show the next change (see [`SETTLE`]).
    settled: bool,
    /// Why the last attempt failed, if it did. The last good sheet keeps drawing.
    error: Option<String>,
    checked: Instant,
    last_frame: u64,
}
#[derive(Default)]
pub(super) struct Cache {
    entries: HashMap<Key, Cached>,
    frame: u64,
    next_texture: u64,
}
impl Cache {
    pub fn begin(&mut self, textures: &mut HashMap<String, Option<ExternalTextureGpu>>) {
        self.frame = self.frame.wrapping_add(1);
        self.entries.retain(|_, v| {
            let retain = self.frame.wrapping_sub(v.last_frame) < 3;
            if !retain {
                for k in &v.textures {
                    textures.remove(k);
                }
            }
            retain
        });
    }
    pub fn draw(&self, root: &Path, reference: &Reference, ms: u64) -> Option<&[Piece]> {
        let data = self.entries.get(&reference.key(root))?.sheet.as_ref()?;
        match reference {
            Reference::Tile(_) => Some(&data.pieces),
            Reference::Sprite(s) => {
                let frame = data.clips.get(&(s.sheet.clone(), s.clip.clone()))?.at(ms);
                data.pieces.get(frame..=frame)
            }
        }
    }
}
/// Texture coordinates of `rect` on an `image`-sized page. Rectangles come from files, so the
/// sums are taken in `f64` (exact for `u32`) rather than `u32`, which could overflow; an empty
/// page is refused by [`checked_page`] before this is called.
#[allow(
    clippy::cast_possible_truncation,
    reason = "UVs are f32 for the GPU; the f64 quotients are in 0..=1 for rects on the page"
)]
fn uv(rect: [u32; 4], image: (u32, u32), flip: [bool; 2]) -> AtlasUv {
    let [x, y, w, h] = rect.map(f64::from);
    let (iw, ih) = (f64::from(image.0.max(1)), f64::from(image.1.max(1)));
    let lo = [(x / iw) as f32, (y / ih) as f32];
    let hi = [((x + w) / iw) as f32, ((y + h) / ih) as f32];
    let [_, _, w, h] = rect;
    AtlasUv {
        min: std::array::from_fn(|i| if flip[i] { hi[i] } else { lo[i] }),
        max: std::array::from_fn(|i| if flip[i] { lo[i] } else { hi[i] }),
        px_size: [w, h],
    }
}
/// A page image's size, refusing an empty page (its UVs would divide by zero).
fn checked_page(image: &ImageAsset) -> Result<(u32, u32), String> {
    if image.width == 0 || image.height == 0 {
        return Err(format!(
            "atlas page is {}x{}; a page needs pixels",
            image.width, image.height
        ));
    }
    Ok((image.width, image.height))
}

/// A frame's atlas page index from the sprite data. The index is stored as `u64`; convert it
/// with a check so a huge value cannot wrap to a different page on 32-bit targets.
fn page_index(value: &serde_json::Value) -> Result<usize, String> {
    let page = value.as_u64().ok_or("missing atlas page")?;
    usize::try_from(page).map_err(|_| format!("atlas page {page} is out of range"))
}

/// World units per pixel for a frame: `1 / pixels_per_unit`, which must be a positive, finite
/// number (default 1).
#[allow(
    clippy::cast_possible_truncation,
    reason = "the density is f32 for the GPU; any positive finite f64 maps to a finite or zero f32"
)]
fn density_scale(value: &serde_json::Value) -> Result<f32, String> {
    let ppu = if value.is_null() {
        1.0
    } else {
        value.as_f64().ok_or("pixels_per_unit must be a number")?
    };
    if !(ppu.is_finite() && ppu > 0.0) {
        return Err(format!("pixels_per_unit is {ppu}; it must be above 0"));
    }
    Ok((1.0 / ppu) as f32)
}

struct Prepared {
    sheet: Sheet,
    pages: Vec<(String, ImageAsset)>,
    paths: Vec<String>,
}
fn prepare(
    root: &Path,
    reference: &Reference,
    prefix: u64,
    max_edge: u32,
) -> Result<Prepared, String> {
    let doc = SpriteDocument::open(root, reference.source())?;
    let mut sheet = Sheet {
        pieces: Vec::new(),
        clips: BTreeMap::new(),
    };
    let mut pages = Vec::new();
    let mut paths;
    let texture = |i: &dyn std::fmt::Display| format!("import/{prefix}/{i}");
    match reference {
        Reference::Sprite(_) => {
            let data = doc.preview()?;
            paths = data.sources.keys().cloned().collect::<Vec<_>>();
            for (i, c) in data.clips.iter().enumerate() {
                let p = data.playback(i).ok_or("invalid animation sequence")?;
                sheet.clips.insert(
                    (
                        c["sheet"].as_str().unwrap_or_default().into(),
                        c["id"].as_str().unwrap_or_default().into(),
                    ),
                    p,
                );
            }
            for f in &data.frames {
                let page = page_index(&f["page"])?;
                let image = data.pages.get(page).ok_or("missing frame texture")?;
                let size = checked_page(image)?;
                let rect = serde_json::from_value(f["rect"].clone()).map_err(|e| e.to_string())?;
                let vector = |key: &str| {
                    serde_json::from_value::<[f32; 2]>(f[key].clone())
                        .map(Vec2::from)
                        .unwrap_or_default()
                };
                let density_scale = density_scale(&f["pixels_per_unit"])?;
                sheet.pieces.push(Piece {
                    texture: texture(&page),
                    uv: uv(rect, size, [false; 2]),
                    offset: (vector("trim_offset") - vector("pivot")) * density_scale,
                    density_scale,
                    alpha: 1.,
                });
            }
            pages.extend(
                data.pages
                    .into_iter()
                    .enumerate()
                    .map(|(i, im)| (texture(&i), im)),
            );
        }
        Reference::Tile(t) => {
            let (map, sources) =
                doc.cooked_tilemap(t.frame, t.include_hidden, max_edge.min(16384))?;
            paths = sources.into_keys().collect();
            let level = map.project.levels().next().ok_or("missing tilemap level")?;
            for l in level.layers.iter().rev() {
                let uid = l.tileset_uid.ok_or("missing tile layer tileset")?;
                let image = map.images.get(&uid).ok_or("missing tile layer atlas")?;
                let size = checked_page(image)?;
                for tile in &l.tiles {
                    sheet.pieces.push(Piece {
                        texture: texture(&uid),
                        uv: uv(
                            [tile.src.x, tile.src.y, l.grid_size, l.grid_size],
                            size,
                            [tile.flip_x, tile.flip_y],
                        ),
                        offset: (l.px_total_offset + tile.px).as_vec2(),
                        density_scale: 1.,
                        alpha: l.opacity * tile.alpha,
                    });
                }
            }
            pages.extend(map.images.into_iter().map(|(id, im)| (texture(&id), im)));
        }
    }
    if pages
        .iter()
        .any(|(_, im)| im.width > max_edge || im.height > max_edge)
    {
        return Err("sprite atlas exceeds the graphics device limit".into());
    }
    paths.push(reference.source().into());
    if engine_scene::sprite_source::native(reference.source()) {
        paths.push(format!("{}.import.json", reference.source()));
    }
    paths.sort();
    paths.dedup();
    Ok(Prepared {
        sheet,
        pages,
        paths,
    })
}
impl WgpuViewportRenderer {
    pub(super) fn prepare_import(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        root: &Path,
        r: &Reference,
    ) {
        let key = r.key(root);
        let now = Instant::now();
        let cached = self
            .imports
            .entries
            .entry(key.clone())
            .or_insert_with(|| Cached {
                sheet: None,
                textures: vec![],
                files: vec![],
                settled: false,
                error: None,
                checked: now,
                last_frame: 0,
            });
        let fresh = cached.last_frame == 0;
        cached.last_frame = self.imports.frame;
        if !fresh {
            if now.duration_since(cached.checked) < Duration::from_millis(350) {
                return;
            }
            cached.checked = now;
            if cached.settled && cached.files.iter().all(|(p, t)| stamp(p) == *t) {
                return;
            }
        }
        cached.checked = now;
        let read_at = SystemTime::now();
        self.imports.next_texture = self.imports.next_texture.wrapping_add(1);
        match prepare(
            root,
            r,
            self.imports.next_texture,
            device.limits().max_texture_dimension_2d,
        ) {
            Ok(Prepared {
                sheet,
                pages,
                paths,
            }) => {
                let keys = pages.iter().map(|(k, _)| k.clone()).collect();
                for (k, img) in pages {
                    let mut uploaded = self.upload_external(device, queue, img, Vec2::ZERO, None);
                    uploaded.rgba = Vec::new();
                    self.external_textures.insert(k, Some(uploaded));
                }
                let cached = self.imports.entries.get_mut(&key).unwrap();
                for old in std::mem::replace(&mut cached.textures, keys) {
                    self.external_textures.remove(&old);
                }
                cached.files = paths
                    .into_iter()
                    .map(|p| {
                        let p = root.join(p);
                        let t = stamp(&p);
                        (p, t)
                    })
                    .collect();
                cached.settled = !cached.files.is_empty() && settled(&cached.files, read_at);
                cached.sheet = Some(sheet);
                cached.error = None;
            }
            Err(error) => {
                // Try again only when something that could fix it changes, not every check.
                cached.files = failure_watch(root, r.source());
                cached.settled = settled(&cached.files, read_at);
                if cached.error.as_ref() != Some(&error) {
                    log::warn!("Could not import `{}`: {error}", r.source());
                }
                cached.error = Some(error);
            }
        }
    }
}

#[cfg(test)]
mod checked_input_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn page_indices_and_densities_from_files_are_checked() {
        assert_eq!(page_index(&json!(2)), Ok(2));
        assert!(page_index(&json!(null)).is_err());
        assert!(page_index(&json!(-1)).is_err());
        // Past u32: refused on 32-bit targets rather than wrapping to another page.
        let huge = page_index(&json!(u64::from(u32::MAX) + 2));
        if usize::BITS < 64 {
            assert!(huge.is_err());
        }
        assert_eq!(density_scale(&json!(null)), Ok(1.0));
        assert_eq!(density_scale(&json!(4.0)), Ok(0.25));
        for bad in [json!(0), json!(-2.0), json!("x")] {
            assert!(density_scale(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rects_at_the_edge_of_u32_do_not_overflow_and_empty_pages_are_refused() {
        let uv = uv([u32::MAX, 0, u32::MAX, 8], (u32::MAX, 16), [false; 2]);
        assert!(uv.min.iter().chain(&uv.max).all(|v| v.is_finite()));
        assert_eq!(uv.min, [1.0, 0.0]);
        assert_eq!(uv.px_size, [u32::MAX, 8]);
        let empty = ImageAsset {
            width: 0,
            height: 4,
            rgba8: Vec::new(),
        };
        assert!(checked_page(&empty).is_err());
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod reload_tests {
    use super::*;

    #[test]
    fn fresh_stamps_are_not_trusted_until_they_settle() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("hero.png");
        fs::write(&file, b"x").unwrap();
        let files = vec![(file.clone(), stamp(&file))];
        let now = SystemTime::now();
        // Just written: a same-size rewrite within the timestamp resolution would be missed.
        assert!(!settled(&files, now));
        assert!(settled(&files, now + SETTLE + Duration::from_millis(10)));
        // Missing files are watched by presence, which is always reliable.
        assert!(settled(&[(dir.path().join("gone.png"), None)], now));
    }

    #[test]
    fn a_failed_import_watches_its_source_settings_and_folder() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("art")).unwrap();
        let watch = failure_watch(dir.path(), "art/hero.aseprite");
        let paths: Vec<_> = watch.iter().map(|(p, _)| p.clone()).collect();
        assert_eq!(
            paths,
            [
                dir.path().join("art/hero.aseprite"),
                dir.path().join("art/hero.aseprite.import.json"),
                dir.path().join("art"),
            ]
        );
        // The missing source is stamped as absent, so creating it is a change.
        assert_eq!(watch[0].1, None);
        fs::write(dir.path().join("art/hero.aseprite"), b"x").unwrap();
        assert_ne!(stamp(&watch[0].0), watch[0].1);
    }
}
