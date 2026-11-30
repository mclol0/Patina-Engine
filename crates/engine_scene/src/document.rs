//! Versioned `*.scene.json` (`SceneDocument`) and `*.prefab.json` (`PrefabDocument`) formats
//! with chunked tile layers, prefab override resolution, and runtime `World` instantiation
//! (`EDITOR_DESIGN.md` `S2`–`S4`).

use std::collections::{BTreeMap, HashMap};
#[cfg(not(target_arch = "wasm32"))]
use std::io::{self, Write};
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};

use engine_core::{Entity, World};
use glam::IVec2;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::registry::{ComponentRegistry, SceneSdkError};

/// Current `*.scene.json` and `*.prefab.json` schema version.
pub const SCENE_SCHEMA_VERSION: u32 = 1;

/// Fixed tile width/height of one sparse `TileLayerDoc` chunk (`16×16` tiles).
pub const TILE_CHUNK_SIDE: i32 = 16;

/// Stable persistent identifier of an entity inside a `SceneDocument`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SceneEntityId(pub u64);

/// Reusable entity template (`*.prefab.json`) storing default component maps (`S3`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrefabDocument {
    /// Schema version (`1`).
    pub schema_version: u32,
    /// Stable prefab slug (e.g. `"npc.villager"`).
    pub prefab_id: String,
    /// Friendly label in the Asset Browser.
    pub display_name: String,
    /// Asset Browser category (`"Characters"`, `"Props"`, `"Triggers"`).
    pub category: String,
    /// Optional relative path to thumbnail PNG.
    pub thumbnail: Option<String>,
    /// Default component map (`stable_component_id -> JSON object`).
    pub components: BTreeMap<String, Value>,
}

impl PrefabDocument {
    /// Creates a new `PrefabDocument` with `schema_version = SCENE_SCHEMA_VERSION`.
    pub fn new(
        prefab_id: impl Into<String>,
        display_name: impl Into<String>,
        category: impl Into<String>,
    ) -> Self {
        Self {
            schema_version: SCENE_SCHEMA_VERSION,
            prefab_id: prefab_id.into(),
            display_name: display_name.into(),
            category: category.into(),
            thumbnail: None,
            components: BTreeMap::new(),
        }
    }

    /// Adds or replaces a default component JSON object on this prefab.
    pub fn with_component(mut self, stable_id: impl Into<String>, value: Value) -> Self {
        self.components.insert(stable_id.into(), value);
        self
    }
}

/// In-memory lookup table of loaded `PrefabDocument`s.
#[derive(Debug, Clone, Default)]
pub struct PrefabRegistry {
    prefabs: BTreeMap<String, PrefabDocument>,
}

impl PrefabRegistry {
    /// Creates an empty `PrefabRegistry`.
    pub const fn new() -> Self {
        Self {
            prefabs: BTreeMap::new(),
        }
    }

    /// Registers a `PrefabDocument`.
    pub fn register(&mut self, prefab: PrefabDocument) -> &mut Self {
        self.prefabs.insert(prefab.prefab_id.clone(), prefab);
        self
    }

    /// Looks up a `PrefabDocument` by `prefab_id`.
    pub fn get(&self, prefab_id: &str) -> Option<&PrefabDocument> {
        self.prefabs.get(prefab_id)
    }

    /// Iterates all registered prefabs.
    pub fn iter(&self) -> impl Iterator<Item = &PrefabDocument> {
        self.prefabs.values()
    }
}

/// Sparse chunked tile layer inside a `SceneDocument` (`Ground`, `Decor`, `Collision`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TileLayerDoc {
    /// Layer name (`"Ground"`, `"Decor"`, `"Collision"`).
    pub name: String,
    /// 2.5D elevation tier (`0.0` default).
    pub elevation: f32,
    /// Sparse `16×16` chunks keyed as `"cx,cy"` for clean JSON map serialization (`0` = empty).
    pub chunks: BTreeMap<String, Vec<i32>>,
}

impl TileLayerDoc {
    /// Creates an empty chunked tile layer.
    pub fn new(name: impl Into<String>, elevation: f32) -> Self {
        Self {
            name: name.into(),
            elevation,
            chunks: BTreeMap::new(),
        }
    }

    /// Reads the tile ID at `coord` (`0` = empty/unpainted).
    pub fn get_tile(&self, coord: IVec2) -> i32 {
        let (key, local_idx) = chunk_key_and_index(coord);
        self.chunks
            .get(&key)
            .and_then(|c| c.get(local_idx).copied())
            .unwrap_or(0)
    }

