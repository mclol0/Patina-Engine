#![cfg(all(feature = "animator", feature = "sprite-import"))]
use engine_assets::{AssetServer, Handle, ImageAsset};
use engine_core::{
    App, AppConfig, EventReader, Events,
    animator::{Controller, Definition, Instance, Value},
};
use engine_render::Sprite;
use engine_sprite::{
    AnimationEventKind, AnimationPlayer, AnimationSet, SpriteAnimationEvent, SpriteAnimationPlugin,
    animator::AnimatorIssue, png_import::build_animation_set,
};
use engine_sprite_import::{Recipe, cook_with_images};
use std::time::Duration;
const SOURCE: &str = include_str!("../../../testdata/animator/courier.sprite.json");
const DEFINITION: &str = include_str!("../../../testdata/animator/courier.json");
fn ready(server: &mut AssetServer, rename: bool) -> Handle<AnimationSet> {
    let mut recipe = Recipe::from_json(SOURCE.as_bytes()).unwrap();
    if rename {
        recipe
            .clips
            .iter_mut()
            .find(|c| c.id == "signal")
            .unwrap()
            .name = "Signal (reimported)".into();
    }
    let image =
        ImageAsset::from_png_bytes(include_bytes!("../../../testdata/animator/courier.png"))
            .unwrap();
    let cooked = cook_with_images(&recipe, |_| Some(&image)).unwrap();
    let set = build_animation_set(cooked, server);
    server.insert(set)
}
#[test]
fn fixed_update_selects_real_reimported_clip_ids_and_emits_each_frame_event_once() {
    let mut app = App::new(AppConfig {
        fixed_hz: 60.,
        ..Default::default()
    });
    app.add_plugin(SpriteAnimationPlugin);
    let mut server = AssetServer::new("");
    let set = ready(&mut server, false);
    let image = server.get(&set).unwrap().image.clone();
    app.insert_resource(server);
    let def: Definition = serde_json::from_str(DEFINITION).unwrap();
    let mut initial_player = AnimationPlayer::new(set.clone()).with_clip("Travel");
    initial_player.resolve(
        app.resources
            .get::<AssetServer>()
            .unwrap()
            .get(&set)
            .unwrap(),
    );
    let actor = app.world.spawn((
        Controller::new(def.clone()).unwrap(),
        initial_player,
        Sprite::new(image),
    ));
    app.tick_frame_with_dt(Duration::ZERO);
    assert!(
        app.resources
            .get::<Events<SpriteAnimationEvent>>()
            .unwrap()
            .is_empty()
    );
    let dt = Duration::from_secs_f64(1. / 60.);
    let mut reader = EventReader::default();
    let mut names = vec![];
    for tick in 1..=40 {
        if tick == 2 {
            let mut s = app.world.get::<&mut Instance>(actor).unwrap();
            s.set("moving", Value::Bool(true)).unwrap();
            s.trigger("wave").unwrap();
        }
        app.tick_frame_with_dt(dt);
        let state = app.world.get::<&Instance>(actor).unwrap();
        if tick == 2 {
            assert_eq!(state.snapshot().state, "signal");
        }
        if tick == 30 {
            assert_eq!(state.snapshot().state, "walk");
        }
        for e in reader.read(app.resources.get::<Events<SpriteAnimationEvent>>().unwrap()) {
            if let AnimationEventKind::FrameEntered { events, .. } = &e.event.kind {
                for name in events {
                    names.push((tick, name.clone()));
                }
            }
        }
    }
    assert_eq!(
        names
            .iter()
            .filter(|(_, s)| s == "flag_up")
            .collect::<Vec<_>>(),
        [&(15, "flag_up".to_owned())]
    );
    assert!(names.iter().any(|(_, s)| s == "step"));
    assert!(names.iter().all(|(tick, name)| *tick > 1 || name != "step"));
    let replacement = ready(app.resources.get_mut::<AssetServer>().unwrap(), true);
    app.world
        .insert_one(actor, AnimationPlayer::new(replacement))
        .unwrap();
    app.world
        .get::<&mut Instance>(actor)
        .unwrap()
        .trigger("wave")
        .unwrap();
    app.tick_frame_with_dt(dt);
    assert_eq!(
        app.world.get::<&AnimationPlayer>(actor).unwrap().clip(),
        Some("Signal (reimported)")
    );
    let mut bad = def;
    bad.states.get_mut("signal").unwrap().clip = "missing".into();
    app.world
        .insert_one(actor, Controller::new(bad).unwrap())
        .unwrap();
    app.tick_frame_with_dt(dt);
    assert!(
        app.world
            .get::<&AnimatorIssue>(actor)
            .unwrap()
            .0
            .contains("states.signal")
    );
    app.world.remove_one::<Controller>(actor).unwrap();
    app.tick_frame_with_dt(dt);
    assert!(
        app.world.get::<&Instance>(actor).is_err()
            && app.world.get::<&AnimatorIssue>(actor).is_err()
    );
}
