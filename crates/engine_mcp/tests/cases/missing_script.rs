//! `scene_validate` and Studio's Problems list report an entity whose script is missing, alike,
//! with a stable code, the entity and the script's path. Validation reports; it refuses nothing.
use super::Client;
use super::meadowbrook::open;
use super::rename_prefab_references::{GUIDE, KIT, MAIN, with_prefabs};
use engine_editor::StudioState;
use engine_scene::SceneEntityId;
use engine_scene::preview::{SCRIPT_MISSING, ValidationProblem};
use serde_json::{Value, json};
use std::path::Path;

const MISSING: &str = "behaviors/missing.pscript";

fn edit_map(root: &Path, f: impl Fn(&mut Value)) {
    let mut v: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join(MAIN)).unwrap()).unwrap();
    f(&mut v);
    std::fs::write(root.join(MAIN), serde_json::to_string_pretty(&v).unwrap()).unwrap();
}

/// The prefab fixture with Rowan (entity 2) pointed at a script the project does not have.
fn with_missing_script() -> (tempfile::TempDir, std::path::PathBuf) {
    let (project, root) = with_prefabs();
    edit_map(&root, |v| {
        v["entities"]["2"]["components"]["patina.behavior"]["asset"] = json!(MISSING);
    });
    (project, root)
}

fn studio(root: &Path) -> StudioState {
    let mut s = StudioState::new_with_sample();
    s.open_project_directory(root).unwrap();
    s.open_project_file(MAIN);
    s
}

/// Studio's problems as `scene_validate` reports them.
fn studio_problems(s: &StudioState) -> Vec<Value> {
    s.problems.iter().map(as_json).collect()
}

fn as_json(p: &ValidationProblem) -> Value {
    let mut out = json!({
        "severity": p.severity.as_str(),
        "message": p.message,
        "entity": p.entity.map(|id| id.0.to_string()),
        "asset_ref": p.asset_ref,
    });
    if let Some(code) = p.code {
        out["code"] = json!(code);
    }
    out
}

fn mcp_problems(c: &mut Client) -> Vec<Value> {
    let v = c.call("scene_validate", json!({}), true);
    v["problems"].as_array().unwrap().clone()
}

