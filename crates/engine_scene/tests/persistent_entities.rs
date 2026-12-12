#![cfg(feature = "save")]
use engine_core::{Transform, World};
use engine_ecs::Name;
use engine_save::{AreaDelta, EntityChange, SaveArchive, SaveHeader, WorldSnapshot};
use engine_scene::{
    ComponentRegistry, EntityRecord, PrefabDocument, PrefabRegistry, SceneDocument, SceneEntityId,
    persistence::PersistentScene,
};
use serde_json::json;

fn document() -> (SceneDocument, PrefabRegistry) {
    let mut prefabs = PrefabRegistry::new();
    prefabs.register(
        PrefabDocument::new("chest", "Chest", "Props")
            .with_component("engine.name", json!({"value":"Chest"}))
            .with_component("engine.transform", json!({"xy":[8,16]})),
    );
    let mut doc = SceneDocument::new_template("Gatehouse", 16);
    for _ in 1..=3 {
        let id = doc.allocate_entity_id();
        doc.entities.insert(
            id,
            EntityRecord {
                extra: Default::default(),
                id,
                prefab: Some("chest".to_owned()),
                components: Default::default(),
            },
        );
    }
    (doc, prefabs)
}

#[test]
fn normalized_entity_delta_and_archive_have_the_same_digest_on_both_widths() {
    let (doc, prefabs) = document();
    let registry = ComponentRegistry::with_engine_defaults();
    let mut world = World::new();
    let mut scene =
        PersistentScene::instantiate(&doc, None, &mut world, &registry, &prefabs).unwrap();
    assert!(
        scene
            .capture(&world, &registry)
            .unwrap()
            .entities
            .is_empty()
    );
    let changed = scene.bindings()[&SceneEntityId(1)];
    world.get::<&mut Transform>(changed).unwrap().position.x = 47.;
    world.remove_one::<Name>(changed).unwrap();
    world.despawn(scene.bindings()[&SceneEntityId(2)]).unwrap();
    let spawned = world.spawn((Name("Coin".into()),));
    let dynamic = SceneEntityId(u64::MAX - 1);
    scene.adopt(dynamic, spawned, &world).unwrap();
    assert!(scene.adopt(dynamic, spawned, &world).is_err());
    let delta = scene.capture(&world, &registry).unwrap();
    assert_eq!(
        delta.entities.keys().copied().collect::<Vec<_>>(),
        [1, 2, dynamic.0]
    );
    assert_eq!(delta.entities[&2], EntityChange::Removed);
    let EntityChange::Set { components } = &delta.entities[&1] else {
        panic!("moved chest must be stored")
    };
    assert!(!components.contains_key("engine.name"));
    assert_eq!(components["engine.transform"]["xy"], json!([47.0, 16.0]));

    let save = SaveArchive {
        header: SaveHeader {
            game_id: "town".into(),
            game_version: "1".into(),
            schema_version: 1,
            label: "Gatehouse".into(),
            saved_unix_seconds: 0,
        },
        world: WorldSnapshot {
            ticks: 37,
            active_area: "east".into(),
            state: json!({"seed":42}),
            areas: [("west".into(), [("gatehouse".into(), delta.clone())].into())].into(),
        },
        thumbnail: None,
    };
    let bytes = save.encode().unwrap();
    assert_eq!(
        engine_core::digest::sha256_hex(&bytes),
        "62710296165925444e15a44635cc5297047bfd0c458d25a95d82f46031f8d89d"
    );
    let decoded = SaveArchive::decode(&bytes).unwrap();
    // Allocate a different runtime handle before importing the same stable IDs.
    let mut restored = World::new();
    restored.spawn(());
    let scene = PersistentScene::instantiate(
        &doc,
        Some(&decoded.world.areas["west"]["gatehouse"]),
        &mut restored,
        &registry,
        &prefabs,
    )
    .unwrap();
    assert_eq!(
        restored.get::<&Name>(scene.bindings()[&dynamic]).unwrap().0,
        "Coin"
    );
    assert!(!scene.bindings().contains_key(&SceneEntityId(2)));
    assert!(
        restored
            .get::<&Name>(scene.bindings()[&SceneEntityId(1)])
            .is_err()
    );
    assert_eq!(
        restored
            .get::<&Transform>(scene.bindings()[&SceneEntityId(1)])
            .unwrap()
            .position
            .x,
        47.
    );
    assert_eq!(scene.capture(&restored, &registry).unwrap(), delta);
}

#[test]
fn invalid_replacement_rolls_back_source_and_other_replacements() {
    let (doc, prefabs) = document();
    let registry = ComponentRegistry::with_engine_defaults();
    let bad = EntityChange::Set {
        components: [("uninstalled.plugin".into(), json!({}))].into(),
    };
    let good = EntityChange::Set {
        components: [("engine.name".into(), json!({"value":"Freed"}))].into(),
    };
    let delta = AreaDelta {
        entities: [(1, good), (2, bad)].into(),
    };
    let mut world = World::new();
    let existing = world.spawn((Name("Existing".into()),));
    assert!(
        PersistentScene::instantiate(&doc, Some(&delta), &mut world, &registry, &prefabs).is_err()
    );
    assert_eq!(world.len(), 1);
    assert_eq!(world.get::<&Name>(existing).unwrap().0, "Existing");
}
