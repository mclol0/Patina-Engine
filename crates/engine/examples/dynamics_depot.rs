//! A kinematic forklift pushes cargo over a six-hinge-span bridge onto a filtered scale.
use engine::{
    core::{Atmosphere, AtmospherePlugin, WeatherState},
    ecs::physics2d::{Character2d, Physics2dPlugin},
    glam::{UVec2, Vec2},
    prelude::*,
    render::{Camera2d, RenderPlugin, Sprite},
    scene_sdk::{ComponentRegistry, PrefabRegistry, SceneDocument},
};
use std::collections::BTreeSet;
#[path = "common/pixel_canvas.rs"]
mod pixel_canvas;
#[path = "common/pixel_glyphs.rs"]
mod pixel_glyphs;
#[path = "dynamics_depot/view.rs"]
mod view;

const SIZE: UVec2 = UVec2::new(320, 200);
const DEPOT: &str = include_str!("../../../testdata/dynamics/depot.scene.json");
struct Depot {
    forklift: Entity,
    axis: f32,
    facing: f32,
    shove: bool,
    gust: bool,
    icy: bool,
    delivered: BTreeSet<String>,
    status: Handle<ImageAsset>,
    shown: Option<(bool, bool, usize)>,
}
fn weather(icy: bool, gust: bool) -> Atmosphere {
    let mut w = WeatherState::CLEAR;
    w.temperature_c = if icy { -6. } else { 12. };
    w.wind.x = if gust { 36. } else { 0. };
    Atmosphere::stationary(w)
}
fn setup(world: &mut World, res: &mut Resources) {
    let doc = SceneDocument::from_json(DEPOT).unwrap();
    // Run the identical scene and art without the optional solver for the export size comparison.
    #[cfg(feature = "dynamic-physics")]
    let authored = &doc;
    #[cfg(not(feature = "dynamic-physics"))]
    let authored = {
        let mut baseline = doc.clone();
        for entity in baseline.entities.values_mut() {
            entity.components.remove("engine.rigid_body_2d");
            entity.components.remove("engine.joint_2d");
        }
        baseline
    };
    let reg = ComponentRegistry::with_engine_defaults();
    let scene = authored
        .instantiate(world, &reg, &PrefabRegistry::default())
        .unwrap();
    let assets = res.get_mut::<AssetServer>().unwrap();
    world.spawn((
        Sprite::new(assets.insert(view::backdrop())),
        Transform::default(),
        RenderLayer::PARALLAX_BG,
    ));
    let status = assets.insert(view::status(true, false, 0));
    world.spawn((
        Sprite::new(status.clone()),
        Transform::from_xy(0., 37.),
        RenderLayer::OVERHEAD,
    ));
    let mut forklift = None;
    for (id, entity) in doc.entities {
        let Some(body) = entity.components.get("engine.rigid_body_2d") else {
            continue;
        };
        let id_str = body["settings"]["id"].as_str().unwrap();
        let half: [i32; 2] =
            serde_json::from_value(body["settings"]["collider"]["shape"]["half"].clone()).unwrap();
        let e = scene.scene_to_ecs[&id];
        let sprite = Sprite::new(assets.insert(view::prop(id_str, half[0] * 2, half[1] * 2)))
            .with_pivot(Vec2::new(half[0] as f32, half[1] as f32));
        let order = if id_str == "scale" {
            RenderLayer::GROUND
        } else {
            RenderLayer::ACTORS
        };
        world.insert(e, (sprite, order)).unwrap();
        if id_str == "forklift" {
            world.insert_one(e, Character2d::default()).unwrap();
            forklift = Some(e);
        }
    }
    world.spawn((Camera2d::new(SIZE.as_vec2() * 0.5),));
    res.insert(Depot {
        forklift: forklift.unwrap(),
        axis: 0.,
        facing: 1.,
        shove: false,
        gust: false,
        icy: true,
        delivered: BTreeSet::new(),
        status,
        shown: None,
    });
}
fn read_input(_: &mut World, res: &mut Resources) {
    let state = res.get::<InputState>().unwrap();
    let axis = i32::from(state.key_pressed(KeyCode::ArrowRight))
        - i32::from(state.key_pressed(KeyCode::ArrowLeft));
    let (shove, ice, wind) = (
        state.key_just_pressed(KeyCode::Space),
        state.key_just_pressed(KeyCode::KeyI),
        state.key_just_pressed(KeyCode::KeyW),
    );
    let depot = res.get_mut::<Depot>().unwrap();
    depot.axis = axis as f32;
    if axis != 0 {
        depot.facing = axis.signum() as f32;
    }
    depot.shove |= shove;
    if ice {
        depot.icy = !depot.icy;
    }
    if wind {
        depot.gust = !depot.gust;
    }
    if ice || wind {
        let next = weather(depot.icy, depot.gust);
        res.insert(next);
    }
}
fn drive(world: &mut World, res: &mut Resources) {
    let mut depot = res.remove::<Depot>().unwrap();
    world
        .get::<&mut Character2d>(depot.forklift)
        .unwrap()
        .velocity = Vec2::new(depot.axis * 70., 0.);
    #[cfg(feature = "dynamic-physics")]
    {
        let environment = *res.get::<engine::core::Environment>().unwrap().weather();
        let sim = res.get_mut::<engine::dynamics::DynamicsWorld>().unwrap();
        if sim.tick > 0 {
            sim.friction(
                "ice",
                if environment.temperature_c < 0. {
                    0.02
                } else {
                    0.8
                },
            )
            .unwrap();
            let position = world.get::<&Transform>(depot.forklift).unwrap().xy();
            for i in 0..6 {
                let id = format!("crate-{i}");
                let p = Vec2::from_array(sim.state(&id).unwrap().position);
                let delta = p - position;
                let close =
                    delta.x * depot.facing >= -1. && delta.x.abs() < 28. && delta.y.abs() < 24.;
                if depot.shove && close {
                    sim.apply_impulse(&id, [depot.facing * 21., -12.]).unwrap();
                }
                if environment.wind.x != 0. {
                    sim.apply_impulse(&id, [environment.wind.x * 0.0015, 0.])
                        .unwrap();
                }
            }
        }
    }
    depot.shove = false;
    res.insert(depot);
}
fn show(_: &mut World, res: &mut Resources) {
    let mut depot = res.remove::<Depot>().unwrap();
    #[cfg(feature = "dynamic-physics")]
    for pair in res
        .get::<engine::dynamics::DynamicsWorld>()
        .unwrap()
        .contacts()
    {
        if pair.sensor && pair.second == "scale" && pair.first.starts_with("crate-") {
            depot.delivered.insert(pair.first.clone());
        }
    }
    let state = (depot.icy, depot.gust, depot.delivered.len());
    if depot.shown != Some(state) {
        *res.get_mut::<AssetServer>()
            .unwrap()
            .get_mut(&depot.status)
            .unwrap() = view::status(state.0, state.1, state.2);
        depot.shown = Some(state);
    }
    res.insert(depot);
}
#[cfg(feature = "profiling")]
#[path = "common/frame_budget.rs"]
mod frame_budget;
fn main() {
    let mut app = App::new(AppConfig {
        title: "Drawbridge depot".into(),
        fixed_hz: 60.,
        viewport: ViewportConfig {
            internal_size: SIZE,
            scaling_mode: ScalingMode::Letterbox,
            ..Default::default()
        },
        ..Default::default()
    });
    app.add_plugin(PlatformPlugin {
        window: WindowConfig {
            initial_size: SIZE * 2,
            ..Default::default()
        },
    })
    .add_plugin(AssetPlugin::default())
    .add_plugin(InputPlugin)
    .add_plugin(RenderPlugin::default())
    .add_plugin(AtmospherePlugin(weather(true, false)))
    .add_system(Stage::Startup, setup)
    .add_system(Stage::PreUpdate, read_input)
    .add_named_system(Stage::FixedUpdate, "depot.drive", drive)
    .add_plugin(Physics2dPlugin);
    #[cfg(feature = "dynamic-physics")]
    app.add_plugin(engine::dynamics::DynamicsPlugin::default());
    app.add_system(Stage::Update, show);
    #[cfg(feature = "profiling")]
    frame_budget::install(
        &mut app,
        "dynamics_depot",
        &["depot.drive", "dynamics.step"],
    );
    app.run();
}

