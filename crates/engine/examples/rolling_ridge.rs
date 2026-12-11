#![forbid(unsafe_code)]
//! Playable 2D Spline Terrain Demo (`rolling_ridge`): smooth Catmull-Rom hillside fill mesh,
//! grassy top-edge cap ribbon, deterministic surface-height traversal, and live crest sculpting.
//!
//! - Hold **ArrowRight / ArrowLeft** (or **D / A**) to roll the amber rover smoothly across the
//!   spline contour up to the ridge crest (clamped safely on the ridge).
//! - Press **Space** to raise or lower the central spline control point live (`-18` <-> `-46`),
//!   rebuilding the soil fill mesh, grassy cap ribbon, and rover support surface immediately.
//!
//! Runs natively and on `wasm32-unknown-unknown` (WebGPU primary, WebGL2 fallback).

use engine::assets::ImageAsset;
use engine::glam::{UVec2, Vec2};
use engine::prelude::*;
use engine::render::{Camera2d, RenderPlugin, SplineTerrain2dPlugin, Sprite};

const SIZE: UVec2 = UVec2::new(320, 180);
const TERRAIN_ROOT: Vec2 = Vec2::new(160.0, 120.0);
const ROVER_START_X: f32 = 90.0;
const ROVER_MIN_X: f32 = 52.0;
const ROVER_MAX_X: f32 = 160.0;
const ROVER_SPEED: f32 = 1.6;
const ROVER_CLEARANCE: f32 = 10.0;

struct RidgeTerrain {
    raised: bool,
}

struct RidgeRover {
    x: f32,
}

#[derive(Default)]
struct PendingInput {
    toggle_crest: bool,
}

fn setup(world: &mut World, res: &mut Resources) {
    let assets = res.get_mut::<AssetServer>().unwrap();
    let rover_tex = assets.insert(ImageAsset::solid(12, 10, [248, 178, 56, 255]));
    let flag_tex = assets.insert(ImageAsset::solid(4, 16, [232, 92, 114, 255]));

    world.spawn((Camera2d::new(SIZE.as_vec2() * 0.5),));

    let terrain = SplineTerrain2dConfig::sample_hill();
    let eval = terrain.evaluate(TERRAIN_ROOT);
    let start_y = eval.sample_surface_y(ROVER_START_X).unwrap_or(120.0);
    let crest_y = eval.sample_surface_y(ROVER_MAX_X).unwrap_or(102.0);

    world.spawn((
        RidgeTerrain { raised: false },
        terrain,
        Transform::from_xy(TERRAIN_ROOT.x, TERRAIN_ROOT.y),
    ));
    world.spawn((
        Sprite::new(flag_tex).with_pivot(Vec2::new(2.0, 16.0)),
        Transform::from_xy(ROVER_MAX_X + 26.0, crest_y),
        RenderLayer::GROUND,
    ));
    world.spawn((
        RidgeRover { x: ROVER_START_X },
        Sprite::new(rover_tex).with_pivot(Vec2::new(6.0, 10.0)),
        Transform::from_xy(ROVER_START_X, start_y - ROVER_CLEARANCE),
        RenderLayer::OVERHEAD,
    ));
    res.insert(PendingInput::default());
}

/// Latch per-frame edge presses once in `PreUpdate` (after `InputPlugin`) so fast 0-tick frames
/// never drop Space and slow multi-tick software WebGPU frames never double-toggle the crest.
fn latch_input(_: &mut World, res: &mut Resources) {
    let pressed = res
        .get::<InputState>()
        .unwrap()
        .key_just_pressed(KeyCode::Space);
    res.get_mut::<PendingInput>().unwrap().toggle_crest |= pressed;
}

fn control(world: &mut World, res: &mut Resources) {
    let dx = {
        let input = res.get::<InputState>().unwrap();
        f32::from(input.key_pressed(KeyCode::ArrowRight) || input.key_pressed(KeyCode::KeyD))
            - f32::from(input.key_pressed(KeyCode::ArrowLeft) || input.key_pressed(KeyCode::KeyA))
    };
    let toggle_crest = std::mem::take(&mut res.get_mut::<PendingInput>().unwrap().toggle_crest);

    let mut evaluated = None;
    for (ridge, terrain) in world
        .query::<(&mut RidgeTerrain, &mut SplineTerrain2dConfig)>()
        .iter()
    {
        if toggle_crest {
            ridge.raised = !ridge.raised;
            if let Some(crest) = terrain.points.get_mut(2) {
                crest.position[1] = if ridge.raised { -46.0 } else { -18.0 };
            }
        }
        evaluated = Some(terrain.evaluate(TERRAIN_ROOT));
    }

    if let Some(eval) = evaluated {
        for (rover, tf) in world.query::<(&mut RidgeRover, &mut Transform)>().iter() {
            rover.x = (rover.x + dx * ROVER_SPEED).clamp(ROVER_MIN_X, ROVER_MAX_X);
            let surface_y = eval.sample_surface_y(rover.x).unwrap_or(TERRAIN_ROOT.y);
            tf.position.x = rover.x;
            tf.position.y = surface_y - ROVER_CLEARANCE;
        }
    }
}

fn main() {
    let mut app = App::new(AppConfig {
        title: "Patina — 2D Spline Terrain Ridge".into(),
        viewport: ViewportConfig {
            internal_size: SIZE,
            clear_color: Color::from_rgba8(20, 28, 40, 255),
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
    .add_plugin(SplineTerrain2dPlugin)
    .add_system(Stage::Startup, setup)
    .add_system(Stage::PreUpdate, latch_input)
    .add_system(Stage::FixedUpdate, control);
    app.run();
}