    /// Sets the tile ID at `coord`, returning the previous tile ID. Automatically prunes all-zero chunks!
    pub fn set_tile(&mut self, coord: IVec2, tile_id: i32) -> i32 {
        let (key, local_idx) = chunk_key_and_index(coord);
        if tile_id == 0 {
            let Some(chunk) = self.chunks.get_mut(&key) else {
                return 0;
            };
            let prev = chunk[local_idx];
            chunk[local_idx] = 0;
            if chunk.iter().all(|&t| t == 0) {
                self.chunks.remove(&key);
            }
            prev
        } else {
            let len = (TILE_CHUNK_SIDE * TILE_CHUNK_SIDE) as usize;
            let chunk = self.chunks.entry(key).or_insert_with(|| vec![0; len]);
            let prev = chunk[local_idx];
            chunk[local_idx] = tile_id;
            prev
        }
    }

    /// Counts non-zero painted tiles across all chunks in this layer.
    pub fn painted_tile_count(&self) -> usize {
        self.chunks
            .values()
            .flat_map(|c| c.iter())
            .filter(|&&t| t != 0)
            .count()
    }
}

fn chunk_key_and_index(coord: IVec2) -> (String, usize) {
    let cx = coord.x.div_euclid(TILE_CHUNK_SIDE);
    let cy = coord.y.div_euclid(TILE_CHUNK_SIDE);
    let lx = coord.x.rem_euclid(TILE_CHUNK_SIDE) as usize;
    let ly = coord.y.rem_euclid(TILE_CHUNK_SIDE) as usize;
    (format!("{cx},{cy}"), ly * (TILE_CHUNK_SIDE as usize) + lx)
}

/// Authoring record for one entity placed in a `SceneDocument`.
///
/// If `prefab` is `Some(id)`, `components` stores only sparse per-component property overrides
/// merged on top of the prefab's defaults!
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntityRecord {
    /// Stable persistent entity ID within this scene.
    pub id: SceneEntityId,
    /// Optional `PrefabDocument` ID this entity inherits from.
    pub prefab: Option<String>,
    /// Component overrides (or full components when `prefab` is `None`).
    pub components: BTreeMap<String, Value>,
}

impl EntityRecord {
    /// Resolves the effective merged component map by overlaying `self.components` on top of
    /// `prefabs.get(prefab_id)` (when `prefab` is set).
    pub fn resolve_components(
        &self,
        registry: &ComponentRegistry,
        prefabs: &PrefabRegistry,
    ) -> Result<BTreeMap<String, Value>, SceneSdkError> {
        let mut resolved: BTreeMap<String, Value> = match &self.prefab {
            Some(pid) => {
                let p = prefabs
                    .get(pid)
                    .ok_or_else(|| SceneSdkError::UnknownPrefab(pid.clone()))?;
                p.components.clone()
            }
            None => BTreeMap::new(),
        };

        for (comp_id, override_val) in &self.components {
            let base = resolved.entry(comp_id.clone()).or_insert_with(|| {
                registry
                    .get(comp_id)
                    .map(|d| (d.default_json)())
                    .unwrap_or_else(|| Value::Object(Map::new()))
            });
            merge_json_objects(base, override_val);
        }

        Ok(resolved)
    }
}

fn merge_json_objects(target: &mut Value, patch: &Value) {
    if let (Some(dst), Some(src)) = (target.as_object_mut(), patch.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    } else {
        *target = patch.clone();
    }
}

/// Versioned scene document (`*.scene.json`) shared identically by the E1 editor and runtime game (`S2`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SceneDocument {
    /// Schema version (`1`).
    pub schema_version: u32,
    /// Human-readable scene title.
    pub name: String,
    /// Logical grid tile size in pixels (e.g. `64` per `art-2p5d-4k`, configurable).
    pub tile_size: u32,
    /// Next monotonic `SceneEntityId` allocator so deleted IDs are never silently reused.
    pub next_entity_id: u64,
    /// Ordered tile layers (`Ground`, `Decor`, `Collision`).
    pub tile_layers: Vec<TileLayerDoc>,
    /// Placed scene entities in deterministic `SceneEntityId` order.
    pub entities: BTreeMap<SceneEntityId, EntityRecord>,
}

