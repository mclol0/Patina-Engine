#![cfg(all(
    feature = "sprite-import",
    feature = "scene",
    not(target_family = "wasm")
))]
use engine_assets::{AssetServer, ImageAsset};
use engine_core::{Resources, World};
use engine_render::Sprite;
use engine_scene::sprite_source::SpriteSource;
use engine_sprite::{
    AnimationPlayer, AnimationSet, PlayDirection,
    png_import::{PngRecipeStatus, build_animation_set, sync_scene_recipes},
};
use engine_sprite_import::{Recipe, cook_with_images};

const DOC: &str = r#"{"version":1,"id":"badge","name":"Badge","sources":[{"id":"art","path":"art.png"}],"layout":{"kind":"sheet","source":"art","grid":{"kind":"count","columns":2,"rows":1}},"clips":[{"id":"idle-key","name":"Idle","direction":"reverse","frames":[{"frame":"art@0,0","duration_ms":40,"pivot":[-2,1]},{"frame":"art@1,0","duration_ms":150,"pivot":[2,2],"events":["chime"]}]}]}"#;
#[test]
fn projected_animation_uses_real_direction_timing_pivots_and_callbacks() {
    let recipe = Recipe::from_json(DOC.as_bytes()).unwrap();
    let image = ImageAsset::solid(4, 2, [20, 30, 40, 255]);
    let cooked = cook_with_images(&recipe, |_| Some(&image)).unwrap();
    let mut server = AssetServer::new("");
    let set = build_animation_set(cooked, &mut server);
    assert_eq!(set.clip("Idle").unwrap().direction, PlayDirection::Reverse);
    assert_eq!(set.frame(0).unwrap().duration_ms, 40);
    assert_eq!(set.pivot(0).unwrap().to_array(), [-2., 1.]);
    let h = server.insert(set);
    let set = server.get(&h).unwrap();
    let mut player = AnimationPlayer::new(h.clone()).with_clip("Idle");
    assert!(player.resolve(set));
    assert_eq!(player.current_frame(), Some(1));
    let mut sprite = Sprite::new(set.image.clone());
    player.apply(set, &mut sprite);
    assert_eq!(sprite.source_rect, Some(set.frames()[1].rect));
    assert_eq!(sprite.pivot.to_array(), [2., 2.]);
    assert_eq!(set.frames()[1].events, ["chime"]);
}

