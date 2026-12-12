//! A destructible's cooked structure file that its check refuses (`destruction::cooked`, which
//! Studio's Play, MCP's `debug_session` and export stand destructibles with) is reported by
//! `scene_validate` and Studio's Problems list alike, with a stable code, the entity, the file
//! and the check's own first finding, as export words it. Validation reports only: it refuses
//! and writes nothing, and reads an oversized file's length, not the file, as the check does.
//! The oversized file here is sparse, so it takes no disk space.
use super::meadowbrook::open;
use super::rename_prefab_references::{KIT, MAIN, with_prefabs};
use super::uncompilable_script::{export_error, mcp_problems, studio, studio_problems};
use engine_editor::StudioState;
use engine_scene::SceneEntityId;
use engine_scene::destruction::MAX_STRUCTURE_BYTES;
use engine_scene::preview::STRUCTURE_UNUSABLE;
use serde_json::{Value, json};
use std::path::Path;

const HOUSE: &str = include_str!("../../../../testdata/destruction/dollhouse.structure.json");
const ONE: &str = include_str!("../../../../testdata/destruction/one_pillar.structure.json");
const WALL: &str = "structures/wall.structure.json";
const DESTRUCTIBLE: &str = "engine.destructible";

fn edit_json(root: &Path, rel: &str, edit: impl FnOnce(&mut Value)) {
    let mut v: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join(rel)).unwrap()).unwrap();
    edit(&mut v);
    std::fs::write(root.join(rel), serde_json::to_string_pretty(&v).unwrap()).unwrap();
}

fn cooked(structure: &str) -> Value {
    json!({"preset":"structural","material":"concrete","structure":structure,"recipe":null})
}

/// The item 68 fixture with `WALL` written as `text` (or left out), and the signpost (#4)
/// destructible from it.
fn fixture(text: Option<&str>) -> (tempfile::TempDir, std::path::PathBuf) {
    let (project, root) = with_prefabs();
    std::fs::create_dir_all(root.join("structures")).unwrap();
    if let Some(text) = text {
        std::fs::write(root.join(WALL), text).unwrap();
    }
    edit_json(&root, MAIN, |m| {
        m["entities"]["4"]["components"][DESTRUCTIBLE] = cooked(WALL);
    });
    (project, root)
}

/// The dollhouse with its first structural piece naming a material it does not have.
fn bad_material() -> String {
    let mut v: Value = serde_json::from_str(HOUSE).unwrap();
    v["pieces"][1]["material"] = json!(7);
    v.to_string()
}

/// The one problem validation reports for entity `id`'s structure `file`, whose check found
/// `code` at `path`.
fn problem(id: u64, file: &str, finding: &Value) -> Value {
    let f = finding;
    json!({
        "severity": "error",
        "message": format!(
            "Entity #{id}'s cooked structure `{file}` cannot be used, so it does not stand in Play and export refuses this map: {} at {} (expected {}, got {}). {}",
            str(&f["code"]), str(&f["path"]), str(&f["expected"]), str(&f["got"]), str(&f["hint"])
        ),
        "entity": id.to_string(),
        "asset_ref": file,
        "code": STRUCTURE_UNUSABLE,
        "asset_kind": "structure",
        "finding": f,
    })
}

fn str(v: &Value) -> &str {
    v.as_str().unwrap()
}

/// The destruction tool's first error finding for entity `id`, without the fields a problem
/// carries elsewhere.
fn tool_finding(c: &mut super::Client, id: u64) -> Value {
    let v = c.call(
        "destruction",
        json!({"operation":"validate","entity":id.to_string()}),
        true,
    );
    let mut f = v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["severity"] == "error")
        .unwrap()
        .clone();
    let f = f.as_object_mut().unwrap();
    assert_eq!(f.remove("entity").unwrap(), id.to_string());
    f.remove("severity");
    json!(f)
}

