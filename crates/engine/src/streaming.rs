//! Continuous area streaming for 2D games. Register `AssetPlugin` and `TilemapPlugin`
//! normally, set the asset manifest, and add [`AreaStreamingPlugin`] with world-pixel bounds
//! for the manifest's bundles. For a shared LDtk project, include its header and the
//! region's `.ldtkl` files in each bundle. Listing just the header loads its complete project.
//! Filenames are logical asset paths before cache-busting. LDtk level positions and scene entity positions are absolute.
mod assets;
mod painted;
#[cfg(feature = "save")]
mod persistence;
pub use painted::SceneTileAtlases;

use std::collections::{BTreeMap, BTreeSet};

use assets::Bundle;
pub use assets::BundleLoaders;
use engine_assets::AssetServer;
use engine_core::{App, Entity, Plugin, Resources, Stage, ViewportConfig, World};
use engine_ecs::physics2d::CollisionKind;
use engine_platform::WindowResource;
use engine_render::{Camera2d, CameraRigComponent, ViewportLayout};
use engine_scene::{ComponentRegistry, PrefabRegistry};
use engine_tilemap::TilemapConfig;
use glam::Vec2;

/// Axis-aligned world rectangle in the camera's projected 2D plane.
#[derive(Debug, Clone, Copy)]
pub struct AreaBounds {
    min: Vec2,
    max: Vec2,
}
impl AreaBounds {
    pub fn new(min: Vec2, max: Vec2) -> Result<Self, String> {
        if !min.is_finite() || !max.is_finite() || !min.cmplt(max).all() {
            return Err("area bounds must be finite and have positive width and height".into());
        }
        Ok(Self { min, max })
    }
    fn overlaps(&self, point: Vec2, half: Vec2) -> bool {
        self.max.cmpgt(point - half).all() && self.min.cmplt(point + half).all()
    }
}

/// Game-authored IntGrid semantics shared by streamed LDtk levels and Studio scenes.
#[derive(Debug, Default, Clone)]
pub struct AreaCollisionRules {
    layers: BTreeMap<String, BTreeMap<i32, CollisionKind>>,
}

impl AreaCollisionRules {
    /// Replace one layer's nonzero value map. Unmapped and zero cells stay traversable.
    pub fn set_layer(
        &mut self,
        name: impl Into<String>,
        values: impl IntoIterator<Item = (i32, CollisionKind)>,
    ) {
        self.layers.insert(
            name.into(),
            values
                .into_iter()
                .filter(|(value, _)| *value != 0)
                .collect(),
        );
    }
}

/// Streams visible and approaching manifest bundles. Margin distances are additional world
/// pixels around the viewport. A wider retention margin prevents repeated edge loads.
pub struct AreaStreamingPlugin {
    regions: BTreeMap<String, AreaBounds>,
    prefetch: f32,
    retain: f32,
    pub tilemap_config: TilemapConfig,
}
impl AreaStreamingPlugin {
    pub fn new(
        regions: BTreeMap<String, AreaBounds>,
        prefetch: f32,
        retain: f32,
    ) -> Result<Self, String> {
        if !prefetch.is_finite() || !retain.is_finite() || prefetch < 0.0 || retain < prefetch {
            return Err("area margins must satisfy 0 <= prefetch <= retain and be finite".into());
        }
        Ok(Self {
            regions,
            prefetch,
            retain,
            tilemap_config: TilemapConfig::default(),
        })
    }
}
impl Plugin for AreaStreamingPlugin {
    fn build(&self, app: &mut App) {
        if app.resources.get::<AreaStreamer>().is_some() {
            return;
        }
        let regions = self
            .regions
            .iter()
            .map(|(name, &bounds)| {
                (
                    name.clone(),
                    Region {
                        bounds,
                        state: AreaState::Dormant,
                        bundle: None,
                        entities: Vec::new(),
                        retry: false,
                        #[cfg(feature = "save")]
                        scenes: BTreeMap::new(),
                        #[cfg(feature = "save")]
                        save_error: None,
                    },
                )
            })
            .collect();
        app.insert_resource(AreaStreamer {
            regions,
            prefetch: self.prefetch,
            retain: self.retain,
            tilemap_config: self.tilemap_config.clone(),
            last_complete_view: BTreeSet::new(),
            #[cfg(feature = "save")]
            saved: Default::default(),
        });
        app.resources.get_or_insert_default::<BundleLoaders>();
        app.resources.get_or_insert_default::<AreaCollisionRules>();
        app.resources.get_or_insert_default::<SceneTileAtlases>();
        if app.resources.get::<ComponentRegistry>().is_none() {
            app.insert_resource(ComponentRegistry::with_engine_defaults());
        }
        app.resources.get_or_insert_default::<PrefabRegistry>();
        app.add_system(Stage::PostUpdate, stream_areas);
    }
}

/// Current status of one region. Failed loads keep the previous complete view available;
/// the game can expose the reason and retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AreaState {
    Dormant,
    Loading,
    Active,
    Failed(String),
}

struct Region {
    bounds: AreaBounds,
    state: AreaState,
    bundle: Option<Bundle>,
    entities: Vec<Entity>,
    retry: bool,
    #[cfg(feature = "save")]
    scenes: BTreeMap<String, engine_scene::persistence::PersistentScene>,
    #[cfg(feature = "save")]
    save_error: Option<String>,
}
impl Region {
    fn unload(&mut self, world: &mut World, server: &mut AssetServer) {
        for entity in self.entities.drain(..) {
            let _ = world.despawn(entity);
        }
        if let Some(bundle) = self.bundle.take() {
            bundle.release(server);
        }
        #[cfg(feature = "save")]
        {
            self.scenes.clear();
            self.save_error = None;
        }
        self.state = AreaState::Dormant;
        self.retry = false;
    }
}

