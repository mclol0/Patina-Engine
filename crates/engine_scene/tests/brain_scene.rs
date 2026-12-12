#![cfg(feature = "ai")]
use engine_ai::{ActionRegistry, AiPlugin, BrainState, Observer, Status};
use engine_core::{App, AppConfig};
use engine_scene::{ComponentRegistry, EntityRecord, PrefabRegistry, SceneDocument};
use serde_json::{Value, json};
#[test]
fn authored_npcs_activate_atomically_and_keep_runtime_memory_when_reentered() {
    let mut doc = SceneDocument::new_template("Day market", 16);
    let def: Value =
        serde_json::from_str(include_str!("../../../testdata/brains/resident.brain.json")).unwrap();
    let a = doc.allocate_entity_id();
    let b = doc.allocate_entity_id();
    for id in [a, b] {
        doc.entities.insert(
            id,
            EntityRecord {
                extra: Default::default(),
                id,
                prefab: None,
                components: [
                    ("engine.transform".into(), json!({"xy":[2,3]})),
                    ("engine.brain".into(), json!({"definition":def})),
                ]
                .into(),
            },
        );
    }
    let mut app = App::new(AppConfig::default());
    app.add_plugin(AiPlugin);
    let map = doc
        .instantiate(
            &mut app.world,
            &ComponentRegistry::with_engine_defaults(),
            &PrefabRegistry::default(),
        )
        .unwrap();
    let mut actions = ActionRegistry::default();
    let identity = |id: engine_scene::SceneEntityId| Observer {
        id: id.0,
        facing: [1, 0],
    };
    assert!(
        map.activate_brains(&mut app.world, &actions, identity)
            .is_err()
    );
    for id in ["shelter", "home", "market"] {
        actions.register(id, |_| Status::Running).unwrap();
    }
    assert!(
        map.activate_brains(&mut app.world, &actions, |_| Observer {
            id: u64::MAX,
            facing: [1, 0]
        })
        .is_err()
    );
    assert_eq!(app.world.query::<&BrainState>().iter().count(), 0);
    assert_eq!(
        map.activate_brains(&mut app.world, &actions, identity)
            .unwrap(),
        2
    );
    app.tick_frame_with_dt(std::time::Duration::from_nanos(16_666_667));
    assert_eq!(
        map.activate_brains(&mut app.world, &actions, identity)
            .unwrap(),
        0
    );
    let live = app
        .world
        .get::<&BrainState>(map.scene_to_ecs[&a])
        .unwrap()
        .inspect()
        .unwrap();
    assert_eq!(live.entity, a.0);
    assert_eq!(live.recent.len(), 1);
    assert_eq!(live.recent[0].status, Status::Running);
}
