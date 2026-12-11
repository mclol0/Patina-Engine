//! An acoustics field test. Walk around the stone divider and ring the surveyor's beacon.
use engine::{
    acoustics::{footstep_surfaces, voice_profile},
    assets::{AudioAsset, AudioFormat},
    audio::{
        Audio, AudioEmitter2d, AudioPlugin, SfxParams, VoiceId,
        adaptive::{AdaptiveScore, ReverbZone, StemSet},
        decode_audio,
    },
    core::{Atmosphere, AtmospherePlugin, PrecipitationKind, WeatherState},
    glam::{IVec2, UVec2, Vec2},
    physics2d::{Aabb2d, CollisionKind, CollisionTiles, CollisionWorld2d},
    prelude::*,
    render::{Camera2d, RenderPlugin, Sprite},
    tilemap::LdtkProject,
};
use std::{collections::BTreeMap, sync::Arc};
#[path = "common/pixel_canvas.rs"]
mod pixel_canvas;
#[path = "common/pixel_glyphs.rs"]
mod pixel_glyphs;
#[path = "echo_quarry/view.rs"]
mod view;
const SIZE: UVec2 = UVec2::new(360, 184);
const BEACON: [f32; 3] = [64., 97., 0.];
const ROOM: ReverbZone = ReverbZone {
    min: [232., 52.],
    max: [348., 141.],
    edge_px: 12.,
    wet: 0.95,
};
const STATES: [&str; 3] = ["Explore", "Danger", "Combat"];
macro_rules! wav {
    ($n:literal) => {
        include_bytes!(concat!("../../../testdata/quarry/audio/", $n, ".wav")).as_slice()
    };
}
struct Quarry {
    listener: Vec2,
    axis: Vec2,
    step: f32,
    storm: bool,
    armed: bool,
    score: Arc<AdaptiveScore>,
    state: usize,
    assets: BTreeMap<String, Handle<AudioAsset>>,
    surfaces: BTreeMap<i32, String>,
    voice: Option<VoiceId>,
    map: CollisionWorld2d,
    canvas: Handle<ImageAsset>,
    ring: bool,
}
fn setup(world: &mut World, res: &mut Resources) {
    let defs: StemSet =
        serde_json::from_str(include_str!("../../../testdata/quarry/score.json")).unwrap();
    let stems = BTreeMap::from([
        ("mallets", wav!("mallets")),
        ("pulse", wav!("pulse")),
        ("drums", wav!("drums")),
    ]);
    let score = Arc::new(
        AdaptiveScore::bind(defs, |k| {
            Some(Arc::new(
                decode_audio(stems.get(k)?, AudioFormat::Wav, None).ok()?,
            ))
        })
        .unwrap(),
    );
    let emitter = BEACON;
    let listener = Vec2::new(emitter[0] + 18., emitter[1]);
    let tileset =
        LdtkProject::from_json(include_str!("../../../testdata/quarry/quarry.ldtk"), "").unwrap();
    let mut map = CollisionWorld2d::default();
    let mut wall = CollisionTiles::new(Vec2::ZERO, 8).unwrap();
    for y in 9..15 {
        wall.set(IVec2::new(18, y), Some(CollisionKind::Solid));
    }
    map.tiles.insert(1, wall);
    let server = res.get_mut::<AssetServer>().unwrap();
    let assets = [
        ("beacon", wav!("beacon")),
        ("wood", wav!("wood")),
        ("gravel", wav!("gravel")),
    ]
    .into_iter()
    .map(|(key, bytes)| {
        (
            key.to_owned(),
            server.insert(AudioAsset {
                path: format!("{key}.wav"),
                bytes: bytes.into(),
                format: AudioFormat::Wav,
                loop_meta: None,
            }),
        )
    })
    .collect();
    let canvas = server.insert(view::draw(listener, 0, false, false, 0., None));
    world.spawn((
        Sprite::new(canvas.clone()),
        Transform::from_xy(0., 0.),
        RenderLayer::GROUND,
    ));
    world.spawn((Camera2d::new(SIZE.as_vec2() * 0.5),));
    res.insert(Quarry {
        listener,
        axis: Vec2::ZERO,
        step: 0.,
        storm: false,
        armed: false,
        score,
        state: 0,
        assets,
        surfaces: footstep_surfaces(&tileset.tilesets[0]).unwrap(),
        voice: None,
        map,
        canvas,
        ring: false,
    });
}
fn control(_: &mut World, res: &mut Resources) {
    let i = res.get::<InputState>().unwrap();
    let axis = Vec2::new(
        f32::from(i.key_pressed(KeyCode::ArrowRight))
            - f32::from(i.key_pressed(KeyCode::ArrowLeft)),
        f32::from(i.key_pressed(KeyCode::ArrowDown)) - f32::from(i.key_pressed(KeyCode::ArrowUp)),
    );
    let ring = i.key_just_pressed(KeyCode::Space);
    let storm = i.key_just_pressed(KeyCode::KeyR);
    let state = [KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3]
        .into_iter()
        .position(|k| i.key_just_pressed(k));
    let q = res.get_mut::<Quarry>().unwrap();
    q.axis = axis.normalize_or_zero();
    q.ring |= ring;
    if storm {
        q.storm = !q.storm;
    }
    let rain = q.storm;
    let start = !q.armed && (ring || state.is_some() || storm || axis != Vec2::ZERO);
    q.armed |= start;
    if let Some(state) = state {
        q.state = state
    }
    if !start && state.is_none() && !storm {
        return;
    }
    let cue = q.assets["beacon"].clone();
    let score = Arc::clone(&q.score);
    let name = STATES[q.state];
    let a = res.get_mut::<Audio>().unwrap();
    if start {
        a.start_score(score, name).unwrap()
    } else if state.is_some() {
        a.request_score_state(name, 33);
        if state == Some(2) {
            a.play_stinger_on_bar(
                &cue,
                engine::audio::StingerParams {
                    volume: 0.4,
                    ..Default::default()
                },
            )
        }
    }
    if storm {
        let mut w = WeatherState::CLEAR;
        if rain {
            w.precipitation = PrecipitationKind::Rain;
            w.precipitation_rate = 0.95;
            w.wind.x = 66.;
        }
        res.insert(Atmosphere::stationary(w));
    }
}
fn update(_: &mut World, res: &mut Resources) {
    let mut q = res.remove::<Quarry>().unwrap();
    let p = q.listener;
    let bounds = Aabb2d::new(p - Vec2::splat(2.), p + Vec2::splat(2.)).unwrap();
    let movement = q.map.move_and_slide(bounds, q.axis * 2.5, None);
    q.listener = (p + movement.applied.as_vec2()).clamp(Vec2::new(14., 49.), Vec2::new(344., 138.));
    let distance = q.listener.distance(p);
    q.step += distance;
    let listener = [q.listener.x, q.listener.y, 0.];
    let voice = voice_profile(&q.map, BEACON, listener, 5);
    let emitter = AudioEmitter2d {
        position: BEACON,
        near_px: 18.,
        far_px: 440.,
    };
    let wet = ROOM.at(q.listener.to_array());
    let weather = *res.get::<Environment>().unwrap().weather();
    let a = res.get_mut::<Audio>().unwrap();
    if q.ring {
        q.voice = Some(a.play_acoustic(
            &q.assets["beacon"],
            Default::default(),
            emitter,
            listener,
            voice,
        ));
        q.ring = false;
    }
    if let Some(id) = q.voice {
        a.update_acoustics(id, emitter, listener, voice)
    }
    if q.step >= 13. {
        q.step %= 13.;
        let tile_id = i32::from((172.0..230.).contains(&q.listener.x));
        let surface = &q.surfaces[&tile_id];
        a.play_sfx(
            &q.assets[surface],
            SfxParams {
                volume: 0.34,
                ..Default::default()
            },
        );
    }
    a.set_room(wet);
    a.set_weather_ambience(weather);
    let beat = a.score_clock().map(|c| (c.beat() % 4) as u8);
    let visual = (
        q.listener.round().as_ivec2(),
        q.state,
        q.storm,
        voice.occlusion > 0.,
        (wet * 10.).round() as u8,
        beat,
    );
    if res.get::<(IVec2, usize, bool, bool, u8, Option<u8>)>() != Some(&visual) {
        *res.get_mut::<AssetServer>()
            .unwrap()
            .get_mut(&q.canvas)
            .unwrap() = view::draw(
            q.listener,
            q.state,
            q.storm,
            voice.occlusion > 0.,
            wet,
            beat,
        );
        engine::log::info!(
            "quarry listener={},{} state={} blocked={} room={:.2} rain={}",
            visual.0.x,
            visual.0.y,
            STATES[q.state],
            visual.3,
            wet,
            q.storm
        );
        res.insert(visual);
    }
    res.insert(q);
}
#[cfg(feature = "profiling")]
#[path = "common/frame_budget.rs"]
mod frame_budget;
fn main() {
    let mut app = App::new(AppConfig {
        title: "Echo Quarry".into(),
        fixed_hz: 60.,
        viewport: ViewportConfig {
            internal_size: SIZE,
            ..Default::default()
        },
        ..Default::default()
    });
    app.add_plugin(PlatformPlugin {
        window: WindowConfig {
            initial_size: SIZE * 2,
            ..Default::default()
        },
    })
    .add_plugin(AssetPlugin::default())
    .add_plugin(InputPlugin)
    .add_plugin(RenderPlugin::default())
    .add_plugin(AudioPlugin::default())
    .add_plugin(AtmospherePlugin::default())
    .add_system(Stage::Startup, setup)
    .add_system(Stage::PreUpdate, control)
    .add_named_system(Stage::FixedPostUpdate, "quarry.acoustics", update);
    #[cfg(feature = "profiling")]
    app.add_system(Stage::Startup, |_, res| {
        let mut storm = WeatherState::CLEAR;
        storm.precipitation = PrecipitationKind::Rain;
        storm.precipitation_rate = 0.95;
        storm.wind.x = 66.;
        res.insert(Atmosphere::stationary(storm));
        res.get_mut::<Quarry>().unwrap().storm = true;
    });
    #[cfg(feature = "profiling")]
    frame_budget::install(&mut app, "echo_quarry", &["quarry.acoustics"]);
    app.run();
}