/// Export's refusal for that finding (`check_destructible`), word for word.
fn refusal(id: u64, f: &Value) -> String {
    format!(
        "Scene entity {id} is destructible but would not stand in the game: {} at {} (expected {}, got {}). {}",
        str(&f["code"]),
        str(&f["path"]),
        str(&f["expected"]),
        str(&f["got"]),
        str(&f["hint"])
    )
}

/// What Studio's Play logs about destructibles that do not stand.
fn play_log(root: &Path) -> Vec<String> {
    let mut s = studio(root);
    s.start_play().unwrap();
    s.console
        .iter()
        .filter(|e| e.text.contains("does not stand in Play"))
        .map(|e| e.text.clone())
        .collect()
}

#[test]
fn every_structure_file_its_check_refuses_is_reported_alike() {
    let cases: [(&str, Option<String>, &str); 6] = [
        ("missing", None, "destruction.structure_missing"),
        (
            "unparseable",
            Some("{ not json".into()),
            "destruction.structure_invalid",
        ),
        (
            "invalid",
            Some(bad_material()),
            "destruction.unknown_material",
        ),
        (
            "does not stand",
            Some(ONE.into()),
            "destruction.overloaded_at_rest",
        ),
        (
            "too large",
            Some(String::new()),
            "destruction.structure_too_large",
        ),
        ("misnamed", Some(HOUSE.into()), "destruction.structure_path"),
    ];
    for (what, text, code) in cases {
        let (_p, root) = fixture(text.as_deref());
        let mut file = WALL.to_owned();
        if what == "too large" {
            std::fs::File::create(root.join(WALL))
                .unwrap()
                .set_len(MAX_STRUCTURE_BYTES + 1)
                .unwrap();
        }
        if what == "misnamed" {
            file = "structures/wall.json".into();
            std::fs::rename(root.join(WALL), root.join(&file)).unwrap();
            edit_json(&root, MAIN, |m| {
                m["entities"]["4"]["components"][DESTRUCTIBLE] = cooked(&file);
            });
        }
        let mut c = open(&root, true);
        // The finding is the destruction tool's own, and export refuses with it.
        let finding = tool_finding(&mut c, 4);
        assert_eq!(finding["code"], code, "{what}");
        assert_eq!(
            mcp_problems(&mut c),
            [problem(4, &file, &finding)],
            "{what}"
        );
        assert_eq!(export_error(&mut c), Some(refusal(4, &finding)), "{what}");
        let s = studio(&root);
        assert_eq!(studio_problems(&s), [problem(4, &file, &finding)], "{what}");
        // Play still starts, and says the destructible does not stand, as before.
        let log = play_log(&root);
        assert_eq!(log.len(), 1, "{what}: {log:?}");
        assert!(
            log[0].starts_with("Destructible 4 does not stand in Play: "),
            "{log:?}"
        );
        assert!(log[0].contains(str(&finding["hint"])), "{log:?}");
        if what == "too large" {
            assert_eq!(
                finding["got"],
                format!(
                    "{} bytes, over {MAX_STRUCTURE_BYTES}",
                    MAX_STRUCTURE_BYTES + 1
                )
            );
        }
    }
}

#[test]
fn a_structure_that_stands_is_clean() {
    let (_p, root) = fixture(Some(HOUSE));
    let mut c = open(&root, true);
    assert_eq!(mcp_problems(&mut c), Vec::<Value>::new());
    assert_eq!(export_error(&mut c), None);
    let v = c.call("destruction", json!({"operation":"validate"}), true);
    assert_eq!(v["ok"], true);
    assert_eq!(studio_problems(&studio(&root)), Vec::<Value>::new());
    assert_eq!(play_log(&root), Vec::<String>::new());
    // The fixture without destructibles is clean too.
    drop(c);
    let (_q, plain) = with_prefabs();
    let mut c = open(&plain, true);
    assert_eq!(mcp_problems(&mut c), Vec::<Value>::new());
    assert_eq!(studio_problems(&studio(&plain)), Vec::<Value>::new());
}

