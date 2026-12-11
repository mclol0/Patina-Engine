#![forbid(unsafe_code)]
//! Playable 2D SortingGroup and SpriteMask showcase.
//!
//! - Left side: an atomic multi-part `SortingGroup` (cape + body + golden crown) standing by a
//!   teal stone pillar. Press **ArrowDown** / **ArrowUp** (or **S** / **W**) to walk the group
//!   root across the pillar's Y line: all three parts flip behind or in front of the pillar
//!   together without ever splitting.
//! - Right side: a hardware stencil `SpriteMask` keyhole (channel `0`, `alpha_cutoff = 0.5`)
//!   revealing a crimson treasure sprite (`VisibleInsideMask`) while clipping a cobalt wall
//!   (`VisibleOutsideMask`), plus an overlapping channel `1` indexed mask revealing an emerald
//!   lantern (`VisibleInsideMask(1)`). Press **ArrowRight** / **ArrowLeft** (or **D** / **A**)
//!   to slide the channel-0 keyhole mask live.
//!
//! Runs natively and on `wasm32-unknown-unknown` (WebGPU primary, WebGL2 fallback).

use engine::assets::{ImageAsset, PaletteAsset};
use engine::glam::{UVec2, Vec2};
use engine::prelude::*;
use engine::render::{Camera2d, RenderPlugin, Sprite};

const SIZE: UVec2 = UVec2::new(320, 180);

struct GroupRoot;
struct SlidingMask;

fn diamond_mask_image() -> ImageAsset {
    // 48x48 mask with:
    // - solid diamond interior (alpha = 255 > 0.5)
    // - soft fringe (alpha = 96 <= 0.5, must be rejected by alpha_cutoff = 0.5)
    // - transparent corners (alpha = 0)
    let w = 48u32;
    let mut rgba8 = vec![0u8; (w * w * 4) as usize];
    for y in 0..w {
        for x in 0..w {
            let dx = (x as i32 - 24).abs();
            let dy = (y as i32 - 24).abs();
            let dist = dx + dy;
            let a = if dist <= 16 {
                255
            } else if dist <= 22 {
                96
            } else {
                0
            };
            let i = ((y * w + x) * 4) as usize;
            rgba8[i..i + 4].copy_from_slice(&[255, 255, 255, a]);
        }
    }
    ImageAsset {
        width: w,
        height: w,
        rgba8,
    }
}

fn indexed_lantern_mask() -> (ImageAsset, PaletteAsset) {
    let w = 24u32;
    let mut rgba8 = vec![0u8; (w * w * 4) as usize];
    for y in 0..w {
        for x in 0..w {
            let slot = if (4..20).contains(&x) && (4..20).contains(&y) {
                1u8
            } else {
                0u8
            };
            let i = ((y * w + x) * 4) as usize;
            rgba8[i] = slot;
            rgba8[i + 3] = 255;
        }
    }
    (
        ImageAsset {
            width: w,
            height: w,
            rgba8,
        },
        PaletteAsset {
            colors_per_row: 2,
            row_count: 1,
            rgba8: vec![0, 0, 0, 0, 255, 255, 255, 255],
        },
    )
}

