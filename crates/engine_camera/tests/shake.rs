//! Shake: authored kicks, held rumbles, Low/Off, mirrored/clamped room rule + both-zero overrun, R-HOLD, rate limit, exact adds.

mod common;

use common::{Driver, XorShift, view, view640};
use engine_camera::{
    BoundsTransition, CameraCommand, CameraMotionPrefs, CameraRigConfig, KickEvent, KickPreset,
    MovingQuantize, QuantizeConfig, RumbleEvent, RumblePreset, ShakeConfig, ShakeLevel, Shot,
    ShotFocus, ShotId,
};
use glam::{IVec2, Vec2, Vec3};

fn shake_cfg(cap: i32, overrun: i32, starts: u8) -> CameraRigConfig {
    CameraRigConfig {
        shake: ShakeConfig {
            quantum_px: 1.0,
            cap_px: IVec2::splat(cap),
            overrun_px: IVec2::splat(overrun),
            max_starts_per_s: starts,
        },
        quantize: QuantizeConfig {
            rest_quantum_px: Some(1.0),
            moving: MovingQuantize::WholePx,
        },
        ..CameraRigConfig::default()
    }
}

fn kick(x: &[i8], y: &[i8], hold: u8, mirror_x: bool) -> CameraCommand {
    CameraCommand::Kick(KickEvent {
        preset: KickPreset {
            x: x.to_vec(),
            y: y.to_vec(),
            hold_ticks: hold,
        },
        mirror_x,
    })
}

/// Shakes of `ticks` steps after sending `cmds` before the first.
fn shakes(d: &mut Driver, cmds: Vec<CameraCommand>, ticks: usize) -> Vec<IVec2> {
    for c in cmds {
        d.cmd(c);
    }
    (0..ticks).map(|_| d.step_at(Vec2::ZERO).shake).collect()
}

fn expected(x: &[i8], y: &[i8], hold: usize, ticks: usize, mirror: bool) -> Vec<IVec2> {
    let len = x.len().max(y.len());
    (0..ticks)
        .map(|t| {
            let i = t / hold;
            if i >= len {
                return IVec2::ZERO;
            }
            let v = |s: &[i8]| s.get(i).map_or(0, |v| i32::from(*v));
            IVec2::new(if mirror { -v(x) } else { v(x) }, v(y))
        })
        .collect()
}

const KICKS: [(&[i8], &[i8]); 7] = [
    (&[1, 0, -1, 0], &[]),
    (&[2, -1, 1, 0], &[]),
    (&[4, -3, 2, -1, 1, 0], &[1, 0, -1, 0]),
    (&[], &[1, 0]),
    (&[2, -2, 1, -1, 0], &[]),
    // Odd first values of 3 pin Low's `max(1, ⌊|v|/2⌋)` (not a rounded-up half).
    (&[3, -2, 1, 0], &[-3, 1, 0]),
    (&[-3, 3, -1, 0], &[]),
];

#[test]
fn kick_sequences_exact() {
    for (x, y) in KICKS {
        for mirror in [false, true] {
            let mut d = Driver::new(shake_cfg(4, 0, 8), view640());
            d.cut(Vec2::ZERO);
            let got = shakes(&mut d, vec![kick(x, y, 2, mirror)], 20);
            assert_eq!(
                got,
                expected(x, y, 2, 20, mirror),
                "{x:?} {y:?} mirror {mirror}"
            );
        }
    }
}

const RUMBLES: [(RumblePreset, f32); 3] = [
    (
        RumblePreset {
            max_offset_px: Vec2::new(2.0, 2.0),
            decay_per_tick: 1.0 / 18.0,
            bias: Vec2::new(0.3, 1.0),
            step_ticks: 5,
            exponent: 1,
        },
        1.0,
    ),
    (
        RumblePreset {
            max_offset_px: Vec2::new(1.0, 1.0),
            decay_per_tick: 0.0,
            bias: Vec2::new(1.0, 1.0),
            step_ticks: 6,
            exponent: 1,
        },
        1.0,
    ),
    (
        RumblePreset {
            max_offset_px: Vec2::new(4.0, 4.0),
            decay_per_tick: 0.01,
            bias: Vec2::new(1.0, 0.5),
            step_ticks: 4,
            exponent: 2,
        },
        0.5,
    ),
];

#[test]
fn every_preset_nonzero_for_every_seed() {
    for (x, y) in KICKS {
        let mut d = Driver::new(shake_cfg(4, 0, 8), view640());
        d.cut(Vec2::ZERO);
        let first = shakes(&mut d, vec![kick(x, y, 2, false)], 1)[0];
        assert_ne!(first, IVec2::ZERO, "{x:?} {y:?}");
    }
    for (preset, trauma) in RUMBLES {
        let strength =
            (preset.max_offset_px * preset.bias) * trauma.powi(i32::from(preset.exponent));
        for seed in 0..10_000u64 {
            let mut d = Driver::new(shake_cfg(4, 0, 8), view640());
            d.cut(Vec2::ZERO);
            let s = shakes(
                &mut d,
                vec![CameraCommand::Rumble(RumbleEvent {
                    preset,
                    trauma,
                    seed,
                })],
                1,
            )[0];
            if strength.x >= 1.0 {
                assert_ne!(s.x, 0, "seed {seed} {preset:?}");
            }
            if strength.y >= 1.0 {
                assert_ne!(s.y, 0, "seed {seed} {preset:?}");
            }
        }
    }
}

#[test]
fn rumble_held_between_knots() {
    for (step, effective) in [(6u8, 6usize), (5, 5), (2, 4), (0, 4)] {
        let preset = RumblePreset {
            max_offset_px: Vec2::new(3.0, 3.0),
            decay_per_tick: 1.0 / 60.0,
            bias: Vec2::ONE,
            step_ticks: step,
            exponent: 1,
        };
        let mut d = Driver::new(shake_cfg(4, 0, 8), view640());
        d.cut(Vec2::ZERO);
        let got = shakes(
            &mut d,
            vec![CameraCommand::Rumble(RumbleEvent {
                preset,
                trauma: 1.0,
                seed: 99,
            })],
            70,
        );
        for knot in got.chunks(effective) {
            assert!(knot.iter().all(|v| *v == knot[0]), "step {step}: {knot:?}");
        }
        assert_ne!(got[0], IVec2::ZERO);
        assert_eq!(got[got.len() - 1], IVec2::ZERO, "expired");
    }
}

#[test]
fn shake_whole_quanta() {
    let cfg = CameraRigConfig {
        shake: ShakeConfig {
            cap_px: IVec2::splat(4),
            max_starts_per_s: 8,
            ..ShakeConfig::default()
        },
        ..CameraRigConfig::default()
    };
    let mut d = Driver::new(cfg, view(640, 360, 2, 1));
    let mut rng = XorShift(0xC0FF_EE01);
    for i in 0..3000 {
        if i % 9 == 0 {
            d.cmd(kick(&[4, -3, 2, -1, 1, 0], &[-2, 3, -1, 0], 2, i % 2 == 0));
        }
        let p = Vec2::new(
            rng.range(-60_000 * 256, 60_000 * 256) as f32 / 256.0,
            rng.range(-60_000 * 256, 60_000 * 256) as f32 / 256.0,
        );
        let pose = d.step_at(p);
        let delta = pose.position() - pose.center;
        assert_eq!(delta, pose.shake.as_vec2(), "{p:?}");
        assert_eq!(pose.position(), pose.center + pose.shake.as_vec2());
    }
}

