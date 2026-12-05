//! Follow: exact critically damped spring, dead zone, speed cap, Lock and the hard-lock preset.

mod common;

use common::{Driver, H60, XorShift, target, view, view640};
use engine_camera::num::{SpringCoeffs, spring_step};
use engine_camera::{
    BoundsTransition, CameraCommand, CameraRigConfig, CameraTarget, FollowConfig, FollowMode,
    MovingQuantize, QuantizeConfig, ViewInfo,
};
use glam::{Vec2, Vec3};

#[test]
fn spring_no_overshoot_from_rest() {
    for omega in [4.0f32, 8.0, 12.0, 20.0] {
        let c = SpringCoeffs::new(omega, H60);
        for y0 in [1.0f32, -1.0, 37.5, -37.5, 500.0, -500.0] {
            // At rest; moving away from the target; opposing with |v0| <= ω|y0|.
            for v0 in [
                0.0,
                y0.signum() * 3.0 * omega,
                -y0 * omega,
                -y0 * omega * 0.5,
            ] {
                let (mut y, mut v) = (y0, v0);
                let mut last = y0.abs();
                let mut decreasing = false;
                for tick in 0..600 {
                    (y, v) = spring_step(y, v, 0.0, &c);
                    assert!(
                        y * y0 >= 0.0,
                        "ω {omega} y0 {y0} v0 {v0}: sign change at {tick}"
                    );
                    if y.abs() < last {
                        decreasing = true;
                    } else if decreasing {
                        assert!(
                            y.abs() <= last,
                            "ω {omega} y0 {y0} v0 {v0}: |y| grew at {tick}"
                        );
                    }
                    last = y.abs();
                }
            }
        }
    }
}

#[test]
fn spring_overshoot_bounded_when_v0_opposes() {
    for omega in [4.0f32, 8.0, 12.0, 20.0] {
        let c = SpringCoeffs::new(omega, H60);
        let (y0, v0) = (1.0f32, -3.0 * omega);
        let (mut y, mut v) = (y0, v0);
        let mut crossings = 0;
        let mut min_y = f32::INFINITY;
        let mut min_ref = f64::INFINITY;
        let w = f64::from(omega);
        for tick in 1..=600 {
            let prev = y;
            (y, v) = spring_step(y, v, 0.0, &c);
            if (prev > 0.0 && y < 0.0) || (prev < 0.0 && y > 0.0) {
                crossings += 1;
            }
            min_y = min_y.min(y);
            let t = f64::from(tick) * f64::from(H60);
            let analytic =
                (f64::from(y0) + (f64::from(v0) + w * f64::from(y0)) * t) * (-w * t).exp();
            min_ref = min_ref.min(analytic);
        }
        assert_eq!(crossings, 1, "ω {omega}");
        assert!(
            (f64::from(min_y) - min_ref).abs() < 1.0e-4,
            "ω {omega}: {min_y} vs {min_ref}"
        );
    }
}

#[test]
fn spring_settles_within_6_6_over_omega() {
    for omega in [4.0f32, 8.0, 12.0, 20.0] {
        let c = SpringCoeffs::new(omega, H60);
        let ticks = (6.6 / (f64::from(omega) * f64::from(H60))).ceil() as u32;
        let (mut y, mut v) = (100.0f32, 0.0f32);
        for _ in 0..ticks {
            (y, v) = spring_step(y, v, 0.0, &c);
        }
        assert!(y.abs() <= 0.011 * 100.0, "ω {omega}: {y} after {ticks}");
    }
}

fn spring_cfg(omega: f32) -> CameraRigConfig {
    CameraRigConfig {
        follow: FollowConfig {
            mode: FollowMode::Spring { omega },
            ..FollowConfig::default()
        },
        ..CameraRigConfig::default()
    }
}

#[test]
fn dead_zone_holds_inside() {
    for mode in [FollowMode::Lock, FollowMode::Spring { omega: 12.0 }] {
        let cfg = CameraRigConfig {
            follow: FollowConfig {
                mode,
                dead_zone: Vec2::new(6.0, 4.0),
                ..FollowConfig::default()
            },
            ..CameraRigConfig::default()
        };
        let mut d = Driver::new(cfg, view640());
        let base = Vec2::new(100.0, 100.0);
        d.cut(base);
        let rest = d.step_at(base).center;
        for (dx, dy) in [(5.0, 0.0), (-6.0, 3.5), (2.5, -4.0), (6.0, 4.0), (0.0, 0.0)] {
            let pose = d.step_at(base + Vec2::new(dx, dy));
            assert_eq!(pose.center, rest, "{mode:?} inside ({dx}, {dy})");
            assert_eq!(pose.center.x.to_bits(), rest.x.to_bits());
        }
        // Leaving the zone: t' = desired − dz·sign.
        let out = base + Vec2::new(10.0, -9.0);
        let first = d.step_at(out);
        if mode == FollowMode::Lock {
            assert_eq!(d.rig.snapshot().follow_x, Vec2::new(104.0, 95.0));
            assert_eq!(first.center, Vec2::new(104.0, 95.0));
        }
        let mut pose = first;
        for _ in 0..240 {
            pose = d.step_at(out);
        }
        assert_eq!(
            pose.center,
            Vec2::new(104.0, 95.0),
            "{mode:?} settles at the edge"
        );
    }
}

