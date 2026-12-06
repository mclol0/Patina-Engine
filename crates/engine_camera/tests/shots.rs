//! Shots and cuts: exact eases, the priority stack, reduced variants, bypass, immediate and
//! stamped commands.

mod common;

use common::{Driver, Mover, view, view640};
use engine_camera::{
    BoundsTransition, CameraCommand, CameraMotionPrefs, CameraRigConfig, EaseCurve, Engage,
    FollowConfig, FollowMode, KickEvent, KickPreset, LookaheadConfig, MovingQuantize,
    QuantizeConfig, ShakeConfig, Shot, ShotFocus, ShotHold, ShotId, ShotMove, ShotReduced,
    StampedCommand, StopPolicy, ZoomMode, ZoomRequest, ZoomStop,
};
use glam::{IVec2, Vec2, Vec3};

fn point_shot(id: u32, p: Vec2, priority: u8) -> Shot {
    Shot {
        id: ShotId(id),
        focus: ShotFocus::Point(p.extend(0.0)),
        priority,
        ..Shot::default()
    }
}

fn whole() -> CameraRigConfig {
    CameraRigConfig {
        quantize: QuantizeConfig {
            rest_quantum_px: Some(1.0),
            moving: MovingQuantize::WholePx,
        },
        ..CameraRigConfig::default()
    }
}

#[test]
fn shot_ease_exact_duration() {
    for curve in [
        EaseCurve::SmoothStep,
        EaseCurve::EaseOut { power: 3 },
        EaseCurve::Linear,
    ] {
        let mut d = Driver::new(CameraRigConfig::default(), view640());
        d.cut(Vec2::ZERO);
        let goal = Vec2::new(100.0, 50.0);
        d.cmd(CameraCommand::PushShot(Shot {
            enter: ShotMove::Ease { ticks: 20, curve },
            hold: ShotHold::Ticks(30),
            exit: ShotMove::Ease { ticks: 20, curve },
            ..point_shot(1, goal, 1)
        }));
        let mut prev = Vec2::ZERO;
        for k in 1..=80u32 {
            let pose = d.step_at(Vec2::ZERO);
            match k {
                1..=19 => {
                    assert_ne!(pose.center, goal, "{curve:?} k {k}");
                    assert!(pose.center.x >= prev.x, "{curve:?} k {k}: monotonic");
                    assert_eq!(pose.shot, Some(ShotId(1)));
                }
                20..=49 => assert_eq!(pose.center, goal, "{curve:?} k {k}: holding"),
                50..=68 => {
                    assert_ne!(pose.center, goal, "{curve:?} k {k}: exiting");
                    assert_ne!(pose.center, Vec2::ZERO, "{curve:?} k {k}: exiting");
                    assert!(pose.center.x <= prev.x);
                    assert_eq!(pose.shot, Some(ShotId(1)));
                }
                _ => {
                    assert_eq!(
                        pose.center,
                        Vec2::ZERO,
                        "{curve:?} k {k}: back on the follow"
                    );
                    assert_eq!(pose.shot, None);
                }
            }
            prev = pose.center;
        }
    }
}

#[test]
fn shot_priority_stack() {
    let mut d = Driver::new(whole(), view640());
    d.cut(Vec2::ZERO);
    let a = Vec2::new(200.0, 0.0);
    let b = Vec2::new(-300.0, 100.0);
    let exit = ShotMove::Ease {
        ticks: 10,
        curve: EaseCurve::Linear,
    };
    d.cmd(CameraCommand::PushShot(Shot {
        exit,
        ..point_shot(1, a, 1)
    }));
    assert_eq!(d.step_at(Vec2::ZERO).center, a);
    d.cmd(CameraCommand::PushShot(Shot {
        exit,
        ..point_shot(2, b, 5)
    }));
    let pose = d.step_at(Vec2::ZERO);
    assert_eq!((pose.center, pose.shot), (b, Some(ShotId(2))));
    // A lower-priority push stays under the top.
    d.cmd(CameraCommand::PushShot(point_shot(
        3,
        Vec2::new(9.0, 9.0),
        3,
    )));
    assert_eq!(d.step_at(Vec2::ZERO).shot, Some(ShotId(2)));
    d.cmd(CameraCommand::ReleaseShot(ShotId(3)));
    d.step_at(Vec2::ZERO);
    assert_eq!(
        d.rig.snapshot().shots,
        2,
        "a non-top release removes without motion"
    );
    // Release B: it exits toward A, then A holds with no re-entry.
    d.cmd(CameraCommand::ReleaseShot(ShotId(2)));
    for k in 1..=10 {
        let pose = d.step_at(Vec2::ZERO);
        if k < 10 {
            assert_eq!(pose.shot, Some(ShotId(2)));
            assert!(
                pose.center.x > b.x && pose.center.x < a.x,
                "k {k}: {:?}",
                pose.center
            );
        } else {
            assert_eq!((pose.center, pose.shot), (a, Some(ShotId(1))));
        }
    }
    for _ in 0..5 {
        assert_eq!(d.step_at(Vec2::ZERO).center, a);
    }
    d.cmd(CameraCommand::ReleaseShot(ShotId(1)));
    for _ in 0..10 {
        d.step_at(Vec2::ZERO);
    }
    let pose = d.step_at(Vec2::ZERO);
    assert_eq!((pose.center, pose.shot), (Vec2::ZERO, None));
    assert_eq!(d.rig.snapshot().shots, 0);
}

