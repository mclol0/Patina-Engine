#![forbid(unsafe_code)]
//! Playable Layered PSD Import Atelier (`psd_atelier`): decodes a PackBits-RLE multi-layer
//! Adobe `.psd` (folder groups, Multiply blend shading, hidden guide layer), renders both a
//! live-composited sprite (`Layout::Images`) and per-layer frame extraction (`Layout::PsdLayers`).
//!
//! - Press **Space** to toggle the `Armor/Helmet` layer on/off on the left composited sprite.
//! - Press **G** to toggle hidden layers (`GuideGrid`) on/off on the left composited sprite.
//! - Press **ArrowRight / ArrowLeft** to switch the right `Layout::PsdLayers` sprite between
//!   the extracted `Body` layer clip and the extracted `Armor/Helmet` layer clip.
//!
//! Runs natively and on `wasm32-unknown-unknown` (WebGPU primary, WebGL2 fallback).

use engine::glam::{UVec2, Vec2};
use engine::prelude::*;
use engine::render::{Camera2d, RenderPlugin, Sprite};
use engine::sprite::{
    AnimationPlayer, SpriteAnimationPlugin,
    import::{
        PsdBlendMode, PsdDocument, PsdSourceOptions, PsdWriteEntry, Recipe, cook, decode_psd,
        encode_psd_rgba8,
    },
    png_import::build_animation_set,
};

const SIZE: UVec2 = UVec2::new(320, 180);

struct AtelierState {
    psd: PsdDocument,
    show_helmet: bool,
    include_hidden: bool,
    right_helmet_clip: bool,
    pending_toggle_helmet: bool,
    pending_toggle_hidden: bool,
    pending_to_helmet: bool,
    pending_to_body: bool,
}

struct CompositePreview;
struct LayerFramesPreview;

fn build_sample_psd() -> Vec<u8> {
    let solid = |rgba: [u8; 4], w: usize, h: usize| -> Vec<u8> {
        let mut out = Vec::with_capacity(w * h * 4);
        for _ in 0..(w * h) {
            out.extend_from_slice(&rgba);
        }
        out
    };
    let body = solid([210, 72, 64, 255], 48, 48);
    let shade = solid([128, 128, 128, 255], 24, 24);
    let helmet = solid([52, 188, 240, 255], 32, 16);
    let guide = solid([240, 48, 224, 255], 48, 48);
    encode_psd_rgba8(
        48,
        48,
        &[
            PsdWriteEntry::Pixel {
                name: "Body",
                left: 0,
                top: 0,
                width: 48,
                height: 48,
                opacity: 255,
                visible: true,
                blend: PsdBlendMode::Normal,
                rgba8: &body,
            },
            PsdWriteEntry::GroupEnd,
            PsdWriteEntry::Pixel {
                name: "Shading",
                left: 0,
                top: 24,
                width: 24,
                height: 24,
                opacity: 255,
                visible: true,
                blend: PsdBlendMode::Multiply,
                rgba8: &shade,
            },
            PsdWriteEntry::Pixel {
                name: "Helmet",
                left: 8,
                top: 2,
                width: 32,
                height: 16,
                opacity: 255,
                visible: true,
                blend: PsdBlendMode::Normal,
                rgba8: &helmet,
            },
            PsdWriteEntry::GroupHeader {
                name: "Armor",
                visible: true,
                opacity: 255,
            },
            PsdWriteEntry::Pixel {
                name: "GuideGrid",
                left: 0,
                top: 0,
                width: 48,
                height: 48,
                opacity: 255,
                visible: false,
                blend: PsdBlendMode::Normal,
                rgba8: &guide,
            },
        ],
        true,
    )
    .expect("encode sample PackBits RLE PSD")
}

fn composite_options(show_helmet: bool, include_hidden: bool) -> PsdSourceOptions {
    if include_hidden {
        PsdSourceOptions {
            include_hidden: true,
            layers: Vec::new(),
        }
    } else if show_helmet {
        PsdSourceOptions::default()
    } else {
        PsdSourceOptions {
            include_hidden: false,
            layers: vec!["Body".into(), "Armor/Shading".into()],
        }
    }
}

