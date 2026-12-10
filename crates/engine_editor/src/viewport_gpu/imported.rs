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
type Stamp = Option<(SystemTime, u64)>;
fn stamp(file: &Path) -> Stamp {
    let m = fs::metadata(file).ok()?;
    Some((m.modified().ok()?, m.len()))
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
    files: Vec<(PathBuf, Stamp)>,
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
fn uv(rect: [u32; 4], image: (u32, u32), flip: [bool; 2]) -> AtlasUv {
    let [x, y, w, h] = rect;
    let lo = [x as f32 / image.0 as f32, y as f32 / image.1 as f32];
    let hi = [
        (x + w) as f32 / image.0 as f32,
        (y + h) as f32 / image.1 as f32,
    ];
    AtlasUv {
        min: std::array::from_fn(|i| if flip[i] { hi[i] } else { lo[i] }),
        max: std::array::from_fn(|i| if flip[i] { lo[i] } else { hi[i] }),
        px_size: [w, h],
    }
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
    let texture = |i| format!("import/{prefix}/{i}");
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
                let page = f["page"].as_u64().ok_or("missing atlas page")? as usize;
                let image = data.pages.get(page).ok_or("missing frame texture")?;
                let rect = serde_json::from_value(f["rect"].clone()).map_err(|e| e.to_string())?;
                let vector = |key: &str| {
                    serde_json::from_value::<[f32; 2]>(f[key].clone())
                        .map(Vec2::from)
                        .unwrap_or_default()
                };
                let density_scale = 1. / f["pixels_per_unit"].as_f64().unwrap_or(1.) as f32;
                sheet.pieces.push(Piece {
                    texture: texture(page as i64),
                    uv: uv(rect, (image.width, image.height), [false; 2]),
                    offset: (vector("trim_offset") - vector("pivot")) * density_scale,
                    density_scale,
                    alpha: 1.,
                });
            }
            pages.extend(
                data.pages
                    .into_iter()
                    .enumerate()
                    .map(|(i, im)| (texture(i as i64), im)),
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
                for tile in &l.tiles {
                    sheet.pieces.push(Piece {
                        texture: texture(uid),
                        uv: uv(
                            [tile.src.x, tile.src.y, l.grid_size, l.grid_size],
                            (image.width, image.height),
                            [tile.flip_x, tile.flip_y],
                        ),
                        offset: (l.px_total_offset + tile.px).as_vec2(),
                        density_scale: 1.,
                        alpha: l.opacity * tile.alpha,
                    });
                }
            }
            pages.extend(map.images.into_iter().map(|(id, im)| (texture(id), im)));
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
            if !cached.files.is_empty() && cached.files.iter().all(|(p, t)| stamp(p) == *t) {
                return;
            }
        }
        cached.checked = now;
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
                cached.sheet = Some(sheet);
            }
            Err(_) => {
                cached.files.clear();
            }
        }
    }
}