#[test]
fn shot_push_same_id_replaces() {
    let mut d = Driver::new(whole(), view640());
    d.cut(Vec2::ZERO);
    d.cmd(CameraCommand::PushShot(point_shot(
        1,
        Vec2::new(50.0, 0.0),
        10,
    )));
    assert_eq!(d.step_at(Vec2::ZERO).center, Vec2::new(50.0, 0.0));
    d.cmd(CameraCommand::PushShot(point_shot(
        1,
        Vec2::new(-70.0, 20.0),
        10,
    )));
    assert_eq!(d.step_at(Vec2::ZERO).center, Vec2::new(-70.0, 20.0));
    assert_eq!(d.rig.snapshot().shots, 1);
    d.cmd(CameraCommand::ReleaseShot(ShotId(1)));
    let pose = d.step_at(Vec2::ZERO);
    assert_eq!((pose.center, pose.shot), (Vec2::ZERO, None));
    assert_eq!(d.rig.snapshot().shots, 0);
}

#[test]
fn shot_reduced_variants() {
    let zoomable = view(640, 360, 6, 1);
    let ease = ShotMove::Ease {
        ticks: 20,
        curve: EaseCurve::Linear,
    };
    let goal = Vec2::new(120.0, 0.0);
    let zoom = Some(ZoomRequest {
        stop: ZoomStop::Steps(1),
        mode: ZoomMode::Cut,
    });
    let no_sweeps = CameraMotionPrefs {
        sweeps: false,
        ..CameraMotionPrefs::FULL
    };
    for sweeps in [false, true] {
        for reduced in [
            ShotReduced::Keep,
            ShotReduced::PanOnly,
            ShotReduced::Cut,
            ShotReduced::Drop,
        ] {
            let mut d = Driver::new(whole(), zoomable);
            d.prefs = if sweeps {
                CameraMotionPrefs::FULL
            } else {
                no_sweeps
            };
            d.cut(Vec2::ZERO);
            d.cmd(CameraCommand::PushShot(Shot {
                enter: ease,
                exit: ease,
                zoom,
                reduced,
                ..point_shot(1, goal, 1)
            }));
            let first = d.step_at(Vec2::ZERO);
            let label = format!("sweeps {sweeps} {reduced:?}");
            let as_authored = sweeps || reduced == ShotReduced::Keep;
            match (sweeps, reduced) {
                (false, ShotReduced::Drop) => {
                    assert_eq!(first.shot, None, "{label}");
                    assert_eq!(first.center, Vec2::ZERO, "{label}");
                    continue;
                }
                (false, ShotReduced::Cut) => {
                    assert_eq!(first.center, goal, "{label}: cut in");
                    assert_eq!(first.zoom_steps, 1, "{label}: zoom kept");
                }
                (false, ShotReduced::PanOnly) => {
                    assert!(first.center.x > 0.0 && first.center.x < goal.x, "{label}");
                    assert_eq!(first.zoom_steps, 0, "{label}: zoom dropped");
                }
                _ => {
                    assert!(as_authored);
                    assert!(first.center.x > 0.0 && first.center.x < goal.x, "{label}");
                    assert_eq!(first.zoom_steps, 1, "{label}");
                }
            }
            d.cmd(CameraCommand::ReleaseShot(ShotId(1)));
            let out = d.step_at(Vec2::ZERO);
            if !sweeps && reduced == ShotReduced::Cut {
                assert_eq!(
                    (out.center, out.shot),
                    (Vec2::ZERO, None),
                    "{label}: cut out"
                );
            } else {
                assert_eq!(out.shot, Some(ShotId(1)), "{label}: eases out");
            }
        }
    }
}

#[test]
fn shot_bypass_bounds() {
    for bypass in [true, false] {
        let mut d = Driver::new(whole(), view640());
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(1000.0, 1000.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(500.0, 500.0));
        d.cmd(CameraCommand::PushShot(Shot {
            focus: ShotFocus::Point(Vec3::new(1500.4, -200.6, 0.0)),
            bypass_bounds: bypass,
            ..point_shot(1, Vec2::ZERO, 1)
        }));
        let pose = d.step_at(Vec2::new(500.0, 500.0));
        let want = if bypass {
            Vec2::new(1500.0, -201.0)
        } else {
            Vec2::new(680.0, 180.0)
        };
        assert_eq!(pose.center, want, "bypass {bypass}");
    }
}

fn lead_spring() -> CameraRigConfig {
    CameraRigConfig {
        follow: FollowConfig {
            mode: FollowMode::Spring { omega: 6.0 },
            offset: Vec2::new(0.0, -16.0),
            ..FollowConfig::default()
        },
        lookahead: LookaheadConfig {
            enabled: true,
            max_lead: Vec2::new(48.0, 28.0),
            engage: Engage::Steps {
                count: 2,
                window_ticks: 8,
            },
            stop: StopPolicy::Hold {
                release_after_ticks: 120,
            },
            ..LookaheadConfig::default()
        },
        ..whole()
    }
}

#[test]
fn cut_resets_spring_lead_and_history() {
    let mut d = Driver::new(lead_spring(), view640());
    d.cmd(CameraCommand::SetBounds {
        rect: Some((Vec2::ZERO, Vec2::new(2000.0, 2000.0))),
        transition: BoundsTransition::Cut,
    });
    let mut m = Mover {
        pos: Vec2::new(900.0, 900.0),
    };
    d.cut(m.pos);
    for _ in 0..6 {
        for t in m.step_ticks(Vec2::X, 4.0, 8) {
            d.step(&[t]);
        }
    }
    let s = d.rig.snapshot();
    assert!(s.lead.x > 0.0 && s.follow_v.x != 0.0 && s.engaged);
    let p = Vec2::new(1990.0, 5.0);
    d.cut(p);
    // Before any step: the clamped, quantized pose at the new focus.
    let pose = d.rig.pose();
    assert_eq!(pose.center, Vec2::new(1680.0, 180.0));
    assert_eq!(pose.focus, p.extend(0.0));
    let s = d.rig.snapshot();
    assert_eq!(
        (s.follow_v, s.lead, s.engaged),
        (Vec2::ZERO, Vec2::ZERO, false)
    );
    assert_eq!(d.rig.previous_pose(), pose);
    assert_eq!(d.rig.sample(0.3), pose);
}

