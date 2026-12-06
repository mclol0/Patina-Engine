//! Bounds: exact half extents, inward rounding, finite soft band, blends, small levels.

mod common;

use common::{Driver, H60, XorShift, target, view, view640};
use engine_camera::num::{grid_ceil, grid_floor, grid_round};
use engine_camera::{
    BoundsConfig, BoundsExtents, BoundsTransition, CameraCommand, CameraMotionPrefs,
    CameraRigConfig, FollowConfig, FollowMode, KickEvent, KickPreset, MovingQuantize,
    QuantizeConfig, ShakeConfig, ViewInfo, ZoomMode, ZoomRequest, ZoomStop,
};
use glam::{IVec2, Vec2};

fn grid_of(cfg: &CameraRigConfig, zview: &ViewInfo, settled: bool) -> f32 {
    let n = zview.texels_per_px() as f32;
    if cfg.interpolate && cfg.follow.mode == FollowMode::Lock {
        return n;
    }
    if settled {
        return cfg.quantize.rest_quantum_px.map_or(n, |q| 1.0 / q);
    }
    match cfg.quantize.moving {
        MovingQuantize::WholePx => 1.0,
        MovingQuantize::SceneTexel => n,
        MovingQuantize::SubPixel => {
            if zview.texel_upscale.is_some() {
                256.0
            } else {
                n
            }
        }
    }
}

fn random_rect(rng: &mut XorShift, world: Vec2, odd_equal: bool) -> (Vec2, Vec2) {
    let fine = rng.range(0, 19) == 0;
    let coord = |rng: &mut XorShift, lo: i64, hi: i64| {
        if fine {
            rng.range(lo * 256, hi * 256) as f32 / 256.0
        } else {
            rng.range(lo, hi) as f32
        }
    };
    let min = Vec2::new(coord(rng, -3000, 3000), coord(rng, -3000, 3000));
    let ext = |rng: &mut XorShift, w: f32| {
        if odd_equal {
            return w;
        }
        match rng.range(0, 3) {
            0 => (w - rng.range(1, 150) as f32).max(1.0),
            1 => w,
            _ => w + coord(rng, 1, 1500),
        }
    };
    let e = Vec2::new(ext(rng, world.x), ext(rng, world.y));
    (min, min + e)
}

