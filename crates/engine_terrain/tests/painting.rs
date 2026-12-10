use engine_terrain::{AutotileLayer, Layout, TerrainDef, TerrainSet};
use std::{collections::BTreeSet, num::NonZeroU16};

fn definition() -> TerrainDef {
    serde_json::from_str(include_str!("../../../testdata/terrain/yard.json")).unwrap()
}
fn set() -> TerrainSet {
    definition().compile().unwrap()
}

#[test]
fn all_raw_masks_cover_the_47_blob_tiles_and_16_wang_cases() {
    let terrain = set();
    let ring = [
        [0, -1],
        [1, -1],
        [1, 0],
        [1, 1],
        [0, 1],
        [-1, 1],
        [-1, 0],
        [-1, -1],
    ];
    let corners = [[0, 0], [1, 0], [1, 1], [0, 1]];
    let mut blobs = BTreeSet::new();
    for raw in 0..=255u8 {
        let neighbours: BTreeSet<_> = ring
            .into_iter()
            .enumerate()
            .filter(|(i, _)| raw & (1 << i) != 0)
            .map(|(_, p)| p)
            .collect();
        let side = |b: u8| raw & (1 << b) != 0;
        let mut expected = raw & 0b01010101;
        for (diagonal, left, right) in [(1, 0, 2), (3, 2, 4), (5, 4, 6), (7, 6, 0)] {
            if side(diagonal) && side(left) && side(right) {
                expected |= 1 << diagonal;
            }
        }
        assert_eq!(Layout::Blob47.normalize(raw), expected);
        blobs.insert(expected);
        let tile = terrain.resolve(19, [0, 0], |p| {
            u16::from(p == [0, 0] || neighbours.contains(&p))
        });
        assert!(
            terrain.terrain(1).unwrap().masks[&expected]
                .iter()
                .any(|v| v.tile == tile)
        );
        let wang = raw & 15;
        let tile = terrain.resolve(19, [0, 0], |p| {
            corners
                .iter()
                .position(|&q| p == q)
                .filter(|&i| wang & (1 << i) != 0)
                .map_or(0, |_| 2)
        });
        if wang == 0 {
            assert_eq!(tile, 0);
        } else {
            assert!(
                terrain.terrain(2).unwrap().masks[&wang]
                    .iter()
                    .any(|v| v.tile == tile)
            );
        }
    }
    assert_eq!(blobs.len(), 47);
}

#[test]
fn editing_a_seam_rebuilds_only_changed_chunks_and_undo_restores_variants() {
    let mut layer = AutotileLayer::new(set(), 818);
    let initial = layer
        .paint([([-20, 3], 1), ([14, 2], 2), ([15, 2], 2), ([16, 2], 2)])
        .unwrap();
    let snapshot: Vec<_> = layer.cells().collect();
    let old_tile = layer.tile_at([15, 2]);
    let edit = layer.paint([([16, 2], 1)]).unwrap();
    assert_eq!(edit.terrain.len(), 1);
    assert_eq!(
        edit.dirty_chunks(NonZeroU16::new(16).unwrap()),
        [[0, 0], [1, 0]].into_iter().collect()
    );
    assert_eq!(
        layer
            .terrain_set()
            .terrain(layer.terrain_at([16, 2]))
            .unwrap()
            .ground
            .nav_cost,
        0
    );
    assert!(layer.paint([([16, 2], 2), ([17, 2], 99)]).is_err());
    assert_eq!(layer.terrain_at([16, 2]), 1);
    layer.paint([([16, 2], 2)]).unwrap();
    assert_eq!(layer.tile_at([15, 2]), old_tile);
    assert_eq!(layer.cells().collect::<Vec<_>>(), snapshot);
    let bytes = serde_json::to_vec(&snapshot).unwrap();
    let mut restored = AutotileLayer::new(set(), 818);
    let cells: Vec<([i32; 2], u16)> = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(restored.paint(cells).unwrap(), initial);
    assert!(layer.paint([([16, 2], 2)]).unwrap().tiles.is_empty());
}

#[test]
fn bounds_erase_and_invalid_sets_are_handled_before_mutation() {
    let mut bad = definition();
    bad.terrains.get_mut(&1).unwrap().masks.remove(&0);
    assert!(bad.compile().is_err());
    let mut bad = definition();
    bad.terrains
        .get_mut(&2)
        .unwrap()
        .masks
        .get_mut(&15)
        .unwrap()[0]
        .weight = 0;
    assert!(bad.compile().is_err());
    let mut layer = AutotileLayer::new(set(), 1);
    let p = [i32::MIN, i32::MAX];
    layer.paint([(p, 2)]).unwrap();
    assert_ne!(layer.tile_at(p), 0);
    assert!(!layer.paint([(p, 0)]).unwrap().tiles.is_empty());
    assert_eq!(layer.tile_at(p), 0);
    assert_eq!(layer.cells().count(), 0);
}

#[test]
fn authored_variant_selection_is_bit_exact() {
    let mut layer = AutotileLayer::new(set(), 0x123456789abcde);
    let stroke = (-16..17)
        .flat_map(|x| (-2..6).map(move |y| ([x, y], if (x + y) % 3 == 0 { 2 } else { 1 })));
    let changes = layer.paint(stroke).unwrap();
    let mut hash = 14695981039346656037u64;
    for ([x, y], tile) in changes.tiles {
        for byte in [x, y, tile].into_iter().flat_map(i32::to_le_bytes) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(1099511628211);
        }
    }
    assert_eq!(hash, 3_199_195_868_078_144_061);
}
