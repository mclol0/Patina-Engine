//! Quantization: rest snap, scene-texel fallback, whole px, exact grids, finite poses on grid
//! overflow.

mod common;

use common::{Driver, Mover, XorShift, view};
use engine_camera::num::{grid_round, packer_snap};
use engine_camera::{
    BoundsConfig, BoundsExtents, BoundsTransition, CameraCommand, CameraPose, CameraRigConfig,
    Engage, FollowConfig, FollowMode, KickEvent, KickPreset, LookaheadConfig, MovingQuantize,
    QuantizeConfig, ShakeConfig, StopPolicy,
};
use glam::{IVec2, Vec2, Vec3};

fn spring(rest: Option<f32>, moving: MovingQuantize) -> CameraRigConfig {
    CameraRigConfig {
        follow: FollowConfig {
            mode: FollowMode::Spring { omega: 10.0 },
            ..FollowConfig::default()
        },
        quantize: QuantizeConfig {
            rest_quantum_px: rest,
            moving,
        },
        ..CameraRigConfig::default()
    }
}

#[test]
fn rest_snap_lands_on_quantum() {
    for density in [1u32, 2] {
        for rest in [Some(1.0f32), Some(0.5), Some(1.0 / 3.0), None] {
            let mut d = Driver::new(
                spring(rest, MovingQuantize::SubPixel),
                view(640, 360, 2, density),
            );
            d.cut(Vec2::new(-37.0, 12.0));
            let goal = Vec2::new(100.3, 50.7);
            let mut settled_at = None;
            for tick in 0..600 {
                let pose = d.step_at(goal);
                if d.rig.snapshot().settled {
                    settled_at.get_or_insert(tick);
                    let g = rest.map_or(density as f32, |q| 1.0 / q);
                    for c in [pose.center.x, pose.center.y] {
                        let k = c * g;
                        assert_eq!(
                            k,
                            k.round(),
                            "D {density} rest {rest:?}: {c} not on the grid"
                        );
                    }
                }
            }
            assert!(settled_at.is_some(), "D {density} rest {rest:?} settles");
            // The settled pose is the rest-rounded goal.
            let g = rest.map_or(density as f32, |q| 1.0 / q);
            let pose = d.rig.pose();
            assert_eq!(
                pose.center,
                Vec2::new(grid_round(goal.x, g), grid_round(goal.y, g))
            );
        }
    }
}

#[test]
fn scene_texel_quantize_without_exact_upscale() {
    // S 3, D 2: no exact texel upscale, so SubPixel moves on the scene-texel grid (n = 2).
    let v = view(640, 360, 3, 2);
    assert_eq!(v.texel_upscale, None);
    for mode in [FollowMode::Lock, FollowMode::Spring { omega: 9.0 }] {
        let cfg = CameraRigConfig {
            follow: FollowConfig {
                mode,
                ..FollowConfig::default()
            },
            ..CameraRigConfig::default()
        };
        let mut d = Driver::new(cfg, v);
        d.cut(Vec2::ZERO);
        let mut rng = XorShift(0x5CE7_0006);
        let mut p = Vec2::ZERO;
        let mut moving = 0;
        for _ in 0..1000 {
            p += Vec2::new(0.6 + rng.unit() * 2.0, -0.6 - rng.unit());
            let pose = d.step_at(p);
            if !d.rig.snapshot().settled {
                moving += 1;
                let k = pose.center * 2.0;
                assert_eq!(k, k.round(), "{mode:?}: {:?}", pose.center);
            }
        }
        assert!(moving > 900);
    }
}

#[test]
fn whole_px_keeps_frac_zero() {
    for mode in [FollowMode::Lock, FollowMode::Spring { omega: 8.0 }] {
        let cfg = CameraRigConfig {
            follow: FollowConfig {
                mode,
                ..FollowConfig::default()
            },
            quantize: QuantizeConfig {
                rest_quantum_px: Some(1.0),
                moving: MovingQuantize::WholePx,
            },
            shake: ShakeConfig {
                cap_px: IVec2::splat(4),
                max_starts_per_s: 8,
                ..ShakeConfig::default()
            },
            ..CameraRigConfig::default()
        };
        let mut d = Driver::new(cfg, view(683, 384, 3, 1));
        d.cut(Vec2::ZERO);
        let mut rng = XorShift(0x1A0E_0007);
        let mut p = Vec2::ZERO;
        let mut shaken = 0;
        for i in 0..2000 {
            if i % 20 == 0 {
                d.cmd(CameraCommand::Kick(KickEvent {
                    preset: KickPreset {
                        x: vec![3, -2, 1, 0],
                        y: vec![-1, 1, 0],
                        hold_ticks: 2,
                    },
                    mirror_x: i % 40 == 0,
                }));
            }
            p += Vec2::new(rng.unit() * 3.3 - 1.0, rng.unit() * 2.7 - 1.3);
            let pose = d.step_at(p);
            assert_eq!(pose.center, pose.center.round(), "{mode:?}");
            assert_eq!(pose.position(), pose.position().round(), "{mode:?}");
            if pose.shake != IVec2::ZERO {
                shaken += 1;
            }
        }
        assert!(shaken > 100);
    }
}