#[test]
fn immediate_commands_apply_at_once() {
    let mut d = Driver::new(lead_spring(), view(683, 384, 2, 1));
    let mut m = Mover {
        pos: Vec2::new(500.0, 500.0),
    };
    d.cut(m.pos);
    for _ in 0..6 {
        for t in m.step_ticks(Vec2::X, 4.0, 8) {
            d.step(&[t]);
        }
    }
    d.cmd(CameraCommand::PushShot(Shot {
        hold: ShotHold::UntilReleased,
        ..point_shot(7, Vec2::new(700.0, 500.0), 1)
    }));
    d.step(&[m.idle(1)[0]]);
    let lead = d.rig.snapshot().lead;
    assert!(lead.x > 0.0);
    // SetBounds(Cut) re-clamps the current pose inside command().
    d.cmd(CameraCommand::SetBounds {
        rect: Some((Vec2::ZERO, Vec2::new(900.0, 700.0))),
        transition: BoundsTransition::Cut,
    });
    assert_eq!(d.rig.pose().center, Vec2::new(900.0 - 342.0, 500.0));
    // SetView re-clamps too, and keeps the lead and the shot.
    let v = view(640, 360, 2, 1);
    d.view = v;
    d.cmd(CameraCommand::SetView(v));
    assert_eq!(d.rig.pose().center, Vec2::new(900.0 - 320.0, 500.0));
    assert_eq!(d.rig.snapshot().lead, lead);
    assert_eq!(d.rig.pose().shot, Some(ShotId(7)));
    // Non-immediate commands wait for the next step.
    d.cmd(CameraCommand::Kick(KickEvent {
        preset: KickPreset {
            x: vec![-2],
            y: vec![],
            hold_ticks: 2,
        },
        mirror_x: false,
    }));
    assert_eq!(d.rig.pose().shake, IVec2::ZERO);
    assert_eq!(d.rig.snapshot().pending, 1);
    let pose = d.step(&[m.idle(1)[0]]);
    assert_eq!(pose.shake, IVec2::new(-2, 0));
}

#[test]
fn stamped_commands_apply_at_tick() {
    // A spring, so the stamped cut is visible as a jump the follow alone would not make.
    let cfg = CameraRigConfig {
        follow: FollowConfig {
            mode: FollowMode::Spring { omega: 5.0 },
            ..FollowConfig::default()
        },
        shake: ShakeConfig {
            cap_px: IVec2::splat(16),
            max_starts_per_s: 8,
            ..ShakeConfig::default()
        },
        ..whole()
    };
    let mut d = Driver::new(cfg, view640());
    d.cut(Vec2::ZERO);
    for _ in 0..5 {
        d.step_at(Vec2::ZERO);
    }
    assert_eq!(d.rig.last_tick(), Some(5));
    let kick = |v: i8| {
        CameraCommand::Kick(KickEvent {
            preset: KickPreset {
                x: vec![v; 10],
                y: vec![],
                hold_ticks: 2,
            },
            mirror_x: false,
        })
    };
    d.rig.command(StampedCommand::at(8, kick(1)));
    d.rig.command(StampedCommand::at(8, kick(2)));
    d.rig.command(StampedCommand::at(3, kick(4)));
    // Immediate commands stamped in the past apply at once; in the future, at their tick.
    d.rig.command(StampedCommand::at(
        2,
        CameraCommand::Cut {
            focus: Vec3::new(10.0, 0.0, 0.0),
        },
    ));
    assert_eq!(d.rig.pose().center, Vec2::new(10.0, 0.0));
    d.rig.command(StampedCommand::at(
        9,
        CameraCommand::Cut {
            focus: Vec3::new(30.0, 0.0, 0.0),
        },
    ));
    let at = |d: &mut Driver| d.step_at(Vec2::new(10.0, 0.0));
    assert_eq!(
        at(&mut d).shake.x,
        4,
        "tick 6: the past stamp applies at the next step"
    );
    assert_eq!(at(&mut d).shake.x, 4, "tick 7");
    let p8 = at(&mut d);
    assert_eq!(p8.shake.x, 7, "tick 8: both stamped kicks");
    assert_ne!(d.rig.previous_pose(), p8);
    let p9 = d.step_at(Vec2::new(30.0, 0.0));
    assert_eq!(p9.center, Vec2::new(30.0, 0.0), "tick 9: the stamped cut");
    assert_eq!(d.rig.previous_pose(), p9, "a cut resets the history");
    assert_eq!(d.rig.stats().shake_starts, 3);
}

