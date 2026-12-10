//! Local crews guide independently controlled launches between two signal buoys.
use engine::{
    camera::{CameraMotionPrefs, CameraRig, CameraTarget, RigInput, ViewInfo},
    core::LocalStorage,
    glam::{IVec2, UVec2, Vec2},
    input::{
        ActionPrompt, GamepadButtonKind, InputBinding, KeyCode,
        haptics::HapticPattern,
        players::{LocalPlayers, MAX_PLAYERS, TickWindow},
    },
    prelude::*,
    render::{Camera2d, RenderPlugin, Sprite},
    script::{BehaviorRegistry, InteractionIntent, ScriptRuntime, compile_pscript},
};
use std::{collections::BTreeMap, sync::Arc};
#[path = "common/pixel_canvas.rs"]
mod pixel_canvas;
#[path = "common/pixel_glyphs.rs"]
mod pixel_glyphs;
#[path = "signal_ferry/view.rs"]
mod view;
const SIZE: UVec2 = UVec2::new(380, 196);
const WIDTH: i32 = 624;
const LANES: [i32; 4] = [67, 84, 101, 118];
struct Harbor {
    map: Handle<ImageAsset>,
    position: [IVec2; MAX_PLAYERS],
    rings: [TickWindow; MAX_PLAYERS],
    arrivals: [bool; MAX_PLAYERS],
    last_signal: [Option<u64>; MAX_PLAYERS],
    camera: CameraRig,
    scripts: ScriptRuntime,
    patterns: BTreeMap<String, Arc<HapticPattern>>,
    store: LocalStorage,
    tide: u32,
    tick: u64,
}
fn start(world: &mut World, res: &mut Resources) {
    let atlas = res
        .get_mut::<AssetServer>()
        .unwrap()
        .insert(pixel_canvas::PixelCanvas::new(SIZE.x as i32, SIZE.y as i32, [19, 39, 48, 255]).0);
    world.spawn((
        Sprite::new(atlas.clone()),
        Transform::from_xy(0., 0.),
        RenderLayer::GROUND,
    ));
    world.spawn((Camera2d::new(SIZE.as_vec2() * 0.5),));
    let store = LocalStorage::new("patina-signal-ferry");
    let players = res.get_mut::<LocalPlayers>().unwrap();
    if let Err(e) = players.load(&store) {
        engine::log::warn!("Player assignments: {e}");
    }
    for slot in &mut players.slots {
        slot.settings
            .actions
            .add_binding("leave", InputBinding::Gamepad(GamepadButtonKind::Select));
        slot.settings
            .actions
            .add_binding("leave", InputBinding::key(KeyCode::Escape));
    }
    let mut scripts = ScriptRuntime::new();
    let path = "bell.pscript";
    scripts.register_behavior(
        compile_pscript(
            path,
            include_str!("signal_ferry/bell.pscript"),
            &BehaviorRegistry::with_patina_defaults(),
        )
        .artifact
        .unwrap(),
    );
    scripts
        .spawn_instance(42, path, Default::default())
        .unwrap();
    for i in 0..MAX_PLAYERS {
        scripts.register_session(format!("seat-{i}"), 100 + i as u64);
    }
    res.insert(Harbor {
        map: atlas,
        position: std::array::from_fn(|i| IVec2::new(94 + i as i32 * 13, LANES[i]) * 256),
        rings: Default::default(),
        arrivals: [false; MAX_PLAYERS],
        last_signal: [None; MAX_PLAYERS],
        camera: CameraRig::new(Default::default()),
        scripts,
        patterns: serde_json::from_str::<BTreeMap<String, HapticPattern>>(include_str!(
            "signal_ferry/signals.json"
        ))
        .unwrap()
        .into_iter()
        .map(|(name, pattern)| (name, Arc::new(pattern)))
        .collect(),
        store,
        tide: 0,
        tick: 0,
    });
}
fn controls(_: &mut World, res: &mut Resources) {
    let input = res.get::<InputState>().unwrap();
    let keyboard = input.key_just_pressed(KeyCode::Enter);
    let prefs = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
    ]
    .map(|k| input.key_just_pressed(k));
    let mut h = res.remove::<Harbor>().unwrap();
    let p = res.get_mut::<LocalPlayers>().unwrap();
    if keyboard {
        p.join_keyboard();
    }
    for (i, toggle) in prefs.into_iter().enumerate() {
        if toggle {
            let level = &mut p.slots[i].settings.rumble;
            *level = if *level >= 1. {
                0.
            } else if *level == 0. {
                0.5
            } else {
                1.
            };
        }
        if p.slots[i].pressed.contains("leave") {
            p.leave(i);
            continue;
        }
        if p.slots[i].pressed.contains("confirm") {
            h.rings[i].mark(h.tick);
        }
    }
    let changed = p.drain_events().count() > 0;
    if (changed || prefs.contains(&true))
        && let Err(e) = p.save(&mut h.store)
    {
        engine::log::warn!("Saving crew preferences: {e}");
    }
    res.insert(h);
}
fn tick(_: &mut World, res: &mut Resources) {
    let mut h = res.remove::<Harbor>().unwrap();
    h.tick += 1;
    let tick = h.tick;
    let p = res.get_mut::<LocalPlayers>().unwrap();
    let mut intents = Vec::new();
    let mut crew = [None; MAX_PLAYERS];
    for (i, slot) in p.slots.iter().enumerate() {
        if !slot.connected() {
            h.rings[i] = Default::default();
            h.arrivals[i] = false;
            continue;
        }
        let delta = IVec2::from_array(slot.frame.movement.map(|v| i32::from(v) * 384 / 32767));
        let next = h.position[i] + delta;
        let clipped = next.clamp(IVec2::new(18, 56) * 256, IVec2::new(WIDTH - 18, 125) * 256);
        if clipped != next && h.position[i] != clipped {
            let _ = p.haptics.play(i, tick, h.patterns["fender"].clone());
        }
        h.position[i] = clipped;
        let pixel = clipped / 256;
        crew[i] = Some(pixel);
        if h.rings[i].consume(tick, 6) {
            intents.push(InteractionIntent {
                session: format!("seat-{i}"),
                sequence: tick,
                target: 42,
            });
            h.last_signal[i] = Some(tick);
            let buoy = if h.tide.is_multiple_of(2) {
                100
            } else {
                WIDTH - 100
            };
            if (pixel.x - buoy).abs() <= 40 {
                h.arrivals[i] = true;
            }
        }
    }
    if crew.iter().any(Option::is_some)
        && crew
            .iter()
            .enumerate()
            .all(|(i, c)| c.is_none() || h.arrivals[i])
    {
        h.tide += 1;
        h.arrivals.fill(false);
        for (i, c) in crew.iter().enumerate() {
            if c.is_some() {
                let _ = p.haptics.play(i, tick, h.patterns["thunder"].clone());
            }
        }
    }
    let outcome = h.scripts.step_tick(tick, &intents, None);
    engine::player_cues::haptics(&outcome, p, &h.patterns, |id| {
        id.checked_sub(100).and_then(|n| usize::try_from(n).ok())
    });
    let target = CameraTarget::shared_group(crew.iter().flatten().map(|p| p.as_vec2()))
        .unwrap_or_else(|| CameraTarget::at_plane(Vec2::new(100., 90.)));
    let pose = h.camera.step(&RigInput {
        tick,
        targets: &[target],
        view: ViewInfo {
            logical_size: SIZE,
            ..Default::default()
        },
        prefs: CameraMotionPrefs::FULL,
    });
    let scroll = (pose.center.x.round() as i32 - SIZE.x as i32 / 2).clamp(0, WIDTH - SIZE.x as i32);
    let rows = std::array::from_fn(|i| {
        let slot = &p.slots[i];
        let prompt = match slot.prompt_for("confirm") {
            Some(ActionPrompt::Controller(f, b)) => f.label(b),
            Some(ActionPrompt::Key(k)) => k,
            _ => "",
        };
        (
            prompt.to_string(),
            (slot.settings.rumble * 100.).round() as u8,
        )
    });
    let marks = h.last_signal.map(|t| t.is_some_and(|t| tick - t < 24));
    let state = view::HarborView {
        crew,
        scroll,
        tide: h.tide,
        marks,
        rows,
    };
    if res.get::<view::HarborView>() != Some(&state) {
        *res.get_mut::<AssetServer>()
            .unwrap()
            .get_mut(&h.map)
            .unwrap() = view::draw(&state);
        res.insert(state);
    }
    res.insert(h);
}
fn main() {
    let mut app = App::new(AppConfig {
        title: "Signal Ferry".into(),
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
    .add_system(Stage::Startup, start)
    .add_system(Stage::PreUpdate, controls)
    .add_system(Stage::FixedPostUpdate, tick);
    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::input::{ControllerFamily, players::PadState};
    #[test]
    fn script_can_ring_only_its_recipients_controller_and_respects_their_off_switch() {
        let mut runtime = ScriptRuntime::new();
        let source = "bell.pscript";
        runtime.register_behavior(
            compile_pscript(
                source,
                include_str!("signal_ferry/bell.pscript"),
                &BehaviorRegistry::with_patina_defaults(),
            )
            .artifact
            .unwrap(),
        );
        runtime
            .spawn_instance(42, source, Default::default())
            .unwrap();
        runtime.register_session("captain", 101);
        let mut crew = LocalPlayers::default();
        crew.join_keyboard();
        crew.sample(
            &InputState::default(),
            &[PadState {
                id: 7,
                fingerprint: "test".into(),
                family: ControllerFamily::Xbox,
                buttons: vec![GamepadButtonKind::Start],
                stick: Vec2::ZERO,
            }],
        );
        let patterns: BTreeMap<_, _> = serde_json::from_str::<BTreeMap<String, HapticPattern>>(
            include_str!("signal_ferry/signals.json"),
        )
        .unwrap()
        .into_iter()
        .map(|(k, v)| (k, Arc::new(v)))
        .collect();
        let intent = InteractionIntent {
            session: "captain".into(),
            sequence: 1,
            target: 42,
        };
        let result = runtime.step_tick(1, &[intent], None);
        let route = |id| if id == 101 { Some(1) } else { None };
        assert_eq!(
            engine::player_cues::haptics(&result, &mut crew, &patterns, route),
            1
        );
        assert_eq!(
            crew.haptics.levels(1, [1.; 4]),
            [[0., 0.], [0.25, 0.85], [0., 0.], [0., 0.]]
        );
        crew.slots[1].settings.rumble = 0.;
        assert_eq!(
            engine::player_cues::haptics(&result, &mut crew, &patterns, route),
            0
        );
    }
    #[test]
    fn shared_target_frames_the_extremes_independently_of_player_order() {
        let a = [
            Vec2::new(20., 20.),
            Vec2::new(10., 70.),
            Vec2::new(70., 90.),
        ];
        let expected = Vec2::new(40., 55.);
        assert_eq!(
            CameraTarget::shared_group(a).unwrap().screen_point(),
            expected
        );
        assert_eq!(
            CameraTarget::shared_group(a.into_iter().rev())
                .unwrap()
                .screen_point(),
            expected
        );
        assert!(CameraTarget::shared_group([Vec2::NAN]).is_none());
    }
}