/// The missing-script problems among `problems`, as (entity, script).
fn missing(problems: &[Value]) -> Vec<(String, String)> {
    problems
        .iter()
        .filter(|p| p["code"] == SCRIPT_MISSING)
        .map(|p| {
            assert_eq!(p["severity"], "error", "{p}");
            (
                p["entity"].as_str().unwrap().to_owned(),
                p["asset_ref"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

#[test]
fn a_missing_script_is_reported_alike_in_studio_and_over_mcp() {
    let (_p, root) = with_missing_script();
    let mut c = open(&root, true);
    let mcp = mcp_problems(&mut c);
    assert_eq!(missing(&mcp), [("2".to_owned(), MISSING.to_owned())]);
    assert!(mcp[0]["message"].as_str().unwrap().contains(MISSING));
    let s = studio(&root);
    assert_eq!(studio_problems(&s), mcp, "the same problems, word for word");
    // Play and export refuse the same entity and path.
    let mut s = s;
    let play = s.start_play().unwrap_err().to_string();
    assert!(play.contains(MISSING) && play.contains("#2"), "{play}");
}

/// A prefab's script resolves through the prefab, as Play resolves it.
#[test]
fn a_prefab_instance_whose_script_is_missing_is_reported_on_the_instance() {
    let (_p, root) = with_prefabs();
    let text = std::fs::read_to_string(root.join(KIT))
        .unwrap()
        .replace(GUIDE, MISSING);
    std::fs::write(root.join(KIT), text).unwrap();
    let mut c = open(&root, true);
    let mcp = mcp_problems(&mut c);
    assert_eq!(missing(&mcp), [("12".to_owned(), MISSING.to_owned())]);
    assert_eq!(studio_problems(&studio(&root)), mcp);
}

/// A behavior with an empty script path is missing its script too: Play and export refuse it.
#[test]
fn a_behavior_with_no_script_is_reported() {
    let (_p, root) = with_prefabs();
    edit_map(&root, |v| {
        v["entities"]["2"]["components"]["patina.behavior"]["asset"] = json!("");
    });
    let mut c = open(&root, true);
    let mcp = mcp_problems(&mut c);
    assert_eq!(missing(&mcp), [("2".to_owned(), String::new())]);
    assert_eq!(studio_problems(&studio(&root)), mcp);
}

/// Present scripts, entities without a behavior, a behavior left at its default script and a
/// path outside the project (already reported by the component's validation) add nothing.
#[test]
fn present_scripts_and_scenes_without_behaviors_stay_clean() {
    let (_p, root) = with_prefabs();
    let mut c = open(&root, true);
    assert_eq!(mcp_problems(&mut c), Vec::<Value>::new());
    assert_eq!(studio_problems(&studio(&root)), Vec::<Value>::new());
    drop(c);
    edit_map(&root, |v| {
        v["entities"]["2"]["components"]["patina.behavior"] = json!({});
    });
    let mut c = open(&root, true);
    assert_eq!(mcp_problems(&mut c), Vec::<Value>::new());
    drop(c);
    edit_map(&root, |v| {
        v["entities"]["2"]["components"]["patina.behavior"]["asset"] = json!("../outside.pscript");
    });
    let mut c = open(&root, true);
    let mcp = mcp_problems(&mut c);
    assert_eq!(mcp.len(), 1, "{mcp:?}");
    assert_eq!(missing(&mcp), Vec::<(String, String)>::new());
    assert_eq!(studio_problems(&studio(&root)), mcp);
    // The sample Studio starts with, which has no project on disk, is clean too.
    let sample = StudioState::new_with_sample();
    assert!(
        sample
            .problems
            .iter()
            .all(|p| p.code != Some(SCRIPT_MISSING)),
        "{:?}",
        sample.problems
    );
}

/// Pointing the entity at a present script, or putting the script back, clears the problem in
/// both hosts; trashing it brings it back, and Undo clears it again.
#[test]
fn fixing_or_restoring_the_script_clears_the_problem() {
    let ((_a, ra), (_b, rb)) = (with_missing_script(), with_missing_script());
    let mut s = studio(&ra);
    let mut c = open(&rb, true);
    s.set_entity_property(
        SceneEntityId(2),
        "patina.behavior",
        "asset",
        json!(GUIDE),
        None,
    )
    .unwrap();
    c.call(
        "transaction_apply",
        json!({"expected_revision":"0","label":"Fix the script","dry_run":false,"edits":[{
            "op":"component.set","entity":"2","component":"patina.behavior",
            "field":"asset","value":GUIDE}]}),
        true,
    );
    assert_eq!(studio_problems(&s), Vec::<Value>::new());
    assert_eq!(mcp_problems(&mut c), Vec::<Value>::new());

    // Trash the script: both report it missing; Undo File Action restores it and clears it.
    s.trash_project_file(GUIDE).unwrap();
    let trashed = c.call(
        "project_file_edit",
        json!({"expected_revision":"1","dry_run":false,"op":"trash","path":GUIDE}),
        true,
    );
    let gone = [
        ("2".to_owned(), GUIDE.to_owned()),
        ("12".to_owned(), GUIDE.to_owned()),
    ];
    assert_eq!(missing(&studio_problems(&s)), gone);
    assert_eq!(missing(&mcp_problems(&mut c)), gone);
    s.undo_file_operation().unwrap();
    c.call(
        "project_file_edit",
        json!({"expected_revision":trashed["revision"],"dry_run":false,"op":"undo"}),
        true,
    );
    assert_eq!(studio_problems(&s), Vec::<Value>::new());
    assert_eq!(mcp_problems(&mut c), Vec::<Value>::new());

    // Writing the file back by hand clears it too.
    drop(c);
    let (_d, rd) = with_missing_script();
    std::fs::write(rd.join(MISSING), "object Missing\nend\n").unwrap();
    let mut c = open(&rd, true);
    assert_eq!(mcp_problems(&mut c), Vec::<Value>::new());
    assert_eq!(studio_problems(&studio(&rd)), Vec::<Value>::new());
}

/// Validation only reports: with a script missing, both hosts still save the map, rename other
/// files and reload it, and validating changes nothing.
#[test]
fn a_missing_script_refuses_nothing() {
    let (_p, root) = with_missing_script();
    let before = std::fs::read(root.join(MAIN)).unwrap();
    let mut c = open(&root, true);
    let first = c.call("scene_validate", json!({}), true);
    assert_eq!(c.call("scene_validate", json!({}), true), first);
    assert_eq!(first["revision"], "0");
    assert_eq!(std::fs::read(root.join(MAIN)).unwrap(), before);
    c.call("scene_save", json!({"expected_revision":"0"}), true);
    c.call(
        "project_file_edit",
        json!({"expected_revision":"0","dry_run":false,"op":"rename","path":KIT,"new_name":"kit_two"}),
        true,
    );
    drop(c);
    let mut s = studio(&root);
    s.set_entity_property(
        SceneEntityId(2),
        "sample.npc",
        "display_name",
        json!("Rowan the Guide"),
        None,
    )
    .unwrap();
    s.save_scene().unwrap();
    s.rename_project_file(GUIDE, "mentor").unwrap();
    assert_eq!(
        missing(&studio_problems(&s)),
        [("2".to_owned(), MISSING.to_owned())],
        "still reported, not fixed or dropped by the save or the rename"
    );
    let mut c = open(&root, true);
    assert_eq!(
        missing(&mcp_problems(&mut c)),
        [("2".to_owned(), MISSING.to_owned())]
    );
}

/// Studio counts a script it holds unsaved as present, as its Play does; MCP holds none, so it
/// reports the file missing until Studio saves it (as export does).
#[test]
fn a_script_studio_holds_unsaved_counts_in_studio_as_play_counts_it() {
    let (_p, root) = with_missing_script();
    let mut s = studio(&root);
    s.scripts.open_script(MISSING, Some(SceneEntityId(2)));
    s.refresh_validation();
    assert_eq!(studio_problems(&s), Vec::<Value>::new());
    s.start_play().unwrap();
    s.stop_play();
    let mut c = open(&root, true);
    assert_eq!(
        missing(&mcp_problems(&mut c)),
        [("2".to_owned(), MISSING.to_owned())]
    );
}