fn setup(world: &mut World, res: &mut Resources) {
    let assets = res.get_mut::<AssetServer>().unwrap();
    let cape_img = assets.insert(ImageAsset::solid(32, 32, [196, 56, 72, 255]));
    let body_img = assets.insert(ImageAsset::solid(24, 24, [232, 168, 84, 255]));
    let crown_img = assets.insert(ImageAsset::solid(24, 24, [248, 224, 64, 255]));
    let pillar_img = assets.insert(ImageAsset::solid(28, 48, [36, 176, 168, 255]));

    let mask0_img = assets.insert(diamond_mask_image());
    let treasure_img = assets.insert(ImageAsset::solid(96, 80, [232, 48, 64, 255]));
    let wall_img = assets.insert(ImageAsset::solid(96, 80, [48, 96, 224, 255]));

    let (lantern_mask_img, lantern_pal) = indexed_lantern_mask();
    let lantern_mask_h = assets.insert(lantern_mask_img);
    let lantern_pal_h = assets.insert(lantern_pal);
    let emerald_img = assets.insert(ImageAsset::solid(24, 24, [48, 224, 108, 255]));

    world.spawn((Camera2d::new(Vec2::new(160.0, 90.0)),));

    // Left scene: Atomic SortingGroup (starts at root y = 78 < pillar y = 84).
    // Even though the crown sits at local +12 (world y = 90 > pillar y = 84), the entire group
    // sorts at root y = 78 behind the pillar until the player walks down past y = 84!
    let root = world.spawn((
        GroupRoot,
        Transform::from_xy(68.0, 78.0),
        GlobalTransform::default(),
        SortingGroup::new(RenderLayer::ACTORS, 0),
    ));
    world.spawn((
        Sprite::new(cape_img),
        Transform::from_xy(-4.0, -8.0),
        GlobalTransform::default(),
        Parent(root),
        YSort {
            z_bias: -1,
            ..Default::default()
        },
    ));
    world.spawn((
        Sprite::new(body_img),
        Transform::from_xy(0.0, 0.0),
        GlobalTransform::default(),
        Parent(root),
        YSort {
            z_bias: 0,
            ..Default::default()
        },
    ));
    world.spawn((
        Sprite::new(crown_img),
        Transform::from_xy(0.0, 12.0),
        GlobalTransform::default(),
        Parent(root),
        YSort {
            z_bias: 1,
            ..Default::default()
        },
    ));
    // Ungrouped teal pillar overlapping x = 68..96, y = 84..132.
    world.spawn((Sprite::new(pillar_img), Transform::from_xy(68.0, 84.0)));

    // Right scene: Channel 0 diamond SpriteMask at (196, 66) -> center at (220, 90).
    world.spawn((
        SlidingMask,
        Sprite::new(mask0_img),
        Transform::from_xy(196.0, 66.0),
        SpriteMask::new(0).with_alpha_cutoff(0.5),
    ));
    // Crimson treasure visible INSIDE channel 0; cobalt wall visible OUTSIDE channel 0.
    world.spawn((
        Sprite::new(treasure_img),
        Transform::from_xy(176.0, 50.0),
        SpriteMaskInteraction::visible_inside(0),
    ));
    world.spawn((
        Sprite::new(wall_img),
        Transform::from_xy(176.0, 50.0),
        SpriteMaskInteraction::visible_outside(0),
    ));

    // Independent channel 1 indexed palette mask at (260, 114) -> interior (264..280, 118..134).
    world.spawn((
        Sprite::indexed(lantern_mask_h, lantern_pal_h, 0),
        Transform::from_xy(260.0, 114.0),
        SpriteMask::new(1).with_alpha_cutoff(0.5),
    ));
    world.spawn((
        Sprite::new(emerald_img),
        Transform::from_xy(260.0, 114.0),
        RenderLayer::OVERHEAD,
        SpriteMaskInteraction::visible_inside(1),
    ));
}

fn control(world: &mut World, res: &mut Resources) {
    let input = res.get::<InputState>().unwrap();
    let dt = res.get::<Time>().unwrap().fixed_delta_secs();
    let dy = (f32::from(input.key_pressed(KeyCode::ArrowDown) || input.key_pressed(KeyCode::KeyS))
        - f32::from(input.key_pressed(KeyCode::ArrowUp) || input.key_pressed(KeyCode::KeyW)))
        * 96.0
        * dt;
    let dx =
        (f32::from(input.key_pressed(KeyCode::ArrowRight) || input.key_pressed(KeyCode::KeyD))
            - f32::from(input.key_pressed(KeyCode::ArrowLeft) || input.key_pressed(KeyCode::KeyA)))
            * 96.0
            * dt;
    if dy != 0.0 {
        for (_, tf) in world.query::<(&GroupRoot, &mut Transform)>().iter() {
            tf.position.y = (tf.position.y + dy).clamp(56.0, 108.0);
        }
    }
    if dx != 0.0 {
        for (_, tf) in world.query::<(&SlidingMask, &mut Transform)>().iter() {
            tf.position.x = (tf.position.x + dx).clamp(168.0, 236.0);
        }
    }
}

fn main() {
    let mut app = App::new(AppConfig {
        title: "Patina Sorting Groups & Sprite Masks".into(),
        viewport: ViewportConfig {
            internal_size: SIZE,
            clear_color: Color::from_rgba8(16, 20, 28, 255),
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
    .add_plugin(AssetPlugin::default())
    .add_plugin(InputPlugin)
    .add_plugin(HierarchyPlugin)
    .add_plugin(RenderPlugin::default())
    .add_system(Stage::Startup, setup)
    .add_system(Stage::FixedUpdate, control);
    app.run();
}
