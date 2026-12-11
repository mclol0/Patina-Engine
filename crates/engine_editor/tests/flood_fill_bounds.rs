//! A fill at the edge of tile space stays inside it: no overflow panic in debug builds, no
//! wrapped window filling a single tile in release.
#![cfg(not(target_family = "wasm"))]

use engine_editor::StudioState;
use glam::IVec2;

const EDGES: [IVec2; 6] = [
    IVec2::new(i32::MAX, 0),
    IVec2::new(i32::MIN, 0),
    IVec2::new(0, i32::MAX),
    IVec2::new(0, i32::MIN),
    IVec2::MAX,
    IVec2::MIN,
];

#[test]
fn a_fill_at_the_edge_of_tile_space_stays_bounded_and_undoes() {
    for start in EDGES {
        let mut studio = StudioState::new_with_sample();
        studio.active_layer = "Ground".into();
        studio.selected_tile_id = 7;
        let before = studio.doc.layer("Ground").unwrap().get_tile(start);
        let filled = studio
            .flood_fill_at(start)
            .unwrap_or_else(|e| panic!("fill at {start:?} failed: {e}"));
        assert!(
            filled > 1 && filled <= 32 * 32,
            "fill at {start:?} painted {filled} tiles"
        );
        assert_eq!(studio.doc.layer("Ground").unwrap().get_tile(start), 7);
        studio.undo().unwrap();
        assert_eq!(studio.doc.layer("Ground").unwrap().get_tile(start), before);
    }
}

#[test]
fn painting_one_tile_at_the_edge_of_tile_space_keeps_validation_alive() {
    for at in EDGES {
        let mut studio = StudioState::new_with_sample();
        studio.active_layer = "Ground".into();
        studio.selected_tile_id = 7;
        studio.paint_tile_at(at, None).unwrap();
        assert_eq!(studio.doc.layer("Ground").unwrap().get_tile(at), 7);
    }
}