#[test]
fn exact_grid_round_is_integral() {
    for n in [3u32, 5, 6] {
        let g = n as f32;
        for k in -(1i32 << 20)..=(1 << 20) {
            let k = k as f32;
            assert_eq!(grid_round(k / g, g) * g, k, "n {n} k {k}");
        }
    }
    // n = 7: some integers have no f32 quotient q with q·7 == k (the first is k = 31); the
    // product is then within one ulp of k.
    for k in -(1i32 << 20)..=(1 << 20) {
        let k = k as f32;
        let back = grid_round(k / 7.0, 7.0) * 7.0;
        let ulp = (k.abs().max(1.0)).next_up() - k.abs().max(1.0);
        assert!((back - k).abs() <= ulp, "n 7 k {k}: {back}");
    }
}

/// A rest quantum is sanitized to `[1/256, 64]` world px, so the rest grid stays finite (a
/// subnormal quantum would make `1 / q` infinite and the centre NaN).
#[test]
fn rest_quantum_is_sanitized() {
    for (q, want) in [
        (1.0e-39f32, 1.0 / 256.0),
        (1.0e-30, 1.0 / 256.0),
        (0.5, 0.5),
        (1.0e9, 64.0),
    ] {
        let cfg = CameraRigConfig {
            quantize: QuantizeConfig {
                rest_quantum_px: Some(q),
                moving: MovingQuantize::SubPixel,
            },
            ..CameraRigConfig::default()
        };
        assert_eq!(cfg.sanitized().quantize.rest_quantum_px, Some(want), "{q}");
        let mut d = Driver::new(cfg, view(640, 360, 2, 1));
        d.cut(Vec2::ZERO);
        for p in [Vec2::ZERO, Vec2::new(0.3, -7.6), Vec2::new(-1000.25, 3.5)] {
            for _ in 0..3 {
                let pose = d.step_at(p);
                assert!(pose.center.is_finite(), "{q}: {pose:?}");
            }
        }
    }
}

/// A settled interpolated camera keeps its rest snap in every sample: at an `Exact` edge with
/// a rest grid finer than the moving grid (WholePx at D 2), no sample is rounded outward.
#[test]
fn interpolated_rest_keeps_rest_snap_at_exact_edge() {
    let cfg = CameraRigConfig {
        interpolate: true,
        bounds: BoundsConfig {
            soft_band_px: 0.0,
            extents: BoundsExtents::Exact,
        },
        ..spring(None, MovingQuantize::WholePx)
    };
    let v = view(321, 181, 2, 2);
    let (h_lo, _) = v.half_extents(BoundsExtents::Exact);
    let rect = (Vec2::splat(-1000.0), Vec2::splat(1000.0));
    let edge = rect.0 + h_lo;
    assert_eq!(edge, Vec2::new(-839.5, -909.5));
    let mut d = Driver::new(cfg, v);
    d.cmd(CameraCommand::SetBounds {
        rect: Some(rect),
        transition: BoundsTransition::Cut,
    });
    // Walk to the corner, then stand there.
    d.cut(Vec2::new(-800.0, -880.0));
    for k in 0..120 {
        let p = if k < 20 {
            Vec2::new(-800.0 - 2.0 * k as f32, -880.0 - 1.5 * k as f32)
        } else {
            edge
        };
        d.step_at(p);
        for a in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
            let c = d.rig.sample(a).center;
            assert!(
                (c - h_lo).cmpge(rect.0).all(),
                "k {k} α {a}: {c:?} shows outside the level"
            );
        }
    }
    let pose = d.rig.pose();
    assert_eq!(pose.center, edge, "rest snap on the half-texel edge");
    assert_eq!(d.rig.previous_pose().center, edge);
    for a in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
        assert_eq!(d.rig.sample(a).center, edge, "α {a}");
    }
    // A free rest on half texels is not re-rounded either.
    let mut d = Driver::new(
        CameraRigConfig {
            interpolate: true,
            ..spring(None, MovingQuantize::WholePx)
        },
        v,
    );
    d.cut(Vec2::new(10.5, 20.5));
    for _ in 0..5 {
        d.step_at(Vec2::new(10.5, 20.5));
    }
    assert_eq!(d.rig.sample(0.5).center, Vec2::new(10.5, 20.5));
}