fn setup(world: &mut World, res: &mut Resources) {
    world.spawn((Camera2d::new(SIZE.as_vec2() * 0.5),));

    let psd_bytes = build_sample_psd();
    let psd = decode_psd(&psd_bytes).expect("decode sample PSD");
    let merged_img = psd
        .composite(&PsdSourceOptions::default())
        .expect("composite initial PSD");

    // Right-hand sprite uses Layout::PsdLayers through the shared recipe compiler + AnimationPlayer.
    let layers_recipe = Recipe::from_json(
        br#"{
            "version": 1,
            "id": "atelier_layers",
            "name": "Atelier Layers",
            "sources": [{"id": "sheet", "path": "sprites/knight.psd"}],
            "layout": {"kind": "psd_layers", "source": "sheet", "include_hidden": false},
            "pivot": [24, 24],
            "clips": [
                {"id": "body_clip", "name": "Body", "frames": [{"frame": "sheet@Body", "duration_ms": 200}]},
                {"id": "helmet_clip", "name": "Helmet", "frames": [{"frame": "sheet@Armor/Helmet", "duration_ms": 200}]}
            ]
        }"#,
    )
    .expect("valid psd_layers recipe");
    let cooked = cook(&layers_recipe, |_| Ok(psd_bytes.clone())).expect("cook psd_layers");

    let assets = res.get_mut::<AssetServer>().unwrap();
    let left_tex = assets.insert(merged_img);
    let anim_set = build_animation_set(cooked, assets);
    let right_tex = anim_set.image.clone();
    let set_handle = assets.insert(anim_set);

    world.spawn((
        CompositePreview,
        Sprite::new(left_tex).with_pivot(Vec2::splat(24.0)),
        Transform::from_xy(96.0, 90.0),
        RenderLayer::GROUND,
    ));
    world.spawn((
        LayerFramesPreview,
        Sprite::new(right_tex).with_pivot(Vec2::splat(24.0)),
        AnimationPlayer::new(set_handle).with_clip("Body"),
        Transform::from_xy(224.0, 90.0),
        RenderLayer::GROUND,
    ));

    res.insert(AtelierState {
        psd,
        show_helmet: true,
        include_hidden: false,
        right_helmet_clip: false,
        pending_toggle_helmet: false,
        pending_toggle_hidden: false,
        pending_to_helmet: false,
        pending_to_body: false,
    });
}

/// Latch per-frame edge inputs once in `PreUpdate` (after `InputPlugin`) so fast 0-tick frames
/// never drop presses and slow multi-tick software WebGPU frames never double-toggle them.
fn latch_input(_: &mut World, res: &mut Resources) {
    let (toggle_helmet, toggle_hidden, to_helmet, to_body) = {
        let input = res.get::<InputState>().unwrap();
        (
            input.key_just_pressed(KeyCode::Space),
            input.key_just_pressed(KeyCode::KeyG),
            input.key_just_pressed(KeyCode::ArrowRight) || input.key_just_pressed(KeyCode::KeyD),
            input.key_just_pressed(KeyCode::ArrowLeft) || input.key_just_pressed(KeyCode::KeyA),
        )
    };
    let state = res.get_mut::<AtelierState>().unwrap();
    state.pending_toggle_helmet |= toggle_helmet;
    state.pending_toggle_hidden |= toggle_hidden;
    state.pending_to_helmet |= to_helmet;
    state.pending_to_body |= to_body;
}

fn control(world: &mut World, res: &mut Resources) {
    let mut recomposite = None;
    let mut switch_clip: Option<&'static str> = None;
    {
        let state = res.get_mut::<AtelierState>().unwrap();
        let toggle_helmet = std::mem::take(&mut state.pending_toggle_helmet);
        let toggle_hidden = std::mem::take(&mut state.pending_toggle_hidden);
        let to_helmet = std::mem::take(&mut state.pending_to_helmet);
        let to_body = std::mem::take(&mut state.pending_to_body);
        if toggle_helmet {
            state.show_helmet = !state.show_helmet;
            recomposite = Some(
                state
                    .psd
                    .composite(&composite_options(state.show_helmet, state.include_hidden))
                    .expect("recomposite PSD"),
            );
        }
        if toggle_hidden {
            state.include_hidden = !state.include_hidden;
            recomposite = Some(
                state
                    .psd
                    .composite(&composite_options(state.show_helmet, state.include_hidden))
                    .expect("recomposite PSD hidden"),
            );
        }
        if to_helmet && !state.right_helmet_clip {
            state.right_helmet_clip = true;
            switch_clip = Some("Helmet");
        } else if to_body && state.right_helmet_clip {
            state.right_helmet_clip = false;
            switch_clip = Some("Body");
        }
    }

    if let Some(img) = recomposite {
        let new_tex = res.get_mut::<AssetServer>().unwrap().insert(img);
        for (_, sprite) in world.query::<(&CompositePreview, &mut Sprite)>().iter() {
            sprite.image = new_tex.clone();
        }
    }
    if let Some(clip) = switch_clip {
        for (_, player) in world
            .query::<(&LayerFramesPreview, &mut AnimationPlayer)>()
            .iter()
        {
            player.play(clip);
        }
    }
}

fn main() {
    let mut app = App::new(AppConfig {
        title: "Patina — Layered PSD Atelier".into(),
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
    .add_plugin(SpriteAnimationPlugin)
    .add_system(Stage::Startup, setup)
    .add_system(Stage::PreUpdate, latch_input)
    .add_system(Stage::FixedUpdate, control);
    app.run();
}
