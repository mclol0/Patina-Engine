//! Generic player for Studio's exported, authored 2D sprite scenes (Web and desktop).
use engine::{
    assets::{Asset, AssetManifest},
    audio::{AudioPlugin, AudioSettings},
    glam::{UVec2, Vec2},
    physics2d::{Physics2dPlugin, TileCollider2d},
    prelude::*,
    render::{
        Camera2d, RenderPlugin, Rig2dPlugin, SplineTerrain2dPlugin, particles::ParticlePlugin,
    },
    scene_sdk::{
        ComponentRegistry, PrefabRegistry, SceneDocument, sprite_source::COMPONENT, starter,
    },
    sprite::{
        SpriteAnimationPlugin, drive_actor,
        starter_play::{spawn_starter_actors, step_starter_npcs},
        stop_actor,
    },
    tilemap::{self, TilemapPlugin},
};
#[cfg(not(target_family = "wasm"))]
use engine::{physics2d::ColliderParts2d, tilemap::Tilemap};
#[derive(serde::Deserialize)]
struct Project {
    scene: SceneDocument,
    manifest: AssetManifest,
}
impl Asset for Project {}
struct Loading(Handle<Project>);
struct Cast {
    actors: Vec<Entity>,
    active: usize,
    /// The player made from a starter scene's player spawn, which walks at its own speed.
    starter_player: Option<(Entity, f32)>,
    #[cfg(not(target_family = "wasm"))]
    ticks: u32,
}

fn asset_base_dir() -> String {
    #[cfg(not(target_family = "wasm"))]
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let beside = dir.join("assets");
        if beside.join("scene.json").is_file() {
            return beside.to_string_lossy().into_owned();
        }
        if let Some(contents) = dir.parent() {
            let bundle = contents.join("Resources").join("assets");
            if bundle.join("scene.json").is_file() {
                return bundle.to_string_lossy().into_owned();
            }
        }
    }
    "assets".into()
}

#[cfg(not(target_family = "wasm"))]
fn smoke_ticks_arg() -> Option<u32> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--smoke-ticks" {
            return args.next().and_then(|v| v.parse::<u32>().ok());
        }
    }
    None
}

/// `--smoke-move X,Y`: hold this movement direction for the whole smoke run.
#[cfg(not(target_family = "wasm"))]
struct SmokeMove(Vec2);

#[cfg(not(target_family = "wasm"))]
fn smoke_move_arg() -> Option<Vec2> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--smoke-move" {
            let value = args.next()?;
            let (x, y) = value.split_once(',')?;
            return Some(Vec2::new(x.parse().ok()?, y.parse().ok()?));
        }
    }
    None
}

fn begin(_: &mut World, res: &mut Resources) {
    let scene = res
        .get_mut::<AssetServer>()
        .unwrap()
        .load_with_bounded_decoder("scene.json", None, [8 << 20, 0], |bytes, _, _| {
            serde_json::from_slice::<Project>(&bytes).map_err(|e| e.to_string())
        });
    res.insert(Loading(scene));
}
fn load(world: &mut World, res: &mut Resources) {
    let Some(loading) = res.get::<Loading>() else {
        return;
    };
    let Some(Project {
        scene: doc,
        manifest,
    }) = res.get::<AssetServer>().and_then(|s| s.get(&loading.0))
    else {
        return;
    };
    let mut registry = ComponentRegistry::with_engine_defaults();
    let mut prefabs = PrefabRegistry::default();
    starter::register_starter_pack(&mut registry, &mut prefabs);
    match doc.instantiate(world, &registry, &prefabs) {
        Ok(live) => {
            let mut actor_ids = doc
                .entities
                .iter()
                .filter(|(_, rec)| rec.components.contains_key(COMPONENT))
                .map(|(id, _)| live.scene_to_ecs[id])
                .collect::<Vec<_>>();
            let origin_id = actor_ids
                .first()
                .copied()
                .or_else(|| doc.entities.keys().next().map(|id| live.scene_to_ecs[id]));
            let center = origin_id
                .and_then(|id| {
                    world
                        .get::<&Transform>(id)
                        .ok()
                        .map(|t| t.position.truncate())
                })
                .unwrap_or_default();
            let painted = PaintedTiles::from_doc(doc);
            let scene_order: Vec<_> = doc
                .entities
                .keys()
                .map(|id| live.scene_to_ecs[id])
                .collect();
            let tile_size = doc.tile_size;
            let bounds = starter::painted_bounds_px(doc);
            let manifest = manifest.clone();
            let assets = res.get_mut::<AssetServer>().unwrap();
            let uses_starter_art = manifest.files.contains_key(starter::STARTER_ATLAS_ASSET);
            assets.set_manifest(manifest);
            let atlas = uses_starter_art.then(|| assets.load_image(starter::STARTER_ATLAS_ASSET));
            let mut starter_player = None;
            let mut center = center;
            if let Some(atlas) = &atlas {
                painted.spawn(world, atlas);
                let cast = spawn_starter_actors(world, scene_order, atlas, tile_size);
                if let Some(player) = cast.player {
                    actor_ids.insert(0, player);
                    starter_player = Some((player, cast.player_speed));
                    res.insert(StarterCamera { tile_size, bounds });
                    center = starter_camera_target(world, player, tile_size, bounds);
                }
            }
            world.spawn((Camera2d::new(center),));
            res.insert(AudioListener2d::from_xy(center.x, center.y));
            res.insert(Cast {
                actors: actor_ids,
                active: 0,
                starter_player,
                #[cfg(not(target_family = "wasm"))]
                ticks: 0,
            });
        }
        Err(e) => eprintln!("Could not instantiate authored scene: {e}"),
    }
    res.remove::<Loading>();
}
/// Painted tile layers drawn with the starter art, and the Collision layer's solid cells.
struct PaintedTiles {
    project: Option<tilemap::LdtkProject>,
    tile_size: u32,
    collision: Option<engine::physics2d::CollisionTiles>,
}