/// Every pose field stays finite when a finite centre overflows on the default SubPixel grid
/// (`|v| · 256 > f32::MAX`), for Lock and Spring, steps and samples, and for huge heights.
#[test]
fn pose_finite_on_grid_overflow() {
    let finite = |p: &CameraPose| {
        p.focus.is_finite()
            && p.look_at.is_finite()
            && p.center.is_finite()
            && p.position().is_finite()
            && p.lead.is_finite()
            && p.shake_quantum.is_finite()
    };
    let modes = [
        (FollowMode::Lock, false),
        (FollowMode::Lock, true),
        (FollowMode::Spring { omega: 10.0 }, true),
    ];
    for (mode, interpolate) in modes {
        for far in [2.0e36f32, 1.0e37, 3.0e38] {
            let cfg = CameraRigConfig {
                follow: FollowConfig {
                    mode,
                    ..FollowConfig::default()
                },
                interpolate,
                ..CameraRigConfig::default()
            };
            let mut d = Driver::new(cfg, view(640, 360, 2, 1));
            d.cut(Vec2::ZERO);
            let label = format!("{mode:?} interpolate {interpolate} {far}");
            for (k, p) in [
                Vec3::new(far, 0.0, 0.0),
                Vec3::new(-far, far, 0.0),
                Vec3::new(0.0, 0.0, far),
            ]
            .into_iter()
            .enumerate()
            {
                let t = engine_camera::CameraTarget {
                    position: p,
                    ..engine_camera::CameraTarget::default()
                };
                for i in 0..200 {
                    let pose = d.step(&[t]);
                    assert!(finite(&pose), "{label} target {k} step {i}: {pose:?}");
                    for a in [0.25f32, 0.5] {
                        let s = d.rig.sample(a);
                        assert!(finite(&s), "{label} target {k} step {i} α {a}: {s:?}");
                    }
                }
            }
            // A cut brings it back.
            d.cut(Vec2::new(30.0, 40.0));
            let pose = d.step_at(Vec2::new(30.0, 40.0));
            assert_eq!(pose.center, Vec2::new(30.0, 40.0), "{label}: recovers");
        }
    }
}

/// A huge shake quantum is clamped to 64 world px, so `position()` stays finite.
#[test]
fn shake_quantum_is_clamped() {
    for (q, want) in [
        (2.0e36f32, 64.0),
        (1.0e9, 64.0),
        (100.0, 64.0),
        (64.0, 64.0),
        (0.3, 77.0 / 256.0),
        (-5.0, 1.0 / 256.0),
        (f32::NAN, 1.0),
    ] {
        let cfg = CameraRigConfig {
            shake: ShakeConfig {
                quantum_px: q,
                ..ShakeConfig::default()
            },
            ..CameraRigConfig::default()
        };
        assert_eq!(cfg.sanitized().shake.quantum_px, want, "{q}");
        let mut d = Driver::new(cfg, view(640, 360, 2, 1));
        d.cut(Vec2::ZERO);
        d.cmd(CameraCommand::Kick(KickEvent {
            preset: KickPreset {
                x: vec![4, -4],
                y: vec![3],
                hold_ticks: 2,
            },
            mirror_x: false,
        }));
        for _ in 0..6 {
            let pose = d.step_at(Vec2::ZERO);
            assert!(pose.position().is_finite(), "{q}: {pose:?}");
        }
    }
}

fn sample_alphas() -> Vec<f32> {
    let mut alphas = Vec::with_capacity(1160);
    alphas.extend([
        0.0f32,
        f32::EPSILON,
        1.0 / 6.0,
        1.0 / 3.0,
        0.5,
        2.0 / 3.0,
        5.0 / 6.0,
        1.0f32.next_down(),
        1.0,
    ]);
    for k in 0..=144 {
        alphas.push(k as f32 / 144.0);
    }
    for k in 0..=1000 {
        alphas.push(k as f32 / 1000.0);
    }
    alphas.sort_by(f32::total_cmp);
    alphas.dedup();
    alphas
}

