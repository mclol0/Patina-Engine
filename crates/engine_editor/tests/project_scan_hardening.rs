//! Studio's project scan must finish and stay inside the project whatever the folder holds:
//! symbolic link loops, pipes and oversized files (Studio audit P0-2b/c/d).
#![cfg(unix)]

use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use engine_editor::{ProjectExplorerState, ProjectScanNote};

/// Runs the project scan on a worker thread and returns the registered entry keys and the
/// scan's notes, or `None` if it did not finish in time (a hang leaves the thread running until
/// the test process exits).
fn scan_with_deadline(root: PathBuf, secs: u64) -> Option<(Vec<String>, Vec<ProjectScanNote>)> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut files = ProjectExplorerState::new_with_sample();
        files.scan_project_directory(&root, "scenes/a.scene.json");
        let _ = tx.send((
            files.entries.keys().cloned().collect::<Vec<_>>(),
            files.scan_notes.clone(),
        ));
    });
    rx.recv_timeout(Duration::from_secs(secs)).ok()
}

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("scenes")).unwrap();
    std::fs::create_dir_all(dir.path().join("assets")).unwrap();
    std::fs::write(dir.path().join("scenes/a.scene.json"), "{}").unwrap();
    dir
}

#[test]
fn project_scan_terminates_with_branching_symlink_loops() {
    let dir = project();
    let root = dir.path();
    symlink(".", root.join("assets/a")).unwrap();
    symlink(".", root.join("assets/b")).unwrap();
    let (keys, notes) = scan_with_deadline(root.to_path_buf(), 10)
        .expect("project scan must terminate when a folder contains symlink loops");
    assert!(keys.iter().any(|k| k == "scenes/a.scene.json"));
    let skipped: Vec<_> = notes
        .iter()
        .filter(|n| n.code == "project.scan.symlink_skipped")
        .map(|n| n.rel_path.as_str())
        .collect();
    assert_eq!(skipped, ["assets/a", "assets/b"]);
}

#[test]
fn project_scan_does_not_register_entries_through_symlink_loops() {
    let dir = project();
    let root = dir.path();
    symlink("..", root.join("assets/loop")).unwrap();
    // A linked top-level folder is skipped too.
    symlink(root.join("scenes"), root.join("maps")).unwrap();
    let (keys, notes) = scan_with_deadline(root.to_path_buf(), 10).expect("scan must terminate");
    assert!(keys.iter().any(|k| k == "scenes/a.scene.json"));
    let phantom: Vec<&String> = keys
        .iter()
        .filter(|k| k.contains("assets/loop") || k.starts_with("maps/"))
        .collect();
    assert!(phantom.is_empty(), "scan followed a symlink: {phantom:?}");
    assert!(notes.iter().any(|n| n.rel_path == "maps"), "{notes:?}");
}

#[test]
fn project_scan_does_not_block_on_non_regular_prefab_files() {
    let dir = project();
    let root = dir.path();
    std::fs::create_dir_all(root.join("prefabs")).unwrap();
    let status = std::process::Command::new("mkfifo")
        .arg(root.join("prefabs/stuck.prefab.json"))
        .status()
        .unwrap();
    assert!(status.success());
    let (keys, notes) = scan_with_deadline(root.to_path_buf(), 10)
        .expect("project scan must not block on a FIFO named *.prefab.json");
    assert!(keys.iter().any(|k| k == "scenes/a.scene.json"));
    assert!(!keys.iter().any(|k| k.contains("stuck")));
    assert!(
        notes
            .iter()
            .any(|n| n.code == "project.scan.not_a_file"
                && n.rel_path == "prefabs/stuck.prefab.json"),
        "{notes:?}"
    );
}

#[test]
fn oversized_prefabs_are_listed_without_reading_them_and_deep_folders_stop() {
    let dir = project();
    let root = dir.path();
    std::fs::create_dir_all(root.join("prefabs")).unwrap();
    let big = root.join("prefabs/big.prefab.json");
    let file = std::fs::File::create(&big).unwrap();
    // Sparse: the length is past the cap without writing the bytes.
    file.set_len(engine_editor::MAX_PREFAB_SCAN_BYTES + 1)
        .unwrap();
    let mut deep = root.join("scenes");
    for i in 0..=engine_editor::MAX_PROJECT_SCAN_DEPTH {
        deep = deep.join(format!("d{i}"));
    }
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("lost.scene.json"), "{}").unwrap();
    let (keys, notes) = scan_with_deadline(root.to_path_buf(), 10).expect("scan must terminate");
    assert!(keys.iter().any(|k| k == "prefabs/big.prefab.json"));
    assert!(!keys.iter().any(|k| k.ends_with("lost.scene.json")));
    let codes: Vec<_> = notes.iter().map(|n| n.code).collect();
    assert!(
        codes.contains(&"project.scan.prefab_too_large"),
        "{notes:?}"
    );
    assert!(codes.contains(&"project.scan.too_deep"), "{notes:?}");
}
