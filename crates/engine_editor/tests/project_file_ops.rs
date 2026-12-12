#![cfg(not(target_family = "wasm"))]
//! Regression tests for Files rename/move/trash safety (studio audit P0-3, P1-1).

use engine_editor::StudioState;
use engine_scene::{SceneDocument, SceneEntityId};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const GUIDE: &str = "behaviors/guide.pscript";

fn sample_project(dir: &Path) -> PathBuf {
    let proj = dir.join("proj");
    StudioState::new_with_sample()
        .bootstrap_and_open_sample_project(&proj)
        .unwrap();
    proj
}

fn open(proj: &Path) -> StudioState {
    let mut studio = StudioState::new_with_sample();
    studio.open_project_directory(proj).unwrap();
    studio
}

fn guide_owner(doc: &SceneDocument) -> SceneEntityId {
    *doc.entities
        .iter()
        .find(|(_, rec)| {
            rec.components
                .get("patina.behavior")
                .and_then(|b| b.get("asset"))
                .and_then(Value::as_str)
                == Some(GUIDE)
        })
        .expect("an entity using guide.pscript")
        .0
}

#[test]
fn renaming_a_referenced_script_keeps_scene_dirty_state_truthful() {
    let temp = tempfile::tempdir().unwrap();
    let proj = sample_project(temp.path());
    let mut studio = open(&proj);
    let rowan = guide_owner(&studio.doc);
    assert!(!studio.undo.is_dirty());
    studio
        .set_entity_property(
            rowan,
            "engine.name",
            "value",
            json!("Rowan the Guide"),
            None,
        )
        .unwrap();
    studio
        .rename_project_file(GUIDE, "rowan_guide.pscript")
        .unwrap();
    studio.undo().unwrap(); // undoes only the name edit
    let on_disk = SceneDocument::load_from_path(&studio.scene_path).unwrap();
    let disk_asset = on_disk.entities[&rowan].components["patina.behavior"]["asset"].clone();
    assert!(
        studio.undo.is_dirty() || disk_asset == json!("behaviors/rowan_guide.pscript"),
        "map reports clean but disk still points Rowan at {disk_asset}"
    );
}

#[test]
fn renaming_a_referenced_script_reports_a_failed_scene_save() {
    let temp = tempfile::tempdir().unwrap();
    let proj = sample_project(temp.path());
    let mut studio = open(&proj);
    assert!(!studio.undo.is_dirty());
    // Make the clean map unwritable: a directory now sits where the scene file was.
    std::fs::remove_file(&studio.scene_path).unwrap();
    std::fs::create_dir(&studio.scene_path).unwrap();
    let result = studio.rename_project_file(GUIDE, "rowan_guide.pscript");
    assert!(
        result.is_err() || studio.undo.is_dirty() || studio.last_error_banner.is_some(),
        "reference rewrite was neither saved nor flagged as unsaved"
    );
}

#[test]
fn a_rename_is_one_scene_undo_step_and_file_undo_points_the_script_back() {
    let temp = tempfile::tempdir().unwrap();
    let proj = sample_project(temp.path());
    let mut studio = open(&proj);
    let rowan = guide_owner(&studio.doc);
    let asset = |studio: &StudioState| {
        studio.doc.entities[&rowan].components["patina.behavior"]["asset"].clone()
    };
    studio
        .rename_project_file(GUIDE, "rowan_guide.pscript")
        .unwrap();
    assert_eq!(asset(&studio), json!("behaviors/rowan_guide.pscript"));
    // The reference change is an unsaved scene edit, not a silent write to disk.
    assert!(studio.undo.is_dirty());
    let on_disk = SceneDocument::load_from_path(&studio.scene_path).unwrap();
    assert_eq!(
        on_disk.entities[&rowan].components["patina.behavior"]["asset"],
        json!(GUIDE)
    );
    // Undoing the file operation moves the file back and points the entity back at it.
    studio.undo_file_operation().unwrap();
    assert!(proj.join(GUIDE).exists());
    assert_eq!(asset(&studio), json!(GUIDE));
    // Scene undo history: forward edit, then the reverse edit; each is one step.
    studio.undo().unwrap();
    assert_eq!(asset(&studio), json!("behaviors/rowan_guide.pscript"));
    studio.undo().unwrap();
    assert_eq!(asset(&studio), json!(GUIDE));
    assert!(!studio.undo.is_dirty());
}