impl SceneDocument {
    /// Creates a starter template scene with `Ground`, `Decor`, and `Collision` layers (`E1` start loop).
    pub fn new_template(name: impl Into<String>, tile_size: u32) -> Self {
        Self {
            schema_version: SCENE_SCHEMA_VERSION,
            name: name.into(),
            tile_size: tile_size.max(1),
            next_entity_id: 1,
            tile_layers: vec![
                TileLayerDoc::new("Ground", 0.0),
                TileLayerDoc::new("Decor", 0.0),
                TileLayerDoc::new("Collision", 0.0),
            ],
            entities: BTreeMap::new(),
        }
    }

    /// Allocates a fresh unique `SceneEntityId`.
    pub fn allocate_entity_id(&mut self) -> SceneEntityId {
        if self.next_entity_id == 0 {
            self.next_entity_id = 1;
        }
        let id = SceneEntityId(self.next_entity_id);
        self.next_entity_id += 1;
        id
    }

    /// Borrows a `TileLayerDoc` by name.
    pub fn layer(&self, name: &str) -> Option<&TileLayerDoc> {
        self.tile_layers.iter().find(|l| l.name == name)
    }

    /// Borrows a `TileLayerDoc` mutably by name.
    pub fn layer_mut(&mut self, name: &str) -> Option<&mut TileLayerDoc> {
        self.tile_layers.iter_mut().find(|l| l.name == name)
    }

    /// Borrows an `EntityRecord` by `SceneEntityId`.
    pub fn entity(&self, id: SceneEntityId) -> Option<&EntityRecord> {
        self.entities.get(&id)
    }

    /// Reads the effective resolved value of `(component_id, field_name)` on `entity_id`.
    pub fn get_effective_property(
        &self,
        entity_id: SceneEntityId,
        component_id: &str,
        field_name: &str,
        registry: &ComponentRegistry,
        prefabs: &PrefabRegistry,
    ) -> Result<Option<Value>, SceneSdkError> {
        let rec = self
            .entities
            .get(&entity_id)
            .ok_or(SceneSdkError::UnknownEntity(entity_id.0))?;
        let resolved = rec.resolve_components(registry, prefabs)?;
        Ok(resolved
            .get(component_id)
            .and_then(|obj| obj.get(field_name))
            .cloned())
    }

    /// Serializes this `SceneDocument` to deterministic pretty-printed JSON (`*.scene.json`).
    pub fn to_json_pretty(&self) -> Result<String, SceneSdkError> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    /// Parses and migrates a `SceneDocument` from JSON text.
    pub fn from_json(json_str: &str) -> Result<Self, SceneSdkError> {
        let mut raw: Value = serde_json::from_str(json_str)?;
        let version = raw
            .get("schema_version")
            .and_then(Value::as_u64)
            .unwrap_or(1) as u32;
        if version > SCENE_SCHEMA_VERSION {
            return Err(SceneSdkError::UnsupportedSchemaVersion {
                found: version,
                max_supported: SCENE_SCHEMA_VERSION,
            });
        }
        if version == 0
            && let Some(obj) = raw.as_object_mut()
        {
            obj.insert("schema_version".into(), Value::from(1u32));
        }
        Ok(serde_json::from_value(raw)?)
    }