/// On Lock + interpolate (`target_phase`), a stationary focus on a half-texel tie (`320.5`,
/// `-993.5`, or `(2k + 1) / (2n)` across densities `1..=4`) never flickers by one texel in
/// `sample(alpha)` at `1/6`, `k/144` or `k/1000`, while a releasing lookahead lead still
/// interpolates smoothly when `prev_l != lead.l`.
#[test]
fn target_phase_rest_never_flickers_on_half_texel_foci() {
    let alphas = sample_alphas();
    let views = [
        view(640, 360, 2, 1),
        view(640, 360, 4, 2),
        view(640, 360, 6, 3),
        view(640, 360, 8, 4),
        view(640, 360, 3, 2), // no exact texel upscale; scene-texel grid n = 2
    ];
    for v in views {
        let n = v.texels_per_px() as f32;
        let foci = [
            Vec2::new(320.5, -993.5),
            Vec2::new(-993.5, 320.5),
            Vec2::new((640.0 + 0.5) / n, (-1987.0 + 0.5) / n),
            Vec2::new((-641.0 + 0.5) / n, (361.0 + 0.5) / n),
            Vec2::new(0.5 / n, -0.5 / n),
        ];
        for dead_zone in [Vec2::ZERO, Vec2::new(8.0, 0.0), Vec2::splat(8.0)] {
            for offset in [Vec2::ZERO, Vec2::new(0.0, -6.0)] {
                let cfg = CameraRigConfig {
                    follow: FollowConfig {
                        mode: FollowMode::Lock,
                        dead_zone,
                        offset,
                        ..FollowConfig::default()
                    },
                    ..CameraRigConfig::interpolated_lock()
                };
                for focus in foci {
                    let mut d = Driver::new(cfg.clone(), v);
                    d.cmd(CameraCommand::SetBounds {
                        rect: Some((Vec2::splat(-4000.0), Vec2::splat(4000.0))),
                        transition: BoundsTransition::Cut,
                    });
                    d.cut(focus);
                    for step_idx in 0..3 {
                        let pose = d.step_at(focus);
                        for &a in &alphas {
                            let s = d.rig.sample(a);
                            assert_eq!(
                                s.center, pose.center,
                                "n {n} dz {dead_zone:?} off {offset:?} focus {focus:?} step {step_idx} alpha {a}"
                            );
                            assert_eq!(s.look_at, pose.look_at);
                            assert_eq!(s.focus, pose.focus);
                            assert_eq!(s.lead, pose.lead);
                        }
                    }
                }
            }
        }
    }

    // With lookahead enabled: while held stationary (`prev_l == lead.l`) on a half-texel focus,
    // `sample(alpha)` stays locked to `pose().center`; once the hold expires and the lead starts
    // releasing (`prev_l != lead.l`) while `focus_s` stays stationary, `sample(0.5)` interpolates
    // the releasing lead instead of short-circuiting to `curr.center`.
    let cfg = CameraRigConfig {
        lookahead: LookaheadConfig {
            enabled: true,
            lead_ticks: 10.0,
            max_lead: Vec2::new(32.0, 32.0),
            omega: 20.0,
            max_slew: 4.0,
            engage: Engage::Steps {
                count: 2,
                window_ticks: 8,
            },
            gap_hold_ticks: 2,
            stop: StopPolicy::Hold {
                release_after_ticks: 4,
            },
        },
        ..CameraRigConfig::interpolated_lock()
    };
    let mut d = Driver::new(cfg, view(640, 360, 2, 1));
    let mut m = Mover {
        pos: Vec2::new(288.5, -993.5),
    };
    d.cut(m.pos);
    for _ in 0..4 {
        for t in m.step_ticks(Vec2::X, 2.0, 4) {
            d.step(&[t]);
        }
    }
    assert_eq!(m.pos, Vec2::new(320.5, -993.5));
    // Wait until the lead settles at its held cap while standing on `320.5`, then verify a
    // stationary held tick (`prev_l == lead.l`) has zero flicker and the later release ticks
    // (`prev_l != lead.l`) interpolate smoothly across `alpha`.
    let mut saw_releasing_interp = false;
    for idle_t in m.idle(40) {
        let pose = d.step(&[idle_t]);
        let prev = d.rig.previous_pose();
        if prev.lead == pose.lead {
            for &a in &alphas {
                assert_eq!(
                    d.rig.sample(a).center,
                    pose.center,
                    "stationary focus + stationary lead at alpha {a}"
                );
            }
        } else {
            let c0 = d.rig.sample(0.0).center.x;
            let cm = d.rig.sample(0.5).center.x;
            let c1 = d.rig.sample(1.0).center.x;
            let lo = c0.min(c1);
            let hi = c0.max(c1);
            assert!(
                lo <= cm && cm <= hi,
                "moving lead stays monotonic: c0={c0} cm={cm} c1={c1}"
            );
            if prev.lead.x - pose.lead.x >= 2.0 {
                assert!(
                    cm > pose.center.x,
                    "releasing lead must not short-circuit to curr.center: prev_l={} curr_l={} cm={cm} curr={}",
                    prev.lead.x,
                    pose.lead.x,
                    pose.center.x
                );
                saw_releasing_interp = true;
            }
        }
    }
    assert!(saw_releasing_interp, "expected an active lead-release step");
}

