#![cfg(all(
    feature = "sprite-import",
    feature = "scene",
    not(target_arch = "wasm32")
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