#[test]
fn bounds_never_exceeded() {
    let sizes = [(683u32, 384u32), (427, 267), (549, 309), (641, 361)];
    let scales = [2u32, 3, 4, 6];
    let mut rng = XorShift(0xB0D5_0004);
    for walk in 0..10_000 {
        let (w, h) = *rng.pick(&sizes);
        let density = if rng.coin() { 1 } else { 2 };
        let scale = *rng.pick(&scales);
        let mut v = view(w, h, scale, density);
        v.camera_zoom = if rng.range(0, 3) == 0 { 2 } else { 1 };
        let mode = if rng.coin() {
            FollowMode::Lock
        } else {
            FollowMode::Spring {
                omega: rng.range(6, 20) as f32,
            }
        };
        let cfg = CameraRigConfig {
            follow: FollowConfig {
                mode,
                max_speed: rng.coin().then_some(rng.range(200, 900) as f32),
                ..FollowConfig::default()
            },
            bounds: BoundsConfig {
                soft_band_px: if rng.coin() { 0.0 } else { 8.0 },
                extents: BoundsExtents::Exact,
            },
            quantize: QuantizeConfig {
                rest_quantum_px: if rng.coin() { None } else { Some(1.0) },
                moving: *rng.pick(&[
                    MovingQuantize::SubPixel,
                    MovingQuantize::SceneTexel,
                    MovingQuantize::WholePx,
                ]),
            },
            shake: ShakeConfig {
                quantum_px: 1.0,
                cap_px: IVec2::splat(rng.range(0, 4) as i32),
                overrun_px: IVec2::splat(rng.range(0, 3) as i32),
                max_starts_per_s: 8,
            },
            interpolate: rng.coin(),
            ..CameraRigConfig::default()
        };
        let overrun = cfg.shake.overrun_px.x as f64;
        let mut d = Driver::new(cfg.clone(), v);
        let odd_equal = walk % 10 == 0;
        if odd_equal {
            d.view = view(683, 384, 2, 2);
            v = d.view;
        }
        let rect = random_rect(&mut rng, v.world_size(), odd_equal);
        d.cmd(CameraCommand::SetBounds {
            rect: Some(rect),
            transition: BoundsTransition::Cut,
        });
        let mut p = rect.0
            + Vec2::new(
                rng.range(-200, 3200) as f32 / 2.0,
                rng.range(-200, 3200) as f32 / 2.0,
            );
        d.cut(p);
        for tick in 0..60 {
            match rng.range(0, 40) {
                0 | 1 => {
                    let r = random_rect(&mut rng, v.world_size(), odd_equal);
                    d.cmd(CameraCommand::SetBounds {
                        rect: Some(r),
                        transition: BoundsTransition::Cut,
                    });
                }
                2 => {
                    let r = random_rect(&mut rng, v.world_size(), odd_equal);
                    d.cmd(CameraCommand::SetBounds {
                        rect: Some(r),
                        transition: BoundsTransition::Blend {
                            ticks: rng.range(1, 40) as u16,
                        },
                    });
                }
                3 => d.cmd(CameraCommand::Zoom(ZoomRequest {
                    stop: ZoomStop::Steps(rng.range(1, 3) as u8),
                    mode: if rng.coin() {
                        ZoomMode::Cut
                    } else {
                        ZoomMode::Stepped { ticks_per_step: 3 }
                    },
                })),
                4 => d.cmd(CameraCommand::ZoomReset {
                    mode: ZoomMode::Cut,
                }),
                5 | 6 => d.cmd(CameraCommand::Kick(KickEvent {
                    preset: KickPreset {
                        x: vec![4, -4, 3, -3],
                        y: vec![-4, 4, -2],
                        hold_ticks: 2,
                    },
                    mirror_x: rng.coin(),
                })),
                _ => {}
            }
            p += Vec2::new(
                rng.range(-1536, 1536) as f32 / 256.0,
                rng.range(-1536, 1536) as f32 / 256.0,
            );
            let pose = d.step(&[target(p, None, false)]);
            let snap = d.rig.snapshot();
            let (min, max) = snap.rect.expect("bounded");
            let (lim_lo_v, lim_hi_v) = snap.limits.expect("limits");
            let zview = v.zoomed(pose.zoom_steps);
            let (h_lo, h_hi) = zview.half_extents(BoundsExtents::Exact);
            let g = grid_of(&cfg, &zview, snap.settled);
            let world = zview.world_size();
            for a in 0..2 {
                let lo = min[a] + h_lo[a];
                let hi = max[a] - h_hi[a];
                let c = pose.center[a];
                let s = f64::from(pose.shake[a]);
                let (c64, lo64, hi64) = (f64::from(c), f64::from(h_lo[a]), f64::from(h_hi[a]));
                let (mn, mx) = (f64::from(min[a]), f64::from(max[a]));
                let ctx = format!(
                    "walk {walk} tick {tick} axis {a}: c {c} rect {min:?}-{max:?} view {zview:?} g {g}"
                );
                // Blended rects are arbitrary f32s: the f32 limit `max − h_hi` carries up to
                // half an ulp of rounding (≈ 3e-5 px at 1000 px), far below a texel.
                let tol = 1.0e-3;
                if grid_ceil(lo, g) <= grid_floor(hi, g) {
                    let q = cfg.shake.quantum_px;
                    let room_lo = (((c - lim_lo_v[a]) / q).floor() as i32).max(0);
                    let room_hi = (((lim_hi_v[a] - c) / q).floor() as i32).max(0);
                    assert!(c64 - lo64 >= mn - tol, "left/top edge outside: {ctx}");
                    assert!(c64 + hi64 <= mx + tol, "right/bottom edge outside: {ctx}");
                    if room_lo > 0 || room_hi > 0 {
                        assert!(c64 + s - lo64 >= mn - tol, "shake overrun with room: {ctx}");
                        assert!(c64 + s + hi64 <= mx + tol, "shake overrun with room: {ctx}");
                        if cfg.interpolate {
                            for alpha in [1.0f32 / 6.0, 0.25, 0.5, 0.75, 5.0 / 6.0] {
                                let sp = d.rig.sample(alpha);
                                assert_eq!(sp.shake, pose.shake, "sample shake constant: {ctx}");
                                let sc64 = f64::from(sp.center[a]);
                                assert!(
                                    sc64 - lo64 >= mn - tol,
                                    "sample centre lo alpha={alpha}: {ctx}"
                                );
                                assert!(
                                    sc64 + hi64 <= mx + tol,
                                    "sample centre hi alpha={alpha}: {ctx}"
                                );
                                assert!(
                                    sc64 + s - lo64 >= mn - tol,
                                    "sample shake lo alpha={alpha}: {ctx}"
                                );
                                assert!(
                                    sc64 + s + hi64 <= mx + tol,
                                    "sample shake hi alpha={alpha}: {ctx}"
                                );
                            }
                        }
                    } else {
                        assert!(s.abs() <= overrun + tol, "room 0, overrun only: {ctx}");
                        assert!(c64 + s - lo64 >= mn - overrun - tol, "shake overrun: {ctx}");
                        assert!(c64 + s + hi64 <= mx + overrun + tol, "shake overrun: {ctx}");
                        if cfg.interpolate {
                            for alpha in [1.0f32 / 6.0, 0.5, 5.0 / 6.0] {
                                let sp = d.rig.sample(alpha);
                                let sc64 = f64::from(sp.center[a]);
                                assert!(
                                    sc64 + s - lo64 >= mn - overrun - tol,
                                    "room 0 sample lo alpha={alpha}: {ctx}"
                                );
                                assert!(
                                    sc64 + s + hi64 <= mx + overrun + tol,
                                    "room 0 sample hi alpha={alpha}: {ctx}"
                                );
                            }
                        }
                    }
                } else {
                    assert_eq!(c, grid_round((lo + hi) * 0.5, g), "centred: {ctx}");
                    if max[a] - min[a] >= world[a] {
                        let step = 1.0 / f64::from(g) + tol;
                        assert!(mn - (c64 - lo64) < step, "outside < one grid step: {ctx}");
                        assert!((c64 + hi64) - mx < step, "outside < one grid step: {ctx}");
                    }
                    assert!(s.abs() <= overrun, "room 0, overrun only: {ctx}");
                }
            }
        }
    }
}

