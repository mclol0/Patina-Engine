//! Run with `cargo run -p engine --example tween_gatehouse`. A scripted lift gate,
//! lantern and retained UI indicator replay every five seconds, on a 20 Hz clock.
//! The same authored assets and input are exercised by engine_script's tween_scene test.
use engine::{
    glam::UVec2,
    prelude::*,
    render::{Camera2d, RenderPlugin, Sprite},
    scene_sdk::{
        ComponentRegistry, InstantiatedScene, PrefabRegistry, SceneDocument, SceneEntityId,
        tween::SceneTweens,
    },
    script::{
        BehaviorRegistry, InteractionIntent, PatinaBehavior, ScriptRuntime, compile_pscript,
        patina_behavior_descriptor, tween,
    },
    ui::{Anchor, Dim, Node, UiId, UiPlugin, UiTheme, UiTree},
};

const SIZE: UVec2 = UVec2::new(160, 90);
const SCENE: &str = include_str!("../../../testdata/tweens/gatehouse.scene.json");
const SCRIPT: &str = include_str!("../../../testdata/tweens/behaviors/gate.pscript");

struct Demo {
    registry: ComponentRegistry,
    scene: InstantiatedScene,
    scripts: ScriptRuntime,
    plays: SceneTweens,
    tick: u64,
    panel: UiId,
    meter: UiId,
}

/// All art uses the same four-tone masonry and brass palette.
fn pixels(width: u32, height: u32, mut color: impl FnMut(u32, u32) -> [u8; 4]) -> ImageAsset {
    let mut rgba8 = Vec::new();
    for y in 0..height {
        for x in 0..width {
            rgba8.extend_from_slice(&color(x, y));
        }
    }
    ImageAsset {
        width,
        height,
        rgba8,
    }
}

const INK: [u8; 4] = [32, 35, 49, 255];
const BRASS: [u8; 4] = [199, 153, 90, 255];
const GOLD: [u8; 4] = [251, 208, 126, 255];

fn wall(x: u32, y: u32) -> [u8; 4] {
    if (65..95).contains(&x) && (26..62).contains(&y) {
        return INK;
    }
    let mortar = y % 8 == 7 || (x + (y / 8 % 2) * 8) % 16 == 15;
    if y >= 62 {
        if y == 62 || mortar {
            [49, 49, 63, 255]
        } else {
            [76, 70, 79, 255]
        }
    } else if mortar {
        [48, 53, 66, 255]
    } else if y.is_multiple_of(8) {
        [92, 98, 108, 255]
    } else {
        [75, 82, 95, 255]
    }
}

