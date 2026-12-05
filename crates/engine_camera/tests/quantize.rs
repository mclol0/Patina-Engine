//! Quantization: rest snap, scene-texel fallback, whole px, exact grids, finite poses on grid
//! overflow.

mod common;

use common::{Driver, XorShift, view};
use engine_camera::num::grid_round;
use engine_camera::{
    BoundsConfig, BoundsExtents, BoundsTransition, CameraCommand, CameraPose, CameraRigConfig,
    FollowConfig, FollowMode, KickEvent, KickPreset, MovingQuantize, QuantizeConfig, ShakeConfig,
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