fn band_cfg(band: f32) -> CameraRigConfig {
    CameraRigConfig {
        bounds: BoundsConfig {
            soft_band_px: band,
            extents: BoundsExtents::Exact,
        },
        quantize: QuantizeConfig {
            rest_quantum_px: Some(1.0 / 256.0),
            moving: MovingQuantize::SubPixel,
        },
        ..CameraRigConfig::default()
    }
}

#[test]
fn soft_band_reaches_edge() {
    let b = 16.0f32;
    let mut d = Driver::new(band_cfg(b), view640());
    d.cmd(CameraCommand::SetBounds {
        rect: Some((Vec2::ZERO, Vec2::new(2000.0, 1000.0))),
        transition: BoundsTransition::Cut,
    });
    let hi = 2000.0 - 320.0;
    d.cut(Vec2::new(1600.0, 500.0));
    let mut prev: Option<(f32, f32)> = None;
    let mut t = 1600.0f32;
    while t <= 1760.0 {
        let out = d.step_at(Vec2::new(t, 500.0)).center.x;
        if t >= hi + b {
            assert_eq!(out, hi, "edge reached exactly at t {t}");
        } else if t > hi - b {
            let dd = t - (hi - b);
            let want = (hi - b) + dd - dd * dd / (4.0 * b);
            assert!((out - want).abs() <= 1.0 / 256.0, "t {t}: {out} vs {want}");
        } else {
            assert_eq!(out, t, "outside the band the output is the target");
        }
        if let Some((pt, po)) = prev {
            let slope = (out - po) / (t - pt);
            assert!(
                (-1.0e-3..=1.0 + 0.02).contains(&slope),
                "t {t}: slope {slope}"
            );
            if t >= hi + b - 0.5 && t < hi + b {
                assert!(slope < 0.05, "slope tends to 0 at the edge: {slope}");
            }
        }
        prev = Some((t, out));
        t += 0.25;
    }
}

