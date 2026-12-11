#![forbid(unsafe_code)]
//! Playable 2D Skeletal Rigging Workshop: FK bone hierarchy, analytic 2-bone IK arm reach,
//! linear-blend skinned cloak mesh, and live sprite swapping (`lantern` <-> `banner`).
//!
//! - Hold **ArrowUp / ArrowDown / ArrowLeft / ArrowRight** (or WASD) to steer the magenta
//!   2-bone IK target orb; the puppet's shoulder/forearm/hand smoothly solve to touch it.
//! - Press **Space** to swap the puppet's hand slot between the amber **lantern** and emerald
//!   **banner** variants live.
//! - The crimson cloak mesh continuously deforms via 2-bone linear-blend skinning.
//!
//! Runs natively and on `wasm32-unknown-unknown` (WebGPU primary, WebGL2 fallback).

use engine::assets::ImageAsset;
use engine::glam::{UVec2, Vec2};
use engine::prelude::*;
use engine::render::{Camera2d, RenderPlugin, Rig2dPlugin, Sprite};

const SIZE: UVec2 = UVec2::new(320, 180);
const PUPPET_ROOT: Vec2 = Vec2::new(150.0, 124.0);

struct PuppetActor;
struct IkMarker;

#[derive(Default)]
struct PendingInput {
    swap_tool: bool,
}

fn setup(world: &mut World, res: &mut Resources) {
    let assets = res.get_mut::<AssetServer>().unwrap();
    let floor = assets.insert(ImageAsset::solid(220, 12, [44, 58, 72, 255]));
    let marker = assets.insert(ImageAsset::solid(6, 6, [244, 114, 182, 255]));

    world.spawn((Camera2d::new(SIZE.as_vec2() * 0.5),));
    world.spawn((
        Sprite::new(floor).with_pivot(Vec2::new(110.0, 6.0)),
        Transform::from_xy(PUPPET_ROOT.x, PUPPET_ROOT.y + 8.0),
        RenderLayer::GROUND,
    ));

    let rig = Rig2dConfig::sample_puppet();
    let initial_target = Vec2::from_array(rig.ik[0].target);
    world.spawn((
        PuppetActor,
        rig,
        Transform::from_xy(PUPPET_ROOT.x, PUPPET_ROOT.y),
    ));
    world.spawn((
        IkMarker,
        Sprite::new(marker).with_pivot(Vec2::splat(3.0)),
        Transform::from_xy(
            PUPPET_ROOT.x + initial_target.x,
            PUPPET_ROOT.y + initial_target.y,
        ),
        RenderLayer::OVERHEAD,
    ));
    res.insert(PendingInput::default());
}

/// Latch per-frame edge presses once in `PreUpdate` (after `InputPlugin`) so fast 0-tick frames
/// never drop Space and slow multi-tick software WebGPU frames never double-toggle the swap.
fn latch_input(_: &mut World, res: &mut Resources) {
    let pressed = res
        .get::<InputState>()
        .unwrap()
        .key_just_pressed(KeyCode::Space);
    res.get_mut::<PendingInput>().unwrap().swap_tool |= pressed;
}

fn control(world: &mut World, res: &mut Resources) {
    let (dx, dy) = {
        let input = res.get::<InputState>().unwrap();
        (
            f32::from(input.key_pressed(KeyCode::ArrowRight) || input.key_pressed(KeyCode::KeyD))
                - f32::from(
                    input.key_pressed(KeyCode::ArrowLeft) || input.key_pressed(KeyCode::KeyA),
                ),
            f32::from(input.key_pressed(KeyCode::ArrowDown) || input.key_pressed(KeyCode::KeyS))
                - f32::from(
                    input.key_pressed(KeyCode::ArrowUp) || input.key_pressed(KeyCode::KeyW),
                ),
        )
    };
    let swap = std::mem::take(&mut res.get_mut::<PendingInput>().unwrap().swap_tool);

    let mut target_world = None;
    for (_, rig) in world.query::<(&PuppetActor, &mut Rig2dConfig)>().iter() {
        if let Some(ik) = rig.ik.first_mut() {
            ik.target[0] = (ik.target[0] + dx * 1.4).clamp(18.0, 34.0);
            ik.target[1] = (ik.target[1] + dy * 1.4).clamp(-52.0, -28.0);
            target_world = Some(PUPPET_ROOT + Vec2::from_array(ik.target));
        }
        if swap {
            let next = if rig.slots[4].active_variant == "lantern" {
                "banner"
            } else {
                "lantern"
            };
            let _ = rig.set_slot_variant("tool", next);
        }
    }
    if let Some(pos) = target_world {
        for (_, tf) in world.query::<(&IkMarker, &mut Transform)>().iter() {
            tf.position.x = pos.x;
            tf.position.y = pos.y;
        }
    }
}

fn main() {
    let mut app = App::new(AppConfig {
        title: "Patina — 2D Skeletal Rig Workshop".into(),
        viewport: ViewportConfig {
            internal_size: SIZE,
            clear_color: Color::from_rgba8(20, 26, 36, 255),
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
    .add_plugin(Rig2dPlugin)
    .add_system(Stage::Startup, setup)
    .add_system(Stage::PreUpdate, latch_input)
    .add_system(Stage::FixedUpdate, control);
    app.run();
}