#[test]
fn shake_room_clamp_ignores_overrun_with_room() {
    let cfg = |overrun| CameraRigConfig {
        quantize: QuantizeConfig {
            rest_quantum_px: Some(1.0 / 256.0),
            moving: MovingQuantize::SubPixel,
        },
        ..shake_cfg(4, overrun, 8)
    };
    for overrun in [0, 2] {
        // 640 px view, level 1000 px: limits [320, 680]; resting at 678.25 leaves 1 whole quantum
        // of high room, so overrun is ignored and ink stays 0.
        let mut d = Driver::new(cfg(overrun), view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(1000.0, 1000.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(678.25, 500.0));
        assert_eq!(d.rig.pose().center.x, 678.25);
        d.cmd(kick(&[4, 4, -4, -4], &[], 2, false));
        let mut got = Vec::new();
        for _ in 0..8 {
            let pose = d.step_at(Vec2::new(678.25, 500.0));
            let lim = d.rig.snapshot().limits.expect("limits");
            let ink = Vec2::new(
                (lim.0.x - pose.position().x)
                    .max(pose.position().x - lim.1.x)
                    .max(0.0),
                (lim.0.y - pose.position().y)
                    .max(pose.position().y - lim.1.y)
                    .max(0.0),
            );
            assert_eq!(ink, Vec2::ZERO, "overrun={overrun}");
            got.push(pose.shake.x);
        }
        assert_eq!(got, [1, 1, 1, 1, -4, -4, -4, -4]);
        // A stage exactly the size of the view: only the overrun.
        let mut d = Driver::new(cfg(overrun), view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(640.0, 360.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(320.0, 180.0));
        d.cmd(kick(&[4, -4], &[3, -3], 2, false));
        let got: Vec<IVec2> = (0..4)
            .map(|_| d.step_at(Vec2::new(320.0, 180.0)).shake)
            .collect();
        let o = overrun;
        assert_eq!(
            got,
            [
                IVec2::splat(o),
                IVec2::splat(o),
                IVec2::splat(-o),
                IVec2::splat(-o)
            ]
        );
        // A shot that bypasses the bounds is not room-clamped.
        d.cmd(CameraCommand::PushShot(Shot {
            id: ShotId(1),
            focus: ShotFocus::Point(Vec3::new(320.0, 180.0, 0.0)),
            bypass_bounds: true,
            ..Shot::default()
        }));
        d.cmd(kick(&[4, -4], &[3, -3], 2, false));
        let got: Vec<IVec2> = (0..4)
            .map(|_| d.step_at(Vec2::new(320.0, 180.0)).shake)
            .collect();
        assert_eq!(
            got,
            [
                IVec2::new(4, 3),
                IVec2::new(4, 3),
                IVec2::new(-4, -3),
                IVec2::new(-4, -3)
            ]
        );
    }
}

#[test]
fn shake_rate_limited() {
    let mut d = Driver::new(shake_cfg(8, 0, 3), view640());
    d.cut(Vec2::ZERO);
    let long = |v: i8| kick(&[v; 8], &[], 10, false);
    let schedule: [(u64, CameraCommand); 5] = [
        (1, long(1)),
        (5, long(2)),
        (10, long(1)),
        (15, long(3)),
        (20, long(1)),
    ];
    let mut shakes = Vec::new();
    for tick in 1..=70u64 {
        for (at, c) in &schedule {
            if *at == tick {
                d.cmd(c.clone());
            }
        }
        if tick == 61 {
            d.cmd(long(1));
        }
        shakes.push(d.step_at(Vec2::ZERO).shake.x);
        if tick == 30 {
            let s = d.rig.stats();
            assert_eq!(s.shake_starts, 3);
            assert_eq!(s.shake_merged, 2);
        }
    }
    // Sources: 1 (tick 1), 2 → replaced by 3 at tick 15, 1 (tick 10); the last 1 did not replace.
    assert_eq!(shakes[15], 1 + 3 + 1);
    assert_eq!(d.rig.stats().shake_starts, 4, "a new start 60 ticks later");
}

#[test]
fn shake_off_under_reduced_motion() {
    let mut d = Driver::new(shake_cfg(4, 0, 8), view640());
    d.cut(Vec2::ZERO);
    d.cmd(kick(&[4; 10], &[2; 10], 2, false));
    assert_ne!(d.step_at(Vec2::ZERO).shake, IVec2::ZERO);
    d.prefs = CameraMotionPrefs::REDUCED;
    assert_eq!(d.step_at(Vec2::ZERO).shake, IVec2::ZERO);
    let dropped = d.rig.stats().shake_dropped;
    d.cmd(kick(&[4; 10], &[], 2, false));
    d.cmd(CameraCommand::Rumble(RumbleEvent {
        preset: RUMBLES[0].0,
        trauma: 1.0,
        seed: 1,
    }));
    for _ in 0..20 {
        assert_eq!(d.step_at(Vec2::ZERO).shake, IVec2::ZERO);
    }
    assert_eq!(d.rig.stats().shake_dropped, dropped + 2);
    // Switching back does not revive cleared sources.
    d.prefs = CameraMotionPrefs::FULL;
    assert_eq!(d.step_at(Vec2::ZERO).shake, IVec2::ZERO);
    assert_eq!(d.rig.snapshot().shake_sources, 0);
}

#[test]
fn shake_low_nonzero_and_halved() {
    let low = CameraMotionPrefs {
        shake: ShakeLevel::Low,
        ..CameraMotionPrefs::FULL
    };
    for (x, y) in KICKS {
        let run = |prefs| {
            let mut d = Driver::new(shake_cfg(4, 0, 8), view640());
            d.prefs = prefs;
            d.cut(Vec2::ZERO);
            shakes(&mut d, vec![kick(x, y, 2, false)], 16)
        };
        let (full, lowv) = (run(CameraMotionPrefs::FULL), run(low));
        let first = |s: &[i8]| s.iter().position(|v| *v != 0);
        for (t, (f, l)) in full.iter().zip(&lowv).enumerate() {
            for (a, seq) in [(0usize, x), (1, y)] {
                let (fv, lv) = (f[a], l[a]);
                let idx = t / 2;
                let want = if first(seq) == Some(idx) {
                    fv.signum() * (fv.abs() / 2).max(1)
                } else {
                    fv / 2
                };
                assert_eq!(lv, want, "{x:?} {y:?} t {t} axis {a}");
                assert!(lv.abs() <= (fv.abs() / 2).max(1));
            }
        }
        assert_ne!(lowv[0], IVec2::ZERO, "Low is never silently Off");
        // A first value of ±3 keeps ±1 under Low.
        for (a, seq) in [(0usize, x), (1, y)] {
            if let Some(i) = first(seq)
                && seq[i].abs() == 3
            {
                assert_eq!(lowv[2 * i][a], i32::from(seq[i].signum()), "{x:?} {y:?}");
            }
        }
    }
    for (preset, trauma) in RUMBLES {
        for seed in 0..200u64 {
            let run = |prefs| {
                let mut d = Driver::new(shake_cfg(4, 0, 8), view640());
                d.prefs = prefs;
                d.cut(Vec2::ZERO);
                shakes(
                    &mut d,
                    vec![CameraCommand::Rumble(RumbleEvent {
                        preset,
                        trauma,
                        seed,
                    })],
                    40,
                )
            };
            let (full, lowv) = (run(CameraMotionPrefs::FULL), run(low));
            for (f, l) in full.iter().zip(&lowv) {
                assert_eq!(*l, f.clamp(IVec2::splat(-1), IVec2::splat(1)));
            }
            for a in 0..2 {
                if full[0][a] != 0 {
                    assert_ne!(lowv[0][a], 0);
                }
            }
        }
    }
}

#[test]
fn shake_add_keeps_frac_bits() {
    let mut rng = XorShift(0xF4AC_0003);
    for _ in 0..20_000 {
        let c = rng.range(-60_000 * 256, 60_000 * 256) as f32 / 256.0;
        let s = rng.range(-4, 4) as f32;
        for n in [1.0f32, 2.0, 4.0] {
            let frac = |x: f32| x - x.floor();
            assert_eq!(
                frac((c + s) * n).to_bits(),
                frac(c * n).to_bits(),
                "c {c} s {s} n {n}"
            );
        }
    }
}

#[test]
fn shake_cap_clamps_sum() {
    let mut d = Driver::new(shake_cfg(4, 0, 8), view640());
    d.cut(Vec2::ZERO);
    let got = shakes(
        &mut d,
        vec![
            kick(&[1; 4], &[-1; 4], 2, false),
            kick(&[2; 4], &[-2; 4], 2, false),
        ],
        4,
    );
    assert_eq!(got[0], IVec2::new(3, -3));
    let got = shakes(
        &mut d,
        vec![
            kick(&[3; 6], &[-3; 6], 2, false),
            kick(&[3; 6], &[-3; 6], 2, true),
            kick(&[4; 6], &[-4; 6], 2, false),
            CameraCommand::Rumble(RumbleEvent {
                preset: RUMBLES[1].0,
                trauma: 1.0,
                seed: 3,
            }),
        ],
        8,
    );
    for s in got {
        assert!(s.x.abs() <= 4 && s.y.abs() <= 4, "{s:?}");
    }
    let cap2 = shake_cfg(2, 0, 8);
    let mut d = Driver::new(cap2, view640());
    d.cut(Vec2::ZERO);
    let got = shakes(&mut d, vec![kick(&[3; 4], &[-4; 4], 2, false)], 2);
    assert_eq!(got[0], IVec2::new(2, -2));
}

/// The summed shake holds every value for at least `MIN_KICK_HOLD_TICKS` ticks, also when
/// sources overlap at different hold phases, a rate-limited merge restarts a kick, and rumbles
/// and a floor run under kicks (no bounds here, so the room clamp does not apply).
#[test]
fn shake_sum_held_at_least_2_ticks() {
    // Two kicks one tick apart: the raw sum would change every tick.
    let mut d = Driver::new(shake_cfg(4, 0, 8), view640());
    d.cut(Vec2::ZERO);
    d.tick = 9;
    d.cmd(kick(&[2, -1, 1, 0], &[], 2, false));
    let mut got = vec![d.step_at(Vec2::ZERO).shake.x];
    d.cmd(kick(&[1, 0, -1, 0], &[], 2, false));
    got.extend((0..9).map(|_| d.step_at(Vec2::ZERO).shake.x));
    assert_eq!(got, [2, 2, 0, 0, 1, 1, -1, -1, 0, 0]);

    let mut rng = XorShift(0x5EED_0002);
    let mut changes = 0usize;
    for (starts, level) in [
        (1u8, ShakeLevel::Full),
        (2, ShakeLevel::Low),
        (3, ShakeLevel::Full),
        (8, ShakeLevel::Full),
    ] {
        let mut d = Driver::new(shake_cfg(4, 0, starts), view640());
        d.prefs = CameraMotionPrefs {
            shake: level,
            ..CameraMotionPrefs::FULL
        };
        d.cut(Vec2::ZERO);
        let mut out = Vec::with_capacity(3000);
        let mut floor_until = 0u32;
        for t in 0..3000u32 {
            if rng.range(0, 5) == 0 {
                let len = rng.range(1, 8) as usize;
                let x: Vec<i8> = (0..len).map(|_| rng.range(-4, 4) as i8).collect();
                let y: Vec<i8> = (0..len).map(|_| rng.range(-4, 4) as i8).collect();
                let hold = rng.range(2, 4) as u8;
                let mirror = rng.coin();
                d.cmd(kick(&x, &y, hold, mirror));
            }
            if rng.range(0, 40) == 0 {
                let preset = RUMBLES[rng.range(0, 2) as usize].0;
                d.cmd(CameraCommand::Rumble(RumbleEvent {
                    preset,
                    trauma: 0.5 + rng.unit() * 0.5,
                    seed: rng.next_u64(),
                }));
            }
            if rng.range(0, 300) == 0 {
                floor_until = t + 90;
            }
            if t < floor_until {
                d.cmd(CameraCommand::RumbleFloor {
                    trauma: 1.0,
                    preset: RUMBLES[1].0,
                });
            }
            let s = d.step_at(Vec2::ZERO).shake;
            assert!(s.x.abs() <= 4 && s.y.abs() <= 4, "cap: {s:?}");
            out.push(s);
        }
        assert!(d.rig.stats().shake_merged > 0 || starts == 8);
        // Every run of one value, except the leading one, lasts at least 2 ticks.
        let mut start = None::<usize>;
        for i in 1..out.len() {
            if out[i] != out[i - 1] {
                if let Some(s) = start {
                    assert!(
                        i - s >= 2,
                        "starts {starts} {level:?}: {:?} shown for {} tick(s) at {s}",
                        out[s],
                        i - s
                    );
                }
                start = Some(i);
                changes += 1;
            }
        }
    }
    assert!(changes > 1000, "{changes}");
}

/// A rumble merged within a knot of the largest tick does not overflow (ticks saturate).
#[test]
fn rumble_merge_near_tick_max_saturates() {
    let mut d = Driver::new(shake_cfg(4, 0, 1), view640());
    d.cut(Vec2::ZERO);
    d.tick = u64::MAX - 12;
    for seed in 0..12u64 {
        d.cmd(CameraCommand::Rumble(RumbleEvent {
            preset: RUMBLES[1].0,
            trauma: 1.0,
            seed,
        }));
        let s = d.step_at(Vec2::ZERO).shake;
        assert!(s.x.abs() <= 1 && s.y.abs() <= 1, "{s:?}");
    }
    assert_eq!(d.rig.last_tick(), Some(u64::MAX));
    assert!(d.rig.stats().shake_merged >= 10);
}

/// A kick does not restart after a tick jump of `2^32` or more: the sequence index is kept in
/// `u64`, so native targets and `wasm32` (32-bit `usize`) agree.
#[test]
fn expired_kick_stays_expired_after_huge_tick_jumps() {
    for jump in [1u64 << 32, 1 << 33, (1 << 33) + 2, 1 << 40] {
        let mut d = Driver::new(shake_cfg(4, 0, 8), view640());
        d.cut(Vec2::ZERO);
        d.step_at(Vec2::ZERO);
        d.cmd(kick(&[3, -2, 1, 0], &[2, 0], 2, false));
        assert_eq!(d.step_at(Vec2::ZERO).shake, IVec2::new(3, 2));
        assert_eq!(d.rig.snapshot().shake_sources, 1);
        d.tick += jump;
        for i in 0..4 {
            let pose = d.step_at(Vec2::ZERO);
            assert_eq!(pose.shake, IVec2::ZERO, "jump {jump} step {i}");
            assert_eq!(d.rig.snapshot().shake_sources, 0, "jump {jump}");
        }
    }
}

fn pose_ink(pose: &engine_camera::CameraPose, lim: (Vec2, Vec2)) -> Vec2 {
    let p = pose.position();
    Vec2::new(
        (lim.0.x - p.x).max(p.x - lim.1.x).max(0.0),
        (lim.0.y - p.y).max(p.y - lim.1.y).max(0.0),
    )
}

fn center_ink(c: Vec2, lim: (Vec2, Vec2)) -> Vec2 {
    Vec2::new(
        (lim.0.x - c.x).max(c.x - lim.1.x).max(0.0),
        (lim.0.y - c.y).max(c.y - lim.1.y).max(0.0),
    )
}

fn assert_zero_sample_ink(
    d: &Driver,
    pose: &engine_camera::CameraPose,
    lim: (Vec2, Vec2),
    ctx: &str,
) {
    for i in 0..=36 {
        let alpha = i as f32 / 36.0;
        let s = d.rig.sample(alpha);
        assert_eq!(s.shake, pose.shake, "sample shake constant ({ctx})");
        assert_eq!(
            pose_ink(&s, lim),
            Vec2::ZERO,
            "sample ink alpha={alpha} ({ctx})"
        );
    }
}

#[test]
fn shake_zero_room_mirrors_and_nonzero_room_clamps_symmetrically() {
    use engine_camera::{FollowConfig, FollowMode};

    // Sequence of raw magnitudes toward the tested wall: +1..+4 push toward the wall, -1..-4 pull away.
    let seq: [i8; 8] = [1, 2, 3, 4, -1, -2, -3, -4];
    let expected: [(i32, [i32; 8]); 3] = [
        // room 0: pushing toward the 0-room wall mirrors away (-1..-4); pulling away stays (-1..-4).
        (0, [-1, -2, -3, -4, -1, -2, -3, -4]),
        // room 1: pushing toward clamps to +1; pulling away stays -1..-4 (no mirror).
        (1, [1, 1, 1, 1, -1, -2, -3, -4]),
        // room 2: pushing toward clamps to +1, +2, +2, +2; pulling away stays -1..-4.
        (2, [1, 2, 2, 2, -1, -2, -3, -4]),
    ];

    for interpolate in [false, true] {
        for spring in [false, true] {
            let base_mode = if spring {
                FollowMode::Spring { omega: 14.0 }
            } else {
                FollowMode::Lock
            };
            for overrun in [0, 4] {
                for (room, exp_toward) in expected {
                    for axis in [0usize, 1usize] {
                        for side_hi in [false, true] {
                            let mut cfg = shake_cfg(4, overrun, 8);
                            cfg.interpolate = interpolate;
                            cfg.follow = FollowConfig {
                                mode: base_mode,
                                ..FollowConfig::default()
                            };
                            let mut d = Driver::new(cfg, view640());
                            d.cmd(CameraCommand::SetBounds {
                                rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
                                transition: BoundsTransition::Cut,
                            });
                            let (lo_lim, hi_lim) = if axis == 0 {
                                (320.0, 1680.0)
                            } else {
                                (180.0, 1820.0)
                            };
                            let coord = if side_hi {
                                hi_lim - room as f32
                            } else {
                                lo_lim + room as f32
                            };
                            let target_pt = if axis == 0 {
                                Vec2::new(coord, 1000.0)
                            } else {
                                Vec2::new(1000.0, coord)
                            };
                            d.cut(target_pt);
                            d.step_at(target_pt);
                            let signed_seq: Vec<i8> = if side_hi {
                                seq.to_vec()
                            } else {
                                seq.iter().map(|v| -*v).collect()
                            };
                            let cmd = if axis == 0 {
                                kick(&signed_seq, &[], 2, false)
                            } else {
                                kick(&[], &signed_seq, 2, false)
                            };
                            d.cmd(cmd);

                            let mut toward = Vec::new();
                            for step in 0..(seq.len() * 2) {
                                let pose = d.step_at(target_pt);
                                let lim = d.rig.snapshot().limits.expect("limits");
                                let ctx = format!(
                                    "interp={interpolate} spring={spring} ov={overrun} room={room} axis={axis} side_hi={side_hi} step={step}"
                                );
                                assert_eq!(pose_ink(&pose, lim), Vec2::ZERO, "{ctx}");
                                if interpolate {
                                    assert_zero_sample_ink(&d, &pose, lim, &ctx);
                                }
                                if step % 2 == 0 {
                                    let s_ax = pose.shake[axis];
                                    toward.push(if side_hi { s_ax } else { -s_ax });
                                }
                            }
                            assert_eq!(
                                toward, exp_toward,
                                "interp={interpolate} spring={spring} ov={overrun} room={room} axis={axis} side_hi={side_hi}"
                            );
                        }
                    }
                }

                // Stationary narrow corridor (width = view + 2 px => total travel 2 quanta):
                // mirroring a magnitude-4 kick off the 0-room wall clamps to opposite room (2).
                for (x_at, kick_val, exp_shake) in [(320.0f32, -4i8, 2), (322.0f32, 4i8, -2)] {
                    let mut cfg = shake_cfg(4, overrun, 8);
                    cfg.interpolate = interpolate;
                    cfg.follow = FollowConfig {
                        mode: base_mode,
                        ..FollowConfig::default()
                    };
                    let mut d = Driver::new(cfg, view640());
                    d.cmd(CameraCommand::SetBounds {
                        rect: Some((Vec2::ZERO, Vec2::new(642.0, 600.0))),
                        transition: BoundsTransition::Cut,
                    });
                    let pt = Vec2::new(x_at, 300.0);
                    d.cut(pt);
                    d.step_at(pt);
                    d.cmd(kick(&[kick_val, kick_val], &[], 2, false));
                    let pose = d.step_at(pt);
                    let lim = d.rig.snapshot().limits.expect("limits");
                    assert_eq!(pose.shake.x, exp_shake);
                    assert_eq!(pose_ink(&pose, lim), Vec2::ZERO);
                    if interpolate {
                        assert_zero_sample_ink(&d, &pose, lim, "corridor stationary");
                    }
                }
            }
        }
    }
}

#[test]
fn shake_walk_into_bound_under_held_kick_pins_one_to_zero_mirror_step() {
    use engine_camera::{FollowConfig, FollowMode};

    for interpolate in [false, true] {
        let mut base = shake_cfg(4, 4, 8);
        base.interpolate = interpolate;
        base.follow = FollowConfig {
            mode: FollowMode::Lock,
            ..FollowConfig::default()
        };

        // Low bound (320): walking 324 -> 320 at 1 px/tick under a held -3 kick with overrun=4.
        let mut d = Driver::new(base.clone(), view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        let mut x = 324.0f32;
        d.cut(Vec2::new(x, 1000.0));
        d.step_at(Vec2::new(x, 1000.0));
        d.cmd(kick(&[-3; 12], &[], 2, false));

        let mut shakes_lo = Vec::new();
        let mut edge_offsets_lo = Vec::new();
        for _ in 0..6 {
            x = (x - 1.0).max(320.0);
            let pose = d.step_at(Vec2::new(x, 1000.0));
            let lim = d.rig.snapshot().limits.expect("limits");
            assert_eq!(pose_ink(&pose, lim), Vec2::ZERO);
            if interpolate {
                assert_zero_sample_ink(&d, &pose, lim, "walk_in_lo");
            }
            shakes_lo.push(pose.shake.x);
            edge_offsets_lo.push(pose.position().x - 320.0);
        }
        assert_eq!(shakes_lo, [-3, -2, -1, 3, 3, 3], "interp={interpolate}");
        assert_eq!(
            edge_offsets_lo,
            [0.0, 0.0, 0.0, 3.0, 3.0, 3.0],
            "interp={interpolate}"
        );

        // High bound (1680): walking 1676 -> 1680 at 1 px/tick under a held +3 kick with overrun=4.
        let mut d = Driver::new(base, view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        let mut x = 1676.0f32;
        d.cut(Vec2::new(x, 1000.0));
        d.step_at(Vec2::new(x, 1000.0));
        d.cmd(kick(&[3; 12], &[], 2, false));

        let mut shakes_hi = Vec::new();
        for _ in 0..6 {
            x = (x + 1.0).min(1680.0);
            let pose = d.step_at(Vec2::new(x, 1000.0));
            let lim = d.rig.snapshot().limits.expect("limits");
            assert_eq!(pose_ink(&pose, lim), Vec2::ZERO);
            if interpolate {
                assert_zero_sample_ink(&d, &pose, lim, "walk_in_hi");
            }
            shakes_hi.push(pose.shake.x);
        }
        assert_eq!(shakes_hi, [3, 2, 1, -3, -3, -3], "interp={interpolate}");
    }
}

#[test]
fn shake_mirror_and_clamp_across_symmetric_extents_grids_quanta_low_level_and_rumbles() {
    use engine_camera::{BoundsConfig, BoundsExtents, FollowConfig, FollowMode};

    // 1. Symmetric extents: assert exact 0 ink at rooms 0, 1, 2 on both walls!
    for v in [view640(), view(683, 384, 2, 2)] {
        let mut cfg = shake_cfg(4, 3, 8);
        cfg.bounds.extents = BoundsExtents::Symmetric;
        cfg.quantize = QuantizeConfig {
            rest_quantum_px: Some(1.0 / 256.0),
            moving: MovingQuantize::SubPixel,
        };
        for side_hi in [false, true] {
            for (room, exp_toward) in [(0, -3), (1, 1), (2, 2)] {
                let mut d = Driver::new(cfg.clone(), v);
                d.cmd(CameraCommand::SetBounds {
                    rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
                    transition: BoundsTransition::Cut,
                });
                let _ = d.step_at(Vec2::new(1000.0, 1000.0));
                let lim = d.rig.snapshot().limits.expect("limits");
                let cx = if side_hi {
                    lim.1.x - room as f32
                } else {
                    lim.0.x + room as f32
                };
                let k = if side_hi { 3i8 } else { -3i8 };
                d.cut(Vec2::new(cx, 1000.0));
                d.step_at(Vec2::new(cx, 1000.0));
                d.cmd(kick(&[k, k], &[], 2, false));
                let p0 = d.step_at(Vec2::new(cx, 1000.0));
                let toward = if side_hi { p0.shake.x } else { -p0.shake.x };
                assert_eq!(
                    toward, exp_toward,
                    "Symmetric side_hi={side_hi} room={room} {v:?}"
                );
                assert_eq!(
                    pose_ink(&p0, lim),
                    Vec2::ZERO,
                    "Symmetric exact 0 ink side_hi={side_hi} room={room} {v:?}"
                );
            }
        }
    }

    // 2. Moving camera (!settled) on SubPixel and SceneTexel moving grids with interpolate off & on!
    for interpolate in [false, true] {
        for moving in [MovingQuantize::SubPixel, MovingQuantize::SceneTexel] {
            let cfg = CameraRigConfig {
                follow: FollowConfig {
                    mode: FollowMode::Spring { omega: 6.0 },
                    ..FollowConfig::default()
                },
                quantize: QuantizeConfig {
                    rest_quantum_px: Some(1.0),
                    moving,
                },
                interpolate,
                ..shake_cfg(4, 3, 8)
            };
            // Start at 320.0, pull toward 400.0 so step 1 moves ~0.374 px and lands at 320.375
            // (SubPixel) / 320.5 (SceneTexel) with !settled (room 0 -> mirrors -3 to +3).
            let mut d = Driver::new(cfg.clone(), view(640, 360, 2, 2));
            d.cmd(CameraCommand::SetBounds {
                rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
                transition: BoundsTransition::Cut,
            });
            d.cut(Vec2::new(320.0, 1000.0));
            d.step_at(Vec2::new(320.0, 1000.0));
            d.cmd(kick(&[-3, -3], &[], 2, false));
            let p_r0 = d.step_at(Vec2::new(400.0, 1000.0));
            assert!(
                !d.rig.snapshot().settled,
                "must exercise moving grid (!settled): {moving:?}"
            );
            assert!(
                p_r0.center.x > 320.0 && p_r0.center.x < 321.0,
                "expected fractional room-0 centre, got {}",
                p_r0.center.x
            );
            let lim = d.rig.snapshot().limits.expect("limits");
            assert_eq!(p_r0.shake.x, 3, "{moving:?} interp={interpolate}");
            assert_eq!(pose_ink(&p_r0, lim), Vec2::ZERO);
            if interpolate {
                assert_zero_sample_ink(&d, &p_r0, lim, "moving_grid_r0");
            }

            // Fresh moving camera starting at 321.0 pulled toward 401.0 so step 1 lands at
            // 321.375 (SubPixel) / 321.5 (SceneTexel) with !settled (room 1 -> clamps -3 to -1).
            let mut d2 = Driver::new(cfg, view(640, 360, 2, 2));
            d2.cmd(CameraCommand::SetBounds {
                rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
                transition: BoundsTransition::Cut,
            });
            d2.cut(Vec2::new(321.0, 1000.0));
            d2.step_at(Vec2::new(321.0, 1000.0));
            d2.cmd(kick(&[-3, -3], &[], 2, false));
            let p_r1 = d2.step_at(Vec2::new(401.0, 1000.0));
            assert!(!d2.rig.snapshot().settled);
            assert!(
                p_r1.center.x > 321.0 && p_r1.center.x < 322.0,
                "expected fractional room-1 centre, got {}",
                p_r1.center.x
            );
            let lim2 = d2.rig.snapshot().limits.expect("limits");
            assert_eq!(p_r1.shake.x, -1, "{moving:?} interp={interpolate}");
            assert_eq!(pose_ink(&p_r1, lim2), Vec2::ZERO);
            if interpolate {
                assert_zero_sample_ink(&d2, &p_r1, lim2, "moving_grid_r1");
            }
        }
    }

    // 3. quantum_px != 1.0 (0.5 px and 2.0 px quanta).
    for (q, dist, kick_q, exp_q) in [
        (0.5f32, 0.25f32, -3i8, 3),
        (0.5f32, 0.75f32, -3i8, -1),
        (2.0f32, 1.5f32, -3i8, 3),
        (2.0f32, 2.5f32, -3i8, -1),
    ] {
        let cfg = CameraRigConfig {
            shake: ShakeConfig {
                quantum_px: q,
                cap_px: IVec2::splat(4),
                overrun_px: IVec2::splat(4),
                max_starts_per_s: 8,
            },
            quantize: QuantizeConfig {
                rest_quantum_px: Some(1.0 / 256.0),
                moving: MovingQuantize::SubPixel,
            },
            bounds: BoundsConfig::default(),
            ..CameraRigConfig::default()
        };
        let mut d = Driver::new(cfg, view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        let pt = Vec2::new(320.0 + dist, 1000.0);
        d.cut(pt);
        d.step_at(pt);
        d.cmd(kick(&[kick_q, kick_q], &[], 2, false));
        let pose = d.step_at(pt);
        let lim = d.rig.snapshot().limits.expect("limits");
        assert_eq!(pose.shake.x, exp_q, "q={q} dist={dist}");
        assert_eq!(pose_ink(&pose, lim), Vec2::ZERO, "q={q} dist={dist}");
    }

    // 4. ShakeLevel::Low at room 0 and room 1.
    for (room, exp) in [(0, [2, 1, 1, 0]), (1, [-1, 1, -1, 0])] {
        let mut d = Driver::new(shake_cfg(4, 4, 8), view640());
        d.prefs = CameraMotionPrefs {
            shake: ShakeLevel::Low,
            ..CameraMotionPrefs::FULL
        };
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        let pt = Vec2::new(320.0 + room as f32, 1000.0);
        d.cut(pt);
        d.step_at(pt);
        d.cmd(kick(&[-4, 3, -2, 0], &[], 2, false));
        let got: Vec<i32> = (0..8)
            .step_by(2)
            .map(|_| {
                let p1 = d.step_at(pt);
                let p2 = d.step_at(pt);
                let lim = d.rig.snapshot().limits.expect("limits");
                assert_eq!(pose_ink(&p1, lim), Vec2::ZERO);
                assert_eq!(pose_ink(&p2, lim), Vec2::ZERO);
                p1.shake.x
            })
            .collect();
        assert_eq!(got, exp, "Low room={room}");
    }

    // 5. Rumbles and RumbleFloor at room 0 and room 1 across seeds: non-zero inward motion, 0 ink.
    let mut nonzero_at_zero_room = 0usize;
    for seed in 0..20u64 {
        for room in [0, 1] {
            let mut d = Driver::new(shake_cfg(4, 4, 8), view640());
            d.cmd(CameraCommand::SetBounds {
                rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
                transition: BoundsTransition::Cut,
            });
            let pt = Vec2::new(320.0 + room as f32, 180.0 + room as f32);
            d.cut(pt);
            d.step_at(pt);
            d.cmd(CameraCommand::Rumble(RumbleEvent {
                preset: RUMBLES[0].0,
                trauma: 1.0,
                seed,
            }));
            for t in 0..24 {
                if t >= 12 {
                    d.cmd(CameraCommand::RumbleFloor {
                        trauma: 0.9,
                        preset: RUMBLES[0].0,
                    });
                }
                let pose = d.step_at(pt);
                let lim = d.rig.snapshot().limits.expect("limits");
                assert_eq!(
                    pose_ink(&pose, lim),
                    Vec2::ZERO,
                    "seed={seed} room={room} t={t}"
                );
                if room == 0 && pose.shake != IVec2::ZERO {
                    assert!(pose.shake.x >= 0 && pose.shake.y >= 0);
                    nonzero_at_zero_room += 1;
                }
            }
        }
    }
    assert!(
        nonzero_at_zero_room > 50,
        "rumbles at 0-room should mirror inward, not vanish"
    );
}

#[test]
fn shake_interpolated_swept_span_keeps_zero_ink_across_spring_lock_and_target_phase_rounding() {
    use common::target;
    use engine_camera::{
        Engage, FollowConfig, FollowMode, LookaheadConfig, ShotHold, ShotMove, StampedCommand,
        StopPolicy,
    };

    // 1. Spring + interpolate: resting on low/high bound, jumping inward under repeated kicks.
    for (start_x, goal_x, k_val) in [(100.0f32, 420.0f32, -4i8), (1900.0f32, 1580.0f32, 4i8)] {
        let cfg = CameraRigConfig {
            follow: FollowConfig {
                mode: FollowMode::Spring { omega: 10.0 },
                ..FollowConfig::default()
            },
            interpolate: true,
            ..shake_cfg(4, 4, 8)
        };
        let mut d = Driver::new(cfg, view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(start_x, 1000.0));
        for _ in 0..8 {
            d.step_at(Vec2::new(start_x, 1000.0));
        }
        for t in 0..32 {
            if t % 6 == 0 {
                d.cmd(kick(&[k_val; 4], &[], 2, false));
            }
            let pose = d.step_at(Vec2::new(goal_x, 1000.0));
            let lim = d.rig.snapshot().limits.expect("limits");
            assert_eq!(pose_ink(&pose, lim), Vec2::ZERO, "spring step t={t}");
            for i in 0..=32 {
                let s = d.rig.sample(i as f32 / 32.0);
                assert_eq!(
                    s.shake, pose.shake,
                    "sample() must never flip shake mid-tick"
                );
                assert_eq!(pose_ink(&s, lim), Vec2::ZERO, "spring sample t={t} i={i}");
            }
        }
    }

    // 2. Stamped Cut and stamped non-target-phase center_cut applied in S1 under Spring +
    //    interpolate=true use [c, c], NOT the pre-cut previous centre at the 0-room wall (320):
    //    cutting from 320 to 500 keeps a -3 kick negative (-3) rather than mirroring to +3!
    //    (Kills both m7 and m7b!)
    {
        let spring_interp = CameraRigConfig {
            follow: FollowConfig {
                mode: FollowMode::Spring { omega: 12.0 },
                ..FollowConfig::default()
            },
            interpolate: true,
            ..shake_cfg(4, 4, 8)
        };

        // (a) Stamped CameraCommand::Cut in S1 (tests cut_this_step -> kills m7).
        let mut d = Driver::new(spring_interp.clone(), view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(320.0, 1000.0));
        d.step_at(Vec2::new(320.0, 1000.0));
        assert_eq!(d.rig.pose().center.x, 320.0);
        let next_tick = d.tick + 1;
        d.rig.command(StampedCommand::at(
            next_tick,
            CameraCommand::Cut {
                focus: Vec3::new(500.0, 1000.0, 0.0),
            },
        ));
        d.rig.command(StampedCommand::at(
            next_tick,
            kick(&[-3, -3], &[], 2, false),
        ));
        let pose = d.step_at(Vec2::new(500.0, 1000.0));
        assert_eq!(pose.center.x, 500.0);
        assert_eq!(d.rig.previous_pose().center.x, 500.0);
        assert_eq!(pose.shake.x, -3, "stamped S1 Cut must use [c, c]");

        // (b) Stamped PushShot (enter: Cut) in S1 under Spring (tests center_cut && !target_phase() -> kills m7b).
        let mut d2 = Driver::new(spring_interp, view640());
        d2.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        d2.cut(Vec2::new(320.0, 1000.0));
        d2.step_at(Vec2::new(320.0, 1000.0));
        let next_tick = d2.tick + 1;
        d2.rig.command(StampedCommand::at(
            next_tick,
            CameraCommand::PushShot(Shot {
                id: ShotId(7),
                focus: ShotFocus::Point(Vec3::new(500.0, 1000.0, 0.0)),
                enter: ShotMove::Cut,
                hold: ShotHold::UntilReleased,
                bypass_bounds: false,
                ..Shot::default()
            }),
        ));
        d2.rig.command(StampedCommand::at(
            next_tick,
            kick(&[-3, -3], &[], 2, false),
        ));
        let pose2 = d2.step_at(Vec2::new(320.0, 1000.0));
        assert_eq!(pose2.center.x, 500.0);
        assert_eq!(d2.rig.previous_pose().center.x, 500.0);
        assert_eq!(pose2.shake.x, -3, "stamped S1 Shot Cut must use [c, c]");

        // (c) Non-cut step from 320 -> 325 starting a fresh -3 kick: interpolate=false uses [c, c]
        //     (room_lo = 5 -> -3, killing m8!), whereas interpolate=true uses swept [320, 325]
        //     (room_lo = 0 -> mirrors to +3, killing m2!).
        for (interp, exp_shake) in [(false, -3), (true, 3)] {
            let mut cfg_c = shake_cfg(4, 4, 8);
            cfg_c.interpolate = interp;
            cfg_c.follow = FollowConfig {
                mode: FollowMode::Lock,
                ..FollowConfig::default()
            };
            let mut dc = Driver::new(cfg_c, view640());
            dc.cmd(CameraCommand::SetBounds {
                rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
                transition: BoundsTransition::Cut,
            });
            dc.cut(Vec2::new(320.0, 1000.0));
            dc.step_at(Vec2::new(320.0, 1000.0));
            dc.cmd(kick(&[-3, -3], &[], 2, false));
            let pc = dc.step_at(Vec2::new(325.0, 1000.0));
            assert_eq!(pc.center.x, 325.0);
            assert_eq!(pc.shake.x, exp_shake, "interp={interp} step 320->325");
        }
    }

    // 3. Lock + interpolate (target_phase), including opposing focus_s + lead half-texel rounding!
    let cfg = CameraRigConfig {
        follow: FollowConfig {
            mode: FollowMode::Lock,
            ..FollowConfig::default()
        },
        lookahead: LookaheadConfig {
            enabled: true,
            engage: Engage::Speed {
                min: 0.05,
                ticks: 1,
            },
            lead_ticks: 8.0,
            max_lead: Vec2::splat(16.0),
            omega: 14.0,
            max_slew: 1.2,
            gap_hold_ticks: 2,
            stop: StopPolicy::Hold {
                release_after_ticks: 0,
            },
        },
        interpolate: true,
        ..shake_cfg(4, 4, 8)
    };
    for v in [view640(), view(640, 360, 2, 2), view(640, 360, 3, 1)] {
        let mut d = Driver::new(cfg.clone(), v);
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        let mut rng = XorShift(0x7149_0004 ^ (v.texels_per_px() as u64));
        for wall_hi in [false, true] {
            let wall_x = if wall_hi { 1680.0f32 } else { 320.0f32 };
            let sign = if wall_hi { -1.0f32 } else { 1.0f32 };
            let mut pos = Vec2::new(wall_x + sign * 1.5, 1000.0);
            d.cut(pos);
            d.step(&[target(pos, None, false)]);

            for t in 0..120 {
                if t % 4 == 0 {
                    let k = if wall_hi { 4i8 } else { -4i8 };
                    d.cmd(kick(&[k, k, -k, k], &[k, -k], 2, false));
                }
                let dx = rng.range(-300, 300) as f32 / 256.0;
                let dy = rng.range(-200, 200) as f32 / 256.0;
                pos.x = (wall_x + sign * (1.2 + dx)).clamp(318.0, 1682.0);
                pos.y = (181.0 + dy).clamp(178.0, 1822.0);
                let hint = Vec2::new(rng.range(-400, 400) as f32 / 128.0, 0.0);
                let pose = d.step(&[target(pos, Some(hint), t % 3 == 0)]);
                let lim = d.rig.snapshot().limits.expect("limits");
                assert_eq!(pose_ink(&pose, lim), Vec2::ZERO, "tp step v={v:?} t={t}");
                for i in 0..=256 {
                    let a = i as f32 / 256.0;
                    let s = d.rig.sample(a);
                    assert_eq!(
                        s.shake, pose.shake,
                        "tp sample shake constant v={v:?} t={t}"
                    );
                    let k = pose_ink(&s, lim);
                    assert!(
                        k.x <= 1.0e-5 && k.y <= 1.0e-5,
                        "tp sample leak {k:?} at alpha={a} v={v:?} t={t} prev_c={:?} curr_c={:?} sample_c={:?} shake={:?}",
                        d.rig.previous_pose().center,
                        pose.center,
                        s.center,
                        s.shake
                    );
                }
            }
        }
    }

    // 4. Exact target_phase opposing focus_s + lead rounding witness (#1667 #4).
    {
        let witness_cfg = CameraRigConfig {
            follow: FollowConfig {
                mode: FollowMode::Lock,
                ..FollowConfig::default()
            },
            lookahead: LookaheadConfig {
                enabled: true,
                engage: Engage::Speed {
                    min: 0.01,
                    ticks: 1,
                },
                lead_ticks: 1.0,
                max_lead: Vec2::splat(10.0),
                omega: 60.0,
                max_slew: 0.02,
                gap_hold_ticks: 4,
                stop: StopPolicy::Hold {
                    release_after_ticks: 4,
                },
            },
            interpolate: true,
            ..shake_cfg(4, 4, 8)
        };
        let mut d = Driver::new(witness_cfg, view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        let p0 = Vec2::new(320.505, 1000.0);
        d.cut(p0);
        for _ in 0..24 {
            d.step(&[target(p0, Some(Vec2::new(5.0, 0.0)), true)]);
        }
        assert_eq!(d.rig.pose().center.x, 321.0);
        assert!(
            (d.rig.snapshot().lead.x - 0.48).abs() < 0.015,
            "lead={:?}",
            d.rig.snapshot().lead
        );
        d.cmd(kick(&[-3, -3], &[], 2, false));
        let pose = d.step(&[target(
            Vec2::new(320.485, 1000.0),
            Some(Vec2::new(5.0, 0.0)),
            true,
        )]);
        assert_eq!(d.rig.previous_pose().center.x, 321.0);
        assert_eq!(pose.center.x, 321.0);
        let mid = d.rig.sample(0.4);
        assert_eq!(
            mid.center.x, 320.0,
            "opposing focus/lead dips 1 px to 320.0 at alpha=0.4"
        );
        let lim = d.rig.snapshot().limits.expect("limits");
        assert_eq!(
            pose.shake.x, 3,
            "room 0 at mid-tick sample mirrors -3 to +3"
        );
        assert_eq!(pose_ink(&mid, lim), Vec2::ZERO);
    }
}

/// E1: When the step centre `c` has whole-quantum room on >= 1 side, `overrun_px` is NEVER used;
/// if the swept span `[c_lo, c_hi]` touches both walls (`room_lo == 0 && room_hi == 0`), shake is
/// `0` for that tick rather than `±overrun_px`.
#[test]
fn shake_e1_step_center_overrun_vs_wall_to_wall_swept_span() {
    use engine_camera::{FollowConfig, FollowMode};

    for spring in [false, true] {
        let cfg = CameraRigConfig {
            follow: FollowConfig {
                mode: if spring {
                    FollowMode::Spring { omega: 40.0 }
                } else {
                    FollowMode::Lock
                },
                ..FollowConfig::default()
            },
            interpolate: true,
            ..shake_cfg(4, 4, 8)
        };

        // (a) Narrow 642 px corridor (limits [320, 322]): jumping 320 -> 322 sweeps both walls
        // while c has room -> shake is 0 and sample ink is 0 across all alpha!
        for k_val in [-4i8, 4i8] {
            let mut d = Driver::new(cfg.clone(), view640());
            d.cmd(CameraCommand::SetBounds {
                rect: Some((Vec2::ZERO, Vec2::new(642.0, 600.0))),
                transition: BoundsTransition::Cut,
            });
            d.cut(Vec2::new(320.0, 300.0));
            d.step_at(Vec2::new(320.0, 300.0));
            d.cmd(kick(&[k_val; 4], &[], 2, false));
            let pose = d.step_at(Vec2::new(340.0, 300.0));
            let lim = d.rig.snapshot().limits.expect("limits");
            assert_eq!(pose.center.x, 322.0);
            assert_eq!(
                pose.shake.x, 0,
                "E1 corridor wall-to-wall span must give shake 0 (spring={spring}, k={k_val})"
            );
            assert_eq!(pose_ink(&pose, lim), Vec2::ZERO);
            assert_zero_sample_ink(&d, &pose, lim, "E1 corridor");
        }

        // (b) Long jump 300 -> 1700 in a 2000 px level (limits [320, 1680]) under Lock + interpolate:
        // span is [320, 1680] (both span rooms 0 while c = 1680 has cen_lo = 1360) -> shake 0, ink 0!
        if !spring {
            for k_val in [-4i8, 4i8] {
                let mut d = Driver::new(cfg.clone(), view640());
                d.cmd(CameraCommand::SetBounds {
                    rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
                    transition: BoundsTransition::Cut,
                });
                d.cut(Vec2::new(300.0, 1000.0));
                d.step_at(Vec2::new(300.0, 1000.0));
                d.cmd(kick(&[k_val; 4], &[], 2, false));
                let pose = d.step_at(Vec2::new(1700.0, 1000.0));
                let lim = d.rig.snapshot().limits.expect("limits");
                assert_eq!(pose.center.x, 1680.0);
                assert_eq!(pose.shake.x, 0, "E1 long jump k={k_val}");
                assert_eq!(pose_ink(&pose, lim), Vec2::ZERO);
                assert_zero_sample_ink(&d, &pose, lim, "E1 long jump");
            }
        }
    }
}

/// E2: `center_cut` resets `prev = curr` without resetting `prev_focus_s` or `prev_l`, so
/// `target_phase()` keeps the swept focus/lead span on `dead_zone == 0` axes across stamped and
/// immediate `SetBounds { Cut }` and across a shot exiting by cut (while `Spring` uses `[c, c]`).
#[test]
fn shake_e2_target_phase_preserves_swept_span_across_bounds_and_shot_center_cuts() {
    use engine_camera::{FollowConfig, FollowMode, ShotHold, ShotMove, StampedCommand};

    // 1. Stamped SetBounds { Cut } changing max.y under Spring: center_cut resets prev=curr -> [c, c].
    {
        let cfg = CameraRigConfig {
            follow: FollowConfig {
                mode: FollowMode::Spring { omega: 14.0 },
                ..FollowConfig::default()
            },
            interpolate: true,
            ..shake_cfg(4, 4, 8)
        };
        let mut d = Driver::new(cfg, view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(320.0, 1000.0));
        d.step_at(Vec2::new(320.0, 1000.0));
        let next = d.tick + 1;
        d.rig.command(StampedCommand::at(
            next,
            CameraCommand::SetBounds {
                rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2001.0))),
                transition: BoundsTransition::Cut,
            },
        ));
        d.rig
            .command(StampedCommand::at(next, kick(&[-3, -3], &[], 2, false)));
        let pose = d.step_at(Vec2::new(400.0, 1000.0));
        assert!(pose.center.x >= 321.0);
        let room_lo = (pose.center.x - 320.0).floor() as i32;
        assert_eq!(pose.shake.x, (-3).max(-room_lo));
    }

    // 2. Lock + interpolate (interpolated_lock): focus steps 300 -> 321 under -3 kick while a
    //    SetBounds { Cut } changes max.y (both stamped in S1 and unstamped immediate after step).
    //    sample(alpha) still lerps focus 300 -> 321 (visiting 320 at small alpha), so shake MUST
    //    mirror to +3 with 0 sample ink!
    for immediate in [false, true] {
        let mut cfg = CameraRigConfig::interpolated_lock();
        cfg.shake = ShakeConfig {
            quantum_px: 1.0,
            cap_px: IVec2::splat(4),
            overrun_px: IVec2::splat(4),
            max_starts_per_s: 8,
        };
        let mut d = Driver::new(cfg, view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        let a = Vec2::new(300.0, 1000.0);
        d.cut(a);
        d.step_at(a);
        d.step_at(a);
        d.cmd(kick(&[-3; 6], &[], 2, false));
        let new_rect = (Vec2::ZERO, Vec2::new(2000.0, 2001.0));
        if !immediate {
            d.rig.command(StampedCommand::at(
                d.tick + 1,
                CameraCommand::SetBounds {
                    rect: Some(new_rect),
                    transition: BoundsTransition::Cut,
                },
            ));
        }
        let pose = d.step_at(Vec2::new(321.0, 1000.0));
        let pose = if immediate {
            d.cmd(CameraCommand::SetBounds {
                rect: Some(new_rect),
                transition: BoundsTransition::Cut,
            });
            d.rig.pose()
        } else {
            pose
        };
        let lim = d.rig.snapshot().limits.expect("limits");
        assert_eq!(pose.center.x, 321.0);
        assert_eq!(
            pose.shake.x, 3,
            "E2 target_phase SetBounds Cut (immediate={immediate}) must keep swept span"
        );
        assert_eq!(pose_ink(&pose, lim), Vec2::ZERO);
        assert_zero_sample_ink(&d, &pose, lim, "E2 bounds cut");
    }

    // 3. Dead-zone != 0 axis on target_phase with SetBounds { Cut } uses p0 = c (since set_pose
    //    sets prev = curr, sample's fallback lerp stays at c).
    {
        let mut cfg = CameraRigConfig::interpolated_lock();
        cfg.follow.dead_zone = Vec2::new(2.0, 0.0);
        cfg.shake = ShakeConfig {
            quantum_px: 1.0,
            cap_px: IVec2::splat(4),
            overrun_px: IVec2::splat(4),
            max_starts_per_s: 8,
        };
        let mut d = Driver::new(cfg, view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(320.0, 1000.0));
        d.step_at(Vec2::new(320.0, 1000.0));
        let next = d.tick + 1;
        d.rig.command(StampedCommand::at(
            next,
            CameraCommand::SetBounds {
                rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2001.0))),
                transition: BoundsTransition::Cut,
            },
        ));
        d.rig
            .command(StampedCommand::at(next, kick(&[-3, -3], &[], 2, false)));
        let pose = d.step_at(Vec2::new(324.0, 1000.0));
        let lim = d.rig.snapshot().limits.expect("limits");
        assert_eq!(pose.center.x, 322.0);
        assert_eq!(pose.shake.x, -2, "dead_zone axis uses p0 = c on center_cut");
        assert_zero_sample_ink(&d, &pose, lim, "E2 dead_zone bounds cut");
    }

    // 4. Shot exit by Cut under Lock + interpolate (interpolated_lock): when the shot pops in S9,
    //    shots becomes empty so target_phase() resumes with prev_focus_s = 320 -> focus_s = 321!
    {
        let mut cfg = CameraRigConfig::interpolated_lock();
        cfg.shake = ShakeConfig {
            quantum_px: 1.0,
            cap_px: IVec2::splat(4),
            overrun_px: IVec2::splat(4),
            max_starts_per_s: 8,
        };
        let mut d = Driver::new(cfg, view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(320.0, 1000.0));
        d.step_at(Vec2::new(320.0, 1000.0));
        d.cmd(CameraCommand::PushShot(Shot {
            id: ShotId(9),
            focus: ShotFocus::Point(Vec3::new(600.0, 1000.0, 0.0)),
            enter: ShotMove::Cut,
            exit: ShotMove::Cut,
            hold: ShotHold::UntilReleased,
            bypass_bounds: false,
            ..Shot::default()
        }));
        d.step_at(Vec2::new(320.0, 1000.0));
        assert_eq!(d.rig.pose().center.x, 600.0);

        d.cmd(CameraCommand::ReleaseShot(ShotId(9)));
        d.cmd(kick(&[-3; 4], &[], 2, false));
        let pose = d.step_at(Vec2::new(321.0, 1000.0));
        let lim = d.rig.snapshot().limits.expect("limits");
        assert_eq!(pose.center.x, 321.0);
        assert_eq!(
            pose.shake.x, 3,
            "E2 shot exit by cut resumes target_phase span"
        );
        assert_eq!(pose_ink(&pose, lim), Vec2::ZERO);
        assert_zero_sample_ink(&d, &pose, lim, "E2 shot exit by cut");
    }
}

/// Half-texel focus (`320.5`, `alpha = 1/6`) and moving `Spring` from a `320.5` rest tie:
/// `glam::Vec2::lerp(320.5, 320.5, 1/6)` rounds 1 ulp below `320.5`, whereas `T-167`'s monotonic
/// endpoint-exact `sample` lerp keeps every `sample(alpha)` inside `[min(p, q), max(p, q)]`, so
/// `shake_center_span` needs zero epsilon widening: `0` sample ink holds both right after a follow
/// `Cut` and at rest without needlessly flipping a held `-1` on `[321.0, 320.5, 321.0]`.
#[test]
fn shake_e3_glam_lerp_ulp_dip_on_half_texel_focus_keeps_zero_sample_ink() {
    use common::target;
    use engine_camera::{FollowConfig, FollowMode, StampedCommand};

    // Confirm raw glam::Vec2::lerp dips 1 ulp below 320.5 at alpha = 1/6.
    let dip = Vec2::new(320.5, 1000.0)
        .lerp(Vec2::new(320.5, 1000.0), 1.0 / 6.0)
        .x;
    assert!(
        dip < 320.5,
        "expected glam lerp 1-ulp dip at 320.5, got {dip}"
    );

    // 1. Stationary and post-Cut half-texel foci on Lock + interpolate (`target_phase`).
    for ov in [0, 4] {
        for post_cut in [false, true] {
            for fx in [320.5f32, 321.5, 1679.5] {
                let mut cfg = CameraRigConfig::interpolated_lock();
                cfg.shake = ShakeConfig {
                    quantum_px: 1.0,
                    cap_px: IVec2::splat(4),
                    overrun_px: IVec2::splat(ov),
                    max_starts_per_s: 8,
                };
                let mut d = Driver::new(cfg, view640());
                d.cmd(CameraCommand::SetBounds {
                    rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
                    transition: BoundsTransition::Cut,
                });
                let p = Vec2::new(fx, 1000.0);
                let k_val = if fx > 1000.0 { 4i8 } else { -4i8 };
                if post_cut {
                    d.cut(Vec2::new(1000.0, 1000.0));
                    d.step(&[target(Vec2::new(1000.0, 1000.0), None, false)]);
                    let next = d.tick + 1;
                    d.rig.command(StampedCommand::at(
                        next,
                        CameraCommand::Cut {
                            focus: p.extend(0.0),
                        },
                    ));
                    d.rig
                        .command(StampedCommand::at(next, kick(&[k_val; 4], &[], 2, false)));
                } else {
                    d.cut(p);
                    d.step(&[target(p, None, false)]);
                    d.step(&[target(p, None, false)]);
                    d.cmd(kick(&[k_val; 4], &[], 2, false));
                }
                let pose = d.step(&[target(p, None, false)]);
                let lim = d.rig.snapshot().limits.expect("limits");
                assert_eq!(pose_ink(&pose, lim), Vec2::ZERO);

                if (fx - 320.5).abs() < 1.0e-6 {
                    // packer_snap(320.5, 1.0) == 321.0 (room_lo == 1): exact sample stays at 321.0
                    // and exact [min, max] span clamps -4 to -1 without tie over-approximation.
                    assert_eq!(d.rig.sample(1.0 / 6.0).center.x, 321.0);
                    assert_eq!(pose.shake.x, -1, "ov={ov} post_cut={post_cut} fx={fx}");
                }
                for k in 0..=144 {
                    let s = d.rig.sample(k as f32 / 144.0);
                    assert_eq!(
                        pose_ink(&s, lim),
                        Vec2::ZERO,
                        "sample ink at k={k}/144 ov={ov} post_cut={post_cut} fx={fx}"
                    );
                }
            }
        }

        // 2. Stepping onto the half-texel tie 320.5 under a held -1 keeps -1 (0 unforced R-HOLD flip,
        //    0 sample ink across alpha = 1/6 and dense [0.75, 1.0] samples).
        let mut cfg = CameraRigConfig::interpolated_lock();
        cfg.shake = ShakeConfig {
            quantum_px: 1.0,
            cap_px: IVec2::splat(4),
            overrun_px: IVec2::splat(ov),
            max_starts_per_s: 8,
        };
        let mut d = Driver::new(cfg, view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(321.0, 1000.0));
        d.step(&[target(Vec2::new(321.0, 1000.0), None, false)]);
        d.cmd(kick(&[-1; 12], &[], 2, false));
        for fx in [321.0f32, 321.0, 321.0, 320.5, 320.5, 321.0] {
            let pose = d.step(&[target(Vec2::new(fx, 1000.0), None, false)]);
            let lim = d.rig.snapshot().limits.expect("limits");
            assert_eq!(pose.center.x, 321.0);
            assert_eq!(pose.shake.x, -1, "held -1 must not flip on tie fx={fx}");
            assert_eq!(pose_ink(&pose, lim), Vec2::ZERO);
            assert_zero_sample_ink(&d, &pose, lim, "tie_flip");
            assert_eq!(pose_ink(&d.rig.sample(1.0 / 6.0), lim), Vec2::ZERO);
        }
    }

    // 3. Moving non-target-phase branch (`Spring`, `rest_quantum_px: Some(0.5)`, `WholePx` moving):
    //    settled at half-texel `320.5` near `lim.lo = 320.0`, kick `[-1; 6]`, step toward `400.0`,
    //    and scan small f32 bit-pattern alphas near 0 -> 0 sample ink!
    for omega in [6.0f32, 20.0, 60.0] {
        let cfg = CameraRigConfig {
            follow: FollowConfig {
                mode: FollowMode::Spring { omega },
                ..FollowConfig::default()
            },
            quantize: QuantizeConfig {
                rest_quantum_px: Some(0.5),
                moving: MovingQuantize::WholePx,
            },
            shake: ShakeConfig {
                quantum_px: 1.0,
                cap_px: IVec2::splat(4),
                overrun_px: IVec2::splat(4),
                max_starts_per_s: 8,
            },
            interpolate: true,
            ..CameraRigConfig::default()
        };
        let mut d = Driver::new(cfg, view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        let rest_pt = Vec2::new(320.5, 1000.0);
        d.cut(rest_pt);
        for _ in 0..8 {
            d.step_at(rest_pt);
        }
        assert_eq!(d.rig.pose().center.x, 320.5);
        d.cmd(kick(&[-1; 6], &[], 2, false));
        let pose = d.step_at(Vec2::new(400.0, 1000.0));
        let lim = d.rig.snapshot().limits.expect("limits");
        assert_eq!(d.rig.previous_pose().center.x, 320.5);
        assert!(pose.center.x >= 321.0);
        assert_eq!(pose.shake.x, -1);
        assert_eq!(pose_ink(&pose, lim), Vec2::ZERO);

        let mut b = 1.0e-9f32.to_bits();
        let end = 1.0e-3f32.to_bits();
        while b < end {
            let s = d.rig.sample(f32::from_bits(b));
            assert!(
                s.position().x >= lim.0.x,
                "moving branch tie dip at omega={omega} alpha_bits={b:#x}: center={} pos={}",
                s.center.x,
                s.position().x
            );
            b += 61;
        }
    }
}

/// R-HOLD: A held raw shake value may change under the room rule ONLY when `raw != last_raw` or
/// when keeping `last_bounded` would now show ink across `[c_lo, c_hi]`.
#[test]
fn shake_r_hold_prevents_mirror_flicker_on_wall_jitter_and_walk_away() {
    use engine_camera::{CameraRig, FollowConfig, FollowMode, RigInput};

    // 1. Jitter 320 <-> 321 at 0-room wall under held -3: constant +3 (no +3 / -1 flicker!).
    for interpolate in [false, true] {
        let mut cfg = shake_cfg(4, 4, 8);
        cfg.interpolate = interpolate;
        cfg.follow = FollowConfig {
            mode: FollowMode::Lock,
            ..FollowConfig::default()
        };
        let mut d = Driver::new(cfg, view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(320.0, 1000.0));
        d.step_at(Vec2::new(320.0, 1000.0));
        d.cmd(kick(&[-3; 8], &[], 2, false));
        let xs = [320.0f32, 321.0, 320.0, 321.0, 320.0, 321.0];
        let mut got = Vec::new();
        for &x in &xs {
            let pose = d.step_at(Vec2::new(x, 1000.0));
            let lim = d.rig.snapshot().limits.expect("limits");
            assert_eq!(pose_ink(&pose, lim), Vec2::ZERO);
            if interpolate {
                assert_zero_sample_ink(&d, &pose, lim, "r_hold_jitter");
            }
            got.push(pose.shake.x);
        }
        assert_eq!(
            got,
            [3, 3, 3, 3, 3, 3],
            "R-HOLD jitter interp={interpolate}"
        );
    }

    // 2. Walking 1 px/tick AWAY from low wall (320 -> 325) under held -3 keeps +3 while -3 is
    //    held, then switches cleanly when raw changes to -2!
    for interpolate in [false, true] {
        let mut cfg = shake_cfg(4, 4, 8);
        cfg.interpolate = interpolate;
        cfg.follow = FollowConfig {
            mode: FollowMode::Lock,
            ..FollowConfig::default()
        };
        let mut d = Driver::new(cfg, view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        let mut x = 320.0f32;
        d.cut(Vec2::new(x, 1000.0));
        d.step_at(Vec2::new(x, 1000.0));
        // 3 knots of -3 (6 ticks: tick 0 at 320, ticks 1..5 walking 321..325), then 1 knot of -2 (2 ticks).
        d.cmd(kick(&[-3, -3, -3, -2], &[], 2, false));
        let p0 = d.step_at(Vec2::new(x, 1000.0));
        assert_eq!(p0.shake.x, 3);
        let mut walk_away = Vec::new();
        for _ in 0..7 {
            x += 1.0;
            let pose = d.step_at(Vec2::new(x, 1000.0));
            let lim = d.rig.snapshot().limits.expect("limits");
            assert_eq!(pose_ink(&pose, lim), Vec2::ZERO);
            if interpolate {
                assert_zero_sample_ink(&d, &pose, lim, "r_hold_walk_away");
            }
            walk_away.push(pose.shake.x);
        }
        // Ticks 1..5 keep +3 while raw == -3; ticks 6..7 see raw == -2 != -3 and evaluate -2!
        assert_eq!(
            walk_away,
            [3, 3, 3, 3, 3, -2, -2],
            "R-HOLD walk away interp={interpolate}"
        );
    }

    // 3. Composition of R-HOLD with E1: mirrored +2 held at 320 in a 642 px corridor ([320, 322]),
    //    then jumping 320 -> 322 with interpolate=true makes span rooms (0, 0) while cen_lo = 2,
    //    so prev_b (+2 > room_hi 0) leaks -> drops to 0 (0 sample ink)!
    {
        let mut cfg = CameraRigConfig::interpolated_lock();
        cfg.shake = ShakeConfig {
            quantum_px: 1.0,
            cap_px: IVec2::splat(4),
            overrun_px: IVec2::splat(4),
            max_starts_per_s: 8,
        };
        let mut d = Driver::new(cfg, view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(642.0, 600.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(320.0, 300.0));
        d.step_at(Vec2::new(320.0, 300.0));
        d.cmd(kick(&[-2; 6], &[], 2, false));
        let p1 = d.step_at(Vec2::new(320.0, 300.0));
        assert_eq!(p1.shake.x, 2);
        let p2 = d.step_at(Vec2::new(322.0, 300.0));
        let lim = d.rig.snapshot().limits.expect("limits");
        assert_eq!(p2.shake.x, 0, "R-HOLD + E1 corridor span must drop +2 to 0");
        assert_zero_sample_ink(&d, &p2, lim, "R-HOLD + E1");
    }

    // 4. Serde snapshot round-trip mid-hold and ShakeLevel::Off behavior.
    //    (Note: the explicit `ShakeLevel::Off` R-HOLD reset in `step()` / `output()` is redundant —
    //    an equivalent mutant — because `Off` evaluates `raw = 0` and R3-3 `|prev_b| <= |raw|` /
    //    `v != last_raw` already forces `0` and writes `0` to both serialized fields.)
    {
        let mut d = Driver::new(shake_cfg(4, 4, 8), view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(320.0, 1000.0));
        d.step_at(Vec2::new(320.0, 1000.0));
        d.cmd(kick(&[-3; 6], &[], 2, false));
        let p0 = d.step_at(Vec2::new(320.0, 1000.0));
        assert_eq!(p0.shake.x, 3);

        // Serialize mid-hold before stepping to 321, deserialize, and verify identical +3 hold!
        let json = serde_json::to_string(&d.rig).expect("serialize CameraRig");
        let mut restored: CameraRig = serde_json::from_str(&json).expect("deserialize CameraRig");
        let next_tick = d.tick + 1;
        let targets = [common::target(Vec2::new(321.0, 1000.0), None, false)];
        let live_pose = d.step_at(Vec2::new(321.0, 1000.0));
        let rest_pose = restored.step(&RigInput {
            tick: next_tick,
            targets: &targets,
            view: view640(),
            prefs: CameraMotionPrefs::FULL,
        });
        assert_eq!(live_pose.shake.x, 3);
        assert_eq!(
            rest_pose, live_pose,
            "serde round-trip mid-hold must match bit-for-bit"
        );

        // ShakeLevel::Off evaluates raw = 0 and clears R-HOLD so a subsequent -3 at room 323 starts at -3.
        d.prefs = CameraMotionPrefs {
            shake: ShakeLevel::Off,
            ..CameraMotionPrefs::FULL
        };
        assert_eq!(d.step_at(Vec2::new(323.0, 1000.0)).shake.x, 0);
        d.prefs = CameraMotionPrefs::FULL;
        d.cmd(kick(&[-3, -3], &[], 2, false));
        assert_eq!(d.step_at(Vec2::new(323.0, 1000.0)).shake.x, -3);
    }

    // 5. Tick rewind (`tick < last_tick` with `d.tick >= 10`) resets R-HOLD:
    //    held -3 mirrored to +3 at 320, held as +3 at 321, then rewound with a fresh -3 kick at
    //    321 -> recomputes -1 (without rewind reset, R-HOLD would see raw == -3 == last_raw and
    //    keep +3!).
    for interpolate in [false, true] {
        let mut cfg = shake_cfg(4, 4, 8);
        cfg.interpolate = interpolate;
        cfg.follow = FollowConfig {
            mode: FollowMode::Lock,
            ..FollowConfig::default()
        };
        let mut d = Driver::new(cfg, view640());
        d.tick = 10;
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(320.0, 1000.0));
        d.step_at(Vec2::new(320.0, 1000.0));
        d.cmd(kick(&[-3; 8], &[], 2, false));
        assert_eq!(d.step_at(Vec2::new(320.0, 1000.0)).shake.x, 3);
        assert_eq!(d.step_at(Vec2::new(321.0, 1000.0)).shake.x, 3);
        assert!(d.tick >= 10);
        d.tick -= 2;
        d.cmd(kick(&[-3; 8], &[], 2, false));
        assert_eq!(
            d.step_at(Vec2::new(321.0, 1000.0)).shake.x,
            -1,
            "tick rewind must reset R-HOLD (interp={interpolate})"
        );
        assert_eq!(d.step_at(Vec2::new(321.0, 1000.0)).shake.x, -1);
    }

    // 6. R-HOLD also latches a clamped non-zero value while raw is unchanged and |held| <= |raw|:
    //    -3 started at 321 (clamped to -1) stays -1 while walking away 322..324 until raw changes.
    for interpolate in [false, true] {
        let mut cfg = shake_cfg(4, 4, 8);
        cfg.interpolate = interpolate;
        cfg.follow = FollowConfig {
            mode: FollowMode::Lock,
            ..FollowConfig::default()
        };
        let mut d = Driver::new(cfg, view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(321.0, 1000.0));
        d.step_at(Vec2::new(321.0, 1000.0));
        d.cmd(kick(&[-3, -3, -2], &[], 2, false));
        let mut seq = Vec::new();
        for x in [321.0f32, 322.0, 323.0, 324.0, 324.0] {
            seq.push(d.step_at(Vec2::new(x, 1000.0)).shake.x);
        }
        assert_eq!(seq, [-1, -1, -1, -1, -2]);
    }
}

/// R3-1: An `E1` wall-to-wall swept-span `0` lasts only for the sweeping tick, not the entire hold.
/// Jumping `320 -> 322` in a `642 px` corridor (`limits = [320, 322]`) under held `±4` (`8` ticks)
/// then resting at `322` yields `[0, -2, -2, -2, -2, -2, -2, -2]` with `interpolate = true`
/// (and `[-2; 8]` with `interpolate = false`).
#[test]
fn shake_r3_1_e1_wall_to_wall_zero_recomputes_on_next_stationary_tick() {
    use engine_camera::{FollowConfig, FollowMode};

    for interpolate in [false, true] {
        for k_val in [-4i8, 4i8] {
            let mut cfg = shake_cfg(4, 4, 8);
            cfg.interpolate = interpolate;
            cfg.follow = FollowConfig {
                mode: FollowMode::Lock,
                ..FollowConfig::default()
            };
            let mut d = Driver::new(cfg, view640());
            d.cmd(CameraCommand::SetBounds {
                rect: Some((Vec2::ZERO, Vec2::new(642.0, 2000.0))),
                transition: BoundsTransition::Cut,
            });
            d.cut(Vec2::new(320.0, 1000.0));
            d.step_at(Vec2::new(320.0, 1000.0));
            d.cmd(kick(&[k_val; 4], &[], 2, false));
            let mut got = Vec::new();
            for _ in 0..8 {
                let pose = d.step_at(Vec2::new(322.0, 1000.0));
                let lim = d.rig.snapshot().limits.expect("limits");
                assert_eq!(pose_ink(&pose, lim), Vec2::ZERO);
                if interpolate {
                    assert_zero_sample_ink(&d, &pose, lim, "R3-1 corridor jump+rest");
                }
                got.push(pose.shake.x);
            }
            let expected = if interpolate {
                [0, -2, -2, -2, -2, -2, -2, -2]
            } else {
                [-2; 8]
            };
            assert_eq!(got, expected, "R3-1 interp={interpolate} k={k_val}");
        }
    }
}

/// R3-2: Every cut (immediate/stamped `Cut`, `SetBounds { Cut }`, and shot enter/exit/reveal by cut)
/// resets `R-HOLD` on both immediate `pose()` re-evaluations and subsequent `step()` poses, whereas
/// `ZoomMode::Cut` preserves `R-HOLD`.
#[test]
fn shake_r3_2_all_cuts_reset_r_hold_and_zoom_cut_preserves_it() {
    use engine_camera::{
        FollowConfig, FollowMode, ShotHold, ShotMove, StampedCommand, ZoomConfig, ZoomMode,
        ZoomRequest, ZoomStop,
    };

    let make_wall_driver = |interpolate: bool| -> Driver {
        let mut cfg = shake_cfg(4, 4, 8);
        cfg.interpolate = interpolate;
        cfg.follow = FollowConfig {
            mode: FollowMode::Lock,
            ..FollowConfig::default()
        };
        cfg.zoom = ZoomConfig {
            max_ratio: 2.0,
            ticks_per_step: 3,
        };
        let mut d = Driver::new(cfg, view(640, 360, 2, 1));
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(320.0, 1000.0));
        d.step_at(Vec2::new(320.0, 1000.0));
        d.cmd(kick(&[-3; 12], &[], 2, false));
        assert_eq!(d.step_at(Vec2::new(320.0, 1000.0)).shake.x, 3);
        d
    };

    for interpolate in [false, true] {
        // 1. Immediate follow Cut -> immediate pose() and next steps recompute -3.
        {
            let mut d = make_wall_driver(interpolate);
            // Rejected non-finite Cut must NOT reset R-HOLD.
            d.cmd(CameraCommand::Cut { focus: Vec3::NAN });
            assert_eq!(d.step_at(Vec2::new(321.0, 1000.0)).shake.x, 3);

            d.cut(Vec2::new(1000.0, 1000.0));
            assert_eq!(
                d.rig.pose().shake.x,
                -3,
                "immediate Cut reevaluate interp={interpolate}"
            );
            assert_eq!(d.step_at(Vec2::new(1000.0, 1000.0)).shake.x, -3);
        }

        // 2. Stamped follow Cut -> queued until next step, then recomputes -3.
        {
            let mut d = make_wall_driver(interpolate);
            d.rig.command(StampedCommand::at(
                d.tick + 1,
                CameraCommand::Cut {
                    focus: Vec3::new(1000.0, 1000.0, 0.0),
                },
            ));
            assert_eq!(d.rig.pose().shake.x, 3);
            assert_eq!(
                d.step_at(Vec2::new(1000.0, 1000.0)).shake.x,
                -3,
                "stamped Cut step interp={interpolate}"
            );
        }

        // 3. SetBounds { Cut } widening low wall while resting at 320 (`unquantized` stays 320.0)
        //    -> both immediate pose() and subsequent steps recompute -3!
        for stamped in [false, true] {
            let mut d = make_wall_driver(interpolate);
            let cmd = CameraCommand::SetBounds {
                rect: Some((Vec2::new(-500.0, 0.0), Vec2::new(2000.0, 2000.0))),
                transition: BoundsTransition::Cut,
            };
            if stamped {
                d.rig.command(StampedCommand::at(d.tick + 1, cmd));
                assert_eq!(d.rig.pose().shake.x, 3);
            } else {
                d.cmd(cmd);
                assert_eq!(
                    d.rig.pose().shake.x,
                    -3,
                    "immediate SetBounds Cut reevaluate interp={interpolate}"
                );
            }
            assert_eq!(
                d.step_at(Vec2::new(320.0, 1000.0)).shake.x,
                -3,
                "SetBounds Cut step stamped={stamped} interp={interpolate}"
            );
        }

        // 4. PushShot (enter: Cut) — both jumping to `(1000, 1000)` (`pre != unquantized`) and
        //    in-place at `(325, 1000)` after settling (`pre == unquantized`, where `R-HOLD` still
        //    holds `+3`), queued-for-step and re-evaluated before an immediate `SetView`!
        for in_place in [false, true] {
            for via_reeval in [false, true] {
                let mut d = make_wall_driver(interpolate);
                let shot_pt = if in_place {
                    assert_eq!(d.step_at(Vec2::new(325.0, 1000.0)).shake.x, 3);
                    assert_eq!(d.step_at(Vec2::new(325.0, 1000.0)).shake.x, 3);
                    Vec2::new(325.0, 1000.0)
                } else {
                    Vec2::new(1000.0, 1000.0)
                };
                d.cmd(CameraCommand::PushShot(Shot {
                    id: ShotId(3),
                    focus: ShotFocus::Point(shot_pt.extend(0.0)),
                    enter: ShotMove::Cut,
                    exit: ShotMove::Cut,
                    hold: ShotHold::UntilReleased,
                    ..Shot::default()
                }));
                if via_reeval {
                    d.cmd(CameraCommand::SetView(view(640, 360, 2, 1)));
                    assert_eq!(
                        d.rig.pose().shake.x,
                        -3,
                        "PushShot Cut reevaluate in_place={in_place} interp={interpolate}"
                    );
                }
                assert_eq!(
                    d.step_at(Vec2::new(325.0, 1000.0)).shake.x,
                    -3,
                    "PushShot Cut step in_place={in_place} via_reeval={via_reeval} interp={interpolate}"
                );
            }
        }

        // 5. ReleaseShot (exit: Cut from a wall shot at 320 back to open-space follow at 1000) —
        //    both queued-for-step and re-evaluated before an immediate SetView!
        for via_reeval in [false, true] {
            let mut cfg = shake_cfg(4, 4, 8);
            cfg.interpolate = interpolate;
            cfg.follow = FollowConfig {
                mode: FollowMode::Lock,
                ..FollowConfig::default()
            };
            let mut d = Driver::new(cfg, view(640, 360, 2, 1));
            d.cmd(CameraCommand::SetBounds {
                rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
                transition: BoundsTransition::Cut,
            });
            d.cut(Vec2::new(1000.0, 1000.0));
            d.step_at(Vec2::new(1000.0, 1000.0));
            d.cmd(CameraCommand::PushShot(Shot {
                id: ShotId(4),
                focus: ShotFocus::Point(Vec3::new(320.0, 1000.0, 0.0)),
                enter: ShotMove::Cut,
                exit: ShotMove::Cut,
                hold: ShotHold::UntilReleased,
                ..Shot::default()
            }));
            d.step_at(Vec2::new(1000.0, 1000.0));
            d.cmd(kick(&[-3; 12], &[], 2, false));
            assert_eq!(d.step_at(Vec2::new(1000.0, 1000.0)).shake.x, 3);

            d.cmd(CameraCommand::ReleaseShot(ShotId(4)));
            if via_reeval {
                d.cmd(CameraCommand::SetView(view(640, 360, 2, 1)));
                assert_eq!(
                    d.rig.pose().shake.x,
                    -3,
                    "ReleaseShot Cut reevaluate interp={interpolate}"
                );
            }
            assert_eq!(
                d.step_at(Vec2::new(1000.0, 1000.0)).shake.x,
                -3,
                "ReleaseShot Cut step via_reeval={via_reeval} interp={interpolate}"
            );
        }

        // 6. ZoomMode::Cut is NOT a cut in R3-2: preserves R-HOLD!
        {
            let mut d = make_wall_driver(interpolate);
            assert_eq!(d.step_at(Vec2::new(325.0, 1000.0)).shake.x, 3);
            d.cmd(CameraCommand::Zoom(ZoomRequest {
                stop: ZoomStop::Steps(1),
                mode: ZoomMode::Cut,
            }));
            let pose = d.step_at(Vec2::new(325.0, 1000.0));
            assert_eq!(pose.zoom_steps, 1);
            assert_eq!(
                pose.shake.x, 3,
                "ZoomMode::Cut must preserve R-HOLD interp={interpolate}"
            );
        }
    }
}

/// R3-3: `R-HOLD` bounds reuse by `|prev_b| <= |raw|` per axis, clamps deserialized `last_*_shake`
/// fields to `[-cap_px, cap_px]` in `ensure_runtime()`, and resumes a pre-R2 snapshot (missing
/// `last_*_shake`) with `R-HOLD` reset.
#[test]
fn shake_r3_3_corrupted_and_pre_r2_snapshots_never_exceed_raw_or_cap() {
    use common::target;
    use engine_camera::{CameraRig, FollowConfig, FollowMode, RigInput, ZoomMode};

    // 1. Hand-edited snapshot with `last_bounded_shake = [9, -7]` and no active source (`raw = 0`)
    //    must show `0` (never phantom shake).
    {
        let mut d = Driver::new(shake_cfg(4, 0, 8), view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(1000.0, 1000.0));
        d.step_at(Vec2::new(1000.0, 1000.0));

        let mut val: serde_json::Value = serde_json::to_value(&d.rig).expect("to_value");
        val["last_raw_shake"] = serde_json::json!([99, -77]);
        val["last_bounded_shake"] = serde_json::json!([9, -7]);
        let mut restored: CameraRig = serde_json::from_value(val).expect("from_value");

        // Trigger ensure_runtime() via a queued command before stepping: serialized fields must
        // already be clamped to [-cap_px, cap_px] = [-4, 4]!
        restored.command(engine_camera::StampedCommand::now(
            CameraCommand::ZoomReset {
                mode: ZoomMode::Cut,
            },
        ));
        let sanitized_val: serde_json::Value =
            serde_json::to_value(&restored).expect("re-serialize");
        assert_eq!(sanitized_val["last_raw_shake"], serde_json::json!([4, -4]));
        assert_eq!(
            sanitized_val["last_bounded_shake"],
            serde_json::json!([4, -4])
        );

        let t = [target(Vec2::new(1000.0, 1000.0), None, false)];
        for i in 1..=4 {
            let p = restored.step(&RigInput {
                tick: d.tick + i,
                targets: &t,
                view: view640(),
                prefs: CameraMotionPrefs::FULL,
            });
            assert_eq!(p.shake, IVec2::ZERO, "no source must show 0 shake");
        }
    }

    // 2. Hand-edited snapshot with `last_bounded_shake = [4, -4]` (already within `cap_px = 4`!)
    //    and `last_raw_shake = [-2, 2]` while active `raw = (-2, 2)` at `(321, 1819)` (`lim.hi.y = 1820`):
    //    `|prev_b| <= |raw|` rejects `[4, -4]` and recomputes `(-1, 1)` (`|shown| <= 2`)!
    {
        let mut cfg = shake_cfg(4, 4, 8);
        cfg.follow = FollowConfig {
            mode: FollowMode::Lock,
            ..FollowConfig::default()
        };
        let mut d = Driver::new(cfg, view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(321.0, 1819.0));
        d.step_at(Vec2::new(321.0, 1819.0));
        d.cmd(kick(&[-2; 6], &[2; 6], 2, false));
        assert_eq!(d.step_at(Vec2::new(321.0, 1819.0)).shake, IVec2::new(-1, 1));

        let mut val: serde_json::Value = serde_json::to_value(&d.rig).expect("to_value");
        val["last_raw_shake"] = serde_json::json!([-2, 2]);
        val["last_bounded_shake"] = serde_json::json!([4, -4]);
        let mut restored: CameraRig = serde_json::from_value(val).expect("from_value");
        let t = [target(Vec2::new(321.0, 1819.0), None, false)];
        let p = restored.step(&RigInput {
            tick: d.tick + 1,
            targets: &t,
            view: view640(),
            prefs: CameraMotionPrefs::FULL,
        });
        assert_eq!(
            p.shake,
            IVec2::new(-1, 1),
            "|prev_b| > |raw| must recompute within |raw|"
        );
    }

    // 3. Pre-R2 snapshot missing `last_raw_shake` / `last_bounded_shake` resumes mid-hold with
    //    `R-HOLD` reset (`#[serde(default)]` -> `-1` at `321`).
    {
        let mut cfg = shake_cfg(4, 4, 8);
        cfg.follow = FollowConfig {
            mode: FollowMode::Lock,
            ..FollowConfig::default()
        };
        let mut d = Driver::new(cfg, view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(320.0, 1000.0));
        d.step_at(Vec2::new(320.0, 1000.0));
        d.cmd(kick(&[-3; 6], &[], 2, false));
        assert_eq!(d.step_at(Vec2::new(320.0, 1000.0)).shake.x, 3);

        let mut val: serde_json::Value = serde_json::to_value(&d.rig).expect("to_value");
        let obj = val.as_object_mut().expect("object");
        obj.remove("last_raw_shake");
        obj.remove("last_bounded_shake");
        let mut legacy: CameraRig = serde_json::from_value(val).expect("legacy from_value");
        let t = [target(Vec2::new(321.0, 1000.0), None, false)];
        let p = legacy.step(&RigInput {
            tick: d.tick + 1,
            targets: &t,
            view: view640(),
            prefs: CameraMotionPrefs::FULL,
        });
        assert_eq!(p.shake.x, -1, "pre-R2 snapshot resumes with R-HOLD reset");
    }
}

/// Widened property sweep across Exact & Symmetric extents, quantum_px in [0.5, 1.0, 2.0],
/// ShakeLevel::Low & Full, kicks & rumbles, and interpolate off & on: 0 shake-caused ink at
/// every step and sample whenever the step centre has whole-quantum room on >= 1 side!
#[test]
fn shake_property_sweep_across_extents_quanta_levels_sources_and_interpolation() {
    use common::target;
    use engine_camera::num::{grid_ceil, grid_floor};
    use engine_camera::{BoundsConfig, BoundsExtents, FollowConfig, FollowMode};

    let mut rng = XorShift(0x7149_5EE9);
    for ext in [BoundsExtents::Exact, BoundsExtents::Symmetric] {
        for q in [0.5f32, 1.0, 2.0] {
            for level in [ShakeLevel::Full, ShakeLevel::Low] {
                for use_rumble in [false, true] {
                    for interpolate in [false, true] {
                        let spring = rng.coin();
                        let moving = *rng.pick(&[
                            MovingQuantize::WholePx,
                            MovingQuantize::SceneTexel,
                            MovingQuantize::SubPixel,
                        ]);
                        let v = *rng.pick(&[view640(), view(640, 360, 2, 2), view(683, 384, 2, 2)]);
                        let cfg = CameraRigConfig {
                            follow: FollowConfig {
                                mode: if spring {
                                    FollowMode::Spring { omega: 11.0 }
                                } else {
                                    FollowMode::Lock
                                },
                                ..FollowConfig::default()
                            },
                            shake: ShakeConfig {
                                quantum_px: q,
                                cap_px: IVec2::splat(4),
                                overrun_px: IVec2::splat(3),
                                max_starts_per_s: 8,
                            },
                            bounds: BoundsConfig {
                                soft_band_px: if rng.coin() { 0.0 } else { 6.0 },
                                extents: ext,
                            },
                            quantize: QuantizeConfig {
                                rest_quantum_px: if rng.coin() { None } else { Some(1.0) },
                                moving,
                            },
                            interpolate,
                            ..CameraRigConfig::default()
                        };
                        let mut d = Driver::new(cfg.clone(), v);
                        d.prefs = CameraMotionPrefs {
                            shake: level,
                            ..CameraMotionPrefs::FULL
                        };
                        let w = v.world_size();
                        let extra = Vec2::new(rng.range(4, 200) as f32, rng.range(4, 200) as f32);
                        let rect = (Vec2::ZERO, w + extra);
                        d.cmd(CameraCommand::SetBounds {
                            rect: Some(rect),
                            transition: BoundsTransition::Cut,
                        });
                        let mut p = w * 0.5;
                        d.cut(p);
                        d.step(&[target(p, None, false)]);

                        let n = v.texels_per_px() as f32;
                        let g = if interpolate && !spring {
                            n
                        } else {
                            match moving {
                                MovingQuantize::WholePx => 1.0,
                                MovingQuantize::SceneTexel => n,
                                MovingQuantize::SubPixel => {
                                    if v.texel_upscale.is_some() {
                                        256.0
                                    } else {
                                        n
                                    }
                                }
                            }
                        };

                        for t in 0..40 {
                            if t % 6 == 0 {
                                if use_rumble {
                                    d.cmd(CameraCommand::Rumble(RumbleEvent {
                                        preset: RUMBLES[0].0,
                                        trauma: 1.0,
                                        seed: rng.next_u64(),
                                    }));
                                } else {
                                    let kx: Vec<i8> =
                                        (0..4).map(|_| rng.range(-4, 4) as i8).collect();
                                    let ky: Vec<i8> =
                                        (0..4).map(|_| rng.range(-4, 4) as i8).collect();
                                    d.cmd(kick(&kx, &ky, 2, false));
                                }
                            }
                            p += Vec2::new(
                                rng.range(-1200, 1200) as f32 / 128.0,
                                rng.range(-1200, 1200) as f32 / 128.0,
                            );
                            p = p.clamp(Vec2::splat(-40.0), rect.1 + Vec2::splat(40.0));
                            let pose = d.step(&[target(p, None, false)]);
                            let lim = d.rig.snapshot().limits.expect("limits");
                            let step_shake_ink = (pose_ink(&pose, lim)
                                - center_ink(pose.center, lim))
                            .max(Vec2::ZERO);
                            for a in 0..2 {
                                let room0 = match ext {
                                    BoundsExtents::Exact => {
                                        lim.0[a] > lim.1[a]
                                            || grid_ceil(lim.0[a], g) > grid_floor(lim.1[a], g)
                                    }
                                    BoundsExtents::Symmetric => rect.1[a] - rect.0[a] <= w[a],
                                };
                                let cen_lo = if room0 {
                                    0
                                } else {
                                    (((pose.center[a] - lim.0[a]) / q).floor() as i32).max(0)
                                };
                                let cen_hi = if room0 {
                                    0
                                } else {
                                    (((lim.1[a] - pose.center[a]) / q).floor() as i32).max(0)
                                };
                                if cen_lo > 0 || cen_hi > 0 {
                                    assert!(
                                        step_shake_ink[a] <= 1.0e-5,
                                        "step shake ink {} on {ext:?} q={q} {level:?} rmb={use_rumble} interp={interpolate} t={t}",
                                        step_shake_ink[a]
                                    );
                                    if interpolate {
                                        for k in [1u32, 6, 12, 18, 24, 30, 35] {
                                            let s = d.rig.sample(k as f32 / 36.0);
                                            let si = (pose_ink(&s, lim)
                                                - center_ink(s.center, lim))
                                            .max(Vec2::ZERO);
                                            assert!(
                                                si[a] <= 1.0e-5,
                                                "sample shake ink {} at k={k}/36 on {ext:?} q={q} {level:?} rmb={use_rumble} t={t}",
                                                si[a]
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