#[test]
fn bounds_blend_invariant_per_mode() {
    for (mode, max_speed) in [
        (FollowMode::Lock, None),
        (FollowMode::Spring { omega: 12.0 }, Some(300.0f32)),
    ] {
        let cfg = CameraRigConfig {
            follow: FollowConfig {
                mode,
                max_speed,
                ..FollowConfig::default()
            },
            ..band_cfg(0.0)
        };
        let mut d = Driver::new(cfg, view(683, 384, 2, 2));
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(900.0, 600.0))),
            transition: BoundsTransition::Cut,
        });
        let mut p = Vec2::new(850.0, 550.0);
        d.cut(p);
        for _ in 0..10 {
            d.step_at(p);
        }
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::new(-400.0, -300.0), Vec2::new(2000.0, 1400.0))),
            transition: BoundsTransition::Blend { ticks: 30 },
        });
        let mut prev = d.rig.snapshot();
        for _ in 0..40 {
            let dp = Vec2::new(3.0, 2.0);
            p += dp;
            d.step_at(p);
            let s = d.rig.snapshot();
            let (lo0, hi0) = prev.limits.unwrap();
            let (lo1, hi1) = s.limits.unwrap();
            let dl = (lo1 - lo0).abs().max((hi1 - hi0).abs());
            let follow = match max_speed {
                None => dp,
                Some(vm) => Vec2::splat(vm * H60),
            };
            let du = (s.unquantized_center - prev.unquantized_center).abs();
            assert!(du.x <= follow.x + dl.x + 1.0e-4, "{mode:?}: {du:?} {dl:?}");
            assert!(du.y <= follow.y + dl.y + 1.0e-4, "{mode:?}: {du:?} {dl:?}");
            prev = s;
        }
    }
    // Without bounds blends (reduced motion) the blend is a cut.
    let mut d = Driver::new(band_cfg(0.0), view640());
    d.cmd(CameraCommand::SetBounds {
        rect: Some((Vec2::ZERO, Vec2::new(900.0, 600.0))),
        transition: BoundsTransition::Cut,
    });
    d.cut(Vec2::new(450.0, 300.0));
    d.prefs = CameraMotionPrefs {
        bounds_blend: false,
        ..CameraMotionPrefs::FULL
    };
    let to = (Vec2::new(-100.0, -100.0), Vec2::new(1000.0, 700.0));
    d.cmd(CameraCommand::SetBounds {
        rect: Some(to),
        transition: BoundsTransition::Blend { ticks: 30 },
    });
    d.step_at(Vec2::new(450.0, 300.0));
    assert_eq!(d.rig.snapshot().rect, Some(to));
}

