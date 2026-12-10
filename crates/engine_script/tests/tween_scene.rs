//! The visual gatehouse example uses these same authored scene/script files.
use engine_core::{Transform, World};
use engine_scene::{
    ComponentRegistry, PrefabRegistry, SceneDocument, SceneEntityId, tween::SceneTweens,
};
use engine_script::{
    BehaviorRegistry, InteractionIntent, PatinaBehavior, ScriptRuntime, compile_pscript,
    patina_behavior_descriptor, tween,
};

const SCENE: &str = include_str!("../../../testdata/tweens/gatehouse.scene.json");
const SCRIPT: &str = include_str!("../../../testdata/tweens/behaviors/gate.pscript");

fn replay() -> u64 {
    let doc = SceneDocument::from_json(SCENE).unwrap();
    let mut registry = ComponentRegistry::with_engine_defaults();
    registry.register(patina_behavior_descriptor());
    let mut world = World::new();
    let map = doc
        .instantiate(&mut world, &registry, &PrefabRegistry::new())
        .unwrap();
    let door = map.scene_to_ecs[&SceneEntityId(1)];
    let asset = world.get::<&PatinaBehavior>(door).unwrap().asset.clone();
    let compiled = compile_pscript(&asset, SCRIPT, &BehaviorRegistry::with_patina_defaults());
    assert!(compiled.is_ok(), "{:?}", compiled.diagnostics);
    let mut scripts = ScriptRuntime::new();
    scripts.register_behavior(compiled.artifact.unwrap());
    scripts
        .spawn_instance(1, &asset, Default::default())
        .unwrap();
    scripts.register_session("local", 9);
    let intent = [InteractionIntent {
        session: "local".to_owned(),
        sequence: 1,
        target: 1,
    }];
    let mut plays = SceneTweens::default();
    let mut digest = 0xcbf29ce484222325u64;
    for tick in 0..=40 {
        let commands = scripts.step_tick(tick, if tick == 1 { &intent } else { &[] }, None);
        assert!(commands.diagnostics.is_empty());
        assert_eq!(commands.commands.len(), usize::from(tick == 1));
        let result = tween::step(&commands, &mut plays, &registry, &map, &mut world);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(result.completed.len(), usize::from(tick == 33));
        if tick == 33 {
            assert_eq!(result.completed[0].1, "open");
        }
        let positions: [_; 3] = [1, 2, 3].map(|id| {
            world
                .get::<&Transform>(map.scene_to_ecs[&SceneEntityId(id)])
                .unwrap()
                .position
                .truncate()
                .to_array()
        });
        match tick {
            0 | 1 => assert_eq!(positions, [[67., 30.], [-36., 6.], [117., 27.]]),
            7 => assert_eq!(positions[1], [-36., 6.]),
            9 => assert_eq!(positions[2], [121., 29.]),
            17 => assert_eq!(positions[0], [67., 15.]),
            33..=40 => assert_eq!(positions, [[67., 0.], [6., 6.], [117., 27.]]),
            _ => {}
        }
        for byte in positions.into_iter().flatten().flat_map(f32::to_le_bytes) {
            digest = (digest ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
    }
    assert_eq!(doc, SceneDocument::from_json(SCENE).unwrap());
    digest
}

#[test]
fn gatehouse_same_input_same_state_on_native_and_wasi() {
    let digest = replay();
    assert_eq!(digest, replay());
    assert_eq!(digest, 0xf0dddd9364e50ff1);
}