/// When one axis sits at rest on a half-texel focus (`x = 320.5` while `y` moves, and vice
/// versa), the whole-vector rest short-circuit does not fire: `sample_lerp_vec2` keeps the
/// stationary axis bit-exact (`0` texel flicker) while the moving axis is endpoint-exact and
/// monotonic across `alpha`.
#[test]
fn target_phase_single_axis_stationary_half_texel_never_flickers_and_moving_axis_is_monotonic() {
    let alphas = sample_alphas();
    for density in [1u32, 2, 3, 4] {
        let v = view(640, 360, density * 2, density);
        let n = density as f32;
        let half_pos = (640.0 + 0.5) / n;
        let half_neg = (-1987.0 + 0.5) / n;
        for dead_zone in [Vec2::ZERO, Vec2::new(8.0, 0.0), Vec2::new(0.0, 8.0)] {
            let cfg = CameraRigConfig {
                follow: FollowConfig {
                    mode: FollowMode::Lock,
                    dead_zone,
                    ..FollowConfig::default()
                },
                ..CameraRigConfig::interpolated_lock()
            };
            // X stationary on half-texel while Y moves positively and negatively.
            for fixed_x in [320.5f32, -993.5, half_pos, half_neg] {
                let mut d = Driver::new(cfg.clone(), v);
                let mut y = -40.25f32;
                d.cut(Vec2::new(fixed_x, y));
                d.step_at(Vec2::new(fixed_x, y));
                for delta_y in [3.75f32, 12.5, -5.25, -18.0, 0.5 / n, -0.5 / n] {
                    y += delta_y;
                    let pose = d.step_at(Vec2::new(fixed_x, y));
                    let mut prev_cy = d.rig.sample(0.0).center.y;
                    assert_eq!(d.rig.sample(1.0).center, pose.center);
                    for &a in &alphas {
                        let s = d.rig.sample(a);
                        assert_eq!(
                            s.center.x, pose.center.x,
                            "D {density} dz {dead_zone:?} fixed_x {fixed_x} dy {delta_y} alpha {a}"
                        );
                        if delta_y >= 0.0 {
                            assert!(
                                s.center.y >= prev_cy,
                                "non-monotonic +Y at D {density} alpha {a}: {} < {prev_cy}",
                                s.center.y
                            );
                        } else {
                            assert!(
                                s.center.y <= prev_cy,
                                "non-monotonic -Y at D {density} alpha {a}: {} > {prev_cy}",
                                s.center.y
                            );
                        }
                        prev_cy = s.center.y;
                    }
                }
            }

            // Y stationary on half-texel while X moves positively and negatively.
            for fixed_y in [320.5f32, -993.5, half_pos, half_neg] {
                let mut d = Driver::new(cfg.clone(), v);
                let mut x = 15.25f32;
                d.cut(Vec2::new(x, fixed_y));
                d.step_at(Vec2::new(x, fixed_y));
                for delta_x in [4.25f32, -9.5, 0.5 / n, -0.5 / n] {
                    x += delta_x;
                    let pose = d.step_at(Vec2::new(x, fixed_y));
                    let mut prev_cx = d.rig.sample(0.0).center.x;
                    assert_eq!(d.rig.sample(1.0).center, pose.center);
                    for &a in &alphas {
                        let s = d.rig.sample(a);
                        assert_eq!(
                            s.center.y, pose.center.y,
                            "D {density} dz {dead_zone:?} fixed_y {fixed_y} dx {delta_x} alpha {a}"
                        );
                        if delta_x >= 0.0 {
                            assert!(s.center.x >= prev_cx);
                        } else {
                            assert!(s.center.x <= prev_cx);
                        }
                        prev_cx = s.center.x;
                    }
                }
            }
        }
    }
}

