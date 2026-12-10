#![cfg(feature = "terrain")]
use engine_ecs::physics2d::{CollisionKind, CollisionWorld2d};
use engine_nav::{Cell, NavQuery, Search, SearchStatus};
use engine_scene::{SceneDocument, terrain::LiveTerrain};
use glam::Vec2;
use serde_json::{Value, json};

fn yard() -> SceneDocument {
    let mut doc = SceneDocument::new_template("Yard", 8);
    let set: Value =
        serde_json::from_str(include_str!("../../../testdata/terrain/yard.json")).unwrap();
    doc.properties.insert(
        "autotiles".into(),
        json!({"Collision":{"display":"Ground","seed":"18446744073709551615","set":set}}),
    );
    doc.properties
        .insert("navigation".into(), json!({"min":[-4,0],"max":[34,0]}));
    doc
}
#[test]
fn single_stroke_updates_normal_atlas_collision_and_live_nav_at_a_chunk_seam() {
    let mut doc = yard();
    let mut physics = CollisionWorld2d::default();
    let mut live = LiveTerrain::new(&mut doc, "Collision", &mut physics, 17).unwrap();
    let route = |map: &LiveTerrain| {
        let q = NavQuery {
            start: Cell::new(14, 0),
            goal: Cell::new(18, 0),
            traversal: map.traversal().clone(),
        };
        Search::new(map.grid(), q).advance(map.grid(), 100)
    };
    let ray = |space: &CollisionWorld2d| {
        space.raycast(
            Vec2::new(118., 4.),
            Vec2::new(148., 4.),
            Some(CollisionKind::Solid),
            None,
        )
    };
    assert!(ray(&physics).is_none());
    assert!(matches!(route(&live), SearchStatus::Found(_)));
    live.grid_mut().set_blocked(Cell::new(29, 0), true);
    live.paint(&mut doc, &mut physics, [([15, 0], 1)]).unwrap();
    let edge = live.tile_at([15, 0]);
    let delta = live.paint(&mut doc, &mut physics, [([16, 0], 1)]).unwrap();
    assert_ne!(edge, live.tile_at([15, 0]));
    assert_eq!(
        delta.dirty_chunks(16.try_into().unwrap()),
        [[0, 0], [1, 0]].into()
    );
    assert!(ray(&physics).is_some());
    assert_eq!(route(&live), SearchStatus::NoPath);
    for (&p, &atlas) in &delta.tiles {
        assert_eq!(doc.layer("Ground").unwrap().get_tile(p.into()), atlas);
    }
    let snapshot = doc.to_json_pretty().unwrap();
    assert!(
        live.paint(&mut doc, &mut physics, [([15, 0], 0), ([16, 0], 7)])
            .is_err()
    );
    assert_eq!(doc.to_json_pretty().unwrap(), snapshot);
    let mut raw: Value = serde_json::from_str(&snapshot).unwrap();
    raw["tile_layers"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|l| l["name"] == "Ground")
        .unwrap()["chunks"] = json!({});
    let restored = SceneDocument::from_json(&raw.to_string()).unwrap();
    assert_eq!(restored, doc);
    live.paint(&mut doc, &mut physics, [([15, 0], 2), ([16, 0], 0)])
        .unwrap();
    assert!(ray(&physics).is_none());
    assert!(matches!(route(&live), SearchStatus::Found(_)));
    assert!(live.grid().blocked(Cell::new(29, 0)));
    assert_eq!(
        live.terrain_set()
            .terrain(2)
            .unwrap()
            .ground
            .footstep
            .as_deref(),
        Some("gravel")
    );
}

#[test]
fn failed_nav_refresh_restores_the_entire_stroke() {
    let mut doc = yard();
    let mut space = CollisionWorld2d::default();
    let mut live = LiveTerrain::new(&mut doc, "Collision", &mut space, 4).unwrap();
    doc.properties.get_mut("navigation").unwrap()["max"] = json!([20, 10]);
    let snapshot = doc.clone();
    let rev = live.grid().revision();
    assert!(
        live.paint(&mut doc, &mut space, [([15, 0], 1), ([16, 0], 1)])
            .is_err()
    );
    assert_eq!(doc, snapshot);
    assert_eq!(live.grid().revision(), rev);
    assert_eq!(live.terrain_at([15, 0]), 0);
    assert_eq!(space.tiles[&4].occupied_cells().count(), 0);
}
