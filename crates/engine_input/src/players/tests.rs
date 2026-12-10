use super::*;
use crate::{ActionPrompt, ActiveInputDevice, KeyCode};
use haptics::{HapticPattern, MotorKey};
use std::sync::Arc;
fn pad(id: u32, name: &str, buttons: &[GamepadButtonKind]) -> PadState {
    PadState {
        id,
        fingerprint: name.into(),
        family: ControllerFamily::classify(name, None),
        buttons: buttons.to_vec(),
        stick: Vec2::ZERO,
    }
}
#[test]
fn keyboard_and_two_pads_keep_separate_controls_prompts_and_saved_remaps() {
    use GamepadButtonKind::*;
    let mut p = LocalPlayers::default();
    let mut keys = InputState::default();
    p.join_keyboard();
    keys.set_binding_state(
        InputBinding::key(KeyCode::ArrowLeft),
        true,
        ActiveInputDevice::KeyboardMouse,
    );
    let mut pads = [
        pad(4, "DualSense", &[Start, East]),
        pad(8, "Xbox", &[Start, DPadRight]),
    ];
    p.sample(&keys, &pads);
    p.slots[1]
        .settings
        .actions
        .rebind("confirm", vec![InputBinding::Gamepad(East)]);
    p.sample(&keys, &pads);
    assert_eq!(p.slots[0].frame.movement, [-32767, 0]);
    assert_eq!(p.slots[2].frame.movement, [32767, 0]);
    assert!(p.slots[1].pressed.contains("confirm"));
    assert!(!p.slots[2].frame.actions.contains("confirm"));
    assert_eq!(
        p.slots[1].prompt_for("confirm"),
        Some(ActionPrompt::Controller(
            ControllerFamily::PlayStation,
            East
        ))
    );
    let mut store = engine_core::LocalStorage::in_memory("coop");
    p.save(&mut store).unwrap();
    let mut reloaded = LocalPlayers::default();
    reloaded.load(&store).unwrap();
    pads[0].id = 21;
    pads[1].id = 22;
    pads[0].buttons = vec![East];
    pads[1].buttons.clear();
    reloaded.sample(&keys, &pads);
    assert_eq!(reloaded.slots[1].controller(), Some(21));
    assert!(reloaded.slots[1].pressed.contains("confirm"));
    reloaded.sample(&keys, &pads[1..]);
    assert!(reloaded.slots[1].released.contains("confirm"));
    assert!(
        reloaded
            .drain_events()
            .any(|e| e == PairingEvent::Disconnected(1))
    );
    reloaded.leave(0);
    assert!(reloaded.slots[0].settings.assignment.is_none());
}
#[test]
fn identical_pads_require_start_and_never_steal_connected_slots() {
    use GamepadButtonKind::Start;
    let mut p = LocalPlayers::default();
    let k = InputState::default();
    p.sample(&k, &[pad(4, "Twin", &[Start]), pad(6, "Twin", &[Start])]);
    p.sample(&k, &[]);
    p.sample(&k, &[pad(1, "Twin", &[]), pad(2, "Twin", &[])]);
    assert!(p.slots.iter().all(|s| !s.connected()));
    p.sample(&k, &[pad(1, "Twin", &[]), pad(2, "Twin", &[Start])]);
    assert_eq!(p.slots[0].controller(), Some(2));
    assert!(!p.slots[1].connected());
    p.sample(&k, &[pad(1, "Twin", &[Start]), pad(2, "Twin", &[])]);
    assert_eq!(p.slots[1].controller(), Some(1));
    assert_eq!(p.slots[0].controller(), Some(2));
}
#[test]
fn buffering_and_coyote_use_inclusive_fixed_ticks() {
    let mut w = TickWindow::default();
    w.mark(95);
    assert!(!w.available(94, 5));
    assert!(w.available(100, 5));
    assert!(!w.available(101, 5));
    assert!(w.consume(99, 5));
    assert!(!w.consume(99, 5));
    assert_eq!(axis(Vec2::splat(0.1), 0.2, 1.), Vec2::ZERO);
    assert!((axis(Vec2::new(0.6, 0.0), 0.2, 2.).x - 0.25).abs() < 1e-6);
}
fn envelope(strong: f32, weak: f32, priority: i16) -> Arc<HapticPattern> {
    Arc::new(HapticPattern {
        duration_ticks: 8,
        priority,
        keys: vec![
            MotorKey {
                tick: 0,
                strong,
                weak,
            },
            MotorKey {
                tick: 4,
                strong: 0.,
                weak: 0.,
            },
        ],
    })
}
#[test]
fn two_motor_priority_blends_ties_and_gates_mute_and_expiration() {
    let mut h = haptics::Haptics::default();
    for p in [
        envelope(1., 1., 0),
        envelope(0.4, 0.2, 5),
        envelope(0.1, 1., 5),
    ] {
        h.play(0, 100, p).unwrap()
    }
    h.play(1, 100, envelope(1., 0., 3)).unwrap();
    assert_eq!(h.levels(99, [1.; 4]), [[0.; 2]; 4]);
    assert_eq!(
        h.levels(102, [0.5, 0., 1., 1.]),
        [[0.1, 0.25], [0., 0.], [0., 0.], [0., 0.]]
    );
    assert_eq!(h.levels(108, [1.; 4]), [[0.; 2]; 4]);
}

#[test]
fn recording_per_slot_frames_replays_two_independent_moves_and_buttons() {
    use GamepadButtonKind::*;
    let mut players = LocalPlayers::default();
    let keyboard = InputState::default();
    let mut recorded = Vec::new();
    for t in 0..120 {
        let a = if t == 0 {
            vec![Start]
        } else if t < 61 {
            vec![DPadRight]
        } else {
            vec![South]
        };
        let b = if t == 0 {
            vec![Start]
        } else if t < 31 {
            vec![DPadUp]
        } else {
            vec![DPadLeft]
        };
        players.sample(&keyboard, &[pad(8, "Blue", &b), pad(4, "Red", &a)]);
        recorded.push(std::array::from_fn::<_, 2, _>(|i| {
            players.slots[i].frame.clone()
        }));
    }
    let mut motion = [glam::IVec2::ZERO; 2];
    let mut bells = 0;
    let bytes = serde_json::to_vec(&recorded).unwrap();
    let replay: Vec<[PlayerFrame; 2]> = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(replay, recorded);
    for frames in replay {
        for (i, f) in frames.iter().enumerate() {
            motion[i] += glam::IVec2::from_array(f.movement.map(i32::from));
            bells += usize::from(f.actions.contains("confirm"));
        }
    }
    assert_eq!(bells, 59);
    assert_eq!(
        motion,
        [
            glam::IVec2::new(60 * 32767, 0),
            glam::IVec2::new(-89 * 32767, -30 * 32767)
        ]
    );
}