#[test]
fn bounds_centre_small_level() {
    let level = (Vec2::ZERO, Vec2::new(301.0, 201.0));
    for extents in [BoundsExtents::Symmetric, BoundsExtents::Exact] {
        let cfg = CameraRigConfig {
            bounds: BoundsConfig {
                soft_band_px: 0.0,
                extents,
            },
            quantize: QuantizeConfig {
                rest_quantum_px: Some(1.0),
                moving: MovingQuantize::WholePx,
            },
            shake: ShakeConfig {
                overrun_px: IVec2::new(2, 1),
                ..ShakeConfig::default()
            },
            ..CameraRigConfig::default()
        };
        let v = view(683, 385, 2, 1);
        let mut d = Driver::new(cfg, v);
        d.cmd(CameraCommand::SetBounds {
            rect: Some(level),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(-500.0, 900.0));
        let pose = d.step_at(Vec2::new(-500.0, 900.0));
        let want = match extents {
            BoundsExtents::Symmetric => ((level.0 + level.1) * 0.5).round(),
            BoundsExtents::Exact => {
                let (h_lo, h_hi) = v.half_extents(BoundsExtents::Exact);
                let lo = level.0 + h_lo;
                let hi = level.1 - h_hi;
                ((lo + hi) * 0.5).round()
            }
        };
        assert_eq!(pose.center, want, "{extents:?}");
        d.cmd(CameraCommand::Kick(KickEvent {
            preset: KickPreset {
                x: vec![4, -4],
                y: vec![-4, 4],
                hold_ticks: 2,
            },
            mirror_x: false,
        }));
        let s = d.step_at(Vec2::new(-500.0, 900.0)).shake;
        assert_eq!(s, IVec2::new(2, -1), "{extents:?}: only the overrun");
    }
}

#[test]
fn exact_extents_match_scene_view_odd_sizes() {
    let mut rng = XorShift(0x0DD5_0005);
    for density in [1u32, 2] {
        let v = view(683, 384, 2, density);
        let big_n = v.scene_size();
        let n = v.texels_per_px();
        let (h_lo, h_hi) = v.half_extents(BoundsExtents::Exact);
        for _ in 0..2000 {
            // Centres on the scene-texel grid: the scene view origin is a whole texel.
            let c = Vec2::new(
                rng.range(-40_000, 40_000) as f32 / n as f32,
                rng.range(-40_000, 40_000) as f32 / n as f32,
            );
            // engine_render::SceneView: top-left texel = c·n − floor(N/2).
            let half = (big_n / 2).as_vec2();
            let origin = (c * n as f32 - half).floor();
            let left = origin / n as f32;
            let right = (origin + big_n.as_vec2()) / n as f32;
            assert_eq!(left, c - h_lo, "D {density} c {c:?}");
            assert_eq!(right, c + h_hi, "D {density} c {c:?}");
        }
        // The rig at both edges keeps the view inside; the symmetric clamp leaks at D 1.
        let rect = (Vec2::new(0.0, 0.0), Vec2::new(1500.0, 900.0));
        for extents in [BoundsExtents::Exact, BoundsExtents::Symmetric] {
            let cfg = CameraRigConfig {
                bounds: BoundsConfig {
                    soft_band_px: 0.0,
                    extents,
                },
                quantize: QuantizeConfig {
                    rest_quantum_px: Some(1.0),
                    moving: MovingQuantize::WholePx,
                },
                ..CameraRigConfig::default()
            };
            let mut d = Driver::new(cfg, v);
            d.cmd(CameraCommand::SetBounds {
                rect: Some(rect),
                transition: BoundsTransition::Cut,
            });
            d.cut(Vec2::new(5000.0, 5000.0));
            let right = d.step_at(Vec2::new(5000.0, 5000.0)).center;
            d.cut(Vec2::new(-5000.0, -5000.0));
            let left = d.step_at(Vec2::new(-5000.0, -5000.0)).center;
            let inside = right.x + h_hi.x <= rect.1.x && left.x - h_lo.x >= rect.0.x;
            match extents {
                BoundsExtents::Exact => assert!(inside, "D {density}: {left:?} {right:?}"),
                BoundsExtents::Symmetric => {
                    if density == 1 {
                        assert!(!inside, "the symmetric clamp keeps its odd-width leak");
                    }
                }
            }
        }
    }
}

/// The soft band never steps backwards on a level only a little wider than the view: the band
/// is limited to half the travel, so the lower and upper bands never overlap.
#[test]
fn soft_band_monotonic_on_narrow_level() {
    for band in [16.0f32, 32.0, 100.0] {
        for extents in [BoundsExtents::Exact, BoundsExtents::Symmetric] {
            let cfg = CameraRigConfig {
                bounds: BoundsConfig {
                    soft_band_px: band,
                    extents,
                },
                quantize: QuantizeConfig {
                    rest_quantum_px: Some(1.0),
                    moving: MovingQuantize::WholePx,
                },
                ..CameraRigConfig::default()
            };
            // 640 wide view, level 0..660: lo 320, hi 340 (20 px of travel).
            let mut d = Driver::new(cfg, view640());
            d.cmd(CameraCommand::SetBounds {
                rect: Some((Vec2::ZERO, Vec2::new(660.0, 1000.0))),
                transition: BoundsTransition::Cut,
            });
            let mut t = 250.0f32;
            d.cut(Vec2::new(t, 500.0));
            let mut prev = d.step_at(Vec2::new(t, 500.0)).center.x;
            while t <= 420.0 {
                t += 0.5;
                let c = d.step_at(Vec2::new(t, 500.0)).center.x;
                let label = format!("band {band} {extents:?} t {t}");
                assert!(c >= prev, "{label}: stepped back from {prev} to {c}");
                assert!((320.0..=340.0).contains(&c), "{label}: {c}");
                prev = c;
            }
            assert_eq!(prev, 340.0, "band {band} {extents:?}: reaches the edge");
        }
    }
}

/// Whether a view of half size `half` centred at `c` lies inside `rect`.
fn inside(c: Vec2, half: Vec2, rect: (Vec2, Vec2)) -> bool {
    (c - half).cmpge(rect.0).all() && (c + half).cmple(rect.1).all()
}

/// An immediate `SetBounds { Cut }` that moves the clamp resets the interpolation history, so
/// no interpolated frame shows outside the new rect (Spring + interpolate).
#[test]
fn bounds_cut_is_not_interpolated_across() {
    let cfg = CameraRigConfig {
        follow: FollowConfig {
            mode: FollowMode::Spring { omega: 8.0 },
            ..FollowConfig::default()
        },
        interpolate: true,
        ..CameraRigConfig::default()
    };
    let mut d = Driver::new(cfg, view640());
    let p = Vec2::new(100.0, 100.0);
    d.cut(p);
    for _ in 0..30 {
        d.step_at(p);
    }
    let rect = (Vec2::new(500.0, 500.0), Vec2::new(2000.0, 2000.0));
    d.cmd(CameraCommand::SetBounds {
        rect: Some(rect),
        transition: BoundsTransition::Cut,
    });
    let pose = d.rig.pose();
    assert_eq!(pose.center, Vec2::new(820.0, 680.0));
    assert_eq!(d.rig.previous_pose(), pose);
    let half = Vec2::new(320.0, 180.0);
    for a in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
        let c = d.rig.sample(a).center;
        assert_eq!(c, pose.center, "α {a}");
        assert!(inside(c, half, rect), "α {a}: {c:?}");
    }
    // The steps that follow stay inside too.
    for _ in 0..30 {
        d.step_at(p);
        for a in [0.25f32, 0.5, 0.75] {
            let c = d.rig.sample(a).center;
            assert!(inside(c, half, rect), "α {a}: {c:?}");
        }
    }
}

