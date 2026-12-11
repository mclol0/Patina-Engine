use engine_sprite_import::{Direction, Recipe, catalog, cook, schema};
use serde_json::{Value, json};

fn png(w: u32, h: u32, bias: u8) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut bytes, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        let rgba: Vec<_> = (0..h)
            .flat_map(|y| (0..w).flat_map(move |x| [x as u8, y as u8, bias, 255]))
            .collect();
        writer.write_image_data(&rgba).unwrap();
    }
    bytes
}
fn recipe(layout: Value) -> Recipe {
    serde_json::from_value(json!({
    "version":1,"id":"runner","name":"Runner","sources":[{"id":"body","path":"sprites/body.png"}],"layout":layout,"pivot":[1,2],"default_duration_ms":75
})).unwrap()
}
fn packed_pixel(sprite: &engine_sprite_import::CookedSprite, i: usize, x: u32, y: u32) -> [u8; 4] {
    let r = sprite.frames[i].rect;
    let at = (((r[1] + y) * sprite.width + r[0] + x) * 4) as usize;
    sprite.rgba[at..at + 4].try_into().unwrap()
}

#[test]
fn grid_by_counts_matches_cell_grid_and_crops_exact_source_pixels() {
    let args = json!({"kind":"sheet","source":"body","grid":{"kind":"cell_size","size":[3,2]},"margin":[1,2],"offset":[1,1],"spacing":[2,1]});
    let mut r = recipe(args);
    let source = png(16, 10, 73);
    let frames = catalog(&r, |_| Ok(source.clone())).unwrap();
    assert_eq!(frames.len(), 6);
    assert_eq!(frames[0].rect, [2, 3, 3, 2]);
    assert_eq!(frames[5].id, "body@2,1");
    assert_eq!(frames[5].rect, [12, 6, 3, 2]);
    let cooked = cook(&r, |_| Ok(source.clone())).unwrap();
    assert_eq!(cooked.clips[0].id, "default");
    assert_eq!(cooked.clips[0].name, "Runner");
    assert_eq!(cooked.frames[4].pivot, [1, 2]);
    assert_eq!(packed_pixel(&cooked, 5, 2, 1), [14, 7, 73, 255]);
    assert!(cooked.width * cooked.height < 16 * 10);
    if let engine_sprite_import::Layout::Sheet { grid, .. } = &mut r.layout {
        *grid = engine_sprite_import::Grid::Count {
            columns: 3,
            rows: 2,
        };
    }
    assert_eq!(frames, catalog(&r, |_| Ok(source.clone())).unwrap());
    assert!(catalog(&r, |_| Ok(png(17, 10, 98))).is_err());
}

#[test]
fn independent_pngs_keep_key_across_rename_reorder_and_detect_removed_pick() {
    let mut r:Recipe=serde_json::from_value(json!({"version":1,"id":"game.logo","name":"Logo","sources":[{"id":"a","path":"a.png"},{"id":"b","path":"b.png"}],"layout":{"kind":"images"},
        "clips":[{"id":"intro","name":"Intro sequence","direction":"pingpong_reverse","repeat":2,"frames":[{"frame":"b","pivot":[-1,3],"duration_ms":32,"events":["bell"]},{"frame":"a"},{"frame":"b","duration_ms":101}]}]})).unwrap();
    let read = |path: &str| {
        Ok(if path == "a.png" {
            png(2, 3, 11)
        } else {
            png(4, 1, 29)
        })
    };
    let one = cook(&r, read).unwrap();
    assert_eq!(
        one.frames.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
        ["b", "a", "b"]
    );
    assert_eq!(one.frames[0].rect, one.frames[2].rect);
    assert_eq!(one.frames[0].duration_ms, 32);
    assert_eq!(one.frames[0].pivot, [-1, 3]);
    assert_eq!(one.frames[0].events, ["bell"]);
    assert_eq!(one.clips[0].direction, Direction::PingPongReverse);
    assert_eq!(one.clips[0].repeat, Some(2));
    assert_eq!(packed_pixel(&one, 1, 1, 2), [1, 2, 11, 255]);
    r.sources[1].path = "sprites/renamed-b.png".into();
    r.sources.reverse();
    let two = cook(&r, read).unwrap();
    assert_eq!(one.clips, two.clips);
    assert_eq!(one.frames, two.frames);
    assert_eq!(one.rgba, two.rgba);
    r.sources.remove(0);
    let err = cook(&r, read).unwrap_err();
    assert!(err.contains("missing frame") && err.contains("intro"));
}