/// A shot with a non-finite point or offset (or a framed point that overflows) is dropped and
/// counted; it never replaces the shot with its id, never reaches the pose and never sticks.
#[test]
fn non_finite_shots_are_dropped() {
    let bad = [
        Shot {
            focus: ShotFocus::Point(Vec3::new(f32::NAN, 0.0, 0.0)),
            exit: ShotMove::Spring { omega: 10.0 },
            ..point_shot(1, Vec2::ZERO, 5)
        },
        Shot {
            focus: ShotFocus::Point(Vec3::new(0.0, f32::INFINITY, 0.0)),
            ..point_shot(1, Vec2::ZERO, 5)
        },
        Shot {
            offset: Vec2::new(f32::INFINITY, 0.0),
            ..point_shot(1, Vec2::new(10.0, 0.0), 5)
        },
        Shot {
            focus: ShotFocus::Blend,
            offset: Vec2::new(0.0, f32::NAN),
            ..point_shot(1, Vec2::ZERO, 5)
        },
        Shot {
            focus: ShotFocus::Point(Vec3::new(0.0, 3.0e38, -3.0e38)),
            ..point_shot(1, Vec2::ZERO, 5)
        },
    ];
    for shot in bad {
        let mut d = Driver::new(whole(), view640());
        d.cut(Vec2::new(5.0, 6.0));
        d.cmd(CameraCommand::PushShot(point_shot(
            1,
            Vec2::new(40.0, 0.0),
            1,
        )));
        assert_eq!(d.step_at(Vec2::new(5.0, 6.0)).center, Vec2::new(40.0, 0.0));
        let dropped = d.rig.stats().commands_dropped;
        d.cmd(CameraCommand::PushShot(shot));
        for _ in 0..30 {
            let pose = d.step_at(Vec2::new(5.0, 6.0));
            assert!(pose.position().is_finite(), "{shot:?}");
            assert_eq!(pose.center, Vec2::new(40.0, 0.0), "{shot:?}");
        }
        assert_eq!(d.rig.stats().commands_dropped, dropped + 1, "{shot:?}");
        assert_eq!(d.rig.snapshot().shots, 1);
        // The valid shot still exits normally.
        d.cmd(CameraCommand::ReleaseShot(ShotId(1)));
        let pose = d.step_at(Vec2::new(5.0, 6.0));
        assert_eq!((pose.center, pose.shot), (Vec2::new(5.0, 6.0), None));
    }
    // A finite shot whose spring move overflows completes instead of sticking.
    let mut d = Driver::new(whole(), view640());
    d.cut(Vec2::ZERO);
    d.cmd(CameraCommand::PushShot(Shot {
        enter: ShotMove::Spring { omega: 1.0e30 },
        exit: ShotMove::Spring { omega: 1.0e30 },
        ..point_shot(2, Vec2::new(3.0e38, 0.0), 5)
    }));
    for _ in 0..5 {
        assert!(d.step_at(Vec2::ZERO).position().is_finite());
    }
    d.cmd(CameraCommand::ReleaseShot(ShotId(2)));
    for _ in 0..5 {
        assert!(d.step_at(Vec2::ZERO).position().is_finite());
    }
    assert_eq!(d.rig.snapshot().shots, 0, "no shot is stuck");
    assert_eq!(d.step_at(Vec2::ZERO).center, Vec2::ZERO);
}

/// Blend focus with weights or points whose sums overflow: the weights are rescaled, else the
/// last focus is held; Lock and Spring both stay finite and recover.
#[test]
fn blend_focus_survives_overflowing_sums() {
    let t = |x: f32, w: f32| engine_camera::CameraTarget {
        position: Vec3::new(x, 10.0, 0.0),
        screen: None,
        weight: w,
        velocity_hint: None,
        step_started: false,
    };
    for mode in [FollowMode::Lock, FollowMode::Spring { omega: 10.0 }] {
        let cfg = CameraRigConfig {
            focus: engine_camera::FocusMode::Blend {
                keep_primary_inside: None,
            },
            follow: FollowConfig {
                mode,
                ..FollowConfig::default()
            },
            ..whole()
        };
        let mut d = Driver::new(cfg, view640());
        d.cut(Vec2::new(200.0, 10.0));
        let pose = d.step(&[t(100.0, 3.0e38), t(300.0, 3.0e38)]);
        assert_eq!(
            pose.focus,
            Vec3::new(200.0, 10.0, 0.0),
            "{mode:?}: rescaled weights"
        );
        assert_eq!(pose.center, Vec2::new(200.0, 10.0));
        for _ in 0..20 {
            let pose = d.step(&[t(3.0e38, 1.0), t(3.0e38, 1.0)]);
            assert_eq!(pose.focus, Vec3::new(200.0, 10.0, 0.0), "{mode:?}: held");
            assert!(pose.position().is_finite());
        }
        let mut pose = d.step(&[t(120.0, 1.0), t(140.0, 3.0)]);
        for _ in 0..600 {
            pose = d.step(&[t(120.0, 1.0), t(140.0, 3.0)]);
        }
        assert_eq!(pose.center, Vec2::new(135.0, 10.0), "{mode:?}: recovers");
    }
}

/// `EaseOut { power: 0 }` is linear (not a hold followed by a jump).
#[test]
fn ease_out_power_zero_is_linear() {
    assert_eq!(EaseCurve::EaseOut { power: 0 }.eval(0.25), 0.25);
    let centres = |curve| {
        let mut d = Driver::new(whole(), view640());
        d.cut(Vec2::ZERO);
        d.cmd(CameraCommand::PushShot(Shot {
            enter: ShotMove::Ease { ticks: 5, curve },
            ..point_shot(1, Vec2::new(50.0, 0.0), 5)
        }));
        (0..6)
            .map(|_| d.step_at(Vec2::ZERO).center.x)
            .collect::<Vec<_>>()
    };
    let got = centres(EaseCurve::EaseOut { power: 0 });
    assert_eq!(got, [10.0, 20.0, 30.0, 40.0, 50.0, 50.0]);
    assert_eq!(got, centres(EaseCurve::Linear));
}

// ---------------------------------------------------------------- cuts and interpolation