#[test]
fn max_speed_caps_velocity() {
    let cfg = CameraRigConfig {
        follow: FollowConfig {
            mode: FollowMode::Spring { omega: 30.0 },
            max_speed: Some(300.0),
            ..FollowConfig::default()
        },
        ..CameraRigConfig::default()
    };
    let mut d = Driver::new(cfg, view640());
    d.cut(Vec2::ZERO);
    let cap = 300.0 * H60;
    let mut x = d.rig.snapshot().follow_x;
    for _ in 0..400 {
        d.step_at(Vec2::new(1000.0, -1000.0));
        let s = d.rig.snapshot();
        let dx = s.follow_x - x;
        assert!(
            dx.x.abs() <= cap * (1.0 + 1.0e-5) && dx.y.abs() <= cap * (1.0 + 1.0e-5),
            "{dx:?}"
        );
        assert!(
            s.follow_v.x.abs() <= 300.0 && s.follow_v.y.abs() <= 300.0,
            "{:?}",
            s.follow_v
        );
        x = s.follow_x;
    }
    assert!((x.x - 1000.0).abs() < 1.0, "reaches the target: {x:?}");
}

#[test]
fn lock_follows_target_exactly() {
    let mut rng = XorShift(0x5EED_0001);
    // WholePx: round(target + offset).
    let whole = CameraRigConfig {
        follow: FollowConfig {
            offset: Vec2::new(3.0, -16.0),
            ..FollowConfig::default()
        },
        quantize: QuantizeConfig {
            rest_quantum_px: Some(1.0),
            moving: MovingQuantize::WholePx,
        },
        ..CameraRigConfig::default()
    };
    let mut d = Driver::new(whole, view640());
    let mut p = Vec2::new(10.0, 20.0);
    for _ in 0..2000 {
        p += Vec2::new(rng.unit() * 7.0 - 3.5, rng.unit() * 7.0 - 3.5) + Vec2::splat(0.01);
        let pose = d.step_at(p);
        let want = (p + Vec2::new(3.0, -16.0)).round();
        assert_eq!(pose.center, want, "{p:?}");
    }
    // SubPixel (exact texel upscale): the 1/256 grid value while moving.
    let sub = CameraRigConfig {
        follow: FollowConfig {
            offset: Vec2::new(3.0, -16.0),
            ..FollowConfig::default()
        },
        ..CameraRigConfig::default()
    };
    let mut d = Driver::new(sub, view640());
    for i in 0..2000 {
        // At least one physical px per tick on x: the Lock is moving, not at rest.
        let sign = if i % 3 == 0 { -1.0 } else { 1.0 };
        p += Vec2::new(sign * (0.6 + rng.unit() * 3.0), rng.unit() * 7.0 - 3.5);
        let pose = d.step_at(p);
        assert!(!d.rig.snapshot().settled);
        let want = ((p + Vec2::new(3.0, -16.0)) * 256.0).round() / 256.0;
        assert_eq!(pose.center, want, "{p:?}");
    }
}

/// Generic reference of the hard-lock clamp: centre on levels no wider than the view, else
/// clamp to the half-view limits; then `f32::round`.
fn reference(t: Vec2, rect: Option<(Vec2, Vec2)>, view: Vec2) -> Vec2 {
    let Some((lo, hi)) = rect else {
        return t.round();
    };
    let axis = |p: f32, lo: f32, hi: f32, w: f32| {
        if hi - lo <= w {
            (lo + hi) * 0.5
        } else {
            let half = w * 0.5;
            p.clamp(lo + half, hi - half)
        }
    };
    Vec2::new(axis(t.x, lo.x, hi.x, view.x), axis(t.y, lo.y, hi.y, view.y)).round()
}