#[test]
fn manual_rects_check_bounds_and_grid_ids_survive_sheet_expansion() {
    let r =
        recipe(json!({"kind":"rects","source":"body","regions":[{"id":"eyes","rect":[2,1,2,2]}]}));
    let cooked = cook(&r, |_| Ok(png(4, 4, 7))).unwrap();
    assert_eq!(packed_pixel(&cooked, 0, 0, 0), [2, 1, 7, 255]);
    assert!(
        cook(&r, |_| Ok(png(3, 4, 7)))
            .unwrap_err()
            .contains("outside")
    );
    let mut r =
        recipe(json!({"kind":"sheet","source":"body","grid":{"kind":"cell_size","size":[2,2]}}));
    r.clips = serde_json::from_value(
        json!([{"id":"walk","name":"Walk","frames":[{"frame":"body@1,1"}]}]),
    )
    .unwrap();
    for width in [4, 8] {
        let c = cook(&r, |_| Ok(png(width, 4, 13))).unwrap();
        assert_eq!(packed_pixel(&c, 0, 0, 0), [2, 2, 13, 255]);
    }
    assert!(
        cook(&r, |_| Ok(png(2, 4, 13)))
            .unwrap_err()
            .contains("body@1,1")
    );
}

#[test]
fn provenance_paths_versions_duplicates_and_source_budgets_are_validated() {
    let mut r = recipe(json!({"kind":"images"}));
    assert!(schema()["$defs"]["grid"]["oneOf"].is_array());
    for path in [
        "../private.png",
        "a//b.png",
        "file:///a.png",
        "/a.png",
        "%2e%2e/image.png",
        "a.png?q=x",
        "a\\b.png",
    ] {
        r.sources[0].path = path.into();
        assert!(catalog(&r, |_| panic!("invalid path was opened")).is_err());
    }
    r.sources[0].path = "sprites/v1.1/正常.png".into();
    r.sources.push(r.sources[0].clone());
    assert!(r.validate().is_err());
    r.sources.pop();
    assert!(catalog(&r, |_| Ok(vec![0; 25])).is_err());
    // Sources may exceed the WebGL2 side, up to the WebGPU and desktop side.
    assert!(catalog(&r, |_| Ok(png(2049, 1, 4))).is_ok());
    assert!(catalog(&r, |_| Ok(png(4097, 1, 4))).is_err());
    let mut value = serde_json::to_value(&r).unwrap();
    value["version"] = json!(2);
    assert!(Recipe::from_json(value.to_string().as_bytes()).is_err());
    let r = recipe(
        json!({"kind":"rects","source":"body","regions":[{"id":"one","rect":[4294967295u32,0,100,1]}]}),
    );
    assert!(r.validate().is_err());
}

