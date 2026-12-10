//! Export a saved authoring scene and its real source dependencies for the generic wasm player.
use super::{SpriteDocument, files};
use engine_core::digest::sha256_hex;
use engine_scene::{
    ComponentRegistry, PrefabRegistry, SceneDocument,
    sprite_source::{COMPONENT, SpriteSource, TILE_COMPONENT, TileSource, native},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

const SHELL: &[&str] = &[
    "index.html",
    "authored_scene.js",
    "authored_scene_bg.wasm",
    "icon-192.png",
    "icon-512.png",
    "manifest.webmanifest",
];
const MAX_EXPORT: usize = 256 << 20;

pub fn player_template() -> Result<PathBuf, String> {
    if let Some(p) = std::env::var_os("PATINA_WEB_PLAYER") {
        return Ok(PathBuf::from(p));
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    for dir in exe.ancestors().skip(1).take(4) {
        for sub in ["player", "web-dist/authored_scene"] {
            let candidate = dir.join(sub);
            if candidate.join("authored_scene_bg.wasm").is_file() {
                return Ok(candidate);
            }
        }
    }
    Err("Install the Patina SDK web player or build it with patina-build web-build --example authored_scene.".into())
}

/// Publish an immutable export. A repeat with the same player and scene reuses the verified
/// directory, while changed or user-added files in previous exports are never overwritten.
pub fn export_web(
    root: &Path,
    doc: &SceneDocument,
    registry: &ComponentRegistry,
    prefabs: &PrefabRegistry,
    template: &Path,
) -> Result<Value, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let template = template.canonicalize().map_err(|e| e.to_string())?;
    let _lock = files::lock(&root)?;
    if let Some(layer) = doc
        .tile_layers
        .iter()
        .find(|l| l.chunks.values().flatten().any(|v| *v != 0))
    {
        return Err(format!(
            "Layer {} contains painted map data. This sprite player supports imported tilemaps; export a game-specific engine entry point for this scene.",
            layer.name
        ));
    }
    let mut flattened = doc.clone();
    let mut source_paths = BTreeSet::new();
    let mut verified = BTreeMap::new();
    let mut checked = BTreeSet::new();
    let mut artwork = 0usize;
    for record in flattened.entities.values_mut() {
        record.components = record
            .resolve_components(registry, prefabs)
            .map_err(|e| e.to_string())?;
        record.prefab = None;
        for (name, value) in &record.components {
            if !matches!(
                name.as_str(),
                COMPONENT
                    | TILE_COMPONENT
                    | "engine.transform"
                    | "engine.visibility"
                    | "engine.name"
                    | "engine.animator"
            ) {
                return Err(format!(
                    "Scene entity {} uses {name}, which needs a game-specific engine entry point.",
                    record.id.0
                ));
            }
            if name != COMPONENT && name != TILE_COMPONENT {
                continue;
            }
            let unique = serde_json::to_string(&(name, value)).map_err(|e| e.to_string())?;
            if !checked.insert(unique) {
                artwork += 1;
                continue;
            }
            let (uri, sources) = if name == COMPONENT {
                let r: SpriteSource =
                    serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
                r.validate()?;
                let document = SpriteDocument::open(&root, &r.source)?;
                let mut preview = document.preview()?;
                if let Some(bytes) = &document.baseline {
                    preview
                        .sources
                        .insert(document.metadata.clone(), sha256_hex(bytes));
                }
                if !preview
                    .clips
                    .iter()
                    .any(|c| c["sheet"] == r.sheet && c["id"] == r.clip)
                {
                    return Err(format!("missing clip {} in {}", r.clip, r.source));
                }
                (r.source, preview.sources)
            } else {
                let tile: TileSource =
                    serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
                let document = SpriteDocument::open(&root, &tile.source)?;
                let (_, sources) =
                    document.cooked_tilemap(tile.frame, tile.include_hidden, 8192)?;
                (tile.source, sources)
            };
            for (path, digest) in sources {
                if verified
                    .insert(path.clone(), digest.clone())
                    .is_some_and(|old| old != digest)
                {
                    return Err(format!("{path} changed during export; retry"));
                }
                source_paths.insert(path);
            }
            if native(&uri) {
                let sidecar = engine_aseprite::import::ImportSettings::sidecar_path(&uri);
                if files::json(&root, &sidecar)?.is_some() {
                    source_paths.insert(sidecar);
                }
            }
            source_paths.insert(uri);
            artwork += 1;
        }
    }
    if artwork == 0 {
        return Err("Place a sprite or native tilemap in this scene before exporting.".into());
    }
    if source_paths.len() > 4096 {
        return Err("export exceeds 4096 source files".into());
    }
    let path = root.join("exports");
    if path.try_exists().map_err(|e| e.to_string())? {
        if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
            return Err("exports must be a project directory".into());
        }
    } else {
        fs::create_dir(&path).map_err(|e| e.to_string())?;
    }
    let stage = tempfile::Builder::new()
        .prefix(".web-")
        .tempdir_in(&path)
        .map_err(|e| e.to_string())?;
    let mut receipt = BTreeMap::new();
    let mut left = MAX_EXPORT;
    let mut write = |relative: &str, data: &[u8]| -> Result<(), String> {
        left = left
            .checked_sub(data.len())
            .ok_or("export exceeds 256 MiB")?;
        let file = stage.path().join(relative);
        fs::create_dir_all(file.parent().unwrap())
            .and_then(|_| fs::write(&file, data))
            .map_err(|e| e.to_string())?;
        receipt.insert(relative.to_owned(), sha256_hex(data));
        Ok(())
    };
    for &name in SHELL {
        let raw = files::read(&template, name, 64 << 20)?;
        if name.ends_with(".wasm") && !raw.starts_with(b"\0asm\x01\0\0\0") {
            return Err("invalid Patina wasm player".into());
        }
        write(name, &raw)?;
    }
    let manifest: BTreeMap<_, _> = source_paths.iter().map(|p| (p, p)).collect();
    let payload =
        serde_json::to_vec(&json!({"scene":flattened,"manifest":{"files":manifest,"bundles":{}}}))
            .map_err(|e| e.to_string())?;
    if payload.len() > 8 << 20 {
        return Err("exported scene exceeds the player's 8 MiB scene limit".into());
    }
    write("assets/scene.json", &payload)?;
    for source in &source_paths {
        if source.eq_ignore_ascii_case("scene.json") {
            return Err("scene.json is reserved by the player".into());
        }
        let raw = files::read(&root, source, 64 << 20)?;
        if verified.get(source).is_some_and(|d| *d != sha256_hex(&raw)) {
            return Err(format!("{source} changed during export; retry"));
        }
        write(&format!("assets/{source}"), &raw)?;
    }
    let digest = sha256_hex(&serde_json::to_vec(&receipt).map_err(|e| e.to_string())?);
    let directory = format!("web-{digest}");
    let dest = path.join(&directory);
    if dest.try_exists().map_err(|e| e.to_string())? {
        if !fs::symlink_metadata(&dest).is_ok_and(|m| m.is_dir()) {
            return Err("export destination is not a project directory".into());
        }
        for (file, hash) in &receipt {
            if sha256_hex(&files::read(&dest, file, 64 << 20)?) != *hash {
                return Err(format!("previous export was modified: {file}"));
            }
        }
    } else {
        fs::rename(stage.path(), &dest).map_err(|e| e.to_string())?;
    }
    Ok(
        json!({"directory":format!("exports/{directory}"),"entry":format!("exports/{directory}/index.html"),"sha256":digest,"artwork":artwork,"files":receipt}),
    )
}