fn setup(world: &mut World, res: &mut Resources) {
    let mut registry = ComponentRegistry::with_engine_defaults();
    registry.register(patina_behavior_descriptor());
    let scene = SceneDocument::from_json(SCENE)
        .unwrap()
        .instantiate(world, &registry, &PrefabRegistry::new())
        .unwrap();
    let door = scene.scene_to_ecs[&SceneEntityId(1)];
    let path = world.get::<&PatinaBehavior>(door).unwrap().asset.clone();
    let mut scripts = ScriptRuntime::new();
    scripts.register_behavior(
        compile_pscript(&path, SCRIPT, &BehaviorRegistry::with_patina_defaults())
            .artifact
            .unwrap(),
    );
    scripts
        .spawn_instance(1, &path, Default::default())
        .unwrap();
    scripts.register_session("local", 9);
    let assets = res.get_mut::<AssetServer>().unwrap();
    let backdrop = assets.insert(pixels(SIZE.x, SIZE.y, wall));
    world.spawn((
        Sprite::new(backdrop),
        Transform::from_xy(0., 0.),
        RenderLayer::GROUND,
    ));
    let gate = assets.insert(pixels(26, 32, |x, y| {
        if x == 0 || x == 25 || y == 31 {
            INK
        } else if y == 3 || y == 24 {
            BRASS
        } else if y == 4 || y == 25 || x % 5 == 4 {
            [83, 57, 53, 255]
        } else if x % 5 == 0 {
            [164, 112, 74, 255]
        } else {
            [141, 91, 63, 255]
        }
    }));
    world
        .insert(door, (Sprite::new(gate), RenderLayer::ACTORS))
        .unwrap();
    // The lintel hides the raised gate in the wall pocket.
    let lintel = assets.insert(pixels(34, 30, |x, y| {
        if y == 29 {
            INK
        } else if y == 27 {
            BRASS
        } else {
            wall(x + 63, y)
        }
    }));
    world.spawn((
        Sprite::new(lintel),
        Transform::from_xy(63., 0.),
        RenderLayer::OVERHEAD,
    ));
    let lantern = assets.insert(pixels(9, 12, |x, y| match (x, y) {
        (4, 0..=2) | (0..=8, 3 | 10) | (1 | 7, 4..=9) => BRASS,
        (2..=6, 4..=9) => GOLD,
        (3..=5, 11) => INK,
        _ => [0; 4],
    }));
    world
        .insert(
            scene.scene_to_ecs[&SceneEntityId(3)],
            (Sprite::new(lantern), RenderLayer::ACTORS),
        )
        .unwrap();
    world.spawn((Camera2d::new(SIZE.as_vec2() * 0.5),));

    let mut theme=UiTheme::from_json(r##"{"panels":{"case":{"color":"#222331"},"track":{"color":"#51454b"},"level":{"color":"#fbd07e"}}}"##).unwrap();
    theme.prepare(assets, None);
    res.insert(theme);
    let tree = res.get_mut::<UiTree>().unwrap();
    let panel = tree.add_root(
        Node::panel("case")
            .anchor(Anchor::TopLeft)
            .offset(-36, 6)
            .size(Dim::Px(32), Dim::Px(9)),
    );
    tree.add(
        Some(panel),
        Node::panel("track")
            .offset(2, 2)
            .size(Dim::Px(28), Dim::Px(5)),
    );
    let meter = tree.add(
        Some(panel),
        Node::panel("level")
            .offset(2, 2)
            .size(Dim::Px(1), Dim::Px(5)),
    );
    res.insert(Demo {
        registry,
        scene,
        scripts,
        plays: Default::default(),
        tick: 0,
        panel,
        meter,
    });
}

fn fixed_tick(world: &mut World, res: &mut Resources) {
    let demo = res.get_mut::<Demo>().unwrap();
    demo.tick += 1;
    let interact = [InteractionIntent {
        session: "local".into(),
        sequence: demo.tick,
        target: 1,
    }];
    let input = if demo.tick % 100 == 1 {
        interact.as_slice()
    } else {
        &[]
    };
    let outcome = demo.scripts.step_tick(demo.tick, input, None);
    let result = tween::step(
        &outcome,
        &mut demo.plays,
        &demo.registry,
        &demo.scene,
        world,
    );
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    let transform = |id| {
        world
            .get::<&Transform>(demo.scene.scene_to_ecs[&SceneEntityId(id)])
            .unwrap()
            .position
            .truncate()
    };
    let offset = transform(2).round().as_ivec2();
    // This track spans y=30..0. The meter has exactly 28 drawable pixels.
    let width = ((30. - transform(1).y) / 30. * 28.).round().clamp(0., 28.) as u32;
    let (panel, meter) = (demo.panel, demo.meter);
    let tree = res.get_mut::<UiTree>().unwrap();
    tree.get_mut(panel).unwrap().layout.offset = offset;
    tree.get_mut(meter).unwrap().layout.width = Dim::Px(width);
}

fn main() {
    let mut app = App::new(AppConfig {
        title: "Patina — Gatehouse".into(),
        fixed_hz: 20.,
        viewport: ViewportConfig {
            internal_size: SIZE,
            scaling_mode: ScalingMode::Letterbox,
            ..Default::default()
        },
        ..Default::default()
    });
    app.add_plugin(HierarchyPlugin)
        .add_plugin(PlatformPlugin {
            window: WindowConfig {
                initial_size: SIZE * 5,
                ..Default::default()
            },
        })
        .add_plugin(AssetPlugin::default())
        .add_plugin(InputPlugin)
        .add_plugin(RenderPlugin::default())
        .add_plugin(UiPlugin)
        .add_system(Stage::Startup, setup)
        .add_system(Stage::FixedUpdate, fixed_tick);
    app.run();
}
