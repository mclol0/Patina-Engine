//! Studio's Files-panel operations over MCP: the same listing, results and undo as Studio.
use super::Client;
use super::meadowbrook::{meadowbrook_copy, open};
use engine_editor::StudioState;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

/// Every file under `root` with its bytes, except the MCP writer lock.
fn tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                stack.push(path);
            } else if kind.is_file() && entry.file_name() != ".patina-mcp.lock" {
                let rel = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, std::fs::read(&path).unwrap());
            }
        }
    }
    out
}

fn studio(root: &Path) -> StudioState {
    let mut s = StudioState::new_with_sample();
    s.open_project_directory(root).unwrap();
    s
}

fn studio_listing(s: &StudioState) -> Vec<(String, bool)> {
    s.files
        .entries
        .values()
        .map(|e| (e.rel_path.clone(), e.is_missing))
        .collect()
}

/// Every page of `project_files`.
fn mcp_listing(c: &mut Client) -> (Vec<(String, bool)>, Value) {
    let mut out = Vec::new();
    let mut args = json!({ "limit": 3 });
    loop {
        let page = c.call("project_files", args.clone(), true);
        for e in page["entries"].as_array().unwrap() {
            out.push((e["path"].as_str().unwrap().to_owned(), e["missing"] == true));
        }
        match page["next_after"].as_str() {
            Some(after) => args = json!({ "limit": 3, "after": after }),
            None => return (out, page),
        }
    }
}

fn edit(c: &mut Client, rev: &mut u64, op: Value) -> Value {
    let mut args = op;
    args["expected_revision"] = json!(rev.to_string());
    args["dry_run"] = json!(false);
    let out = c.call("project_file_edit", args, true);
    *rev = out["revision"].as_str().unwrap().parse().unwrap();
    out
}

fn guide_asset_mcp(c: &mut Client) -> Value {
    c.call("entity_get", json!({ "entity": "2" }), true)["components"]["patina.behavior"]["asset"]
        .clone()
}

fn guide_asset_studio(s: &StudioState) -> Value {
    s.doc.entities[&engine_scene::SceneEntityId(2)].components["patina.behavior"]["asset"].clone()
}

#[test]
fn file_operations_over_mcp_match_studio_and_undo_the_same_way() {
    let (a, b) = (meadowbrook_copy(), meadowbrook_copy());
    let (ra, rb) = (
        a.path().canonicalize().unwrap(),
        b.path().canonicalize().unwrap(),
    );
    let original = tree(&rb);
    let mut s = studio(&ra);
    let mut c = open(&rb, true);
    assert_eq!(mcp_listing(&mut c).0, studio_listing(&s));
    assert_eq!(guide_asset_mcp(&mut c), "behaviors/guide.pscript");

    // A dry run changes nothing and says what a rename would re-point.
    let plan = c.call(
        "project_file_edit",
        json!({"expected_revision":"0","dry_run":true,"op":"rename","path":"behaviors/guide.pscript","new_name":"mentor"}),
        true,
    );
    assert_eq!(plan["new_path"], "behaviors/mentor.pscript");
    assert_eq!(plan["references"], json!(["2"]));
    assert_eq!(tree(&rb), original);

    let mut rev = 0;
    s.create_project_script("hello").unwrap();
    let made = edit(&mut c, &mut rev, json!({"op":"create","path":"hello"}));
    assert_eq!(made["path"], "behaviors/hello.pscript");

    s.rename_project_file("behaviors/guide.pscript", "mentor")
        .unwrap();
    let renamed = edit(
        &mut c,
        &mut rev,
        json!({"op":"rename","path":"behaviors/guide.pscript","new_name":"mentor"}),
    );
    assert_eq!(renamed["references"], json!(["2"]));
    // The open map is re-pointed as an unsaved, undoable scene edit; nothing is saved.
    assert_eq!(guide_asset_mcp(&mut c), "behaviors/mentor.pscript");
    assert_eq!(guide_asset_studio(&s), "behaviors/mentor.pscript");
    assert_eq!(c.call("session_info", json!({}), true)["dirty"], true);
    assert!(s.undo.is_dirty());

    s.move_project_file("behaviors/hello.pscript", "behaviors/quests")
        .unwrap();
    edit(
        &mut c,
        &mut rev,
        json!({"op":"move","path":"behaviors/hello.pscript","folder":"behaviors/quests"}),
    );
    s.trash_project_file("behaviors/quests/hello.pscript")
        .unwrap();
    let trashed = edit(
        &mut c,
        &mut rev,
        json!({"op":"trash","path":"behaviors/quests/hello.pscript"}),
    );
    assert_eq!(trashed["kept_as_missing"], false);

    // Same files on disk (the Trash slot included), same listing, same references.
    assert_eq!(tree(&rb), tree(&ra));
    assert!(tree(&rb).contains_key(".patina-trash/1/behaviors/quests/hello.pscript"));
    assert_eq!(mcp_listing(&mut c).0, studio_listing(&s));
    let (_, page) = mcp_listing(&mut c);
    assert!(page["undo"].as_str().unwrap().contains("Trash"), "{page}");

    // Undo File Action four times on both: back to the template, references included.
    for _ in 0..4 {
        let studio_summary = s.undo_file_operation().unwrap();
        let out = edit(&mut c, &mut rev, json!({"op":"undo"}));
        assert_eq!(out["summary"].as_str(), studio_summary.as_deref());
        assert_eq!(tree(&rb), tree(&ra));
    }
    assert_eq!(tree(&rb), original);
    assert_eq!(guide_asset_mcp(&mut c), "behaviors/guide.pscript");
    assert_eq!(guide_asset_studio(&s), "behaviors/guide.pscript");
    assert_eq!(mcp_listing(&mut c).0, studio_listing(&s));
    let none = edit(&mut c, &mut rev, json!({"op":"undo"}));
    assert_eq!(none["summary"], Value::Null);
}

