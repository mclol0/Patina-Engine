use super::{Client, initial};
use engine_debug::{
    BuildProvenanceV1,
    crash::{CrashPolicy, CrashRecorder},
    replay::SessionHeader,
};
use serde_json::json;
use std::{fs, path::PathBuf, process::Command};

#[test]
fn child_local_panic() {
    let Some(root) = std::env::var_os("PATINA_MCP_TEST_CRASH") else {
        return;
    };
    let policy = CrashPolicy {
        areas: &["town"],
        save: &[],
        settings: &[],
        input: &[],
        intent: &[],
    };
    let h = SessionHeader {
        schema_version: 1,
        fixed_hz: 60,
        session_seed: 5,
        encounter_seed: 9,
        starting_unix_secs: 333,
        starting_area: "town".into(),
        build: BuildProvenanceV1::default(),
    };
    let rec =
        CrashRecorder::start(&PathBuf::from(root), h, policy, &json!({}), &json!({})).unwrap();
    std::panic::set_hook(Box::new(|_| std::process::exit(86)));
    rec.arm().unwrap();
    panic!("local test");
}
#[test]
fn reader_inspects_actual_crash_in_project_by_id_only() {
    let dir = tempfile::tempdir().unwrap();
    initial()
        .save_to_path(&dir.path().join("map.scene.json"))
        .unwrap();
    let folder = dir.path().join("crashes");
    let result = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crash::child_local_panic"])
        .env("PATINA_MCP_TEST_CRASH", &folder)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(86));
    let id = fs::read_dir(&folder)
        .unwrap()
        .flatten()
        .find(|e| e.path().is_dir())
        .unwrap()
        .file_name()
        .into_string()
        .unwrap();
    let mut r = Client::new(dir.path(), false);
    assert_eq!(
        r.call("crash_inspect", json!({}), true)["sessions"],
        json!([id])
    );
    let docs = r.call("docs_search", json!({"query":"crash_inspect"}), true);
    assert!(docs.to_string().contains("crash_inspect"));
    let result = r.call("crash_inspect", json!({"id":id}), true);
    assert_eq!(
        result,
        engine_debug::crash::inspect_project(dir.path(), &id).unwrap()
    );
    assert_eq!(result["through_tick"], "0");
    assert!(result.get("settings").is_none());
    r.call("crash_inspect", json!({"id":"../other-project"}), false);
}
