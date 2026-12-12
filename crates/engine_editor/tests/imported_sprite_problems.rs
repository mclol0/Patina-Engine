//! Studio's Problems list reports imported sprites and tilemaps the viewport cannot draw
//! (Studio audit P1-4b1), with the same check MCP placement uses.
#![cfg(not(target_family = "wasm"))]

use engine_editor::StudioState;
use engine_scene::{EntityRecord, SceneEntityId};
use serde_json::json;
use std::path::Path;

fn corpus(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/aseprite")
        .join(name)
}

fn problems_for(studio: &StudioState, id: SceneEntityId) -> Vec<String> {
    studio
        .problems
        .iter()
        .filter(|p| p.entity == Some(id))
        .map(|p| p.message.clone())
        .collect()
}

#[test]
fn broken_imports_are_problems_and_working_ones_are_not() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("art")).unwrap();
    std::fs::copy(
        corpus("layers_and_tags.aseprite"),
        dir.path().join("art/hero.aseprite"),
    )
    .unwrap();
    std::fs::copy(
        corpus("tilemap.aseprite"),
        dir.path().join("art/dock.aseprite"),
    )
    .unwrap();
    let mut studio = StudioState::new_with_sample();
    studio.files.project_root = Some(dir.path().to_path_buf());

    let sprite = SceneEntityId(90_001);
    let tiles = SceneEntityId(90_002);
    let set = |studio: &mut StudioState, id: SceneEntityId, component: &str, value| {
        studio.doc.entities.insert(
            id,
            EntityRecord {
                extra: Default::default(),
                id,
                prefab: None,
                components: [(component.to_owned(), value)].into(),
            },
        );
    };
    let sprite_ref =
        |source: &str, clip: &str| json!({"source": source, "sheet": "merged", "clip": clip});
    set(
        &mut studio,
        sprite,
        "engine.sprite_source",
        sprite_ref("art/hero.aseprite", "T1"),
    );
    set(
        &mut studio,
        tiles,
        "engine.aseprite_tilemap",
        json!({"source": "art/dock.aseprite", "frame": 0}),
    );
    studio.refresh_validation();
    assert!(
        problems_for(&studio, sprite).is_empty(),
        "{:?}",
        studio.problems
    );
    assert!(
        problems_for(&studio, tiles).is_empty(),
        "{:?}",
        studio.problems
    );

    // A clip that is not in the file, and a source that does not exist.
    set(
        &mut studio,
        sprite,
        "engine.sprite_source",
        sprite_ref("art/hero.aseprite", "nope"),
    );
    set(
        &mut studio,
        tiles,
        "engine.aseprite_tilemap",
        json!({"source": "art/gone.aseprite", "frame": 0}),
    );
    studio.refresh_validation();
    let sprite_problems = problems_for(&studio, sprite);
    assert_eq!(sprite_problems.len(), 1, "{sprite_problems:?}");
    assert!(
        sprite_problems[0].contains("art/hero.aseprite"),
        "{sprite_problems:?}"
    );
    assert!(
        sprite_problems[0].contains("no clip nope"),
        "{sprite_problems:?}"
    );
    let tile_problems = problems_for(&studio, tiles);
    assert_eq!(tile_problems.len(), 1, "{tile_problems:?}");
    assert!(
        tile_problems[0].contains("art/gone.aseprite"),
        "{tile_problems:?}"
    );

    // Creating the missing file clears its problem on the next validation.
    std::fs::copy(
        corpus("tilemap.aseprite"),
        dir.path().join("art/gone.aseprite"),
    )
    .unwrap();
    studio.refresh_validation();
    assert!(
        problems_for(&studio, tiles).is_empty(),
        "{:?}",
        studio.problems
    );
}
