//! A 30-second gate encounter. Camera, movement, sprite tags, weather, captions and cues
//! come from one seekable timeline shared with Studio and headless playback.
use engine::{
    audio::{Audio, AudioPlugin},
    core::{Atmosphere, AtmospherePlugin, PrecipitationKind},
    glam::{UVec2, Vec2},
    prelude::*,
    render::{Camera2d, RenderPlugin, Sprite, ViewportLayout},
    text::i18n::Localizer,
    timeline::{Cue, Player, Timeline},
};
use std::collections::BTreeMap;
#[path = "common/pixel_canvas.rs"]
mod pixel_canvas;
#[path = "common/pixel_glyphs.rs"]
mod pixel_glyphs;
#[path = "gate_intro/signals.rs"]
mod signals;
#[path = "gate_intro/sound.rs"]
mod sound;
#[path = "gate_intro/view.rs"]
mod view;
const WIDTH: i32 = 370;
const HEIGHT: i32 = 192;
const SIZE: UVec2 = UVec2::new(WIDTH as u32, HEIGHT as u32);
const TRACKS: &str = include_str!("../../../testdata/timeline/gate-intro.json");
const HUD_Y: i32 = HEIGHT - 46;
fn viewport() -> ViewportConfig {
    ViewportConfig {
        internal_size: SIZE,
        scaling_mode: ScalingMode::Letterbox,
        ..Default::default()
    }
}
fn catalogue() -> Localizer {
    let mut catalog = Localizer::new("en".parse().unwrap());
    for (locale, asset) in [
        ("en", include_str!("gate_intro/locales/en.ftl")),
        ("de", include_str!("gate_intro/locales/de.ftl")),
    ] {
        catalog
            .load(locale.parse().unwrap(), asset.into())
            .expect("bundled subtitles");
    }
    catalog
}
struct GateIntro {
    player: Player,
    scripts: signals::SceneScripts,
    sounds: sound::Sounds,
    camera: Entity,
    gate: Entity,
    actors: BTreeMap<String, Entity>,
    frames: BTreeMap<(&'static str, u32), Handle<ImageAsset>>,
    hud: Entity,
    hud_image: Handle<ImageAsset>,
    drops: Vec<Entity>,
    last: Option<(u32, bool, u64)>,
}
fn setup(world: &mut World, res: &mut Resources) {
    let cut: Timeline = serde_json::from_str(TRACKS).expect("bundled timeline");
    let player = Player::new(&cut).expect("finite timeline clips");
    let scripts = signals::SceneScripts::new();
    let assets = res.get_mut::<AssetServer>().unwrap();
    let background = assets.insert(view::landscape());
    world.spawn((
        Sprite::new(background),
        Transform::from_xy(view::ORIGIN[0] as f32, view::ORIGIN[1] as f32),
        RenderLayer::GROUND,
    ));
    let gate = world.spawn((
        Sprite::new(assets.insert(view::gate())),
        Transform::from_xy(222., 65.),
        RenderLayer(-5),
        Visibility::VISIBLE,
    ));
    let camera = world.spawn((Camera2d::new(player.snapshot().camera.position()),));
    let mut frames = BTreeMap::new();
    let mut actors = BTreeMap::new();
    for (name, tags) in [
        ("ranger", &["walk", "idle"][..]),
        ("warden", &["wait", "emerge", "guard"][..]),
    ] {
        for tag in tags {
            for frame in 0..2 {
                frames.insert(
                    (*tag, frame),
                    assets.insert(view::actor(name == "warden", tag, frame * 8)),
                );
            }
        }
        actors.insert(
            name.into(),
            world.spawn((
                Sprite::new(frames[&(tags[0], 0)].clone()).with_pivot(Vec2::new(12., 29.)),
                Transform::default(),
                RenderLayer::ACTORS,
            )),
        );
    }
    let hud_image = assets.insert(view::hud(0, player.duration(), false, false, "en", ""));
    let hud = world.spawn((
        Sprite::new(hud_image.clone()),
        Transform::default(),
        RenderLayer::OVERHEAD,
    ));
    let drop = assets.insert(view::raindrop());
    let drops = (0..72)
        .map(|_| {
            world.spawn((
                Sprite::new(drop.clone()),
                Transform::default(),
                Visibility::HIDDEN,
                RenderLayer(5),
            ))
        })
        .collect();
    let sounds = sound::Sounds::new(assets);
    res.get_or_insert_default::<ActionMap>()
        .add_binding("scrub", InputBinding::Mouse("Left".into()));
    res.insert(catalogue());
    res.insert(GateIntro {
        player,
        scripts,
        sounds,
        camera,
        gate,
        actors,
        frames,
        hud,
        hud_image,
        drops,
        last: None,
    });
}
fn scrub_tick(window: UVec2, cursor: Vec2, duration: u32) -> Option<u32> {
    let layout = ViewportLayout::compute(&viewport(), window);
    let logical =
        (cursor - layout.dst_origin.as_vec2()) / layout.dst_size.as_vec2() * SIZE.as_vec2();
    ((HUD_Y + 24..=HUD_Y + 33).contains(&(logical.y as i32))
        && (6. ..=(WIDTH - 6) as f32).contains(&logical.x))
    .then(|| ((logical.x - 6.) * (duration as f32) / (WIDTH - 12) as f32).round() as u32)
}
fn dispatch(game: &mut GateIntro, cues: Vec<Cue>, res: &mut Resources) {
    for cue in cues {
        match &cue {
            Cue::Audio { at, sound } => {
                game.sounds.play(res.get_mut::<Audio>().unwrap(), &cue);
                engine::log::info!("gate-intro audio={} tick={}", sound, at);
            }
            Cue::Script { at, trigger, .. } => {
                game.scripts.dispatch(&cue);
                engine::log::info!("gate-intro script={} tick={}", trigger, at);
            }
        }
    }
}
fn input(_: &mut World, res: &mut Resources) {
    let state = res.get::<InputState>().unwrap();
    let play = state.key_just_pressed(KeyCode::Space);
    let reset = state.key_just_pressed(KeyCode::KeyR);
    let skip = state.key_just_pressed(KeyCode::KeyS);
    let lang = state.key_just_pressed(KeyCode::KeyL);
    let left = state.key_just_pressed(KeyCode::ArrowLeft);
    let right = state.key_just_pressed(KeyCode::ArrowRight);
    let click = state.action_pressed(res.get::<ActionMap>().unwrap(), "scrub")
        || state.action_just_pressed(res.get::<ActionMap>().unwrap(), "scrub");
    let cursor = state.cursor_position();
    let window = res.get::<WindowResource>().map(|w| w.physical_size);
    let mut game = res.remove::<GateIntro>().unwrap();
    if lang {
        let locale = res.get_mut::<Localizer>().unwrap();
        let next = if locale.locale().language.as_str() == "en" {
            "de"
        } else {
            "en"
        };
        locale.select(next.parse().unwrap());
    }
    if reset {
        game.scripts.restore();
        game.player.restart();
    }
    if play {
        if game.player.playing() {
            game.player.pause();
        } else if game.player.tick() == game.player.duration() {
            game.scripts.restore();
            game.player.restart();
        } else {
            game.player.play();
        }
    }
    let dest = if click {
        window.and_then(|size| scrub_tick(size, cursor, game.player.duration()))
    } else if left {
        Some(game.player.tick().saturating_sub(60))
    } else if right {
        Some((game.player.tick() + 60).min(game.player.duration()))
    } else {
        None
    };
    if let Some(tick) = dest {
        game.player.pause();
        if game.player.tick() != tick {
            game.player.seek(tick).unwrap();
            game.scripts.restore();
            for event in game.player.required_cues_at_cursor() {
                game.scripts.dispatch(&event);
            }
            engine::log::info!(
                "gate-intro seek={} unlocked={}",
                tick,
                game.scripts.unlocked()
            );
        }
    }
    if skip {
        let cues = game.player.skip();
        dispatch(&mut game, cues, res);
    }
    res.insert(game);
}
fn advance(_: &mut World, res: &mut Resources) {
    let mut game = res.remove::<GateIntro>().unwrap();
    let cues = game.player.advance(1);
    dispatch(&mut game, cues, res);
    let sample = game.player.snapshot();
    // The atmosphere plugin remains the weather writer. Supply the timeline sample before its fixed step.
    if res.get::<Atmosphere>().unwrap().weather() != sample.weather {
        *res.get_mut::<Atmosphere>().unwrap() = Atmosphere::stationary(sample.weather);
    }
    res.insert(game);
}
fn present(world: &mut World, res: &mut Resources) {
    let mut game = res.remove::<GateIntro>().unwrap();
    let locale = res.get::<Localizer>().unwrap();
    let stamp = (game.player.tick(), game.player.playing(), locale.revision());
    if game.last == Some(stamp) {
        res.insert(game);
        return;
    }
    let frame = game.player.snapshot();
    let center = frame.camera.position();
    world.get::<&mut Camera2d>(game.camera).unwrap().position = center;
    engine::cinematics::apply_transforms(world, &frame, &game.actors).unwrap();
    for (name, &id) in &game.actors {
        let sprite = &frame.sprites[name];
        world.get::<&mut Sprite>(id).unwrap().image =
            game.frames[&(sprite.tag.as_str(), sprite.elapsed / 8 % 2)].clone();
    }
    world.get::<&mut Visibility>(game.gate).unwrap().visible = !game.scripts.unlocked();
    let top_left = center - SIZE.as_vec2() * 0.5;
    *world.get::<&mut Transform>(game.hud).unwrap() =
        Transform::from_xy(top_left.x, top_left.y + HUD_Y as f32);
    let translated = frame
        .subtitle
        .as_ref()
        .map(|m| locale.get(m))
        .unwrap_or_default();
    let language = locale.locale().language.as_str();
    let hud = view::hud(
        frame.tick,
        game.player.duration(),
        game.player.playing(),
        game.scripts.finished(),
        language,
        &translated,
    );
    if game.last.is_none()
        || game.last.is_some_and(|s| s.0 / 60 != frame.tick / 60)
        || !game.player.playing()
    {
        engine::log::info!(
            "gate-intro frame={} playing={} unlocked={} complete={} lang={} subtitle={}",
            frame.tick,
            game.player.playing(),
            game.scripts.unlocked(),
            game.scripts.finished(),
            language,
            translated
        );
    }
    let rate = if frame.weather.precipitation == PrecipitationKind::Rain {
        frame.weather.precipitation_rate
    } else {
        0.
    };
    let assets = res.get_mut::<AssetServer>().unwrap();
    *assets.get_mut(&game.hud_image).unwrap() = hud;
    let visible = (rate * game.drops.len() as f32) as usize;
    for (i, &id) in game.drops.iter().enumerate() {
        world.get::<&mut Visibility>(id).unwrap().visible = i < visible;
        if i < visible {
            let x = (i as i32 * 73 - frame.tick as i32 * 2).rem_euclid(WIDTH);
            let y = (i as i32 * 47 + frame.tick as i32 * 4).rem_euclid(HEIGHT);
            *world.get::<&mut Transform>(id).unwrap() =
                Transform::from_xy(top_left.x + x as f32, top_left.y + y as f32);
        }
    }
    game.last = Some(stamp);
    res.insert(game);
}
fn main() {
    let mut app = App::new(AppConfig {
        title: "The Floodgate • Patina timeline".into(),
        fixed_hz: 60.,
        viewport: viewport(),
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
    .add_plugin(AudioPlugin::default())
    .add_plugin(EnvironmentPlugin::default())
    .add_plugin(RenderPlugin::default())
    .add_system(Stage::Startup, setup)
    .add_system(Stage::PreUpdate, input)
    .add_named_system(Stage::FixedPreUpdate, "floodgate.timeline", advance)
    .add_plugin(AtmospherePlugin::default())
    .add_system(Stage::Update, present);
    app.run();
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn play_seek_and_skip_run_the_required_game_scripts_and_localize_every_subtitle() {
        let timeline: Timeline = serde_json::from_str(TRACKS).unwrap();
        let mut p = Player::new(&timeline).unwrap();
        let mut scripts = signals::SceneScripts::new();
        p.play();
        for evt in p.advance(1580) {
            scripts.dispatch(&evt);
        }
        assert!(scripts.unlocked() && !scripts.finished());
        p.seek(900).unwrap();
        scripts.restore();
        for e in p.required_cues_at_cursor() {
            scripts.dispatch(&e);
        }
        assert!(!scripts.unlocked());
        for e in p.skip() {
            scripts.dispatch(&e);
        }
        assert!(scripts.unlocked() && scripts.finished());
        let mut locale = catalogue();
        for id in ["en", "de"] {
            locale.select(id.parse().unwrap());
            for at in [125, 630, 1040, 1520] {
                p.seek(at).unwrap();
                let message = p.snapshot().subtitle.unwrap();
                let text = locale.get(&message);
                assert!(text.len() < 60 && text.contains(' '), "{text}");
                assert!(text.is_ascii());
            }
        }
    }
    #[test]
    fn click_seek_includes_the_final_tick_and_excludes_the_world() {
        assert_eq!(
            scrub_tick(SIZE * 2, Vec2::new(12., ((HUD_Y + 27) * 2) as f32), 1800),
            Some(0)
        );
        assert_eq!(
            scrub_tick(
                SIZE * 2,
                Vec2::new(((WIDTH - 6) * 2) as f32, ((HUD_Y + 27) * 2) as f32),
                1800
            ),
            Some(1800)
        );
        assert_eq!(scrub_tick(SIZE * 2, Vec2::splat(20.), 1800), None);
    }
}
