//! Generic player for Studio's exported, authored 2D sprite scenes.
use engine::{
    assets::{Asset, AssetManifest},
    glam::{UVec2, Vec2},
    prelude::*,
    render::{Camera2d, RenderPlugin},
    scene_sdk::{ComponentRegistry, PrefabRegistry, SceneDocument, sprite_source::COMPONENT},
    sprite::SpriteAnimationPlugin,
    tilemap::TilemapPlugin,
};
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
    match doc.instantiate(
        world,
        &ComponentRegistry::with_engine_defaults(),
        &PrefabRegistry::default(),
    ) {
        Ok(live) => {
            let actor_ids = doc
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
            world.spawn((Camera2d::new(center),));
            let manifest = manifest.clone();
            res.get_mut::<AssetServer>().unwrap().set_manifest(manifest);
            res.insert(Cast {
                actors: actor_ids,
                active: 0,
            });
        }
        Err(e) => eprintln!("Could not instantiate authored scene: {e}"),
    }
    res.remove::<Loading>();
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
    let speed = 96. * res.get::<Time>().unwrap().fixed_delta_secs();
    let Some(cast) = res.get_mut::<Cast>() else {
        return;
    };
    if cast.actors.is_empty() {
        return;
    }
    if let Ok(mut t) = world.get::<&mut Transform>(cast.actors[cast.active]) {
        t.position += (movement * speed).extend(0.);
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
    app.add_plugin(PlatformPlugin {
        window: WindowConfig {
            initial_size: SIZE * 3,
            ..Default::default()
        },
    })
    .add_plugin(AssetPlugin {
        base_dir: "assets".into(),
    })
    .add_plugin(InputPlugin)
    .add_plugin(RenderPlugin::default())
    .add_plugin(TilemapPlugin)
    .add_plugin(SpriteAnimationPlugin)
    .add_system(Stage::Startup, begin)
    .add_system(Stage::Update, load)
    .add_system(Stage::Update, select_actor)
    .add_system(Stage::FixedUpdate, interact);
    app.run();
}
