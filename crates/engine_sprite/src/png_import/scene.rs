//! Deduplicates document loads and atlas generations across scene instances. Asset revisions
//! update a whole generation at once. Failed edits leave the previously bound player usable.
use super::build_animation_set;
use crate::{AnimationPlayer, AnimationSet};
use engine_assets::{Asset, AssetLoadState, AssetServer, Handle, ImageAsset};
use engine_core::{Entity, Resources, World};
use engine_render::Sprite;
use engine_scene::sprite_source::SpriteSource;
use engine_sprite_import::{
    DecodedSource, MAX_RECIPE_BYTES, MAX_SOURCE_BYTES, Recipe, cook_with_sources, decode_source,
    project_path,
};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn install(app: &mut engine_core::App) {
    app.add_event::<engine_assets::AssetEvent<RecipeAsset>>()
        .add_event::<engine_assets::AssetEvent<Png>>()
        .add_system(engine_core::Stage::Update, sync_scene_recipes);
}
struct RecipeAsset(Recipe);
impl Asset for RecipeAsset {}
struct Png {
    media: DecodedSource,
    encoded: usize,
}
impl Asset for Png {}
struct Ready {
    set: Handle<AnimationSet>,
    clips: BTreeMap<String, String>,
}
struct Entry {
    doc: Handle<RecipeAsset>,
    recipe_revision: Option<u64>,
    paths: BTreeSet<String>,
    images: BTreeMap<String, Handle<Png>>,
    attempted: Option<Vec<u64>>,
    ready: Option<Ready>,
    error: Option<String>,
}
impl Entry {
    fn load(path: &str, assets: &mut AssetServer) -> Self {
        let doc =
            assets.load_with_bounded_decoder(path, None, [MAX_RECIPE_BYTES, 0], |bytes, _, _| {
                Recipe::from_json(&bytes).map(RecipeAsset)
            });
        assets.release_when_unused(&doc);
        Self {
            doc,
            recipe_revision: None,
            paths: BTreeSet::new(),
            images: BTreeMap::new(),
            attempted: None,
            ready: None,
            error: None,
        }
    }
    fn update(&mut self, assets: &mut AssetServer) {
        if let AssetLoadState::Failed(e) = assets.state(&self.doc) {
            self.error = Some(e);
            return;
        }
        let revision = assets.revision(&self.doc);
        if revision != self.recipe_revision {
            let Some(recipe) = assets.get(&self.doc) else {
                return;
            };
            let paths: BTreeSet<_> = recipe.0.sources.iter().map(|s| s.path.clone()).collect();
            self.images.retain(|p, _| paths.contains(p));
            self.paths = paths;
            self.recipe_revision = revision;
            self.attempted = None;
        }
        let mut versions = Vec::with_capacity(self.images.len());
        let (mut encoded, mut decoded) = (0usize, 0usize);
        for path in &self.paths {
            // One uncached PNG at a time per recipe bounds simultaneous browser decodes.
            let image = self.images.entry(path.clone()).or_insert_with(|| {
                let path_owned = path.clone();
                let handle = assets.load_with_bounded_decoder(
                    path,
                    None,
                    [MAX_SOURCE_BYTES, 0],
                    move |data, _, _| {
                        Ok(Png {
                            media: decode_source(&path_owned, &data)?,
                            encoded: data.len(),
                        })
                    },
                );
                assets.release_when_unused(&handle);
                handle
            });
            if let AssetLoadState::Failed(e) = assets.state(image) {
                self.error = Some(format!("{path}: {e}"));
                return;
            }
            let Some(v) = assets.revision(image) else {
                return;
            };
            let Some(png) = assets.get(image) else {
                return;
            };
            encoded += png.encoded;
            decoded = decoded.saturating_add(png.media.decoded_bytes());
            if encoded > 64 * 1024 * 1024 || decoded > 128 * 1024 * 1024 {
                self.error = Some("sprite sources exceed the recipe budget".into());
                return;
            }
            versions.push(v);
        }
        if self.attempted.as_ref() == Some(&versions) {
            return;
        }
        let Some(recipe) = assets.get(&self.doc) else {
            return;
        };
        self.attempted = Some(versions);
        let result = cook_with_sources(&recipe.0, |path| {
            self.images
                .get(path)
                .and_then(|h| assets.get(h))
                .map(|p| &p.media)
        });
        match result {
            Ok(cooked) => {
                let clips = cooked
                    .clips
                    .iter()
                    .map(|c| (c.id.clone(), c.name.clone()))
                    .collect();
                let set = build_animation_set(cooked, assets);
                let set = assets.insert(set);
                assets.release_when_unused(&set);
                self.ready = Some(Ready { set, clips });
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
    }
}
#[derive(Default)]
struct Cache(BTreeMap<String, Entry>);
#[derive(Clone)]
struct Bound {
    set: Handle<AnimationSet>,
    image: Handle<ImageAsset>,
    clip: String,
}
/// Per-entity diagnostic; `error` contains a source/clip or import failure, including on
/// hot reload when the last usable appearance remains visible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PngRecipeStatus {
    pub error: Option<String>,
}

fn attach(
    world: &mut World,
    e: Entity,
    req: &SpriteSource,
    entry: &Entry,
    assets: &AssetServer,
) -> Option<String> {
    if req.sheet != "merged" {
        return Some(format!("PNG recipes have no sheet {:?}", req.sheet));
    }
    let ready = entry.ready.as_ref()?;
    let Some(name) = ready.clips.get(&req.clip) else {
        return Some(format!("unknown sprite clip ID {:?}", req.clip));
    };
    if world
        .get::<&Bound>(e)
        .is_ok_and(|b| b.set == ready.set && b.clip == req.clip)
    {
        return None;
    }
    let set = assets.get(&ready.set)?;
    let mut player = AnimationPlayer::new(ready.set.clone());
    player.play(name);
    let mut sprite = world
        .get::<&Sprite>(e)
        .ok()
        .map(|s| (*s).clone())
        .unwrap_or_else(|| Sprite::new(set.image.clone()));
    player.resolve(set);
    player.apply(set, &mut sprite);
    let image = sprite.image.clone();
    let _ = world.insert(
        e,
        (
            player,
            sprite,
            Bound {
                set: ready.set.clone(),
                image,
                clip: req.clip.clone(),
            },
        ),
    );
    None
}
/// Runs automatically for `engine.sprite_source` PNG recipes when both features are enabled.
pub fn sync_scene_recipes(world: &mut World, res: &mut Resources) {
    let Some(mut assets) = res.remove::<AssetServer>() else {
        return;
    };
    let mut cache = res.remove::<Cache>().unwrap_or_default();
    let requested: Vec<_> = world
        .query::<(Entity, &SpriteSource)>()
        .iter()
        .filter(|(_, s)| s.source.ends_with(".sprite.json"))
        .map(|(e, s)| (e, s.clone()))
        .collect();
    let entities: BTreeSet<_> = requested.iter().map(|(e, _)| *e).collect();
    let active: BTreeSet<_> = requested.iter().map(|(_, s)| s.source.as_str()).collect();
    cache.0.retain(|path, _| active.contains(path.as_str()));
    for path in active {
        if project_path(path, "json") {
            cache
                .0
                .entry(path.to_owned())
                .or_insert_with(|| Entry::load(path, &mut assets))
                .update(&mut assets);
        }
    }
    for (e, req) in requested {
        let error = if let Some(entry) = cache.0.get(&req.source) {
            attach(world, e, &req, entry, &assets).or_else(|| entry.error.clone())
        } else {
            Some("invalid project-relative sprite recipe path".into())
        };
        let status = PngRecipeStatus { error };
        if !world.get::<&PngRecipeStatus>(e).is_ok_and(|s| *s == status) {
            let _ = world.insert_one(e, status);
        }
    }
    let unused: Vec<_> = world
        .query::<(Entity, &PngRecipeStatus)>()
        .iter()
        .map(|(e, _)| e)
        .filter(|e| !entities.contains(e))
        .collect();
    for e in unused {
        let _ = world.remove_one::<PngRecipeStatus>(e);
        if let Ok(b) = world.remove_one::<Bound>(e) {
            if world
                .get::<&AnimationPlayer>(e)
                .is_ok_and(|p| p.set == b.set)
            {
                let _ = world.remove_one::<AnimationPlayer>(e);
            }
            if world.get::<&Sprite>(e).is_ok_and(|s| s.image == b.image) {
                let _ = world.remove_one::<Sprite>(e);
            }
        }
    }
    res.insert(assets);
    res.insert(cache);
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_assets::AssetPlugin;
    use engine_core::{App, AppConfig};
    #[test]
    fn decoded_sources_retire_after_lifecycle_events_expire() {
        let mut app = App::new(AppConfig::default());
        app.add_plugin(AssetPlugin::default())
            .add_plugin(crate::SpriteAnimationPlugin);
        let assets = app.resources.get_mut::<AssetServer>().unwrap();
        let png = assets.insert(Png {
            media: DecodedSource::Image(ImageAsset::solid(1, 1, [12, 34, 56, 255])),
            encoded: 8,
        });
        let doc=Recipe::from_json(br#"{"version":1,"id":"test","name":"Test","sources":[{"id":"art","path":"art.png"}],"layout":{"kind":"images"}}"#);
        // This test creates a handle for each internal asset type without scheduling a file read.
        let recipe = assets.insert(RecipeAsset(doc.unwrap()));
        let png_id = png.id();
        let doc_id = recipe.id();
        assets.release_when_unused(&png);
        assets.release_when_unused(&recipe);
        drop((png, recipe));
        for _ in 0..6 {
            app.tick_frame_with_dt(std::time::Duration::from_millis(16));
        }
        let assets = app.resources.get_mut::<AssetServer>().unwrap();
        assert!(!assets.unload(png_id));
        assert!(!assets.unload(doc_id));
    }
}
