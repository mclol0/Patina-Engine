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
    let f = |a: usize| (lim.0[a] - p[a]).max(p[a] - lim.1[a]).max(0.0);
    Vec2::new(f(0), f(1))
}

#[test]
fn shake_zero_room_mirrors_and_nonzero_room_clamps_symmetrically() {
    let seq: &[i8] = &[4, -3, 2, -1, 1, 0];
    let expected_by_room: [(i32, [i32; 6]); 3] = [
        (0, [-4, -3, -2, -1, -1, 0]),
        (1, [1, -3, 1, -1, 1, 0]),
        (2, [2, -3, 2, -1, 1, 0]),
    ];

    for overrun in [0, 4] {
        for (room, exp_toward) in expected_by_room {
            // Check both X and Y axes, and both low and high bounds.
            for axis in 0..2 {
                for side_hi in [false, true] {
                    let mut d = Driver::new(shake_cfg(4, overrun, 8), view640());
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
                        assert_eq!(
                            pose_ink(&pose, lim),
                            Vec2::ZERO,
                            "ov={overrun} room={room} axis={axis} side_hi={side_hi} step={step}"
                        );
                        if step % 2 == 0 {
                            let s_ax = pose.shake[axis];
                            toward.push(if side_hi { s_ax } else { -s_ax });
                        }
                    }
                    assert_eq!(
                        toward, exp_toward,
                        "ov={overrun} room={room} axis={axis} side_hi={side_hi}"
                    );
                }
            }
        }

        // Narrow corridor (width = view + 2 px => total travel 2 quanta): mirroring a magnitude-4
        // kick off the 0-room wall clamps to the opposite wall's room (2), keeping 0 ink on both!
        for (x_at, kick_val, exp_shake) in [(320.0f32, -4i8, 2), (322.0f32, 4i8, -2)] {
            let mut d = Driver::new(shake_cfg(4, overrun, 8), view640());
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
        }
    }
}

#[test]
fn shake_walk_into_bound_under_held_kick_pins_one_to_zero_mirror_step() {
    // Low bound (320): walking 324 -> 320 at 1 px/tick under a held -3 kick with overrun=4.
    let mut d = Driver::new(shake_cfg(4, 4, 8), view640());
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
        shakes_lo.push(pose.shake.x);
        edge_offsets_lo.push(pose.position().x - 320.0);
    }
    // Rooms 3, 2, 1 clamp to -3, -2, -1 (view edge pinned at 0); reaching room 0 mirrors to +3
    // (view edge jumps from 0 to +3 == |s|, never going negative).
    assert_eq!(shakes_lo, [-3, -2, -1, 3, 3, 3]);
    assert_eq!(edge_offsets_lo, [0.0, 0.0, 0.0, 3.0, 3.0, 3.0]);

    // High bound (1680): walking 1676 -> 1680 at 1 px/tick under a held +3 kick with overrun=4.
    let mut d = Driver::new(shake_cfg(4, 4, 8), view640());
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
        shakes_hi.push(pose.shake.x);
    }
    assert_eq!(shakes_hi, [3, 2, 1, -3, -3, -3]);
}