#[cfg(all(test, feature = "dynamic-physics"))]
mod tests {
    use super::*;
    #[test]
    fn loaded_scene_accepts_crates_and_keeps_the_driver_kinematic() {
        let mut app = App::new(AppConfig {
            fixed_hz: 60.,
            ..Default::default()
        });
        app.add_plugin(AssetPlugin::default())
            .add_plugin(AtmospherePlugin(weather(true, false)))
            .add_system(Stage::Startup, setup)
            .add_system(Stage::FixedUpdate, drive)
            .add_plugin(Physics2dPlugin)
            .add_plugin(engine::dynamics::DynamicsPlugin::default())
            .add_system(Stage::Update, show);
        app.run_startup_if_needed();
        let frame = std::time::Duration::from_secs_f64(1. / 60.);
        for _ in 0..40 {
            app.tick_frame_with_dt(frame);
        }
        app.resources.get_mut::<Depot>().unwrap().axis = 1.;
        for _ in 0..260 {
            app.tick_frame_with_dt(frame);
        }
        let sim = app
            .resources
            .get::<engine::dynamics::DynamicsWorld>()
            .unwrap();
        let depot = app.resources.get::<Depot>().unwrap();
        assert!(
            app.resources
                .get::<engine::dynamics::DynamicsIssues>()
                .unwrap()
                .0
                .is_empty()
        );
        assert_eq!(
            sim.state("forklift").unwrap().position[0],
            app.world
                .get::<&Transform>(depot.forklift)
                .unwrap()
                .position
                .x
        );
        assert!(sim.state("forklift").unwrap().position[0] > 290.);
        assert!(
            !depot.delivered.is_empty(),
            "scale was clear for the entire delivery"
        );
    }
}
