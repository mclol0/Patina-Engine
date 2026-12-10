use super::*;
use engine_ai::preview::{TownReplay, TownRole};

fn action(sample: &Value) -> &Value {
    &sample["frame"]["recent"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()["last_action"]
}

#[test]
fn replay_uses_the_authored_studio_definition_and_captures_edits_at_one_revision() {
    let temp = tempfile::tempdir().unwrap();
    let mut studio = StudioState::new_with_sample();
    studio.doc = initial();
    let entity = SceneEntityId(u64::MAX - 1);
    studio
        .doc
        .save_to_path(&temp.path().join("map.scene.json"))
        .unwrap();
    let mut client = Client::with_permissions(temp.path(), true, true);
    let guard: Value =
        serde_json::from_str(include_str!("../../../../testdata/brains/guard.brain.json")).unwrap();
    studio
        .set_entity_property(entity, "engine.brain", "definition", guard.clone(), None)
        .unwrap();
    let definition =
        studio.resolve_effective_components(entity).unwrap()["engine.brain"]["definition"].clone();
    let mut studio_preview = TownReplay::new(
        TownRole::Guard,
        Some(serde_json::from_value(definition).unwrap()),
    )
    .unwrap();
    let id = entity.0.to_string();
    let query = json!({"role":"guard","ticks":225,"entity":id});
    let edit = |revision: u32, brain: &Value, dry_run: bool| {
        json!({
            "label":"Edit guard decision","expected_revision":revision.to_string(),"dry_run":dry_run,
            "edits":[{"op":"component.set","entity":id,"component":"engine.brain","field":"definition","value":brain}]
        })
    };
    client.call("transaction_apply", edit(0, &guard, true), true);
    assert_eq!(
        client.call("ai_simulate", query.clone(), false)["code"],
        "ai_preview_error"
    );
    client.call("transaction_apply", edit(0, &guard, false), true);
    let report = client.call("ai_simulate", query.clone(), true);
    assert_eq!(report["scene_revision"], "1");
    assert_eq!(report["scene_entity"], id);
    assert_eq!(
        report["sample"],
        serde_json::to_value(studio_preview.seek(225).unwrap()).unwrap()
    );
    assert_eq!(action(&report["sample"]), "chase");
    assert!(report["activity"]["moving_ticks"].as_u64().unwrap() > 0);
    assert!(report["activity"]["rain_ticks"].as_u64().unwrap() > 0);
    let explain = |tick: u32| json!({"run_id":report["run_id"],"tick":tick});
    let before = client.call("ai_explain", explain(90), true)["sample"].clone();
    assert_eq!(
        before,
        serde_json::to_value(studio_preview.seek(90).unwrap()).unwrap()
    );
    assert_eq!(action(&before), "search");
    assert!(before["frame"]["perception"]["last_seen"].is_object());
    let idle = json!({"root":"stand","nodes":{"stand":{"type":"action","action":"idle"}}});
    client.call("transaction_apply", edit(1, &idle, false), true);
    let other = client.call("ai_simulate", query.clone(), true);
    assert_eq!(other["scene_revision"], "2");
    assert_eq!(other["activity"]["action_ticks"]["idle"], 225);
    assert_eq!(other["activity"]["moving_ticks"], 0);
    assert_eq!(action(&other["sample"]), "idle");
    assert_eq!(
        client.call("ai_explain", explain(26), true)["sample"],
        serde_json::to_value(studio_preview.seek(26).unwrap()).unwrap()
    );
    let immutable = client.call("ai_explain", explain(90), true);
    assert_eq!(immutable["scene_revision"], "1");
    assert_eq!(immutable["sample"], before);
    client.call("undo", revision(2), true);
    assert_eq!(
        client.call("ai_simulate", query, true)["sample"],
        report["sample"]
    );
}

#[test]
fn preview_permissions_roles_bounds_and_capture_eviction() {
    let tmp = tempfile::tempdir().unwrap();
    initial()
        .save_to_path(&tmp.path().join("map.scene.json"))
        .unwrap();
    let mut c = Client::new(tmp.path(), false);
    let tools = c.rpc("tools/list", json!({}));
    assert!(
        tools["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "ai_simulate" && t["annotations"]["readOnlyHint"] == true)
    );
    let request = json!({"role":"resident","ticks":210});
    let resident = c.call("ai_simulate", request, true);
    assert_eq!(action(&resident["sample"]), "shelter");
    assert!(resident["scene_entity"].is_null());
    assert_eq!(resident["sample"]["frame"]["entity"], "2");
    assert_eq!(
        c.call(
            "ai_explain",
            json!({"run_id":resident["run_id"],"tick":211}),
            false
        )["code"],
        "invalid_tick"
    );
    assert_eq!(
        c.call("ai_simulate", json!({"role":"guard","ticks":3601}), false)["code"],
        "invalid_tick"
    );
    assert_eq!(
        c.call(
            "ai_simulate",
            json!({"role":"resident","ticks":1,"entity":"42"}),
            false
        )["code"],
        "ai_preview_error"
    );
    let schedules = c.call(
        "ai_simulate",
        json!({"role":"resident","ticks":3600,"report":"schedules"}),
        true,
    );
    let shifts = schedules["report"]["schedule_ticks"].as_object().unwrap();
    assert_eq!(
        shifts.values().map(|v| v.as_u64().unwrap()).sum::<u64>(),
        3600
    );
    assert!(shifts.contains_key("market") && shifts.contains_key("home"));
    let events = c.call(
        "ai_simulate",
        json!({"role":"resident","ticks":210,"report":"events"}),
        true,
    );
    assert_eq!(events["report"]["events"][1]["tick"], 210);
    assert_eq!(events["report"]["events"][1]["action"], "shelter");
    let stuck = c.call(
        "ai_simulate",
        json!({"role":"resident","ticks":210,"report":"stuck"}),
        true,
    );
    assert_eq!(stuck["report"]["episodes"], 0);
    assert_eq!(c.call("history_list", json!({}), true)["undo_count"], 0);
    for _ in 0..8 {
        c.call("ai_simulate", json!({"role":"guard","ticks":1}), true);
    }
    assert_eq!(
        c.call(
            "ai_explain",
            json!({"run_id":resident["run_id"],"tick":1}),
            false
        )["code"],
        "run_not_found"
    );
}

#[test]
fn project_prefab_brain_previews_with_the_same_inheritance_and_overrides_as_studio() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("Prefabs").join("Town");
    fs::create_dir_all(&folder).unwrap();
    let guard: Value =
        serde_json::from_str(include_str!("../../../../testdata/brains/guard.brain.json")).unwrap();
    let prefab = engine_scene::PrefabDocument::new("npc.guard", "Patroller", "NPC")
        .with_component("engine.brain", json!({"definition":guard}));
    prefab
        .save_to_path(&folder.join("guard.prefab.json"))
        .unwrap();
    let mut studio = StudioState::new_with_sample();
    studio.doc = initial();
    let id = SceneEntityId(u64::MAX - 1);
    studio.doc.entities.get_mut(&id).unwrap().prefab = Some("npc.guard".into());
    studio
        .doc
        .save_to_path(&temp.path().join("map.scene.json"))
        .unwrap();
    assert!(studio.prefabs.load_project_prefabs(temp.path()).is_empty());
    let value =
        studio.resolve_effective_components(id).unwrap()["engine.brain"]["definition"].clone();
    let mut preview = TownReplay::new(
        TownRole::Guard,
        Some(serde_json::from_value(value).unwrap()),
    )
    .unwrap();
    let mut client = Client::new(temp.path(), true);
    let query = json!({"role":"guard","entity":id.0.to_string(),"ticks":26});
    let inherited = client.call("ai_simulate", query.clone(), true);
    assert_eq!(
        inherited["sample"],
        serde_json::to_value(preview.seek(26).unwrap()).unwrap()
    );
    let idle = json!({"root":"wait","nodes":{"wait":{"type":"action","action":"idle"}}});
    client.call("transaction_apply",batch(json!([{"op":"component.set","entity":id.0.to_string(),"component":"engine.brain","field":"definition","value":idle}])),true);
    assert_eq!(
        action(&client.call("ai_simulate", query.clone(), true)["sample"]),
        "idle"
    );
    client.call("undo", revision(1), true);
    assert_eq!(
        client.call("ai_simulate", query, true)["sample"],
        inherited["sample"]
    );
}