/// The interpolation-history checks of a shot cut: the pose is `goal`, the history was reset
/// to it, and every sample is the pose (nothing pans across the jump).
fn assert_cut_to(d: &Driver, goal: Vec2, label: &str) {
    let pose = d.rig.pose();
    assert_eq!(pose.center, goal, "{label}");
    assert_eq!(d.rig.previous_pose(), pose, "{label}: history reset");
    for a in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
        assert_eq!(d.rig.sample(a), pose, "{label}: α {a}");
    }
}

fn spring_interp() -> CameraRigConfig {
    CameraRigConfig {
        follow: FollowConfig {
            mode: FollowMode::Spring { omega: 10.0 },
            ..FollowConfig::default()
        },
        interpolate: true,
        ..CameraRigConfig::default()
    }
}

/// A shot that enters by cut is drawn as a cut, not as a one-tick pan, under the
/// `interpolated_lock` preset (a shot on the stack leaves the target phase).
#[test]
fn shot_cut_enter_is_not_interpolated() {
    let mut d = Driver::new(CameraRigConfig::interpolated_lock(), view640());
    d.cut(Vec2::ZERO);
    for _ in 0..3 {
        d.step_at(Vec2::ZERO);
    }
    let goal = Vec2::new(1000.0, 0.0);
    d.cmd(CameraCommand::PushShot(point_shot(1, goal, 1)));
    d.step_at(Vec2::ZERO);
    assert_cut_to(&d, goal, "cut enter");
    // Holding: the centre stays, so samples stay on the pose too.
    d.step_at(Vec2::ZERO);
    assert_eq!(d.rig.sample(0.5).center, goal);
}

/// A shot that exits by cut under Spring + interpolate is drawn as a cut back to the follow.
#[test]
fn shot_cut_exit_is_not_interpolated() {
    let mut d = Driver::new(spring_interp(), view640());
    d.cut(Vec2::ZERO);
    let goal = Vec2::new(1000.0, 0.0);
    d.cmd(CameraCommand::PushShot(point_shot(1, goal, 1)));
    d.step_at(Vec2::ZERO);
    assert_cut_to(&d, goal, "cut enter");
    d.step_at(Vec2::ZERO);
    d.cmd(CameraCommand::ReleaseShot(ShotId(1)));
    let pose = d.step_at(Vec2::ZERO);
    assert_eq!(pose.shot, None);
    assert_cut_to(&d, Vec2::ZERO, "cut exit");
}

/// Reduced motion with `ShotReduced::Cut`: an eased shot enters and exits by cut, and the
/// interpolated frames show the cut too (no fast pan for reduced-motion players).
#[test]
fn reduced_cut_shot_is_not_interpolated() {
    let ease = ShotMove::Ease {
        ticks: 20,
        curve: EaseCurve::SmoothStep,
    };
    let goal = Vec2::new(1000.0, 0.0);
    for cfg in [CameraRigConfig::interpolated_lock(), spring_interp()] {
        let mut d = Driver::new(cfg, view640());
        d.prefs = CameraMotionPrefs {
            sweeps: false,
            ..CameraMotionPrefs::FULL
        };
        d.cut(Vec2::ZERO);
        d.step_at(Vec2::ZERO);
        d.cmd(CameraCommand::PushShot(Shot {
            enter: ease,
            exit: ease,
            reduced: ShotReduced::Cut,
            ..point_shot(1, goal, 1)
        }));
        d.step_at(Vec2::ZERO);
        assert_cut_to(&d, goal, "reduced enter");
        d.cmd(CameraCommand::ReleaseShot(ShotId(1)));
        d.step_at(Vec2::ZERO);
        assert_cut_to(&d, Vec2::ZERO, "reduced exit");
    }
}

/// A shot revealed without an exit (its cover was moved below it) jumps into view: a cut.
#[test]
fn revealed_pending_shot_is_not_interpolated() {
    let mut d = Driver::new(spring_interp(), view640());
    d.cut(Vec2::ZERO);
    let a = Vec2::new(400.0, 0.0);
    let b = Vec2::new(-600.0, 200.0);
    d.cmd(CameraCommand::PushShot(point_shot(1, a, 5)));
    d.cmd(CameraCommand::PushShot(point_shot(2, b, 1)));
    d.step_at(Vec2::ZERO);
    d.step_at(Vec2::ZERO);
    assert_eq!(d.rig.pose().center, a);
    // Shot 1 pushed again below shot 2: shot 2 (never shown) becomes the top.
    d.cmd(CameraCommand::PushShot(point_shot(1, a, 0)));
    let pose = d.step_at(Vec2::ZERO);
    assert_eq!(pose.shot, Some(ShotId(2)));
    assert_cut_to(&d, b, "reveal");
}