impl PaintedTiles {
    fn from_doc(doc: &SceneDocument) -> Self {
        let project = tilemap::starter::starter_project(doc).unwrap_or_else(|e| {
            eprintln!("Could not draw the painted tiles: {e}");
            None
        });
        let collision = doc.layer("Collision").and_then(|layer| {
            doc.collision_tiles("Collision", |v| starter::collision_kind(layer, v))
                .filter(|tiles| tiles.occupied_cells().next().is_some())
        });
        Self {
            project,
            tile_size: doc.tile_size,
            collision,
        }
    }

    fn spawn(self, world: &mut World, atlas: &Handle<engine::assets::ImageAsset>) {
        if let Some(project) = self.project {
            let map = tilemap::starter::starter_tilemap(project, atlas.clone(), self.tile_size);
            world.spawn((map, Transform::default()));
        }
        if let Some(tiles) = self.collision {
            world.spawn((TileCollider2d(std::sync::Arc::new(tiles)),));
        }
    }
}

/// A starter scene's camera follows the player within the painted map, as in Play mode.
struct StarterCamera {
    tile_size: u32,
    bounds: Option<(Vec2, Vec2)>,
}

/// Where the camera looks for an actor: its feet, kept inside the painted map.
fn starter_camera_target(
    world: &World,
    actor: Entity,
    tile_size: u32,
    bounds: Option<(Vec2, Vec2)>,
) -> Vec2 {
    #[allow(clippy::cast_precision_loss, reason = "tile sizes are far below 2^24")]
    let foot = starter::foot_offset(tile_size.max(1) as f32);
    let target = world
        .get::<&Transform>(actor)
        .map(|t| t.position.truncate() + foot)
        .unwrap_or_default();
    // Half of the 320 x 180 view.
    bounds.map_or(target, |b| {
        starter::clamp_camera(target, b, Vec2::new(160.0, 90.0))
    })
}

fn follow_camera(world: &mut World, res: &mut Resources) {
    let (Some(camera), Some(cast)) = (res.get::<StarterCamera>(), res.get::<Cast>()) else {
        return;
    };
    let Some(&active) = cast.actors.get(cast.active) else {
        return;
    };
    let target = starter_camera_target(world, active, camera.tile_size, camera.bounds);
    let dt = res.get::<Time>().map_or(0.0, |t| t.delta_secs());
    let alpha = (dt * 8.0).clamp(0.0, 1.0);
    for cam in world.query::<&mut Camera2d>().iter() {
        cam.position = cam.position.lerp(target, alpha);
    }
}

fn patrol(world: &mut World, res: &mut Resources) {
    let (Some(camera), Some(time)) = (res.get::<StarterCamera>(), res.get::<Time>()) else {
        return;
    };
    step_starter_npcs(world, camera.tile_size, time.fixed_delta_secs());
}

fn interact(world: &mut World, res: &mut Resources) {
    let input = res.get::<InputState>().unwrap();
    let axis = |positive, negative| {
        f32::from(input.key_pressed(positive)) - f32::from(input.key_pressed(negative))
    };
    let movement = Vec2::new(
        axis(KeyCode::ArrowRight, KeyCode::ArrowLeft) + axis(KeyCode::KeyD, KeyCode::KeyA),
        axis(KeyCode::ArrowDown, KeyCode::ArrowUp) + axis(KeyCode::KeyS, KeyCode::KeyW),
    )
    .normalize_or_zero();
    #[cfg(not(target_family = "wasm"))]
    let movement = res
        .get::<SmokeMove>()
        .map_or(movement, |m| m.0.normalize_or_zero());
    let dt = res.get::<Time>().unwrap().fixed_delta_secs();
    let Some(cast) = res.get_mut::<Cast>() else {
        return;
    };
    #[cfg(not(target_family = "wasm"))]
    {
        cast.ticks = cast.ticks.saturating_add(1);
    }
    if cast.actors.is_empty() {
        return;
    }
    let active_actor = cast.actors[cast.active];
    // Actors with solid hitboxes or colliders move through physics, so walls stop them.
    for (i, &actor) in cast.actors.iter().enumerate() {
        if i != cast.active {
            stop_actor(world, actor);
        }
    }
    let speed = match cast.starter_player {
        Some((player, speed)) if player == active_actor => speed,
        _ => 96.,
    };
    drive_actor(world, active_actor, movement * speed, dt);
    let listener_pos = world
        .get::<&Transform>(active_actor)
        .ok()
        .map(|t| (t.position.x, t.position.y));
    if let Some((lx, ly)) = listener_pos {
        res.insert(AudioListener2d::from_xy(lx, ly));
    }
}

