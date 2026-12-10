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
    assert!(catalog(&r, |_| Ok(png(2049, 1, 4))).is_err());
    let mut value = serde_json::to_value(&r).unwrap();
    value["version"] = json!(2);
    assert!(Recipe::from_json(value.to_string().as_bytes()).is_err());
    let r = recipe(
        json!({"kind":"rects","source":"body","regions":[{"id":"one","rect":[4294967295u32,0,100,1]}]}),
    );
    assert!(r.validate().is_err());
}