/// When an eased shot finishes exiting back onto `Lock + interpolate` (`target_phase`) while the
/// player stands still on a half-texel focus:
/// - with `dead_zone == 0`, the arrival tick and later idle ticks stay locked to the snapped
///   half-texel pose with zero `sample(alpha)` flicker;
/// - with a non-zero `dead_zone`, the arrival tick (`prev.center != curr.center`) still
///   interpolates the final step from the exiting shot to the dead-zoned follow, and the next
///   stationary tick holds steady without flicker.
#[test]
fn eased_shot_exit_to_stationary_half_texel_target_phase_never_flickers() {
    let focus = Vec2::new(320.5, -993.5);
    let shot_goal = Vec2::new(420.5, -993.5);
    let ease = ShotMove::Ease {
        ticks: 10,
        curve: EaseCurve::Linear,
    };

    // Case 1: `dead_zone == 0` (`interpolated_lock`).
    let mut d = Driver::new(CameraRigConfig::interpolated_lock(), view640());
    d.cut(focus);
    let rest_pose = d.step_at(focus);
    assert_eq!(rest_pose.center, Vec2::new(321.0, -993.0));
    d.cmd(CameraCommand::PushShot(Shot {
        enter: ShotMove::Cut,
        hold: ShotHold::UntilReleased,
        exit: ease,
        ..point_shot(1, shot_goal, 1)
    }));
    d.step_at(focus);
    d.cmd(CameraCommand::ReleaseShot(ShotId(1)));
    for _ in 1..10 {
        assert_eq!(d.step_at(focus).shot, Some(ShotId(1)));
    }
    let arrived = d.step_at(focus);
    assert_eq!(arrived.shot, None);
    assert_eq!(arrived.center, Vec2::new(321.0, -993.0));
    for _ in 0..2 {
        let pose = d.rig.pose();
        for k in 0..=144 {
            let a = k as f32 / 144.0;
            assert_eq!(d.rig.sample(a).center, pose.center, "dz=0 alpha {a}");
        }
        assert_eq!(d.rig.sample(1.0 / 6.0).center, pose.center);
        d.step_at(focus);
    }

    // Case 2: `dead_zone != 0` — the arrival tick has `prev.center != curr.center` even though
    // `prev_focus_s == focus_s`, so `sample(0.5)` must interpolate `fallback` rather than
    // jumping immediately to `curr.center`.
    let cfg_dz = CameraRigConfig {
        follow: FollowConfig {
            mode: FollowMode::Lock,
            dead_zone: Vec2::splat(8.0),
            ..FollowConfig::default()
        },
        ..CameraRigConfig::interpolated_lock()
    };
    let mut d = Driver::new(cfg_dz, view640());
    d.cut(focus);
    d.step_at(focus);
    d.cmd(CameraCommand::PushShot(Shot {
        enter: ShotMove::Cut,
        hold: ShotHold::UntilReleased,
        exit: ease,
        ..point_shot(1, shot_goal, 1)
    }));
    d.step_at(focus);
    d.cmd(CameraCommand::ReleaseShot(ShotId(1)));
    for _ in 1..10 {
        d.step_at(focus);
    }
    let arrived = d.step_at(focus);
    let prev = d.rig.previous_pose();
    assert_eq!(arrived.shot, None);
    assert!(prev.center.x > arrived.center.x + 4.0);
    let mid_x = d.rig.sample(0.5).center.x;
    assert!(
        arrived.center.x < mid_x && mid_x < prev.center.x,
        "arrival tick with dead_zone must interpolate fallback: curr={} mid={mid_x} prev={}",
        arrived.center.x,
        prev.center.x
    );
    let settled = d.step_at(focus);
    for k in 0..=144 {
        let a = k as f32 / 144.0;
        assert_eq!(
            d.rig.sample(a).center,
            settled.center,
            "dz=8 settled alpha {a}"
        );
    }
    assert_eq!(d.rig.sample(1.0 / 6.0).center, settled.center);
}

/// Eased moves still interpolate: only cuts reset the history.
#[test]
fn eased_shot_still_interpolates() {
    let mut d = Driver::new(CameraRigConfig::interpolated_lock(), view640());
    d.cut(Vec2::ZERO);
    d.step_at(Vec2::ZERO);
    d.cmd(CameraCommand::PushShot(Shot {
        enter: ShotMove::Ease {
            ticks: 10,
            curve: EaseCurve::Linear,
        },
        ..point_shot(1, Vec2::new(100.0, 0.0), 1)
    }));
    for k in 1..=10 {
        let pose = d.step_at(Vec2::ZERO);
        let prev = d.rig.previous_pose();
        assert!(prev.center.x < pose.center.x, "k {k}: moving");
        let mid = d.rig.sample(0.5).center.x;
        assert!(
            prev.center.x < mid && mid < pose.center.x,
            "k {k}: {} < {mid} < {}",
            prev.center.x,
            pose.center.x
        );
    }
}

// ---------------------------------------------------------- immediate command ordering

/// A queued `SetBounds { Blend }` sent before an immediate `SetBounds { Cut }` applies first,
/// so the later cut's rect is the one that stays (with or without bounds blends).
#[test]
fn queued_bounds_blend_never_overrides_a_later_cut() {
    for bounds_blend in [true, false] {
        let mut d = Driver::new(whole(), view640());
        d.prefs = CameraMotionPrefs {
            bounds_blend,
            ..CameraMotionPrefs::FULL
        };
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::splat(2000.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::splat(1000.0));
        d.step_at(Vec2::splat(1000.0));
        let far = (Vec2::splat(5000.0), Vec2::splat(7000.0));
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::splat(1500.0))),
            transition: BoundsTransition::Blend { ticks: 30 },
        });
        d.cmd(CameraCommand::SetBounds {
            rect: Some(far),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::splat(6000.0));
        assert_eq!(d.rig.pose().center, Vec2::splat(6000.0));
        for _ in 0..40 {
            let pose = d.step_at(Vec2::splat(6000.0));
            assert_eq!(pose.center, Vec2::splat(6000.0), "blend {bounds_blend}");
        }
        assert_eq!(d.rig.snapshot().rect, Some(far), "blend {bounds_blend}");
    }
}