fn select_actor(world: &mut World, res: &mut Resources) {
    if !res
        .get::<InputState>()
        .is_some_and(|i| i.key_just_pressed(KeyCode::Tab))
    {
        return;
    }
    let Some(cast) = res.get_mut::<Cast>() else {
        return;
    };
    if cast.actors.is_empty() {
        return;
    }
    cast.active = (cast.active + 1) % cast.actors.len();
    let position = world
        .get::<&Transform>(cast.actors[cast.active])
        .ok()
        .map(|t| t.position.truncate());
    if let Some(position) = position {
        for cam in world.query::<&mut Camera2d>().iter() {
            cam.position = position;
        }
    }
}
fn main() {
    const SIZE: UVec2 = UVec2::new(320, 180);
    let mut app = App::new(AppConfig {
        title: "Patina 2D scene".into(),
        viewport: ViewportConfig {
            internal_size: SIZE,
            ..Default::default()
        },
        ..Default::default()
    });
    #[cfg(not(target_family = "wasm"))]
    let smoke_ticks = smoke_ticks_arg();
    #[cfg(target_family = "wasm")]
    let smoke_ticks: Option<u32> = None;

    if smoke_ticks.is_none() {
        app.add_plugin(PlatformPlugin {
            window: WindowConfig {
                initial_size: SIZE * 3,
                ..Default::default()
            },
        });
    }
    app.add_plugin(AssetPlugin {
        base_dir: asset_base_dir(),
    })
    .add_plugin(InputPlugin);
    if smoke_ticks.is_none() {
        app.add_plugin(RenderPlugin::default());
    }
    app.add_plugin(ParticlePlugin)
        .add_plugin(Rig2dPlugin)
        .add_plugin(SplineTerrain2dPlugin)
        .add_plugin(AudioPlugin {
            settings: AudioSettings {
                enabled: smoke_ticks.is_none(),
                ..AudioSettings::default()
            },
        })
        .add_plugin(TilemapPlugin)
        .add_plugin(SpriteAnimationPlugin)
        .add_plugin(Physics2dPlugin)
        .add_system(Stage::Startup, begin)
        .add_system(Stage::Update, load)
        .add_system(Stage::Update, select_actor)
        .add_system(Stage::Update, follow_camera)
        .add_system(Stage::FixedUpdate, interact)
        .add_system(Stage::FixedUpdate, patrol);
    #[cfg(not(target_family = "wasm"))]
    if let Some(limit) = smoke_ticks {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        if let Some(direction) = smoke_move_arg() {
            app.resources.insert(SmokeMove(direction));
        }
        app.run_startup_if_needed();
        loop {
            app.tick_frame_with_dt(std::time::Duration::from_millis(17));
            let ready = app
                .resources
                .get::<Cast>()
                .is_some_and(|c| c.ticks >= limit);
            if ready {
                let hitboxes: usize = app
                    .world
                    .query::<&ColliderParts2d>()
                    .iter()
                    .map(|p| p.0.len())
                    .sum();
                let tilemaps = app.world.query::<&Tilemap>().iter().count();
                let tile_colliders = app.world.query::<&TileCollider2d>().iter().count();
                let actors = app.resources.get::<Cast>().map_or(0, |c| c.actors.len());
                let player = app
                    .resources
                    .get::<Cast>()
                    .and_then(|c| c.starter_player)
                    .and_then(|(p, _)| app.world.get::<&Transform>(p).ok().map(|t| t.position))
                    .map_or_else(|| "none".to_owned(), |p| format!("{},{}", p.x, p.y));
                let sprites = app.world.query::<&engine::render::Sprite>().iter().count();
                let particles = app
                    .resources
                    .get::<engine::render::particles::ParticleSystem>()
                    .map_or(0, |s| s.live_count());
                if (hitboxes > 0 && tilemaps > 0)
                    || app
                        .resources
                        .get::<Cast>()
                        .is_some_and(|c| c.ticks >= limit + 120)
                {
                    println!(
                        "PATINA_AUTHORED_SCENE_READY actors={actors} hitboxes={hitboxes} tilemaps={tilemaps} tile_colliders={tile_colliders} particles={particles} sprites={sprites} player={player}"
                    );
                    return;
                }
            }
            if std::time::Instant::now() >= deadline {
                eprintln!("Timed out waiting for authored scene assets and hitboxes to load");
                std::process::exit(1);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    app.run();
}