#[test]
fn scene_source_reimport_updates_instances_and_preserves_last_good_binding() {
    use std::{fs, path::PathBuf};
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/recipe-scene-test-{}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    // Hot reload compares modification time and length. The 4- and 3-pixel-wide images encode
    // to the same length, and on Windows two quick writes can share a timestamp, so give each
    // write its own time.
    let base_time = std::time::SystemTime::now();
    let writes = std::cell::Cell::new(0u64);
    let write_png = |w: u32, c: u8| {
        let mut data = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut data, w, 2);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&[c, 0, 0, 255].repeat((w * 2) as usize))
                .unwrap();
        }
        fs::write(dir.join("art.png"), data).unwrap();
        writes.set(writes.get() + 1);
        fs::File::options()
            .write(true)
            .open(dir.join("art.png"))
            .unwrap()
            .set_modified(base_time + std::time::Duration::from_secs(writes.get()))
            .unwrap();
    };
    write_png(4, 18);
    fs::write(dir.join("badge.sprite.json"), DOC).unwrap();
    let mut res = Resources::new();
    res.insert(AssetServer::new(dir.to_str().unwrap()));
    let mut world = World::new();
    let reference = SpriteSource {
        source: "badge.sprite.json".into(),
        sheet: "merged".into(),
        clip: "idle-key".into(),
    };
    let first = world.spawn((reference.clone(),));
    let second = world.spawn((reference,));
    let step = |world: &mut World, res: &mut Resources| {
        let mut assets = res.remove::<AssetServer>().unwrap();
        assets.pump(res);
        res.insert(assets);
        sync_scene_recipes(world, res);
    };
    for _ in 0..6 {
        step(&mut world, &mut res);
    }
    let set = world.get::<&AnimationPlayer>(first).unwrap().set.clone();
    assert_eq!(set, world.get::<&AnimationPlayer>(second).unwrap().set);
    assert_eq!(
        world.get::<&AnimationPlayer>(first).unwrap().clip(),
        Some("Idle")
    );
    write_png(3, 99);
    for _ in 0..5 {
        step(&mut world, &mut res);
    }
    assert!(
        world
            .get::<&PngRecipeStatus>(first)
            .unwrap()
            .error
            .as_ref()
            .unwrap()
            .contains("divide")
    );
    assert_eq!(world.get::<&AnimationPlayer>(first).unwrap().set, set);
    write_png(6, 99);
    for _ in 0..5 {
        step(&mut world, &mut res);
    }
    assert!(
        world
            .get::<&PngRecipeStatus>(first)
            .unwrap()
            .error
            .is_none()
    );
    let new_set = world.get::<&AnimationPlayer>(first).unwrap().set.clone();
    assert_ne!(set, new_set);
    let cooked: &AnimationSet = res.get::<AssetServer>().unwrap().get(&new_set).unwrap();
    assert_eq!(cooked.frames()[0].source_size.x, 3);
    assert_eq!(
        res.get::<AssetServer>()
            .unwrap()
            .get(&cooked.image)
            .unwrap()
            .rgba8[0],
        99
    );
    world.remove_one::<SpriteSource>(first).unwrap();
    step(&mut world, &mut res);
    assert!(world.get::<&AnimationPlayer>(first).is_err() && world.get::<&Sprite>(first).is_err());
    assert!(world.get::<&AnimationPlayer>(second).is_ok());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn scene_psd_recipe_loads_composites_recovers_from_corrupt_write_and_hot_reloads() {
    use engine_sprite_import::{PsdBlendMode, PsdWriteEntry, encode_psd_rgba8};
    use std::{fs, path::PathBuf};

    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/psd-scene-test-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let make_psd = |body_rgb: [u8; 3]| {
        let mut body = Vec::with_capacity(4 * 4 * 4);
        for _ in 0..16 {
            body.extend_from_slice(&[body_rgb[0], body_rgb[1], body_rgb[2], 255]);
        }
        let mut badge = Vec::with_capacity(2 * 2 * 4);
        for _ in 0..4 {
            badge.extend_from_slice(&[40, 220, 180, 255]);
        }
        encode_psd_rgba8(
            4,
            4,
            &[
                PsdWriteEntry::Pixel {
                    name: "Body",
                    left: 0,
                    top: 0,
                    width: 4,
                    height: 4,
                    opacity: 255,
                    visible: true,
                    blend: PsdBlendMode::Normal,
                    rgba8: &body,
                },
                PsdWriteEntry::Pixel {
                    name: "Badge",
                    left: 2,
                    top: 0,
                    width: 2,
                    height: 2,
                    opacity: 255,
                    visible: true,
                    blend: PsdBlendMode::Normal,
                    rgba8: &badge,
                },
            ],
            true,
        )
        .unwrap()
    };

    fs::write(dir.join("knight.psd"), make_psd([200, 60, 50])).unwrap();
    fs::write(
        dir.join("knight.sprite.json"),
        r#"{"version":1,"id":"knight","name":"Knight","sources":[{"id":"art","path":"knight.psd"}],"layout":{"kind":"images"}}"#,
    )
    .unwrap();

    let mut res = Resources::new();
    res.insert(AssetServer::new(dir.to_str().unwrap()));
    let mut world = World::new();
    let entity = world.spawn((SpriteSource {
        source: "knight.sprite.json".into(),
        sheet: "merged".into(),
        clip: "default".into(),
    },));

    let step = |world: &mut World, res: &mut Resources| {
        let mut assets = res.remove::<AssetServer>().unwrap();
        assets.pump(res);
        res.insert(assets);
        sync_scene_recipes(world, res);
    };
    for _ in 0..6 {
        step(&mut world, &mut res);
    }
    let first_set = world.get::<&AnimationPlayer>(entity).unwrap().set.clone();
    {
        let assets = res.get::<AssetServer>().unwrap();
        let set = assets.get(&first_set).unwrap();
        let img = assets.get(&set.image).unwrap();
        assert_eq!(&img.rgba8[0..4], &[200, 60, 50, 255]);
        assert_eq!(&img.rgba8[8..12], &[40, 220, 180, 255]);
    }

    // Corrupt PSD write keeps last-good AnimationSet active and reports status error.
    fs::write(dir.join("knight.psd"), b"BROKEN_PSD").unwrap();
    for _ in 0..5 {
        step(&mut world, &mut res);
    }
    assert!(
        world
            .get::<&PngRecipeStatus>(entity)
            .unwrap()
            .error
            .is_some()
    );
    assert_eq!(
        world.get::<&AnimationPlayer>(entity).unwrap().set,
        first_set
    );

    // Valid updated PSD hot-reloads cleanly with new pixels.
    fs::write(dir.join("knight.psd"), make_psd([70, 130, 240])).unwrap();
    for _ in 0..5 {
        step(&mut world, &mut res);
    }
    assert!(
        world
            .get::<&PngRecipeStatus>(entity)
            .unwrap()
            .error
            .is_none()
    );
    let second_set = world.get::<&AnimationPlayer>(entity).unwrap().set.clone();
    assert_ne!(first_set, second_set);
    {
        let assets = res.get::<AssetServer>().unwrap();
        let set = assets.get(&second_set).unwrap();
        let img = assets.get(&set.image).unwrap();
        assert_eq!(&img.rgba8[0..4], &[70, 130, 240, 255]);
    }
    fs::remove_dir_all(dir).unwrap();
}
