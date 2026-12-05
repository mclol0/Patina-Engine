//! Shake: authored kicks, held rumbles, Low/Off, room + overrun, rate limit, exact adds.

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
fn shake_room_clamp_whole_plus_overrun() {
    let cfg = |overrun| CameraRigConfig {
        quantize: QuantizeConfig {
            rest_quantum_px: Some(1.0 / 256.0),
            moving: MovingQuantize::SubPixel,
        },
        ..shake_cfg(4, overrun, 8)
    };
    for overrun in [0, 2] {
        // 640 px view, level 1000 px: limits [320, 680]; the camera rests 1.75 px from 680.
        let mut d = Driver::new(cfg(overrun), view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(1000.0, 1000.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(678.25, 500.0));
        assert_eq!(d.rig.pose().center.x, 678.25);
        d.cmd(kick(&[4, 4, -4, -4], &[], 2, false));
        let got: Vec<i32> = (0..8)
            .map(|_| d.step_at(Vec2::new(678.25, 500.0)).shake.x)
            .collect();
        assert_eq!(
            got,
            [
                1 + overrun,
                1 + overrun,
                1 + overrun,
                1 + overrun,
                -4,
                -4,
                -4,
                -4
            ]
        );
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
