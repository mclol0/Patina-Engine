//! Drive a courier's imported sprite through a named fixed-tick animation controller.
use engine::{
    glam::UVec2,
    prelude::*,
    render::{Camera2d, RenderPlugin, Sprite},
    scene_sdk::{ComponentRegistry, PrefabRegistry, SceneDocument, SceneEntityId},
    sprite::{
        AnimationEventKind, SpriteAnimationEvent, SpriteAnimationPlugin,
        animator::{Instance, Value},
    },
};
#[path = "common/pixel_canvas.rs"]
mod pixel_canvas;
#[path = "common/pixel_glyphs.rs"]
mod pixel_glyphs;
use pixel_canvas::PixelCanvas;

const SIZE: UVec2 = UVec2::new(288, 164);
struct Game {
    actor: Entity,
    axis: i32,
    wave: bool,
    steps: u64,
    flags: u64,
    hud: Handle<ImageAsset>,
    shown: String,
    reader: engine::core::EventReader<SpriteAnimationEvent>,
}
fn yard() -> ImageAsset {
    let mut c = PixelCanvas::new(288, 164, [129, 172, 182, 255]);
    c.rect(0, 65, 288, 41, [168, 187, 173]);
    for (x, y, w) in [
        (0, 80, 38),
        (26, 71, 28),
        (47, 86, 57),
        (110, 75, 31),
        (133, 68, 47),
        (170, 87, 43),
        (221, 73, 53),
        (263, 85, 36),
    ] {
        c.rect(x, y, w, 108 - y, [85, 115, 117]);
        for col in (x + 4..x + w - 2).step_by(7) {
            c.rect(col, y + 4, 3, 4, [143, 156, 138]);
        }
    }
    c.rect(0, 112, 288, 20, [129, 111, 89]);
    c.rect(0, 113, 288, 3, [218, 185, 133]);
    for x in (0..288).step_by(14) {
        c.rect(x, 117, 1, 15, [100, 92, 80]);
    }
    for x in [23, 256] {
        c.rect(x, 84, 3, 28, [76, 81, 73]);
        c.rect(x - 2, 81, 7, 6, [55, 71, 67]);
        c.rect(x, 82, 3, 3, [239, 207, 145]);
    }
    c.rect(0, 0, 288, 34, [34, 49, 54]);
    c.text(10, 8, "Signal yard", 2, [244, 226, 190]);
    c.rect(0, 132, 288, 32, [34, 49, 54]);
    c.text(
        10,
        150,
        "Arrows  Walk      Space  Raise flag",
        1,
        [213, 217, 194],
    );
    c.0
}
fn hud(text: &str) -> ImageAsset {
    let mut c = PixelCanvas::new(288, 13, [34, 49, 54, 255]);
    c.text(10, 2, text, 1, [170, 208, 194]);
    c.0
}
fn setup(world: &mut World, res: &mut Resources) {
    let doc = SceneDocument::from_json(include_str!(
        "../../../testdata/animator/courier.scene.json"
    ))
    .unwrap();
    let live = doc
        .instantiate(
            world,
            &ComponentRegistry::with_engine_defaults(),
            &PrefabRegistry::default(),
        )
        .unwrap();
    let actor = live.scene_to_ecs[&SceneEntityId(1)];
    world.insert_one(actor, RenderLayer::ACTORS).unwrap();
    let assets = res.get_mut::<AssetServer>().unwrap();
    world.spawn((
        Sprite::new(assets.insert(yard())),
        Transform::default(),
        RenderLayer::PARALLAX_BG,
    ));
    let hud = assets.insert(hud("Opening sprite"));
    world.spawn((
        Sprite::new(hud.clone()),
        Transform::from_xy(0., 135.),
        RenderLayer::OVERHEAD,
    ));
    world.spawn((Camera2d::new(SIZE.as_vec2() * 0.5),));
    res.insert(Game {
        actor,
        axis: 0,
        wave: false,
        steps: 0,
        flags: 0,
        hud,
        shown: String::new(),
        reader: Default::default(),
    });
}
fn input(_: &mut World, res: &mut Resources) {
    let keys = res.get::<InputState>().unwrap();
    let axis = i32::from(keys.key_pressed(KeyCode::ArrowRight))
        - i32::from(keys.key_pressed(KeyCode::ArrowLeft));
    let wave = keys.key_just_pressed(KeyCode::Space);
    let g = res.get_mut::<Game>().unwrap();
    g.axis = axis;
    g.wave |= wave;
}
fn drive(world: &mut World, res: &mut Resources) {
    let g = res.get_mut::<Game>().unwrap();
    if let Ok(mut s) = world.get::<&mut Instance>(g.actor) {
        s.set("moving", Value::Bool(g.axis != 0)).unwrap();
        if g.wave {
            s.trigger("wave").unwrap();
            g.wave = false;
        }
    }
    if let Ok(mut t) = world.get::<&mut Transform>(g.actor) {
        t.position.x = (t.position.x + g.axis as f32 * 0.75).clamp(12., 274.);
    }
}
fn present(world: &mut World, res: &mut Resources) {
    let mut g = res.remove::<Game>().unwrap();
    for e in g.reader.read(
        res.get::<engine::core::Events<SpriteAnimationEvent>>()
            .unwrap(),
    ) {
        if e.entity == g.actor
            && let AnimationEventKind::FrameEntered { events, .. } = &e.event.kind
        {
            for name in events {
                match name.as_str() {
                    "step" => g.steps += 1,
                    "flag_up" => g.flags += 1,
                    _ => {}
                }
            }
        }
    }
    if let Ok(s) = world.get::<&Instance>(g.actor) {
        let line = format!(
            "{}    Steps {}    Signals {}",
            s.snapshot().state,
            g.steps,
            g.flags
        );
        if line != g.shown {
            *res.get_mut::<AssetServer>()
                .unwrap()
                .get_mut(&g.hud)
                .unwrap() = hud(&line);
            g.shown = line;
        }
    }
    res.insert(g);
}
fn main() {
    let mut app = App::new(AppConfig {
        title: "Signal yard".into(),
        fixed_hz: 60.,
        viewport: ViewportConfig {
            internal_size: SIZE,
            ..Default::default()
        },
        ..Default::default()
    });
    let base = if cfg!(target_arch = "wasm32") {
        "assets"
    } else {
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/animator")
    };
    app.add_plugin(PlatformPlugin {
        window: WindowConfig {
            initial_size: SIZE * 2,
            ..Default::default()
        },
    })
    .add_plugin(AssetPlugin {
        base_dir: base.into(),
    })
    .add_plugin(InputPlugin)
    .add_plugin(RenderPlugin::default())
    .add_plugin(SpriteAnimationPlugin)
    .add_system(Stage::Startup, setup)
    .add_system(Stage::PreUpdate, input)
    .add_system(Stage::FixedPreUpdate, drive)
    .add_system(Stage::Update, present);
    app.run();
}
