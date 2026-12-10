//! Adapt Studio's sparse painted layers to the tile renderer's existing project, chunk,
//! culling and sorting model. Region-owned images are acquired before scene publication.
use std::{collections::BTreeMap, sync::Arc};

use engine_assets::{AssetLoadState, AssetServer, Handle, ImageAsset};
use engine_scene::{SceneDocument, SceneLayerKind, TILE_CHUNK_SIDE, TileLayerDoc};
use engine_tilemap::{
    Layer, LayerKind, LdtkProject, LdtkWorld, Level, TileInstance, Tilemap, TilemapConfig, Tileset,
};
use glam::{IVec2, UVec2};

/// Optional logical atlas path per Studio layer for documents painted without an external
/// tileset. A document's own relative tileset path takes precedence.
#[derive(Default)]
pub struct SceneTileAtlases(pub BTreeMap<String, String>);

#[derive(Default)]
pub(super) struct PaintedTiles {
    images: BTreeMap<String, Handle<ImageAsset>>,
    map: Option<Tilemap>,
    prepared: bool,
}

impl PaintedTiles {
    pub(super) fn retry(&self, server: &mut AssetServer) {
        for image in self.images.values() {
            server.retry_failed_on_next_load(image);
        }
    }
    pub(super) fn release(&self, server: &mut AssetServer) {
        for image in self.images.values() {
            server.release_when_unused(image);
        }
    }
    pub(super) fn take(&mut self) -> Option<Tilemap> {
        self.map.take()
    }

    pub(super) fn prepare(
        &mut self,
        server: &mut AssetServer,
        scene: &SceneDocument,
        dir: &str,
        atlases: &SceneTileAtlases,
        config: &TilemapConfig,
    ) -> Result<bool, String> {
        if self.prepared {
            return Ok(true);
        }
        let mut layers = Vec::new();
        for (i, layer) in scene.tile_layers.iter().enumerate() {
            #[cfg(feature = "terrain")]
            let live_display = engine_scene::terrain::is_display(scene, &layer.name);
            #[cfg(not(feature = "terrain"))]
            let live_display = false;
            if layer.kind == SceneLayerKind::IntGrid
                || (layer.chunks.is_empty() && !live_display)
                || (config.respect_editor_visibility && !layer.visible)
                || !config.layer_settings(&layer.name).visible
            {
                continue;
            }
            let path = layer
                .tileset_rel_path
                .as_ref()
                .map(|p| engine_assets::relative_asset_path(dir, p))
                .or_else(|| atlases.0.get(&layer.name).cloned());
            if path.is_none() && layer.name == "Collision" {
                // Older Studio templates stored the logic grid as a Tiles layer.
                continue;
            }
            if let Some(path) = path {
                self.images
                    .entry(path.clone())
                    .or_insert_with(|| server.load_image(&path));
                layers.push((i, layer, path));
            } else {
                return Err(format!(
                    "painted layer {} in {} needs a tileset path or SceneTileAtlases binding",
                    layer.name, scene.name
                ));
            }
        }
        for h in self.images.values() {
            match server.state(h) {
                AssetLoadState::Loading => return Ok(false),
                AssetLoadState::Loaded => {}
                AssetLoadState::Failed(e) => return Err(e),
                AssetLoadState::NotFound => return Err("painted scene tileset was unloaded".into()),
            }
        }
        if !layers.is_empty() {
            let mut tilesets = Vec::new();
            let mut tile_layers = Vec::new();
            let mut images = Vec::new();
            let mut settings = config.clone();
            let logical = scene.tile_size;
            let physical = logical
                .checked_mul(config.atlas_scale.max(1))
                .filter(|&n| n > 0)
                .ok_or("invalid painted tile size")?;
            for (i, layer, path) in layers.into_iter().rev() {
                let image = &self.images[&path];
                let art = server.get(image).expect("ready tileset");
                let dimensions = UVec2::new(art.width, art.height);
                let cells = dimensions / physical;
                if cells.min_element() == 0 {
                    return Err(format!(
                        "tileset {path} is smaller than one {physical}px tile"
                    ));
                }
                let uid = i as i64 + 1;
                let tiles = painted_cells(layer, logical, cells)?;
                if !config.layers.contains_key(&layer.name) {
                    let mut s = config.default_layer.clone();
                    s.elevation = layer.elevation;
                    settings.layers.insert(layer.name.clone(), s);
                }
                tile_layers.push(Layer {
                    identifier: layer.name.clone(),
                    iid: String::new(),
                    layer_def_uid: uid,
                    kind: if layer.kind == SceneLayerKind::AutoLayer {
                        LayerKind::AutoLayer
                    } else {
                        LayerKind::Tiles
                    },
                    grid_size: logical,
                    size_cells: UVec2::from(layer.size_cells.unwrap_or_default()),
                    px_total_offset: IVec2::from(layer.px_offset),
                    opacity: 1.0,
                    visible: layer.visible,
                    tileset_uid: Some(uid),
                    tileset_rel_path: Some(path.clone()),
                    tiles,
                    int_grid: Vec::new(),
                    entities: Vec::new(),
                    origin: IVec2::from(layer.px_offset).as_vec2(),
                });
                tilesets.push(Tileset {
                    uid,
                    identifier: layer.name.clone(),
                    rel_path: Some(path),
                    tile_grid_size: logical,
                    spacing: 0,
                    padding: 0,
                    px_size: dimensions / config.atlas_scale.max(1),
                    columns: cells.x,
                    custom_data: Default::default(),
                    enum_tags: Default::default(),
                    tags: Vec::new(),
                });
                images.push((uid, image.clone()));
            }
            let level = Level {
                identifier: scene.name.clone(),
                iid: String::new(),
                uid: 0,
                world_position: IVec2::from(scene.origin_px.unwrap_or_default()),
                world_depth: 0,
                size: UVec2::from(scene.size_px.unwrap_or_default()),
                bg_color: None,
                layers: tile_layers,
                fields: Vec::new(),
                external_rel_path: None,
            };
            let project = LdtkProject {
                json_version: String::new(),
                base_dir: String::new(),
                worlds: vec![LdtkWorld {
                    identifier: scene.name.clone(),
                    iid: String::new(),
                    levels: vec![level],
                }],
                tilesets,
                layer_defs: Vec::new(),
            };
            let mut map = Tilemap::new(Arc::new(project), settings);
            for (uid, image) in images {
                map.set_tileset_image(uid, image);
            }
            self.map = Some(map);
        }
        self.prepared = true;
        Ok(true)
    }
}