/// A `ReleaseShot` queued before an immediate `Cut`: the frame right after the cut already
/// shows the (clamped) follow when the shot exits by cut, and the next step agrees.
#[test]
fn queued_release_then_cut_shows_the_follow() {
    let mut d = Driver::new(whole(), view640());
    d.cut(Vec2::splat(5000.0));
    d.cmd(CameraCommand::PushShot(point_shot(
        1,
        Vec2::splat(5000.0),
        1,
    )));
    d.step_at(Vec2::splat(5000.0));
    d.cmd(CameraCommand::ReleaseShot(ShotId(1)));
    d.cmd(CameraCommand::SetBounds {
        rect: Some((Vec2::ZERO, Vec2::splat(2000.0))),
        transition: BoundsTransition::Cut,
    });
    d.cut(Vec2::new(100.0, 100.0));
    let follow = Vec2::new(320.0, 180.0);
    assert_eq!(
        d.rig.pose().center,
        follow,
        "the frame before the next step"
    );
    let pose = d.step_at(Vec2::new(100.0, 100.0));
    assert_eq!((pose.center, pose.shot), (follow, None));
    // An eased exit keeps its frozen position until the next step continues the ease.
    let mut d = Driver::new(whole(), view640());
    d.cut(Vec2::ZERO);
    d.cmd(CameraCommand::PushShot(Shot {
        exit: ShotMove::Ease {
            ticks: 10,
            curve: EaseCurve::Linear,
        },
        ..point_shot(1, Vec2::new(500.0, 0.0), 1)
    }));
    d.step_at(Vec2::ZERO);
    d.cmd(CameraCommand::ReleaseShot(ShotId(1)));
    d.cut(Vec2::new(-100.0, 0.0));
    assert_eq!(d.rig.pose().center, Vec2::new(500.0, 0.0));
    let pose = d.step_at(Vec2::new(-100.0, 0.0));
    assert_eq!(pose.center, Vec2::new(440.0, 0.0), "the ease continues");
}

/// A `PushShot` queued before an immediate `Cut` applies first; a shot that enters by cut is
/// shown at once, and the next step shows the same centre.
#[test]
fn queued_push_then_cut_shows_the_shot() {
    let mut d = Driver::new(whole(), view640());
    d.cut(Vec2::ZERO);
    d.step_at(Vec2::ZERO);
    let goal = Vec2::new(300.0, 40.0);
    d.cmd(CameraCommand::PushShot(point_shot(2, goal, 20)));
    d.cut(Vec2::new(-700.0, 0.0));
    assert_eq!(
        d.rig.snapshot().pending,
        0,
        "the push applied before the cut"
    );
    assert_eq!(d.rig.pose().center, goal);
    let pose = d.step_at(Vec2::new(-700.0, 0.0));
    assert_eq!((pose.center, pose.shot), (goal, Some(ShotId(2))));
    // Commands that depend on the step tick (here a kick) still wait for the step.
    d.cmd(CameraCommand::Kick(KickEvent {
        preset: KickPreset {
            x: vec![2],
            y: vec![],
            hold_ticks: 2,
        },
        mirror_x: false,
    }));
    d.cut(Vec2::new(-700.0, 0.0));
    assert_eq!(d.rig.snapshot().pending, 1);
}

/// A shot command applied just before an immediate command that is not a cut itself (a
/// `SetView`, or a `SetBounds { Cut }` that keeps the rect) shows where the shot's cut lands.
/// That move is a cut too: the history is reset and no sample pans across it, both on the
/// frame of the command and after the next step, under `interpolated_lock` and under Spring +
/// interpolate.
#[test]
fn early_shot_cut_is_not_interpolated() {
    let rect = Some((Vec2::splat(-4000.0), Vec2::splat(4000.0)));
    let goal = Vec2::new(1000.0, 0.0);
    for cfg in [CameraRigConfig::interpolated_lock(), spring_interp()] {
        for via_bounds in [false, true] {
            let label = format!("{:?}, via bounds {via_bounds}", cfg.follow.mode);
            let immediate = |d: &mut Driver| {
                if via_bounds {
                    d.cmd(CameraCommand::SetBounds {
                        rect,
                        transition: BoundsTransition::Cut,
                    });
                } else {
                    let v = d.view;
                    d.cmd(CameraCommand::SetView(v));
                }
            };
            let mut d = Driver::new(cfg.clone(), view640());
            d.cmd(CameraCommand::SetBounds {
                rect,
                transition: BoundsTransition::Cut,
            });
            d.cut(Vec2::ZERO);
            for _ in 0..3 {
                d.step_at(Vec2::ZERO);
            }
            d.cmd(CameraCommand::PushShot(point_shot(1, goal, 1)));
            immediate(&mut d);
            assert_eq!(
                d.rig.snapshot().pending,
                0,
                "{label}: the push applied early"
            );
            assert_cut_to(&d, goal, &format!("{label}: push"));
            let pose = d.step_at(Vec2::ZERO);
            assert_eq!(pose.shot, Some(ShotId(1)), "{label}");
            assert_cut_to(&d, goal, &format!("{label}: push, next step"));
            d.step_at(Vec2::ZERO);
            d.cmd(CameraCommand::ReleaseShot(ShotId(1)));
            immediate(&mut d);
            assert_eq!(
                d.rig.snapshot().pending,
                0,
                "{label}: the release applied early"
            );
            assert_cut_to(&d, Vec2::ZERO, &format!("{label}: release"));
            let pose = d.step_at(Vec2::ZERO);
            assert_eq!(pose.shot, None, "{label}");
            assert_cut_to(&d, Vec2::ZERO, &format!("{label}: release, next step"));
        }
    }
}