    /// Writes `*.scene.json` to disk and clears any stale `.autosave` recovery sibling (desktop).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn save_to_path(&self, path: &Path) -> Result<(), SceneSdkError> {
        self.write_snapshot_to(path)?;
        let autosave = autosave_path_for(path);
        if autosave.exists() {
            let _ = std::fs::remove_file(autosave);
        }
        Ok(())
    }

    /// Writes this scene atomically, preserving a separate recovery revision at its sidecar path.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn write_snapshot_to(&self, path: &Path) -> Result<(), SceneSdkError> {
        let text = self.to_json_pretty()?;
        write_replacement(path, |file| file.write_all(text.as_bytes()))
            .map_err(|e| SceneSdkError::Io(e.to_string()))
    }

    /// Writes a crash-recovery sidecar `<scene>.autosave.json` without touching the saved file (desktop).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn write_autosave(&self, target_scene_path: &Path) -> Result<PathBuf, SceneSdkError> {
        let autosave = autosave_path_for(target_scene_path);
        self.write_snapshot_to(&autosave)?;
        Ok(autosave)
    }

    /// Loads a `SceneDocument` from disk (desktop).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load_from_path(path: &Path) -> Result<Self, SceneSdkError> {
        let text = std::fs::read_to_string(path).map_err(|e| SceneSdkError::Io(e.to_string()))?;
        Self::from_json(&text)
    }

    /// Instantiates all entities in this `SceneDocument` into `world`, returning the mapping
    /// between persistent `SceneEntityId`s and live `hecs::Entity` handles (`S4`).
    pub fn instantiate(
        &self,
        world: &mut World,
        registry: &ComponentRegistry,
        prefabs: &PrefabRegistry,
    ) -> Result<InstantiatedScene, SceneSdkError> {
        let mut scene_to_ecs = HashMap::with_capacity(self.entities.len());
        let mut ecs_to_scene = HashMap::with_capacity(self.entities.len());

        for (&scene_id, rec) in &self.entities {
            let resolved = rec.resolve_components(registry, prefabs)?;
            let ecs_entity = world.spawn(());
            for (comp_id, comp_json) in &resolved {
                let desc = registry
                    .get(comp_id)
                    .ok_or_else(|| SceneSdkError::UnknownComponent(comp_id.clone()))?;
                desc.validate_object(comp_json)?;
                (desc.apply_to_entity)(world, ecs_entity, comp_json).map_err(|reason| {
                    SceneSdkError::ValidationFailed {
                        component: comp_id.clone(),
                        field: "<apply>".into(),
                        reason,
                    }
                })?;
            }
            scene_to_ecs.insert(scene_id, ecs_entity);
            ecs_to_scene.insert(ecs_entity, scene_id);
        }

        Ok(InstantiatedScene {
            scene_to_ecs,
            ecs_to_scene,
        })
    }
}

/// Flush a complete sibling file before replacing a saved scene or its recovery copy.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_replacement(
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> io::Result<()>,
) -> io::Result<()> {
    use std::fs::{self, OpenOptions};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_FILE: AtomicU64 = AtomicU64::new(0);
    // Preserve the scene link, including a link to a new scene that has yet to be written.
    let mut destination = path.to_owned();
    for hops in 0..=40 {
        match fs::symlink_metadata(&destination) {
            Ok(metadata) if metadata.is_symlink() => {
                if hops == 40 {
                    return Err(io::Error::other("too many symbolic links in scene path"));
                }
                destination = destination.with_file_name(fs::read_link(&destination)?);
            }
            Ok(_) => break,
            Err(err) if err.kind() == io::ErrorKind::NotFound => break,
            Err(err) => return Err(err),
        }
    }
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let old_permissions = match OpenOptions::new().write(true).open(&destination) {
        Ok(file) => Some(file.metadata()?.permissions()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => return Err(err),
    };
    let (temporary, mut file) = loop {
        let number = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".patina-save-{}-{number}.tmp", std::process::id()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => break (candidate, file),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    };
    let result = (|| {
        if let Some(permissions) = old_permissions {
            file.set_permissions(permissions)?;
        }
        write(&mut file)?;
        file.sync_all()
    })();
    drop(file);
    let result = result.and_then(|()| fs::rename(&temporary, &destination));
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

/// Bidirectional map between authoring `SceneEntityId`s and spawned `hecs::Entity` handles.
#[derive(Debug, Default)]
pub struct InstantiatedScene {
    /// Authoring ID -> runtime `hecs::Entity`.
    pub scene_to_ecs: HashMap<SceneEntityId, Entity>,
    /// Runtime `hecs::Entity` -> authoring ID.
    pub ecs_to_scene: HashMap<Entity, SceneEntityId>,
}

/// Computes the `<scene>.autosave.json` recovery file path for `path`.
#[cfg(not(target_arch = "wasm32"))]
pub fn autosave_path_for(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".autosave.json");
    PathBuf::from(os)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod disk_tests {
    use super::*;

    #[test]
    fn incomplete_replacement_preserves_the_last_complete_file() {
        use std::fs;
        use std::time::{SystemTime, UNIX_EPOCH};

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("patina-scene-test-{}-{stamp}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("meadow.scene.json");
        let autosave = autosave_path_for(&path);
        for destination in [&path, &autosave] {
            write_replacement(destination, |f| f.write_all(b"previous complete revision")).unwrap();
            let error = write_replacement(destination, |f| {
                f.write_all(b"incomplete revision")?;
                Err(io::Error::other("simulated interrupted write"))
            })
            .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::Other);
            assert_eq!(
                fs::read(destination).unwrap(),
                b"previous complete revision"
            );
            write_replacement(destination, |f| f.write_all(b"new complete revision")).unwrap();
            assert_eq!(fs::read(destination).unwrap(), b"new complete revision");
        }
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_file(autosave).unwrap();
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