fn painted_cells(
    layer: &TileLayerDoc,
    logical: u32,
    atlas_cells: UVec2,
) -> Result<Vec<TileInstance>, String> {
    let side = TILE_CHUNK_SIDE;
    let grid =
        i32::try_from(logical).map_err(|_| "painted tile size outside world coordinate range")?;
    let mut tiles = Vec::new();
    for (key, values) in &layer.chunks {
        let invalid = || format!("invalid chunk {key} in painted layer {}", layer.name);
        let (cx, cy) = key.split_once(',').ok_or_else(invalid)?;
        let start = |s: &str| {
            s.parse::<i32>()
                .ok()
                .and_then(|n| n.checked_mul(side))
                .ok_or_else(invalid)
        };
        let (x, y) = (start(cx)?, start(cy)?);
        if values.len() != (side * side) as usize {
            return Err(invalid());
        }
        for (slot, &value) in values.iter().enumerate() {
            if value == 0 {
                continue;
            }
            let id = u32::try_from(value)
                .ok()
                .and_then(|n| n.checked_sub(1))
                .ok_or_else(invalid)?;
            if id / atlas_cells.x >= atlas_cells.y {
                return Err(format!("tile {value} outside atlas for {}", layer.name));
            }
            let pos = |n: i32, offset: i32| {
                n.checked_add(offset)
                    .and_then(|v| v.checked_mul(grid))
                    .ok_or_else(invalid)
            };
            tiles.push(TileInstance {
                px: IVec2::new(pos(x, slot as i32 % side)?, pos(y, slot as i32 / side)?),
                src: UVec2::new(id % atlas_cells.x, id / atlas_cells.x) * logical,
                flip_x: false,
                flip_y: false,
                tile_id: value - 1,
                alpha: 1.0,
            });
        }
    }
    Ok(tiles)
}