/// An unchanged rect keeps the interpolation history (a game may send the same
/// `SetBounds { Cut }` every tick), and a resize that moves the clamp (no cut) still never
/// samples outside the level: the lerp is clamped to the current limits.
#[test]
fn interpolated_samples_stay_inside_the_current_limits() {
    let cfg = CameraRigConfig {
        follow: FollowConfig {
            mode: FollowMode::Spring { omega: 8.0 },
            ..FollowConfig::default()
        },
        interpolate: true,
        ..CameraRigConfig::default()
    };
    let rect = (Vec2::ZERO, Vec2::new(2000.0, 1000.0));
    let mut d = Driver::new(cfg, view640());
    d.cmd(CameraCommand::SetBounds {
        rect: Some(rect),
        transition: BoundsTransition::Cut,
    });
    d.cut(Vec2::new(1000.0, 500.0));
    // Moving right: the same rect again keeps the history.
    for _ in 0..10 {
        d.step_at(Vec2::new(1400.0, 500.0));
    }
    let before = d.rig.previous_pose();
    assert_ne!(before.center, d.rig.pose().center, "moving");
    d.cmd(CameraCommand::SetBounds {
        rect: Some(rect),
        transition: BoundsTransition::Cut,
    });
    assert_eq!(
        d.rig.previous_pose(),
        before,
        "unchanged rect: history kept"
    );
    assert_ne!(d.rig.sample(0.5).center, d.rig.pose().center);
    // Settle at the right edge, then widen the view: the clamp moves left without a cut.
    for _ in 0..240 {
        d.step_at(Vec2::new(5000.0, 500.0));
    }
    assert_eq!(d.rig.pose().center.x, 2000.0 - 320.0);
    d.step_at(Vec2::new(5000.0, 500.0));
    let wide = view(800, 360, 2, 1);
    d.view = wide;
    d.cmd(CameraCommand::SetView(wide));
    assert_eq!(d.rig.pose().center.x, 2000.0 - 400.0);
    for a in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
        let c = d.rig.sample(a).center;
        assert!(
            c.x + 400.0 <= rect.1.x,
            "α {a}: {c:?} shows past the right edge"
        );
    }
}
