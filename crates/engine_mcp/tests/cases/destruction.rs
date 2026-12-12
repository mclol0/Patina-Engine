use super::*;
use engine_scene::destruction::{inspect, preview};

const FOUR: &str = "four_pillars.structure.json";
const ONE: &str = "one_pillar.structure.json";

fn set(rev: u32, entity: &str, edits: &[(&str, Value)], dry_run: bool) -> Value {
    let edits: Vec<_> = edits
        .iter()
        .map(|(field, value)| json!({"op":"component.set","entity":entity,"component":"engine.destructible","field":field,"value":value}))
        .collect();
    json!({"expected_revision":rev.to_string(),"label":"Destructible","dry_run":dry_run,"edits":edits})
}

fn codes(findings: &Value) -> Vec<String> {
    findings
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn destructible_component_and_checks_discover_edit_validate_undo_over_stdio_and_match_studio() {
    let root = tempfile::tempdir().unwrap();
    for (name, raw) in [
        (
            FOUR,
            include_str!("../../../../testdata/destruction/four_pillars.structure.json"),
        ),
        (
            ONE,
            include_str!("../../../../testdata/destruction/one_pillar.structure.json"),
        ),
    ] {
        fs::write(root.path().join(name), raw).unwrap();
    }
    let mut baseline = SceneDocument::new_template("House", 16);
    let house = baseline.allocate_entity_id();
    let crate_id = baseline.allocate_entity_id();
    for id in [house, crate_id] {
        baseline.entities.insert(
            id,
            EntityRecord {
                id,
                prefab: None,
                components: Default::default(),
            },
        );
    }
    let path = root.path().join("map.scene.json");
    baseline.save_to_path(&path).unwrap();
    let h = house.0.to_string();

    // Discover and read without write access: the component by registration, the checks
    // as read tools.
    let mut ro = Client::new(root.path(), false);
    let tools = ro.rpc("tools/list", json!({}));
    assert!(
        tools.to_string().len() < 32768,
        "{}",
        tools.to_string().len()
    );
    let names: Vec<_> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect();
    // One tool for every destruction read keeps tools/list inside its budget.
    assert_eq!(
        names
            .iter()
            .filter(|n| n.starts_with("destruction"))
            .count(),
        1
    );
    assert!(names.contains(&"destruction".to_owned()));
    let docs = ro.call("docs_search", json!({"query":"destruction"}), true);
    assert!(
        docs["matches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["component"] == "engine.destructible"),
        "{docs}"
    );
    let schema = ro.call(
        "schema_describe",
        json!({"component":"engine.destructible"}),
        true,
    );
    let fields = schema["fields"].as_array().unwrap();
    assert_eq!(fields.len(), 4);
    assert!(fields[3]["schema"]["oneOf"].is_array());
    assert!(
        fields[0]["schema"]["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("multiplayer_safe"))
    );
    assert_eq!(
        fields[2]["schema"]["x-patina-asset"],
        "destruction_structure"
    );
    let none = ro.call("destruction", json!({"operation":"validate",}), true);
    assert_eq!(none["ok"], true);
    assert_eq!(none["destructibles"], 0);
    assert_eq!(
        ro.call(
            "destruction",
            json!({"operation":"report","entity":h}),
            false
        )["code"],
        "not_destructible"
    );
    assert_eq!(
        ro.call(
            "destruction",
            json!({"operation":"report","entity":"999999"}),
            false
        )["code"],
        "unknown_entity"
    );
    assert_eq!(
        ro.call(
            "destruction",
            json!({"operation":"validate","entity":"01"}),
            false
        )["code"],
        "invalid_id"
    );
    assert_eq!(
        ro.call(
            "destruction",
            json!({"operation":"validate","scene":"x"}),
            false
        )["code"],
        "invalid_arguments"
    );
    let denied = ro.call(
        "transaction_apply",
        set(0, &h, &[("preset", json!("structural"))], false),
        false,
    );
    assert_eq!(denied["code"], "permission_denied");
    drop(ro);

    let mut c = Client::new(root.path(), true);
    // Invalid values are refused before anything applies.
    c.call(
        "transaction_apply",
        set(0, &h, &[("preset", json!("everything"))], false),
        false,
    );
    c.call(
        "transaction_apply",
        set(
            0,
            &h,
            &[("structure", json!("../outside.structure.json"))],
            false,
        ),
        false,
    );
    // A dry run changes nothing.
    let make = [("preset", json!("structural")), ("structure", json!(FOUR))];
    assert_eq!(
        c.call("transaction_apply", set(0, &h, &make, true), true)["revision"],
        "0"
    );
    assert!(
        c.call("entity_get", json!({"entity":h}), true)["components"]
            .get("engine.destructible")
            .is_none()
    );
    assert_eq!(
        c.call("destruction", json!({"operation":"validate",}), true)["destructibles"],
        0
    );

    // Make it destructible on four pillars: valid, with the support numbers to show for it.
    c.call("transaction_apply", set(0, &h, &make, false), true);
    let got = c.call("entity_get", json!({"entity":h}), true)["components"]["engine.destructible"]
        .clone();
    assert_eq!(got["structure"], FOUR);
    let ok = c.call("destruction", json!({"operation":"validate",}), true);
    assert_eq!(
        (
            ok["ok"].clone(),
            ok["destructibles"].clone(),
            ok["errors"].clone()
        ),
        (json!(true), json!(1), json!(0)),
        "{ok}"
    );
    let report = c.call(
        "destruction",
        json!({"operation":"report","entity":h}),
        true,
    );
    let a = &report["structures"][0]["analysis"];
    assert_eq!(
        (&a["pieces"], &a["anchors"], &a["bonds"], &a["overloaded"]),
        (&json!(6), &json!(1), &json!(8), &json!(0)),
        "{report}"
    );
    assert_eq!(a["unsupported"], json!([]));
    assert_eq!(a["cooked_hash"].as_str().unwrap().len(), 16);
    assert!(a["weak_points"].as_array().unwrap().len() <= 8);
    assert_eq!(a["budgets_3d"]["active_bodies"], 512);
    assert_eq!(a["budgets_3d_weak"]["active_bodies"], 256);

    // One corner pillar does not hold the floor: an authoring error pointing into the file.
    c.call(
        "transaction_apply",
        set(1, &h, &[("structure", json!(ONE))], false),
        true,
    );
    let bad = c.call(
        "destruction",
        json!({"operation":"validate","entity":h}),
        true,
    );
    assert_eq!(bad["ok"], false);
    let f = &bad["findings"][0];
    assert_eq!(f["code"], "destruction.overloaded_at_rest", "{bad}");
    assert_eq!(f["severity"], "error");
    assert_eq!(f["entity"], h);
    assert!(
        f["path"]
            .as_str()
            .unwrap()
            .starts_with("one_pillar.structure.json#")
    );
    assert!(!f["hint"].as_str().unwrap().is_empty());

    // Undo and redo move the check with the scene.
    c.call("undo", revision(2), true);
    assert_eq!(
        c.call("destruction", json!({"operation":"validate",}), true)["ok"],
        true
    );
    c.call("redo", revision(3), true);
    assert_eq!(
        c.call("destruction", json!({"operation":"validate",}), true)["ok"],
        false
    );

    // A missing file and an uncooked destructible are distinct, structured findings.
    c.call(
        "transaction_apply",
        set(4, &h, &[("structure", json!("gone.structure.json"))], false),
        true,
    );
    let missing = c.call("destruction", json!({"operation":"validate",}), true);
    assert_eq!(
        codes(&missing["findings"]),
        ["destruction.structure_missing"]
    );
    assert_eq!(
        missing["findings"][0]["path"],
        format!("scene/entities/{h}/components/engine.destructible/structure")
    );
    c.call(
        "transaction_apply",
        set(5, &h, &[("structure", json!(""))], false),
        true,
    );
    let uncooked = c.call("destruction", json!({"operation":"validate",}), true);
    assert_eq!(codes(&uncooked["findings"]), ["destruction.not_cooked"]);
    assert_eq!(
        (&uncooked["ok"], &uncooked["warnings"]),
        (&json!(true), &json!(1))
    );
    c.call(
        "transaction_apply",
        set(6, &h, &[("structure", json!(FOUR))], false),
        true,
    );
    c.call("scene_save", revision(7), true);
    let committed = SceneDocument::load_from_path(&path).unwrap();
    let mcp_report = c.call("destruction", json!({"operation":"report",}), true);
    // Exported games do not run destruction yet, so export says so instead of dropping it.
    let export = c.call(
        "scene_export",
        json!({"target":"web","expected_revision":"7","dry_run":true}),
        false,
    );
    assert!(
        export["message"]
            .as_str()
            .unwrap()
            .contains("engine.destructible"),
        "{export}"
    );

    // Studio makes the same edits through its inspector path and sees the same report.
    let mut studio = StudioState::new_with_sample();
    studio.doc = baseline;
    studio.files.project_root = Some(root.path().to_owned());
    for (field, value) in make {
        studio
            .set_entity_property(house, "engine.destructible", field, value, None)
            .unwrap();
    }
    assert_eq!(studio.doc, committed);
    let studio_report = inspect(
        studio.files.project_root.as_deref(),
        &studio.doc,
        &studio.registry,
        &studio.prefabs,
        None,
    )
    .unwrap();
    // Compared as the text an agent receives, parsed the same way.
    let studio_text = serde_json::to_value(&studio_report).unwrap().to_string();
    assert_eq!(
        serde_json::from_str::<Value>(&studio_text).unwrap(),
        mcp_report["structures"]
    );
}

#[test]
fn a_recipe_cooks_a_wall_and_a_sledgehammer_preview_makes_a_hole_without_changing_the_scene() {
    let root = tempfile::tempdir().unwrap();
    let mut doc = SceneDocument::new_template("Yard", 16);
    let id = doc.allocate_entity_id();
    doc.entities.insert(
        id,
        EntityRecord {
            id,
            prefab: None,
            components: Default::default(),
        },
    );
    doc.save_to_path(&root.path().join("map.scene.json"))
        .unwrap();
    let e = id.0.to_string();
    let wall = json!({"shape":"brick_wall","size_m":[4.0,2.0,0.2],"brick_m":[0.4,0.1]});
    let mut c = Client::new(root.path(), true);
    // A recipe the cooker refuses is refused as an edit.
    let mut tiny = wall.clone();
    tiny["brick_m"] = json!([0.001, 0.1]);
    c.call(
        "transaction_apply",
        set(0, &e, &[("recipe", tiny)], false),
        false,
    );
    assert_eq!(
        c.call(
            "transaction_apply",
            set(0, &e, &[("recipe", wall.clone())], true),
            true
        )["revision"],
        "0"
    );
    c.call(
        "transaction_apply",
        set(0, &e, &[("recipe", wall.clone())], false),
        true,
    );
    let report = c.call(
        "destruction",
        json!({"operation":"report","entity":e}),
        true,
    );
    assert_eq!(report["ok"], true, "{report}");
    let a = &report["structures"][0]["analysis"];
    assert_eq!(a["pieces"], 211);
    let centre = a["centre_m"].clone();

    // Five sledgehammer blows at the centre, in a sandbox.
    let blow = json!({"kind":"melee","amount":400.0,"position":centre,"direction":[0,0,-1]});
    let hits = json!({"operation":"preview","entity":e,"hits":[blow.clone(),blow.clone(),blow.clone(),blow.clone(),blow]});
    let before = c.call("entity_get", json!({"entity":e}), true);
    let history = c.call("history_list", json!({}), true);
    let out = c.call("destruction", hits.clone(), true);
    assert!(out["bonds_broken"].as_u64().unwrap() > 0, "{out}");
    assert!(out["pieces_loose"].as_u64().unwrap() > 0, "{out}");
    assert_eq!(out["events"][0]["event"], "damage");
    assert_eq!(out["events"][0]["tick"], 1);
    assert_eq!(
        out["analysis"]["overloaded"], 0,
        "the rest of the wall stands"
    );
    assert_eq!(c.call("entity_get", json!({"entity":e}), true), before);
    assert_eq!(c.call("history_list", json!({}), true), history);
    // Read-only sessions can preview the saved scene and get the same answer, but not edit.
    c.call("scene_save", revision(1), true);
    let mut ro = Client::new(root.path(), false);
    assert_eq!(ro.call("destruction", hits, true), out);
    ro.call(
        "transaction_apply",
        set(1, &e, &[("preset", json!("cover"))], false),
        false,
    );
    drop(ro);
    // Studio's Test calls the same preview.
    let mut studio = StudioState::new_with_sample();
    studio.doc = doc.clone();
    studio.files.project_root = Some(root.path().to_owned());
    studio
        .set_entity_property(id, "engine.destructible", "recipe", wall, None)
        .unwrap();
    let blows: Vec<engine_destruction::Hit> = (0..5)
        .map(|_| engine_destruction::Hit {
            piece: engine_destruction::PieceId(0),
            kind: engine_destruction::journal::DamageKind::Melee,
            amount: 400.0,
            position: serde_json::from_value(centre.clone()).unwrap(),
            direction: [0.0, 0.0, -1.0],
            source: 0,
        })
        .collect();
    let studio_preview = preview(
        studio.files.project_root.as_deref(),
        &studio.doc,
        &studio.registry,
        &studio.prefabs,
        id,
        &blows,
    )
    .unwrap();
    // Through the same value-then-text path the server sends.
    let text = serde_json::to_value(&studio_preview).unwrap().to_string();
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), out);

    // Refusals: a recipe and a file at once, unknown entities, too many hits, bad hits.
    c.call(
        "transaction_apply",
        set(1, &e, &[("structure", json!("wall.structure.json"))], false),
        true,
    );
    let both = c.call("destruction", json!({"operation":"validate",}), true);
    assert_eq!(both["findings"][0]["code"], "destruction.source_conflict");
    c.call("undo", revision(2), true);
    let many: Vec<_> = (0..65)
        .map(|_| json!({"kind":"melee","amount":1.0,"position":[0,0,0]}))
        .collect();
    assert_eq!(
        c.call(
            "destruction",
            json!({"operation":"preview","entity":e,"hits":many}),
            false
        )["code"],
        "too_many_hits"
    );
    let typo = json!({"operation":"preview","entity":e,"hits":[{"kind":"melee","amount":1.0,"position":[0,0,0],"energy":5}]});
    c.call("destruction", typo, false);
    for bad in [
        json!({"operation":"preview","hits":[]}),
        json!({"operation":"preview","entity":e}),
        json!({"operation":"validate","hits":[]}),
    ] {
        assert_eq!(
            c.call("destruction", bad, false)["code"],
            "invalid_arguments"
        );
    }
    assert_eq!(
        c.call(
            "destruction",
            json!({"operation":"preview","entity":"424242","hits":[]}),
            false
        )["code"],
        "unknown_entity"
    );
    let far = json!({"operation":"preview","entity":e,"hits":[{"kind":"melee","amount":1.0,"position":[0,0,0],"piece":99999}]});
    assert_eq!(
        c.call("destruction", far, false)["code"],
        "destruction.unknown_piece"
    );
    // Undoing the recipe leaves an uncooked destructible.
    c.call("undo", revision(3), true);
    let none = c.call("destruction", json!({"operation":"validate",}), true);
    assert_eq!(none["destructibles"], 0, "{none}");
}
