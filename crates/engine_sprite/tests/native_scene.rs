#![cfg(all(
    feature = "aseprite-native",
    feature = "scene",
    not(target_family = "wasm")
))]
use engine_assets::{AssetPlugin, AssetServer};
use engine_core::{App, AppConfig, Transform};
use engine_scene::sprite_source::SpriteSource;
use engine_sprite::{AnimationPlayer, SpriteAnimationPlugin};
use std::time::Duration;
#[test]
fn reflected_scene_reference_spawns_and_authored_updates_do_not_override_gameplay_clip_every_frame()
{
    let mut app = App::new(AppConfig::default());
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/aseprite");
    app.add_plugin(AssetPlugin {
        base_dir: assets.to_string_lossy().into(),
    })
    .add_plugin(SpriteAnimationPlugin);
    let e = app.world.spawn((
        Transform::IDENTITY,
        SpriteSource {
            source: "layers_and_tags.aseprite".into(),
            sheet: "merged".into(),
            clip: "T1".into(),
        },
    ));
    for _ in 0..4 {
        app.tick_frame_with_dt(Duration::from_millis(17));
    }
    let handle = app.world.get::<&AnimationPlayer>(e).unwrap().set.clone();
    assert_eq!(
        app.world
            .get::<&AnimationPlayer>(e)
            .unwrap()
            .resolved_clip(),
        Some("T1")
    );
    assert!(
        app.resources
            .get::<AssetServer>()
            .unwrap()
            .get(&handle)
            .unwrap()
            .has_clip("T3")
    );
    app.world.get::<&mut AnimationPlayer>(e).unwrap().play("T3");
    for _ in 0..3 {
        app.tick_frame_with_dt(Duration::from_millis(17));
    }
    assert_eq!(
        app.world
            .get::<&AnimationPlayer>(e)
            .unwrap()
            .resolved_clip(),
        Some("T3")
    );
    app.world.get::<&mut SpriteSource>(e).unwrap().clip = "T2".into();
    app.tick_frame_with_dt(Duration::from_millis(17));
    assert_eq!(
        app.world
            .get::<&AnimationPlayer>(e)
            .unwrap()
            .resolved_clip(),
        Some("T2")
    );
    app.world.remove_one::<SpriteSource>(e).unwrap();
    app.tick_frame_with_dt(Duration::from_millis(17));
    assert!(app.world.get::<&AnimationPlayer>(e).is_err());
}