/// Region states and area-owned entities. Assets held by the game or a neighbouring region
/// stay valid after the original region is evicted.
pub struct AreaStreamer {
    regions: BTreeMap<String, Region>,
    prefetch: f32,
    retain: f32,
    tilemap_config: TilemapConfig,
    last_complete_view: BTreeSet<String>,
    #[cfg(feature = "save")]
    saved: engine_save::AreaDeltas,
}
impl AreaStreamer {
    pub fn state(&self, name: &str) -> Option<&AreaState> {
        self.regions.get(name).map(|r| &r.state)
    }
    pub fn entities(&self, name: &str) -> Option<&[Entity]> {
        self.regions.get(name).map(|r| r.entities.as_slice())
    }
    /// Releases the failed acquisition, then requests its manifest bundle again on the
    /// next frame if still in range.
    pub fn retry(&mut self, name: &str) {
        if let Some(region) = self.regions.get_mut(name)
            && matches!(region.state, AreaState::Failed(_))
        {
            region.retry = true;
        }
    }

    fn update(&mut self, world: &mut World, resources: &Resources, server: &mut AssetServer) {
        let (camera, ahead) = camera_points(world, resources);
        let viewport = resources
            .get::<ViewportConfig>()
            .cloned()
            .unwrap_or_default();
        let surface = resources
            .get::<WindowResource>()
            .map_or(viewport.internal_size, |window| window.physical_size);
        let view = ViewportLayout::compute(&viewport, surface)
            .logical_size
            .as_vec2()
            / (2.0 * camera.zoom.max(1) as f32);
        let load = view + Vec2::splat(self.prefetch);
        let keep = view + Vec2::splat(self.retain);
        let mut visible = BTreeSet::new();
        let mut incomplete = false;
        let loaders = resources
            .get::<BundleLoaders>()
            .expect("area plugin installs loaders");
        for (name, region) in &mut self.regions {
            if region.retry {
                if let Some(bundle) = &region.bundle {
                    bundle.retry_failed(server);
                }
                region.unload(world, server);
                // Give AssetServer::pump one opportunity to collect the failed handles.
                if region.bounds.overlaps(camera.position, view) {
                    incomplete = true;
                }
                continue;
            }
            if region.bounds.overlaps(camera.position, load) || region.bounds.overlaps(ahead, load)
            {
                if region.state == AreaState::Dormant {
                    match Bundle::request(name, server, loaders) {
                        Ok(bundle) => {
                            region.bundle = Some(bundle);
                            region.state = AreaState::Loading;
                        }
                        Err(err) => region.state = AreaState::Failed(err),
                    }
                }
                if region.state == AreaState::Loading {
                    let bundle = region.bundle.as_mut().expect("loading region has a bundle");
                    match bundle.ready(
                        server,
                        &self.tilemap_config,
                        resources
                            .get::<SceneTileAtlases>()
                            .expect("installed tile atlas bindings"),
                    ) {
                        Ok(true) => match bundle.activate(
                            world,
                            server,
                            resources
                                .get::<AreaCollisionRules>()
                                .expect("installed collision rules"),
                            resources
                                .get::<ComponentRegistry>()
                                .expect("installed registry"),
                            resources
                                .get::<PrefabRegistry>()
                                .expect("installed prefabs"),
                            #[cfg(feature = "save")]
                            self.saved.get(name),
                        ) {
                            Ok(active) => {
                                region.entities = active.entities;
                                #[cfg(feature = "save")]
                                {
                                    region.scenes = active.scenes;
                                }
                                region.state = AreaState::Active;
                            }
                            Err(err) => region.state = AreaState::Failed(err),
                        },
                        Err(err) => region.state = AreaState::Failed(err),
                        Ok(false) => {}
                    }
                }
            }
            if region.bounds.overlaps(camera.position, view) {
                if region.state == AreaState::Active {
                    visible.insert(name.clone());
                } else {
                    incomplete = true;
                }
            }
        }
        if !incomplete {
            self.last_complete_view = visible;
        }
        for (name, region) in &mut self.regions {
            if region.state != AreaState::Dormant
                && !region.bounds.overlaps(camera.position, keep)
                && !region.bounds.overlaps(ahead, keep)
                && !self.last_complete_view.contains(name)
            {
                #[cfg(feature = "save")]
                if region.state == AreaState::Active {
                    let registry = resources
                        .get::<ComponentRegistry>()
                        .expect("installed registry");
                    match region.capture(world, registry, self.saved.get(name)) {
                        Ok(captured) => {
                            if captured.is_empty() {
                                self.saved.remove(name);
                            } else {
                                self.saved.insert(name.clone(), captured);
                            }
                        }
                        Err(error) => {
                            region.save_error = Some(error);
                            continue;
                        }
                    }
                }
                region.unload(world, server);
            }
        }
    }
}

fn camera_points(world: &World, resources: &Resources) -> (Camera2d, Vec2) {
    if let Some((_, camera, rig)) = world
        .query::<(Entity, &Camera2d, Option<&CameraRigComponent>)>()
        .iter()
        .min_by_key(|(entity, _, _)| entity.to_bits().get())
    {
        return (
            *camera,
            rig.map_or(camera.position, |rig| rig.0.pose().prefetch_point()),
        );
    }
    let camera = resources.get::<Camera2d>().copied().unwrap_or_default();
    (camera, camera.position)
}

fn stream_areas(world: &mut World, resources: &mut Resources) {
    let Some(mut server) = resources.remove::<AssetServer>() else {
        return;
    };
    if let Some(mut streamer) = resources.remove::<AreaStreamer>() {
        streamer.update(world, resources, &mut server);
        resources.insert(streamer);
    }
    resources.insert(server);
}