#[test]
fn prefab_and_instance_structures_are_judged_alike() {
    let (_p, root) = fixture(Some(HOUSE));
    edit_json(&root, MAIN, |m| {
        m["entities"]["4"]["components"]
            .as_object_mut()
            .unwrap()
            .remove(DESTRUCTIBLE);
    });
    // The guide kit's prefab file makes its instance (#12) destructible.
    std::fs::write(root.join("structures/kit.structure.json"), "{ not json").unwrap();
    edit_json(&root, KIT, |k| {
        k["components"][DESTRUCTIBLE] = cooked("structures/kit.structure.json");
    });
    let mut c = open(&root, true);
    let finding = tool_finding(&mut c, 12);
    assert_eq!(finding["code"], "destruction.structure_invalid");
    let want = [problem(12, "structures/kit.structure.json", &finding)];
    assert_eq!(mcp_problems(&mut c), want);
    assert_eq!(export_error(&mut c), Some(refusal(12, &finding)));
    assert_eq!(studio_problems(&studio(&root)), want);
    // An instance override naming a good structure is judged by the instance's file.
    drop(c);
    edit_json(&root, MAIN, |m| {
        m["entities"]["12"]["components"][DESTRUCTIBLE] = cooked(WALL);
    });
    let mut c = open(&root, true);
    assert_eq!(mcp_problems(&mut c), Vec::<Value>::new());
    assert_eq!(studio_problems(&studio(&root)), Vec::<Value>::new());
}

#[test]
fn a_shared_structure_is_reported_once_per_entity_and_nothing_else_is_judged() {
    let (_p, root) = fixture(Some("{ not json"));
    edit_json(&root, MAIN, |m| {
        let e = &mut m["entities"];
        e["3"]["components"][DESTRUCTIBLE] = cooked(WALL);
        // An uncooked destructible and a recipe are their own checks', not a file's.
        e["2"]["components"][DESTRUCTIBLE] = cooked("");
    });
    let mut c = open(&root, true);
    let (three, four) = (tool_finding(&mut c, 3), tool_finding(&mut c, 4));
    let want = [problem(3, WALL, &three), problem(4, WALL, &four)];
    assert_eq!(mcp_problems(&mut c), want);
    assert_eq!(studio_problems(&studio(&root)), want);
    assert_ne!(three["path"], four["path"], "each names its own entity");
}

#[test]
fn fixing_or_replacing_the_structure_clears_both_hosts() {
    let (_p, root) = fixture(Some(ONE));
    let mut c = open(&root, true);
    let mut s = studio(&root);
    assert_eq!(mcp_problems(&mut c).len(), 1);
    assert_eq!(studio_problems(&s).len(), 1);
    // Recooking the file clears it.
    std::fs::write(root.join(WALL), HOUSE).unwrap();
    s.refresh_validation();
    assert_eq!(mcp_problems(&mut c), Vec::<Value>::new());
    assert_eq!(studio_problems(&s), Vec::<Value>::new());
    // Pointing the destructible at another file, in either host, is judged by that file.
    std::fs::write(root.join(WALL), "{ not json").unwrap();
    std::fs::write(root.join("structures/house.structure.json"), HOUSE).unwrap();
    s.refresh_validation();
    assert_eq!(studio_problems(&s).len(), 1);
    s.set_entity_property(
        SceneEntityId(4),
        DESTRUCTIBLE,
        "structure",
        json!("structures/house.structure.json"),
        None,
    )
    .unwrap();
    assert_eq!(studio_problems(&s), Vec::<Value>::new());
    assert_eq!(mcp_problems(&mut c).len(), 1);
    c.call(
        "transaction_apply",
        json!({"expected_revision":"0","label":"Use the house","dry_run":false,"edits":[{
            "op":"component.set","entity":"4","component":DESTRUCTIBLE,
            "field":"structure","value":"structures/house.structure.json"}]}),
        true,
    );
    assert_eq!(mcp_problems(&mut c), Vec::<Value>::new());
    // Undo brings the bad file back, and its problem with it.
    c.call("undo", json!({"expected_revision":"1"}), true);
    assert_eq!(mcp_problems(&mut c).len(), 1);
    s.undo().unwrap();
    assert_eq!(studio_problems(&s).len(), 1);
}