#[test]
fn shake_mirror_and_clamp_across_symmetric_extents_grids_quanta_low_level_and_rumbles() {
    use engine_camera::{BoundsConfig, BoundsExtents};

    // 1. Symmetric extents (even 640 and odd 683 logical widths).
    for v in [view640(), view(683, 384, 2, 2)] {
        let mut cfg = shake_cfg(4, 3, 8);
        cfg.bounds.extents = BoundsExtents::Symmetric;
        cfg.quantize = QuantizeConfig {
            rest_quantum_px: Some(0.5),
            moving: MovingQuantize::SceneTexel,
        };
        let mut d = Driver::new(cfg, v);
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(-100.0, 1000.0));
        d.step_at(Vec2::new(-100.0, 1000.0));
        d.cmd(kick(&[-3, 2], &[], 2, false));
        let p0 = d.step_at(Vec2::new(-100.0, 1000.0));
        assert_eq!(p0.shake.x, 3, "Symmetric 0-room mirrors inward: {v:?}");
        let lim = d.rig.snapshot().limits.expect("limits");
        assert!(p0.position().x >= lim.0.x - 0.5 && p0.position().x <= lim.1.x);
    }

    // 2. SubPixel and SceneTexel moving grids with fractional centres.
    for moving in [MovingQuantize::SubPixel, MovingQuantize::SceneTexel] {
        let cfg = CameraRigConfig {
            quantize: QuantizeConfig {
                rest_quantum_px: Some(1.0 / 256.0),
                moving,
            },
            ..shake_cfg(4, 3, 8)
        };
        let mut d = Driver::new(cfg, view(640, 360, 2, 2));
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        // 320.5 has 0 whole 1-px quanta to 320.0 -> mirrors -3 to +3; 321.5 has 1 -> clamps to -1.
        for (cx, expected_x) in [(320.5f32, 3), (321.5f32, -1)] {
            let pt = Vec2::new(cx, 1000.0);
            d.cut(pt);
            d.step_at(pt);
            d.cmd(kick(&[-3, -3], &[], 2, false));
            let pose = d.step_at(pt);
            let lim = d.rig.snapshot().limits.expect("limits");
            assert_eq!(pose.shake.x, expected_x, "{moving:?} cx={cx}");
            assert_eq!(pose_ink(&pose, lim), Vec2::ZERO, "{moving:?} cx={cx}");
        }
    }

    // 3. quantum_px != 1.0 (0.5 px and 2.0 px quanta).
    for (q, dist, kick_q, exp_q) in [
        (0.5f32, 0.25f32, -3i8, 3), // 0.25 / 0.5 -> room 0 -> mirrors +3 quanta (+1.5 px)
        (0.5f32, 0.75f32, -3i8, -1), // 0.75 / 0.5 -> room 1 -> clamps -1 quantum (-0.5 px)
        (2.0f32, 1.5f32, -3i8, 3),  // 1.5 / 2.0 -> room 0 -> mirrors +3 quanta (+6.0 px)
        (2.0f32, 2.5f32, -3i8, -1), // 2.5 / 2.0 -> room 1 -> clamps -1 quantum (-2.0 px)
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
        // [-4, 3, -2, 0] under Low halves to [-2, 1, -1, 0]; at room 0 negative values mirror positive!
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
    use engine_camera::{Engage, FollowConfig, FollowMode, LookaheadConfig, StopPolicy};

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

    // 2. Cut step with interpolate=true uses [c, c], not the pre-cut previous centre: cutting
    //    from the 0-room wall (320) to an interior point (500) keeps a negative kick negative!
    {
        let mut cfg = shake_cfg(4, 4, 8);
        cfg.interpolate = true;
        let mut d = Driver::new(cfg, view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(320.0, 1000.0));
        d.step_at(Vec2::new(320.0, 1000.0));
        d.cmd(CameraCommand::Cut {
            focus: Vec3::new(500.0, 1000.0, 0.0),
        });
        d.cmd(kick(&[-3, -3], &[], 2, false));
        let pose = d.step_at(Vec2::new(500.0, 1000.0));
        assert_eq!(pose.shake.x, -3);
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
        // Sweep scripted sub-texel reversals right against both low (320) and high (1680) walls,
        // driving focus_s inward across 0.5/n while lead slews outward across 0.5/n!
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
    // 4. Exact target_phase opposing focus_s + lead rounding witness (#1667 #4):
    //    prev.center.x == 321.0 (320.505 -> 321 + lead 0.49 -> 0) and
    //    curr.center.x == 321.0 (320.485 -> 320 + lead 0.51 -> 1), yet at alpha = 0.4
    //    s = 320.497 -> 320 and l = 0.498 -> 0 give sample(0.4).center.x == 320.0!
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
        // Slew lead up in 0.02 increments until lead.x == 0.48 (24 steps: round(0.48) == 0).
        for _ in 0..24 {
            d.step(&[target(p0, Some(Vec2::new(5.0, 0.0)), true)]);
        }
        assert_eq!(d.rig.pose().center.x, 321.0);
        assert!(
            (d.rig.snapshot().lead.x - 0.48).abs() < 0.015,
            "lead={:?}",
            d.rig.snapshot().lead
        );
        // Step 25: focus steps down across 320.5 (320.505 -> 320.485, snap 321 -> 320) while
        // lead slews up across 0.5 (0.48 -> 0.50, round 0 -> 1), keeping step center at 321.0!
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