/// A shot that enters by cut at the centre already shown does not move it, so the history of a
/// moving camera is kept: the frame keeps interpolating the last step's motion.
#[test]
fn early_shot_cut_in_place_keeps_the_history() {
    let mut d = Driver::new(spring_interp(), view640());
    d.cut(Vec2::ZERO);
    d.step_at(Vec2::new(200.0, 0.0));
    let before = (d.rig.previous_pose(), d.rig.pose());
    assert_ne!(before.0.center, before.1.center, "the spring is moving");
    let here = d.rig.snapshot().unquantized_center;
    d.cmd(CameraCommand::PushShot(point_shot(1, here, 1)));
    let v = d.view;
    d.cmd(CameraCommand::SetView(v));
    assert_eq!(d.rig.snapshot().pending, 0, "the push applied early");
    assert_eq!(d.rig.active_shot(), Some(ShotId(1)));
    assert_eq!(d.rig.previous_pose(), before.0, "history kept");
    assert_eq!(
        d.rig.pose().center,
        before.1.center,
        "the centre did not move"
    );
    let mid = d.rig.sample(0.5).center.x;
    assert!(
        before.0.center.x < mid && mid < before.1.center.x,
        "still interpolating: {} < {mid} < {}",
        before.0.center.x,
        before.1.center.x
    );
}

/// A rig that has never stepped has no motion preferences yet. Shot commands and bounds blends
/// queued before its first step therefore wait for that step, even when an immediate command
/// arrives first, and are judged with the step's preferences: a reduced-motion player never
/// sees a `Drop` shot or a bounds blend. With full motion the same commands still apply.
#[test]
fn never_stepped_rig_waits_for_its_preferences() {
    let player = Vec2::new(100.0, 100.0);
    let drop_shot = Shot {
        reduced: ShotReduced::Drop,
        ..point_shot(1, Vec2::new(1000.0, 0.0), 1)
    };
    for prefs in [CameraMotionPrefs::REDUCED, CameraMotionPrefs::FULL] {
        for cut in [true, false] {
            let label = format!("sweeps {}, cut {cut}", prefs.sweeps);
            let mut d = Driver::new(whole(), view640());
            d.prefs = prefs;
            d.cmd(CameraCommand::PushShot(drop_shot));
            if cut {
                d.cut(player);
            } else {
                let v = d.view;
                d.cmd(CameraCommand::SetView(v));
            }
            assert_eq!(d.rig.snapshot().pending, 1, "{label}: waits for the step");
            assert_eq!(d.rig.active_shot(), None, "{label}");
            for k in 0..5 {
                let pose = d.step_at(player);
                if prefs.sweeps {
                    assert_eq!(pose.shot, Some(ShotId(1)), "{label}, step {k}");
                } else {
                    assert_eq!(
                        (pose.center, pose.shot),
                        (player, None),
                        "{label}, step {k}"
                    );
                }
            }
        }
    }
    // A bounds blend queued before the first step, then a `Cut`: reduced motion applies the
    // new rect at once on the first step; full motion blends toward it.
    let a = (Vec2::ZERO, Vec2::splat(2000.0));
    let b = (Vec2::splat(500.0), Vec2::splat(1500.0));
    let p = Vec2::splat(300.0);
    for prefs in [CameraMotionPrefs::REDUCED, CameraMotionPrefs::FULL] {
        let mut d = Driver::new(whole(), view640());
        d.prefs = prefs;
        d.cmd(CameraCommand::SetBounds {
            rect: Some(a),
            transition: BoundsTransition::Cut,
        });
        d.cmd(CameraCommand::SetBounds {
            rect: Some(b),
            transition: BoundsTransition::Blend { ticks: 30 },
        });
        d.cut(p);
        assert_eq!(d.rig.snapshot().rect, Some(a), "the blend waits");
        assert_eq!(d.rig.pose().center, Vec2::new(320.0, 300.0));
        let pose = d.step_at(p);
        let b_clamp = Vec2::new(820.0, 680.0);
        if prefs.bounds_blend {
            assert!(pose.center.x < b_clamp.x, "blending: {:?}", pose.center);
            for _ in 0..40 {
                d.step_at(p);
            }
            assert_eq!(d.rig.pose().center, b_clamp, "the blend ends on b");
        } else {
            assert_eq!(pose.center, b_clamp, "reduced motion: a cut to b");
        }
        assert_eq!(d.rig.snapshot().rect, Some(b));
    }
}

/// Before the first step, a due immediate `SetBounds { Cut }` replaces an earlier queued
/// `SetBounds { Blend }`: the blend is removed, so the later cut's rect stays.
#[test]
fn never_stepped_bounds_cut_replaces_a_queued_blend() {
    let a = (Vec2::ZERO, Vec2::splat(2000.0));
    let b = (Vec2::splat(500.0), Vec2::splat(1500.0));
    let c = (Vec2::splat(-2000.0), Vec2::splat(2000.0));
    let p = Vec2::splat(300.0);
    for prefs in [CameraMotionPrefs::FULL, CameraMotionPrefs::REDUCED] {
        let mut d = Driver::new(whole(), view640());
        d.prefs = prefs;
        d.cmd(CameraCommand::SetBounds {
            rect: Some(a),
            transition: BoundsTransition::Cut,
        });
        d.cmd(CameraCommand::SetBounds {
            rect: Some(b),
            transition: BoundsTransition::Blend { ticks: 30 },
        });
        d.cmd(CameraCommand::PushShot(point_shot(
            1,
            Vec2::new(900.0, 0.0),
            1,
        )));
        d.cmd(CameraCommand::SetBounds {
            rect: Some(c),
            transition: BoundsTransition::Cut,
        });
        d.cut(p);
        assert_eq!(d.rig.snapshot().pending, 1, "only the push is left");
        assert_eq!(d.rig.snapshot().rect, Some(c));
        d.cmd(CameraCommand::ReleaseShot(ShotId(1)));
        for _ in 0..40 {
            let pose = d.step_at(p);
            assert_eq!(pose.center, p, "sweeps {}", prefs.sweeps);
        }
        assert_eq!(d.rig.snapshot().rect, Some(c));
    }
}