#[test]
fn an_unusable_structure_refuses_nothing_else() {
    let (_p, root) = fixture(None);
    std::fs::File::create(root.join(WALL))
        .unwrap()
        .set_len(MAX_STRUCTURE_BYTES + 1)
        .unwrap();
    let before = std::fs::read(root.join(MAIN)).unwrap();
    let mut c = open(&root, true);
    let first = c.call("scene_validate", json!({}), true);
    assert_eq!(c.call("scene_validate", json!({}), true), first);
    assert_eq!(first["revision"], "0");
    assert_eq!(std::fs::read(root.join(MAIN)).unwrap(), before);
    assert_eq!(
        std::fs::metadata(root.join(WALL)).unwrap().len(),
        MAX_STRUCTURE_BYTES + 1
    );
    c.call("scene_save", json!({"expected_revision": "0"}), true);
    drop(c);
    let mut s: StudioState = studio(&root);
    s.set_entity_property(
        SceneEntityId(2),
        "sample.npc",
        "display_name",
        json!("Rowan the Guide"),
        None,
    )
    .unwrap();
    s.save_scene().unwrap();
    assert_eq!(studio_problems(&s).len(), 1);
}

/// `WALL` and its folder, last changed long enough ago that a kept check can trust them.
fn settle(root: &Path) {
    let then = std::time::SystemTime::now() - std::time::Duration::from_secs(10);
    for path in [root.join(WALL), root.join("structures")] {
        std::fs::File::open(path)
            .unwrap()
            .set_modified(then)
            .unwrap();
    }
}

#[test]
fn a_kept_check_is_redone_when_the_file_or_the_settings_change() {
    let (_p, root) = fixture(Some(ONE));
    settle(&root);
    let mut c = open(&root, true);
    let mut s = studio(&root);
    for _ in 0..2 {
        s.refresh_validation();
        assert_eq!(studio_problems(&s).len(), 1);
        assert_eq!(mcp_problems(&mut c).len(), 1);
    }
    // A cover is not checked for standing under its own weight, so the same file is usable.
    s.set_entity_property(
        SceneEntityId(4),
        DESTRUCTIBLE,
        "preset",
        json!("cover"),
        None,
    )
    .unwrap();
    assert_eq!(studio_problems(&s), Vec::<Value>::new());
    c.call(
        "transaction_apply",
        json!({"expected_revision":"0","label":"Make it cover","dry_run":false,"edits":[{
            "op":"component.set","entity":"4","component":DESTRUCTIBLE,
            "field":"preset","value":"cover"}]}),
        true,
    );
    assert_eq!(mcp_problems(&mut c), Vec::<Value>::new());
    s.undo().unwrap();
    c.call("undo", json!({"expected_revision":"1"}), true);
    assert_eq!(studio_problems(&s).len(), 1);
    assert_eq!(mcp_problems(&mut c).len(), 1);
    // Recooking the file is seen though the check was kept.
    std::fs::write(root.join(WALL), HOUSE).unwrap();
    s.refresh_validation();
    assert_eq!(studio_problems(&s), Vec::<Value>::new());
    assert_eq!(mcp_problems(&mut c), Vec::<Value>::new());
    // So is the file going missing.
    settle(&root);
    s.refresh_validation();
    assert_eq!(mcp_problems(&mut c), Vec::<Value>::new());
    std::fs::remove_file(root.join(WALL)).unwrap();
    s.refresh_validation();
    let missing = studio_problems(&s);
    assert_eq!(missing.len(), 1);
    assert_eq!(
        missing[0]["finding"]["code"],
        "destruction.structure_missing"
    );
    assert_eq!(mcp_problems(&mut c), missing);
}
