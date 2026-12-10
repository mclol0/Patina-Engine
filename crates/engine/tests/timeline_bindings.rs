#![cfg(all(
    feature = "timeline",
    feature = "script",
    feature = "audio",
    feature = "assets"
))]
use engine::{
    assets::{AssetServer, AudioAsset},
    audio::{Audio, AudioSettings},
    cinematics::{apply_transforms, dispatch_audio, dispatch_script},
    core::{Transform, World},
    script::ScriptRuntime,
    timeline::{Player, Timeline},
};
#[test]
fn checked_actor_and_sound_bindings_commit_to_the_existing_ecs_audio_and_script_runtime() {
    let data: Timeline =
        serde_json::from_str(include_str!("../../../testdata/timeline/gate-intro.json")).unwrap();
    let mut p = Player::new(&data).unwrap();
    p.play();
    let cues = p.advance(1800);
    let mut world = World::new();
    let a = world.spawn((Transform::from_xyz(2., 3., 7.),));
    let b = world.spawn((Transform::from_xy(5., 0.),));
    let f = p.snapshot();
    assert!(apply_transforms(&mut world, &f, &[("ranger".into(), a)].into()).is_err());
    assert_eq!(world.get::<&Transform>(a).unwrap().position.x, 2.);
    apply_transforms(
        &mut world,
        &f,
        &[("ranger".into(), a), ("warden".into(), b)].into(),
    )
    .unwrap();
    assert_eq!(
        world.get::<&Transform>(a).unwrap().position.to_array(),
        [174., 108., 7.]
    );
    let mut runtime = ScriptRuntime::new();
    assert!(dispatch_script(&cues, &mut runtime, 1950, &Default::default()).is_err());
    assert!(runtime.checkpoint().timers.is_empty());
    dispatch_script(
        &cues,
        &mut runtime,
        1950,
        &[
            ("ranger".into(), 2),
            ("warden".into(), 3),
            ("gate".into(), 5),
        ]
        .into(),
    )
    .unwrap();
    let cp = runtime.checkpoint();
    assert_eq!(cp.timers.len(), 3);
    assert_eq!(cp.timers[1].target, 5);
    assert_eq!(cp.timers[1].due_tick, 1950);
    let mut audio = Audio::new(AudioSettings::default());
    let mut server = AssetServer::new("");
    let h = server.insert(AudioAsset {
        path: "cue.wav".into(),
        format: engine::assets::AudioFormat::Wav,
        bytes: engine::audio::encode_wav(&[0., 0.25, 0.], 1, 8000),
        loop_meta: None,
    });
    assert!(dispatch_audio(&cues, &mut audio, &Default::default()).is_err());
    assert_eq!(
        dispatch_audio(
            &cues,
            &mut audio,
            &[
                ("gate-bell".into(), h.clone()),
                ("stone-step".into(), h.clone()),
                ("gate-latch".into(), h)
            ]
            .into()
        )
        .unwrap()
        .len(),
        4
    );
}