#[test]
fn hard_lock_preset_matches_reference_clamp() {
    let offset = Vec2::new(0.0, -16.0);
    let cfg = CameraRigConfig {
        follow: FollowConfig {
            offset,
            ..CameraRigConfig::hard_lock().follow
        },
        ..CameraRigConfig::hard_lock()
    };
    let sizes = [(640, 360), (683, 384), (568, 320), (880, 400), (427, 267)];
    let mut rng = XorShift(0x4A4D_0002);
    for walk in 0..5000 {
        let (w, h) = *rng.pick(&sizes);
        let density = if rng.coin() { 1 } else { 2 };
        let mut v = view(w, h, 2, density);
        let mut d = Driver::new(cfg.clone(), v);
        let random_rect = |rng: &mut XorShift, v: &ViewInfo| {
            let size = v.logical_size.as_vec2();
            let mut extent = |s: f32| match rng.range(0, 2) {
                0 => s - rng.range(1, 200) as f32,
                1 => s,
                _ => s + rng.range(1, 900) as f32,
            };
            let ext = Vec2::new(extent(size.x), extent(size.y));
            let min = Vec2::new(rng.range(-500, 500) as f32, rng.range(-500, 500) as f32);
            (min, min + ext)
        };
        let mut rect = if walk % 7 == 0 {
            None
        } else {
            Some(random_rect(&mut rng, &v))
        };
        d.cmd(CameraCommand::SetBounds {
            rect,
            transition: BoundsTransition::Cut,
        });
        let mut t = Vec2::new(rng.range(-600, 1500) as f32, rng.range(-600, 1500) as f32);
        d.cut(t);
        let check = |d: &Driver, t: Vec2, rect, v: &ViewInfo, what: &str| {
            let want = reference(t + offset, rect, v.logical_size.as_vec2());
            assert_eq!(
                d.rig.pose().center,
                want,
                "walk {walk} {what}: t {t:?} rect {rect:?} view {v:?}"
            );
        };
        check(&d, t, rect, &v, "cut");
        for tick in 0..40 {
            match rng.range(0, 30) {
                0 => {
                    rect = Some(random_rect(&mut rng, &v));
                    d.cmd(CameraCommand::SetBounds {
                        rect,
                        transition: BoundsTransition::Cut,
                    });
                    check(&d, t, rect, &v, "set_bounds");
                }
                1 => {
                    let (w, h) = *rng.pick(&sizes);
                    v = view(w, h, 2, density);
                    d.view = v;
                    d.cmd(CameraCommand::SetView(v));
                    check(&d, t, rect, &v, "set_view");
                }
                2 => {
                    t = Vec2::new(rng.range(-600, 1500) as f32, rng.range(-600, 1500) as f32);
                    d.cut(t);
                    check(&d, t, rect, &v, "cut");
                }
                3 => {
                    // No target: the focus is held.
                    d.step(&[]);
                    check(&d, t, rect, &v, "hold");
                    continue;
                }
                _ => {}
            }
            t += Vec2::new(rng.range(-4, 4) as f32, rng.range(-4, 4) as f32);
            let pose = d.step(&[CameraTarget::at_plane(t)]);
            let want = reference(t + offset, rect, v.logical_size.as_vec2());
            assert_eq!(
                pose.center, want,
                "walk {walk} tick {tick}: t {t:?} rect {rect:?}"
            );
            assert_eq!(pose.position(), want);
        }
    }
}

#[test]
fn lock_set_view_reclamps_from_target() {
    let mut d = Driver::new(CameraRigConfig::hard_lock(), view(683, 384, 2, 2));
    let rect = (Vec2::ZERO, Vec2::new(1000.0, 800.0));
    d.cmd(CameraCommand::SetBounds {
        rect: Some(rect),
        transition: BoundsTransition::Cut,
    });
    let t = Vec2::new(990.0, 20.0);
    d.cut(t);
    let pose = d.step(&[target(t, None, false)]);
    assert_eq!(
        pose.center,
        reference(t, Some(rect), Vec2::new(683.0, 384.0))
    );
    for (w, h) in [(640, 360), (880, 400), (568, 320), (683, 384)] {
        let v = view(w, h, 2, 2);
        d.view = v;
        d.cmd(CameraCommand::SetView(v));
        let want = reference(t, Some(rect), Vec2::new(w as f32, h as f32));
        assert_eq!(d.rig.pose().center, want, "{w}x{h} before any step");
    }
    // Shrinking then widening the level likewise starts from the target.
    for rect in [
        (Vec2::ZERO, Vec2::new(700.0, 500.0)),
        (Vec2::ZERO, Vec2::new(3000.0, 3000.0)),
    ] {
        d.cmd(CameraCommand::SetBounds {
            rect: Some(rect),
            transition: BoundsTransition::Cut,
        });
        let want = reference(t, Some(rect), Vec2::new(683.0, 384.0));
        assert_eq!(d.rig.pose().center, want);
    }
}

#[test]
fn non_finite_targets_hold_the_focus() {
    let mut d = Driver::new(spring_cfg(10.0), view640());
    d.cut(Vec2::new(5.0, 6.0));
    let bad = CameraTarget {
        position: Vec3::new(f32::NAN, 0.0, 0.0),
        ..CameraTarget::default()
    };
    for _ in 0..10 {
        let pose = d.step(&[bad]);
        assert_eq!(pose.focus, Vec3::new(5.0, 6.0, 0.0));
        assert!(pose.center.is_finite());
    }
}