#[cfg(unix)]
#[test]
fn escapes_and_links_out_are_refused_and_scan_notes_are_readable() {
    let project = meadowbrook_copy();
    let root = project.path().canonicalize().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join("behaviors/away")).unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join("scenes/linked")).unwrap();
    let mut s = studio(&root);
    let mut c = open(&root, true);

    let (_, page) = mcp_listing(&mut c);
    let notes: Vec<(String, String)> = s
        .files
        .scan_notes
        .iter()
        .map(|n| (n.code.to_owned(), n.rel_path.clone()))
        .collect();
    let mcp_notes: Vec<(String, String)> = page["scan_notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            (
                n["code"].as_str().unwrap().into(),
                n["path"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert_eq!(mcp_notes, notes);
    assert!(notes.contains(&(
        "project.scan.symlink_skipped".into(),
        "scenes/linked".into()
    )));

    let refused = |c: &mut Client, op: Value| {
        let mut args = op;
        args["expected_revision"] = json!("0");
        args["dry_run"] = json!(false);
        c.call("project_file_edit", args, false)["code"].clone()
    };
    assert_eq!(
        refused(
            &mut c,
            json!({"op":"move","path":"behaviors/guide.pscript","folder":"../outside"})
        ),
        "path_outside_project"
    );
    assert!(
        s.move_project_file("behaviors/guide.pscript", "../outside")
            .is_err()
    );
    assert_eq!(
        refused(
            &mut c,
            json!({"op":"move","path":"behaviors/guide.pscript","folder":"behaviors/away"})
        ),
        "path_outside_project"
    );
    assert!(
        s.move_project_file("behaviors/guide.pscript", "behaviors/away")
            .is_err()
    );
    assert_eq!(
        refused(&mut c, json!({"op":"create","path":"../evil"})),
        "path_outside_project"
    );
    assert!(s.create_project_script("../evil").is_err());
    // The open map cannot be trashed, here or in Studio.
    assert_eq!(
        refused(
            &mut c,
            json!({"op":"trash","path":"scenes/meadowbrook.scene.json"})
        ),
        "file_operation_refused"
    );
    assert!(
        s.trash_project_file("scenes/meadowbrook.scene.json")
            .is_err()
    );
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
    assert!(root.join("behaviors/guide.pscript").is_file());
}

#[test]
fn a_read_session_can_list_and_preview_but_not_change_files() {
    let project = meadowbrook_copy();
    let root = project.path().canonicalize().unwrap();
    let before = tree(&root);
    let mut c = open(&root, false);
    assert!(!mcp_listing(&mut c).0.is_empty());
    let preview = c.call(
        "project_file_edit",
        json!({"expected_revision":"0","dry_run":true,"op":"trash","path":"behaviors/guide.pscript"}),
        true,
    );
    assert_eq!(preview["kept_as_missing"], true);
    let denied = c.call(
        "project_file_edit",
        json!({"expected_revision":"0","dry_run":false,"op":"trash","path":"behaviors/guide.pscript"}),
        false,
    );
    assert_eq!(denied["code"], "permission_denied");
    assert_eq!(tree(&root), before);
    let found = c.call("docs_search", json!({ "query": "trash" }), true);
    assert!(found.to_string().contains("project_file_edit"), "{found}");
}