/// Pins endpoint exactness, monotonicity across `1-ulp` half-texel intervals, and the
/// opposite-sign overflow fallback in `sample()`.
#[test]
fn sample_lerp_monotonic_and_endpoint_exact_across_f32_extremes() {
    let alphas = sample_alphas();
    let v = view(640, 360, 2, 1);

    // 1. Distinct `1-ulp` interval `[320.5, 320.5.next_up()]`: both endpoints snap via
    //    `packer_snap(_, 1.0)` to `321.0`, whereas `p * (1 - a) + q * a` at `a = 1 / 6` dips to
    //    `320.49997` (`320.0`).
    let mut d = Driver::new(CameraRigConfig::interpolated_lock(), v);
    let p = Vec2::new(320.5f32, -993.5f32);
    let q = Vec2::new(320.5f32.next_up(), (-993.5f32).next_up());
    assert_eq!(packer_snap(p.x, 1.0), 321.0);
    assert_eq!(packer_snap(q.x, 1.0), 321.0);
    d.cut(p);
    d.step_at(p);
    let pose = d.step_at(q);
    assert_eq!(pose.center, Vec2::new(321.0, -993.0));
    for &a in &alphas {
        assert_eq!(
            d.rig.sample(a).center,
            Vec2::new(321.0, -993.0),
            "1-ulp half-texel step dipped at alpha {a}"
        );
    }

    // 2. Large-magnitude asymmetry (`-20_000_000.0 -> 0.5` and `-524_288.0 -> 0.47`): `p + d * 1`
    //    alone loses low bits (`0.0` instead of `0.5`, or `0.5` instead of `0.47`); `sample(0.0)`
    //    and `sample(1.0)` must stay exact and intermediate samples must never exceed `[p, q]`.
    for (x0, x1, want_end) in [
        (-20_000_000.0f32, 0.5f32, 1.0f32),
        (-524_288.0f32, 0.47f32, 0.0f32),
    ] {
        let mut d = Driver::new(CameraRigConfig::interpolated_lock(), v);
        d.cut(Vec2::new(x0, 0.0));
        let prev_pose = d.step_at(Vec2::new(x0, 0.0));
        let curr_pose = d.step_at(Vec2::new(x1, 0.0));
        assert_eq!(curr_pose.center.x, want_end);
        assert_eq!(d.rig.sample(0.0).center.x, prev_pose.center.x);
        assert_eq!(d.rig.sample(1.0).center.x, curr_pose.center.x);
        let mut last = d.rig.sample(0.0).center.x;
        for &a in &alphas {
            let cx = d.rig.sample(a).center.x;
            assert!(
                cx >= last && cx <= curr_pose.center.x,
                "x0 {x0} x1 {x1} alpha {a}: cx={cx} last={last} end={}",
                curr_pose.center.x
            );
            last = cx;
        }
    }

    // 3. Opposite-sign span where `q - p` overflows `f32::MAX` (`-2e38 -> +2e38`): the weighted
    //    fallback `p * (1 - a) + q * a` keeps `sample(0.5).focus.x == 0.0` (instead of clamping
    //    `+inf` to `2e38`) and varies monotonically across `alpha`.
    let mut d = Driver::new(CameraRigConfig::interpolated_lock(), v);
    d.cut(Vec2::new(-2.0e38, 0.0));
    d.step_at(Vec2::new(-2.0e38, 0.0));
    d.step_at(Vec2::new(2.0e38, 0.0));
    assert_eq!(d.rig.sample(0.0).focus.x, -2.0e38);
    assert_eq!(d.rig.sample(0.5).focus.x, 0.0);
    assert_eq!(d.rig.sample(1.0).focus.x, 2.0e38);
    let mut last_fx = d.rig.sample(0.0).focus.x;
    for &a in &alphas {
        let fx = d.rig.sample(a).focus.x;
        assert!(
            fx.is_finite() && fx >= last_fx && fx <= 2.0e38,
            "alpha {a}: {fx}"
        );
        last_fx = fx;
    }
}
