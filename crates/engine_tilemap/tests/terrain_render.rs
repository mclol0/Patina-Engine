#![cfg(feature = "terrain")]
use engine_assets::{AssetServer, ImageAsset};
use engine_scene::{SceneDocument, terrain::Changes};
use engine_tilemap::{LdtkProject, TileExtractParams, Tilemap, TilemapConfig};
use glam::{UVec2, Vec2};
use serde_json::json;
use std::sync::Arc;
#[test]
fn paint_into_empty_layer_extracts_atlas_rects_and_erases_only_edited_cells() {
    let mut project = LdtkProject::from_json(include_str!("fixtures/small.ldtk"), "").unwrap();
    project.worlds[0].levels.truncate(1);
    let l = &mut project.worlds[0].levels[0];
    l.layers.retain(|l| l.identifier == "Ground");
    l.layers[0].tiles.clear();
    l.layers[0].origin = Vec2::ZERO;
    project.tilesets[0].px_size = UVec2::new(128, 128);
    project.tilesets[0].columns = 16;
    let mut server = AssetServer::new("");
    let image = server.insert(ImageAsset::solid(128, 128, [255; 4]));
    let mut map =
        Tilemap::new(Arc::new(project), TilemapConfig::default()).with_tileset_image(1, image);
    let mut doc = SceneDocument::new_template("Level_0", 8);
    doc.properties.insert("autotiles".into(),json!({"Collision":{"display":"Ground","seed":"42","set":serde_json::from_str::<serde_json::Value>(include_str!("../../../testdata/terrain/yard.json")).unwrap()}}));
    let change = |edits: &[([i32; 2], i32)]| Changes {
        terrain: Default::default(),
        tiles: edits.iter().copied().collect(),
    };
    map.apply_terrain_changes(&doc, "Collision", &change(&[([-1, 0], 1), ([16, 0], 101)]))
        .unwrap();
    let draw = |m: &Tilemap| {
        let mut sprites = Vec::new();
        m.extract_into(&mut sprites, &TileExtractParams::default());
        sprites
    };
    let first = draw(&map);
    assert_eq!(first.len(), 2);
    assert_eq!(map.chunk_count(), 2);
    let a = first[0].source_rect.unwrap();
    let b = first[1].source_rect.unwrap();
    assert_eq!([a.x, a.y, b.x, b.y], [0, 0, 32, 48]);
    let untouched = first[1].stable_id;
    assert!(
        map.apply_terrain_changes(&doc, "Collision", &change(&[([-1, 0], 0), ([1, 0], 99999)]))
            .is_err()
    );
    assert_eq!(draw(&map).len(), 2);
    map.apply_terrain_changes(&doc, "Collision", &change(&[([-1, 0], 0)]))
        .unwrap();
    assert_eq!(map.chunk_count(), 1);
    assert_eq!(draw(&map)[0].stable_id, untouched);
    map.apply_terrain_changes(&doc, "Collision", &change(&[([16, 0], 0)]))
        .unwrap();
    assert!(draw(&map).is_empty());
}
