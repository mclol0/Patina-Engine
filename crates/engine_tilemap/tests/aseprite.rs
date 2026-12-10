#![cfg(feature = "aseprite-native")]

use engine_aseprite::{CelData, LayerKind, SpriteFile, decode};
use engine_assets::{AssetServer, ImageAsset};
use engine_tilemap::{TileExtractParams, TilemapConfig, aseprite::import};

macro_rules! data {
    ($name:literal) => {
        include_bytes!(concat!("../../../testdata/aseprite/", $name))
    };
}

// Use the same extracted rectangles, offsets and flips consumed by the GPU sprite batcher.
// These exported tile fixtures use opaque pixels over transparent pixels.
fn extracted(file: &SpriteFile, frame: usize) -> Vec<u8> {
    let imported = import(file, frame, false, 2048).unwrap();
    let mut assets = AssetServer::new("");
    let map = imported.into_tilemap(TilemapConfig::default(), &mut assets);
    let mut tiles = Vec::new();
    assert!(map.extract_into(&mut tiles, &TileExtractParams::default()) > 0);
    let mut out = ImageAsset::solid(file.width.into(), file.height.into(), [0; 4]);
    for tile in tiles {
        let atlas = assets.get(&tile.image).unwrap();
        let rect = tile.source_rect.unwrap();
        let left = tile.translation.truncate() - tile.pivot;
        for y in 0..rect.height {
            for x in 0..rect.width {
                let dx = left.x as i32 + x as i32;
                let dy = left.y as i32 + y as i32;
                if dx < 0 || dy < 0 || dx >= out.width as i32 || dy >= out.height as i32 {
                    continue;
                }
                let sx = rect.x + if tile.flip_x { rect.width - 1 - x } else { x };
                let sy = rect.y + if tile.flip_y { rect.height - 1 - y } else { y };
                let src = ((sy * atlas.width + sx) * 4) as usize;
                let px = &atlas.rgba8[src..src + 4];
                if px[3] == 0 {
                    continue;
                }
                let dst = ((dy as u32 * out.width + dx as u32) * 4) as usize;
                out.rgba8[dst..dst + 4].copy_from_slice(px);
                out.rgba8[dst + 3] = (f32::from(px[3]) * tile.tint.a).round() as u8;
            }
        }
    }
    out.rgba8
}
fn equal(expected: &[u8], actual: &[u8]) {
    assert_eq!(expected.len(), actual.len());
    for (at, (p, q)) in expected
        .as_chunks::<4>()
        .0
        .iter()
        .zip(actual.as_chunks::<4>().0)
        .enumerate()
    {
        assert!(
            p == q || p[3] == 0 && q[3] == 0,
            "pixel {at}: {p:?} != {q:?}"
        );
    }
}
#[test]
fn original_editor_exports_match_real_extracted_tiles_with_rgba_gray_and_indexed_atlases() {
    for (doc, png) in [
        (
            data!("tilemap.aseprite").as_slice(),
            data!("tilemap.png").as_slice(),
        ),
        (
            data!("tilemap_grayscale.aseprite").as_slice(),
            data!("tilemap_grayscale.png").as_slice(),
        ),
        (
            data!("tilemap_indexed.aseprite").as_slice(),
            data!("tilemap_indexed.png").as_slice(),
        ),
    ] {
        let file = decode(doc).unwrap();
        let map = import(&file, 0, false, 2048).unwrap();
        let layer = &map.project.levels().next().unwrap().layers[0];
        assert_eq!(layer.identifier, "Tilemap 1");
        assert_eq!(layer.grid_size, 16);
        assert!(layer.tiles.iter().all(|t| t.tile_id > 0));
        assert_eq!(layer.tiles.len(), 4);
        let oracle = ImageAsset::from_png_bytes(png).unwrap();
        equal(&oracle.rgba8, &extracted(&file, 0));
    }
}