#[test]
fn layered_psd_recipes_support_merged_combos_per_layer_frames_hitboxes_and_sheet_slicing() {
    use engine_sprite_import::{PsdBlendMode, PsdWriteEntry, encode_psd_rgba8};

    let solid = |rgba: [u8; 4], w: usize, h: usize| -> Vec<u8> {
        let mut out = Vec::with_capacity(w * h * 4);
        for _ in 0..(w * h) {
            out.extend_from_slice(&rgba);
        }
        out
    };
    let body = solid([210, 72, 64, 255], 8, 8);
    let helm = solid([52, 188, 240, 255], 4, 4);
    let shade = solid([128, 128, 128, 255], 4, 4);
    let guide = solid([255, 0, 255, 255], 8, 8);

    let psd_bytes = encode_psd_rgba8(
        8,
        8,
        &[
            PsdWriteEntry::Pixel {
                name: "Body",
                left: 0,
                top: 0,
                width: 8,
                height: 8,
                opacity: 255,
                visible: true,
                blend: PsdBlendMode::Normal,
                rgba8: &body,
            },
            PsdWriteEntry::GroupEnd,
            PsdWriteEntry::Pixel {
                name: "Shade",
                left: 0,
                top: 4,
                width: 4,
                height: 4,
                opacity: 255,
                visible: true,
                blend: PsdBlendMode::Multiply,
                rgba8: &shade,
            },
            PsdWriteEntry::Pixel {
                name: "Helmet",
                left: 2,
                top: 0,
                width: 4,
                height: 4,
                opacity: 255,
                visible: true,
                blend: PsdBlendMode::Normal,
                rgba8: &helm,
            },
            PsdWriteEntry::GroupHeader {
                name: "Armor",
                visible: true,
                opacity: 255,
            },
            PsdWriteEntry::Pixel {
                name: "Guide",
                left: 0,
                top: 0,
                width: 8,
                height: 8,
                opacity: 255,
                visible: false,
                blend: PsdBlendMode::Normal,
                rgba8: &guide,
            },
        ],
        true,
    )
    .unwrap();

    // 1. One PSD file referenced twice with distinct layer subsets in Layout::Images.
    let combo_recipe: Recipe = serde_json::from_value(json!({
        "version": 1,
        "id": "knight",
        "name": "Knight",
        "sources": [
            {"id": "armored", "path": "sprites/knight.psd"},
            {"id": "unarmored", "path": "sprites/knight.psd", "psd": {"layers": ["Body"]}}
        ],
        "layout": {"kind": "images"}
    }))
    .unwrap();
    let combo = cook(&combo_recipe, |_| Ok(psd_bytes.clone())).unwrap();
    assert_eq!(combo.frames.len(), 2);
    assert_eq!(packed_pixel(&combo, 0, 3, 1), [52, 188, 240, 255]); // Helmet over Body
    assert_eq!(packed_pixel(&combo, 0, 1, 5), [105, 36, 32, 255]); // Multiply Shade over Body
    assert_eq!(packed_pixel(&combo, 1, 3, 1), [210, 72, 64, 255]); // Body only
    assert_eq!(packed_pixel(&combo, 1, 1, 5), [210, 72, 64, 255]); // No Shade

    // 2. Layout::PsdLayers extracts each visible pixel layer as an individual frame with hitboxes.
    let layers_recipe: Recipe = serde_json::from_value(json!({
        "version": 1,
        "id": "knight_parts",
        "name": "Knight Parts",
        "sources": [{"id": "sheet", "path": "sprites/knight.psd"}],
        "layout": {"kind": "psd_layers", "source": "sheet", "include_hidden": false},
        "clips": [{
            "id": "swap",
            "name": "Swap",
            "frames": [
                {"frame": "sheet@Body", "duration_ms": 100},
                {"frame": "sheet@Armor/Helmet", "duration_ms": 100}
            ]
        }],
        "hitboxes": {
            "frames": {
                "sheet@Body": [{"id": 1, "rect": [0, 0, 8, 8], "sensor": false}]
            }
        }
    }))
    .unwrap();
    let frames = catalog(&layers_recipe, |_| Ok(psd_bytes.clone())).unwrap();
    assert_eq!(
        frames.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
        ["sheet@Body", "sheet@Armor/Shade", "sheet@Armor/Helmet"]
    );
    let cooked_parts = cook(&layers_recipe, |_| Ok(psd_bytes.clone())).unwrap();
    assert_eq!(cooked_parts.frames.len(), 2);
    assert_eq!(packed_pixel(&cooked_parts, 0, 0, 0), [210, 72, 64, 255]);
    assert_eq!(packed_pixel(&cooked_parts, 1, 0, 0), [0, 0, 0, 0]);
    assert_eq!(packed_pixel(&cooked_parts, 1, 3, 1), [52, 188, 240, 255]);

    // 3. Reject PSD options on a PNG source cleanly.
    let bad: Recipe = serde_json::from_value(json!({
        "version": 1,
        "id": "bad",
        "name": "Bad",
        "sources": [{"id": "a", "path": "a.png", "psd": {"include_hidden": true}}],
        "layout": {"kind": "images"}
    }))
    .unwrap();
    assert!(bad.validate().is_err());
}

#[test]
fn atlases_that_fit_webgl2_stay_within_it_and_larger_frames_use_the_webgpu_side() {
    use engine_sprite_import::{MAX_SIDE_WEBGL2, exceeds_webgl2_texture_side};
    // Three 1024x1024 frames pack smallest as 3072x1024, but 2048x2048 fits every backend.
    let r: Recipe = serde_json::from_value(json!({"version":1,"id":"tiles","name":"Tiles","sources":[
        {"id":"a","path":"a.png"},{"id":"b","path":"b.png"},{"id":"c","path":"c.png"}],"layout":{"kind":"images"}}))
    .unwrap();
    let tile = png(1024, 1024, 5);
    let cooked = cook(&r, |_| Ok(tile.clone())).unwrap();
    assert!(
        cooked.width <= MAX_SIDE_WEBGL2 && cooked.height <= MAX_SIDE_WEBGL2,
        "{}x{}",
        cooked.width,
        cooked.height
    );
    assert!(!exceeds_webgl2_texture_side(cooked.width, cooked.height));

    // A frame wider than the WebGL2 side cooks on the WebGPU and desktop side, pixel for pixel.
    let r: Recipe =
        serde_json::from_value(json!({"version":1,"id":"banner","name":"Banner","sources":[
        {"id":"wide","path":"wide.png"}],"layout":{"kind":"images"}}))
        .unwrap();
    let cooked = cook(&r, |_| Ok(png(2560, 8, 9))).unwrap();
    assert_eq!((cooked.width, cooked.height), (2560, 8));
    assert!(exceeds_webgl2_texture_side(cooked.width, cooked.height));
    assert_eq!(packed_pixel(&cooked, 0, 2559, 3), [255, 3, 9, 255]);
}
