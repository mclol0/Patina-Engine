//! Bind the authored ECS reference to a chunked map and rebuild on asset revision changes.
use crate::{LdtkProject, Tilemap, TilemapConfig};
#[path = "aseprite_dependencies.rs"]
mod dependencies;
use dependencies::{Dependencies, Document};
use engine_assets::{AssetLoadState, AssetServer, Handle};
use engine_core::{Entity, Resources, World};
use engine_scene::sprite_source::{TileSource, tile_asset_path};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Weak},
};

/// Atlas edge used by scene imports. Games can select the available device's texture limit.
#[derive(Debug, Clone, Copy)]
pub struct TileImportLimits {
    pub max_texture_edge: u32,
}
impl Default for TileImportLimits {
    fn default() -> Self {
        Self {
            max_texture_edge: 4096,
        }
    }
}

/// State of a scene's imported tilemap. The last valid tilemap remains drawable during a failed edit.
pub struct TileImportState {
    reference: TileSource,
    document: Option<Handle<Document>>,
    dependencies: Dependencies,
    applied: Option<(u64, Vec<u64>, u32)>,
    installed: Weak<LdtkProject>,
    pub error: Option<String>,
}
type CacheKey = (u64, u32, bool, u32);
struct Prepared {
    revision: (u64, Vec<u64>),
    map: Option<Tilemap>,
    error: Option<String>,
}
#[derive(Default)]
struct Cache(BTreeMap<CacheKey, Prepared>);

pub(crate) fn register(app: &mut engine_core::App) {
    app.add_event::<engine_assets::AssetEvent<Document>>();
    app.add_system(engine_core::Stage::Update, update);
}
fn update(world: &mut World, res: &mut Resources) {
    let limit = res
        .get::<TileImportLimits>()
        .copied()
        .unwrap_or_default()
        .max_texture_edge;
    let mut cache = res.remove::<Cache>().unwrap_or_default();
    let Some(assets) = res.get_mut::<AssetServer>() else {
        return;
    };

    let stale: Vec<_> = world
        .query::<(Entity, &TileImportState, Option<&TileSource>)>()
        .iter()
        .filter(|(_, _, r)| r.is_none_or(|r| r.source.is_empty()))
        .map(|(id, _, _)| id)
        .collect();
    for e in stale {
        if let Ok(binding) = world.remove_one::<TileImportState>(e)
            && let Some(installed) = binding.installed.upgrade()
            && world
                .get::<&Tilemap>(e)
                .is_ok_and(|map| Arc::ptr_eq(map.project(), &installed))
        {
            let _ = world.remove_one::<Tilemap>(e);
        }
    }
    let edits: Vec<_> = world
        .query::<(Entity, &TileSource, Option<&TileImportState>)>()
        .iter()
        .filter(|(_, r, b)| !r.source.is_empty() && b.is_none_or(|b| b.reference != **r))
        .map(|(id, r, _)| (id, r.clone()))
        .collect();
    for (id, reference) in edits {
        let valid = tile_asset_path(&reference.source);
        let document = valid.then(|| {
            let handle = assets.load_with_bounded_decoder(
                &reference.source,
                None,
                [64 << 20, 0],
                |bytes, _, path| Document::decode(bytes).map_err(|e| format!("{path}: {e}")),
            );
            assets.release_when_unused(&handle);
            handle
        });
        let error = (!valid)
            .then(|| String::from("expected a project-relative .ase or .aseprite tilemap source"));
        let installed = world
            .remove_one::<TileImportState>(id)
            .map(|old| old.installed)
            .unwrap_or_default();
        let _ = world.insert_one(
            id,
            TileImportState {
                reference,
                document,
                dependencies: Default::default(),
                applied: None,
                installed,
                error,
            },
        );
    }
    let mut used = BTreeSet::new();
    let mut installs = Vec::new();
    for (id, state) in world.query::<(Entity, &mut TileImportState)>().iter() {
        let Some(handle) = &state.document else {
            continue;
        };
        let key = (
            handle.id().raw(),
            state.reference.frame,
            state.reference.include_hidden,
            limit,
        );
        used.insert(key);
        if let AssetLoadState::Failed(message) = assets.state(handle) {
            state.error = Some(message);
            continue;
        }
        let Some(revision) = assets.revision(handle) else {
            continue;
        };
        let Some(doc) = assets.get(handle).map(|d| Arc::clone(&d.0)) else {
            continue;
        };
        let deps = match state
            .dependencies
            .revisions(assets, &state.reference.source, &doc)
        {
            Ok(Some(revs)) => revs,
            Ok(None) => continue,
            Err(message) => {
                state.error = Some(message);
                continue;
            }
        };
        let stamp = (revision, deps, limit);
        if state.applied.as_ref() == Some(&stamp) {
            continue;
        }
        if cache
            .0
            .get(&key)
            .is_none_or(|e| e.revision.0 != revision || e.revision.1 != stamp.1)
        {
            let imported = state.dependencies.import(
                assets,
                &doc,
                state.reference.frame,
                state.reference.include_hidden,
                limit,
            );
            let prepared = cache.0.entry(key).or_insert_with(|| Prepared {
                revision: (0, vec![]),
                map: None,
                error: None,
            });
            prepared.revision = (revision, stamp.1.clone());
            match imported {
                Ok(imported) => {
                    prepared.map = Some(imported.bind(
                        TilemapConfig::default(),
                        assets,
                        prepared.map.as_ref(),
                    ));
                    prepared.error = None;
                }
                Err(error) => prepared.error = Some(error),
            }
        }
        let prepared = &cache.0[&key];
        state.error = prepared.error.clone();
        if let Some(map) = &prepared.map {
            state.installed = Arc::downgrade(map.project());
            installs.push((id, map.clone()));
        }
        state.applied = Some(stamp);
    }
    for (id, map) in installs {
        let _ = world.insert_one(id, map);
    }
    cache.0.retain(|key, _| used.contains(key));
    res.insert(cache);
}