#[test]
fn all_eight_orientations_keep_authored_tile_id_and_match_the_source_compositor() {
    let mut file = decode(data!("tilemap.aseprite")).unwrap();
    let base = import(&file, 0, false, 2048)
        .unwrap()
        .project
        .levels()
        .next()
        .unwrap()
        .layers[0]
        .tiles[0]
        .tile_id;
    for flags in 0..8 {
        let cel = file.frames[0].cels.values_mut().next().unwrap();
        cel.x = -3;
        cel.y = 2;
        let CelData::Tiles { bytes, masks, .. } = &mut cel.data else {
            panic!("missing tilemap")
        };
        let mut word = base as u32;
        for (i, mask) in masks[1..].iter().enumerate() {
            if flags & (1 << i) != 0 {
                word |= mask;
            }
        }
        bytes[..4].copy_from_slice(&word.to_le_bytes());
        let imported = import(&file, 0, false, 2048).unwrap();
        let l = &imported.project.levels().next().unwrap().layers[0];
        assert_eq!(l.tiles[0].tile_id, base);
        assert_eq!(l.px_total_offset.to_array(), [-3, 2]);
        equal(&file.render_frame(0).unwrap(), &extracted(&file, 0));
    }
}

#[test]
fn frame_selection_keeps_sparse_cells_link_placement_opacity_and_target_limits() {
    let mut file = decode(data!("tilemap_empty_edges.aseprite")).unwrap();
    for i in 0..file.frames.len() {
        equal(&file.render_frame(i).unwrap(), &extracted(&file, i));
    }
    let key = *file.frames[0].cels.keys().next().unwrap();
    let later = file.frames[1].cels.get_mut(&key).unwrap();
    later.x = 31;
    later.y = 19;
    later.opacity = 93;
    later.data = CelData::Link(0);
    let map = import(&file, 1, false, 2048).unwrap();
    let layer = &map.project.levels().next().unwrap().layers[0];
    assert_eq!(layer.origin.to_array(), [31., 19.]);
    assert!((layer.opacity - 93. / 255.).abs() < 0.00001);
    equal(&file.render_frame(1).unwrap(), &extracted(&file, 1));
    assert!(
        import(&file, 1, false, 16)
            .err()
            .unwrap()
            .contains("texture limit")
    );
    assert!(import(&file, 2, false, 2048).is_err());
    file.layers[usize::from(key)].flags &= !1;
    assert!(import(&file, 0, false, 2048).is_err());
    assert!(import(&file, 0, true, 2048).is_ok());
}

#[test]
fn multiple_layer_specific_square_sizes_are_preserved_rectangular_cells_get_a_diagnostic() {
    let mut file = decode(data!("tilemap_multi.aseprite")).unwrap();
    assert!(
        import(&file, 0, false, 2048)
            .err()
            .unwrap()
            .contains("20 × 16")
    );
    let tile = &mut file.tilesets[0];
    tile.width = 8;
    tile.height = 8;
    let length = 8 * 8 * tile.count as usize * file.format.bytes_per_pixel();
    tile.pixels.as_mut().unwrap().truncate(length);
    let map = import(&file, 0, false, 2048).unwrap();
    let layers = &map.project.levels().next().unwrap().layers;
    assert_eq!(layers.len(), 2);
    assert_eq!(
        layers.iter().map(|l| l.grid_size).collect::<Vec<_>>(),
        [16, 8]
    );
    assert_eq!(layers[0].px_total_offset.to_array(), [32, 48]);
    assert_eq!(layers[1].px_total_offset.to_array(), [0, 16]);
    assert_eq!(map.images.len(), 2);
    let image_layer = file
        .layers
        .iter_mut()
        .find(|l| l.kind == LayerKind::Image)
        .unwrap();
    image_layer.flags &= !1;
    equal(&file.render_frame(0).unwrap(), &extracted(&file, 0));
}

#[test]
fn a_standalone_palette_includes_unplaced_tilesets_with_authored_ids() {
    let file = decode(data!("tileset.aseprite")).unwrap();
    let sets = engine_tilemap::aseprite::import_tilesets(&file, 0, 4096).unwrap();
    assert_eq!(sets.len(), 2);
    for ((set, image), original) in sets.iter().zip(&file.tilesets) {
        assert_eq!(set.uid, i64::from(original.id));
        assert_eq!(set.identifier, original.name);
        let mut pixels = Vec::new();
        let side = set.tile_grid_size;
        for i in 0..original.count {
            for y in 0..side {
                let src_x = i % set.columns * side;
                let src_y = i / set.columns * side + y;
                let start = ((src_y * image.width + src_x) * 4) as usize;
                pixels.extend_from_slice(&image.rgba8[start..start + side as usize * 4]);
            }
        }
        assert_eq!(pixels.as_slice(), original.pixels.as_deref().unwrap());
    }
}
