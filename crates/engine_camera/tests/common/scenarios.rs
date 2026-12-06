//! Scenario builders for the checked-in expected traces (`tests/fixtures/traces/*.trace`).
//! Generic numbers only. Each returns the trace text.

use engine_camera::{
    BoundsConfig, BoundsExtents, BoundsTransition, CameraCommand, CameraMotionPrefs,
    CameraRigConfig, CameraTarget, EaseCurve, Engage, FollowConfig, FollowMode, KickEvent,
    KickPreset, LookaheadConfig, MovingQuantize, QuantizeConfig, RecordedRig, ReplayLog, RigInput,
    RumbleEvent, RumblePreset, ShakeConfig, ShakeLevel, Shot, ShotFocus, ShotHold, ShotId,
    ShotMove, ShotReduced, StampedCommand, StopPolicy, ViewCrop, ViewInfo, ZoomConfig, ZoomMode,
    ZoomRequest, ZoomStop,
};
use glam::{IVec2, UVec2, Vec2, Vec3};

use super::{Driver, Mover, target, view};

fn finish(d: &Driver) -> String {
    d.rig.trace().expect("trace enabled").to_text()
}

/// Spring with dead zone, speed cap and soft band; a grid walk with pauses and turns.
pub fn follow_spring_walk() -> String {
    let cfg = CameraRigConfig {
        follow: FollowConfig {
            mode: FollowMode::Spring { omega: 10.0 },
            dead_zone: Vec2::new(6.0, 4.0),
            max_speed: Some(400.0),
            offset: Vec2::new(0.0, -16.0),
        },
        bounds: BoundsConfig {
            soft_band_px: 8.0,
            extents: BoundsExtents::Exact,
        },
        ..CameraRigConfig::default()
    };
    let mut d = Driver::new(cfg, view(640, 360, 2, 1));
    d.rig.enable_trace(400);
    d.cmd(CameraCommand::SetBounds {
        rect: Some((Vec2::ZERO, Vec2::new(1600.0, 1200.0))),
        transition: BoundsTransition::Cut,
    });
    let mut m = Mover {
        pos: Vec2::new(340.0, 200.0),
    };
    d.cut(m.pos);
    let plan: [(Vec2, u32, u32); 10] = [
        (Vec2::X, 4, 1),
        (Vec2::Y, 3, 2),
        (Vec2::NEG_X, 2, 1),
        (Vec2::X, 6, 0),
        (Vec2::NEG_Y, 5, 2),
        (Vec2::NEG_X, 4, 1),
        (Vec2::Y, 2, 30),
        (Vec2::X, 3, 2),
        (Vec2::NEG_X, 10, 0),
        (Vec2::NEG_Y, 6, 1),
    ];
    for (dir, steps, gap) in plan {
        for _ in 0..steps {
            for t in m.step_ticks(dir, 2.0, 16) {
                d.step(&[t]);
            }
            for t in m.idle(gap) {
                d.step(&[t]);
            }
        }
    }
    for t in m.idle(60) {
        d.step(&[t]);
    }
    finish(&d)
}

/// Lock with an engaged lead on chained 4 px/tick steps, a reversal, a stop and the hold.
pub fn lookahead_grid_run() -> String {
    let cfg = CameraRigConfig {
        follow: FollowConfig {
            offset: Vec2::new(0.0, -16.0),
            ..FollowConfig::default()
        },
        lookahead: LookaheadConfig {
            enabled: true,
            lead_ticks: 12.0,
            max_lead: Vec2::new(48.0, 28.0),
            engage: Engage::Steps {
                count: 2,
                window_ticks: 8,
            },
            gap_hold_ticks: 30,
            max_slew: 1.0,
            omega: 8.0,
            stop: StopPolicy::Hold {
                release_after_ticks: 120,
            },
        },
        quantize: QuantizeConfig {
            rest_quantum_px: Some(1.0),
            moving: MovingQuantize::WholePx,
        },
        ..CameraRigConfig::default()
    };
    let mut d = Driver::new(cfg, view(683, 384, 2, 2));
    d.rig.enable_trace(600);
    let mut m = Mover {
        pos: Vec2::new(1000.0, 1000.0),
    };
    d.cut(m.pos);
    let plan: [(Vec2, u32, u32); 6] = [
        (Vec2::X, 8, 2),
        (Vec2::Y, 4, 1),
        (Vec2::NEG_X, 6, 2),
        (Vec2::NEG_X, 2, 40),
        (Vec2::X, 1, 3),
        (Vec2::NEG_Y, 5, 1),
    ];
    for (dir, steps, gap) in plan {
        for _ in 0..steps {
            for t in m.step_ticks(dir, 4.0, 8) {
                d.step(&[t]);
            }
            for t in m.idle(gap) {
                d.step(&[t]);
            }
        }
    }
    for t in m.idle(200) {
        d.step(&[t]);
    }
    finish(&d)
}

fn kick(x: &[i8], y: &[i8], mirror_x: bool) -> CameraCommand {
    CameraCommand::Kick(KickEvent {
        preset: KickPreset {
            x: x.to_vec(),
            y: y.to_vec(),
            hold_ticks: 2,
        },
        mirror_x,
    })
}

/// Kicks, mirrored kicks, a rumble, the Low level, the rate limit and the room clamp with
/// overrun on a stage exactly the size of the view.
pub fn shake_catalogue() -> String {
    let cfg = CameraRigConfig {
        shake: ShakeConfig {
            quantum_px: 1.0,
            cap_px: IVec2::splat(4),
            overrun_px: IVec2::splat(4),
            max_starts_per_s: 3,
        },
        quantize: QuantizeConfig {
            rest_quantum_px: Some(1.0),
            moving: MovingQuantize::WholePx,
        },
        ..CameraRigConfig::default()
    };
    let mut d = Driver::new(cfg, view(640, 360, 2, 2));
    d.rig.enable_trace(400);
    let stage = Vec2::new(1000.0, 2000.0);
    d.cmd(CameraCommand::SetBounds {
        rect: Some((stage, stage + Vec2::new(640.0, 360.0))),
        transition: BoundsTransition::Cut,
    });
    let p = stage + Vec2::new(320.0, 180.0);
    d.cut(p);
    let story = RumblePreset {
        max_offset_px: Vec2::new(2.0, 2.0),
        decay_per_tick: 1.0 / 18.0,
        bias: Vec2::new(0.3, 1.0),
        step_ticks: 5,
        exponent: 1,
    };
    for tick in 1..=330u32 {
        match tick {
            5 => d.cmd(kick(&[1, 0, -1, 0], &[], false)),
            40 => d.cmd(kick(&[2, -1, 1, 0], &[], false)),
            75 => d.cmd(kick(&[4, -3, 2, -1, 1, 0], &[1, 0, -1, 0], false)),
            110 => d.cmd(kick(&[4, -3, 2, -1, 1, 0], &[1, 0, -1, 0], true)),
            145 => d.cmd(kick(&[], &[1, 0], false)),
            180 => d.cmd(kick(&[2, -2, 1, -1, 0], &[], false)),
            215 => d.cmd(CameraCommand::Rumble(RumbleEvent {
                preset: story,
                trauma: 1.0,
                seed: 7,
            })),
            250 => {
                d.prefs = CameraMotionPrefs {
                    shake: ShakeLevel::Low,
                    ..CameraMotionPrefs::FULL
                };
                d.cmd(kick(&[4, -3, 2, -1, 1, 0], &[1, 0, -1, 0], false));
            }
            270 => {
                d.prefs = CameraMotionPrefs::FULL;
                for k in 0..5i8 {
                    d.cmd(kick(&[k + 1, -k, 1, 0], &[], k % 2 == 1));
                }
            }
            300 => d.prefs = CameraMotionPrefs::REDUCED,
            _ => {}
        }
        d.step(&[target(p, None, false)]);
    }
    finish(&d)
}

/// Spring with bounds blends at odd view sizes (D 2), a resize and a cut.
pub fn bounds_blend_odd_view() -> String {
    let cfg = CameraRigConfig {
        follow: FollowConfig {
            mode: FollowMode::Spring { omega: 12.0 },
            max_speed: Some(600.0),
            ..FollowConfig::default()
        },
        ..CameraRigConfig::default()
    };
    let mut d = Driver::new(cfg, view(683, 384, 2, 2));
    d.rig.enable_trace(400);
    d.cmd(CameraCommand::SetBounds {
        rect: Some((Vec2::ZERO, Vec2::new(1200.0, 800.0))),
        transition: BoundsTransition::Cut,
    });
    let mut p = Vec2::new(1150.0, 760.0);
    d.cut(p);
    for tick in 1..=320u32 {
        match tick {
            20 => d.cmd(CameraCommand::SetBounds {
                rect: Some((Vec2::new(-200.0, -100.0), Vec2::new(1500.0, 900.0))),
                transition: BoundsTransition::Blend { ticks: 30 },
            }),
            90 => d.view = view(641, 361, 2, 2),
            120 => d.cmd(CameraCommand::SetBounds {
                rect: Some((Vec2::new(100.0, 50.0), Vec2::new(700.0, 400.0))),
                transition: BoundsTransition::Blend { ticks: 45 },
            }),
            200 => d.cut(Vec2::new(-50.0, -40.0)),
            230 => d.cmd(CameraCommand::SetBounds {
                rect: Some((Vec2::new(-300.0, -300.0), Vec2::new(2000.0, 1500.0))),
                transition: BoundsTransition::Cut,
            }),
            _ => {}
        }
        if tick < 200 {
            p += Vec2::new(-3.0, -1.5);
        } else {
            p = Vec2::new(-50.0, -40.0) + Vec2::new((tick - 200) as f32 * 2.5, 0.0);
        }
        d.step(&[target(p, None, false)]);
    }
    finish(&d)
}

/// A priority stack of shots: ease, spring, a held point, a target shot, bypass and cuts.
pub fn shots_stack() -> String {
    let cfg = CameraRigConfig {
        follow: FollowConfig {
            offset: Vec2::new(0.0, -8.0),
            ..FollowConfig::default()
        },
        ..CameraRigConfig::default()
    };
    let mut d = Driver::new(cfg, view(640, 360, 3, 1));
    d.rig.enable_trace(400);
    d.cmd(CameraCommand::SetBounds {
        rect: Some((Vec2::ZERO, Vec2::new(2000.0, 1000.0))),
        transition: BoundsTransition::Cut,
    });
    let mut p = Vec2::new(500.0, 400.0);
    d.cut(p);
    let shot_a = Shot {
        id: ShotId(1),
        focus: ShotFocus::Point(Vec3::new(900.0, 520.0, 8.0)),
        enter: ShotMove::Ease {
            ticks: 20,
            curve: EaseCurve::SmoothStep,
        },
        exit: ShotMove::Ease {
            ticks: 12,
            curve: EaseCurve::Linear,
        },
        priority: 1,
        ..Shot::default()
    };
    let shot_b = Shot {
        id: ShotId(2),
        focus: ShotFocus::Target(0),
        offset: Vec2::new(24.0, -12.0),
        enter: ShotMove::Spring { omega: 10.0 },
        hold: ShotHold::Ticks(30),
        exit: ShotMove::Ease {
            ticks: 15,
            curve: EaseCurve::EaseOut { power: 3 },
        },
        priority: 5,
        ..Shot::default()
    };
    let shot_c = Shot {
        id: ShotId(3),
        focus: ShotFocus::Point(Vec3::new(-150.0, 1200.0, 0.0)),
        hold: ShotHold::Ticks(20),
        priority: 9,
        reduced: ShotReduced::Cut,
        bypass_bounds: true,
        ..Shot::default()
    };
    for tick in 1..=330u32 {
        match tick {
            10 => d.cmd(CameraCommand::PushShot(shot_a)),
            60 => d.cmd(CameraCommand::PushShot(shot_b)),
            170 => d.cmd(CameraCommand::ReleaseShot(ShotId(1))),
            200 => d.cmd(CameraCommand::PushShot(shot_c)),
            240 => d.cut(Vec2::new(1500.0, 700.0)),
            250 => d.cmd(CameraCommand::PushShot(Shot {
                id: ShotId(4),
                focus: ShotFocus::Blend,
                enter: ShotMove::Ease {
                    ticks: 10,
                    curve: EaseCurve::Linear,
                },
                hold: ShotHold::Ticks(15),
                exit: ShotMove::Spring { omega: 14.0 },
                offset: Vec2::new(-40.0, 0.0),
                priority: 2,
                ..Shot::default()
            })),
            _ => {}
        }
        if tick >= 240 {
            p = Vec2::new(1500.0, 700.0) + Vec2::new(0.0, (tick - 240) as f32 * 1.25);
        } else {
            p += Vec2::new(1.75, 0.5);
        }
        d.step(&[target(p, None, false)]);
    }
    finish(&d)
}

/// Integer zoom steps (C2 A), recorded with `RecordedRig` so the same session also replays
/// from its JSON lines: a view at density 1 and scale 6 (`S'` 7, 8, 9 within max ratio 1.6),
/// stepped and cut zooms by steps and by ratio, the bounds clamp against the zoomed extents
/// while the target walks to the level edge, stepped and cut resets, a view change while
/// zoomed (density 2: `S'` 8), a crop view with crop data (its zoomed view frames the part of
/// the zoomed scene the surface shows, 241 × 136 logical px at `S'` 3), and reduced motion
/// dropping the zoom.
pub fn zoom_steps_log() -> (ReplayLog, String) {
    let cfg = CameraRigConfig {
        follow: FollowConfig {
            mode: FollowMode::Spring { omega: 12.0 },
            offset: Vec2::new(0.0, -16.0),
            ..FollowConfig::default()
        },
        zoom: ZoomConfig {
            max_ratio: 1.6,
            ticks_per_step: 4,
        },
        ..CameraRigConfig::default()
    };
    let zoom = |stop, mode| CameraCommand::Zoom(ZoomRequest { stop, mode });
    let mut rig = RecordedRig::new(cfg);
    rig.enable_trace(256);
    let mut view_now = view(640, 360, 6, 1);
    rig.command(StampedCommand::now(CameraCommand::SetView(view_now)));
    rig.command(StampedCommand::now(CameraCommand::SetBounds {
        rect: Some((Vec2::ZERO, Vec2::new(1400.0, 900.0))),
        transition: BoundsTransition::Cut,
    }));
    let mut pos = Vec2::new(700.0, 450.0);
    rig.command(StampedCommand::now(CameraCommand::Cut {
        focus: pos.extend(0.0),
    }));
    let mut prefs = CameraMotionPrefs::FULL;
    for tick in 1..=200u64 {
        let command = match tick {
            5 => Some(zoom(
                ZoomStop::Steps(3),
                ZoomMode::Stepped { ticks_per_step: 4 },
            )),
            30 => Some(CameraCommand::ZoomReset {
                mode: ZoomMode::Stepped { ticks_per_step: 2 },
            }),
            45 => Some(zoom(ZoomStop::Ratio(1.5), ZoomMode::Cut)),
            70 => {
                view_now = view(640, 360, 6, 2);
                Some(CameraCommand::SetView(view_now))
            }
            90 => Some(zoom(ZoomStop::Steps(1), ZoomMode::Cut)),
            110 => {
                view_now = ViewInfo {
                    logical_size: UVec2::new(360, 201),
                    crop: Some(ViewCrop {
                        surface_size: UVec2::new(718, 400),
                        full_logical_size: UVec2::new(640, 360),
                    }),
                    ..view(640, 360, 2, 1)
                };
                Some(CameraCommand::SetView(view_now))
            }
            112 => Some(zoom(ZoomStop::Steps(1), ZoomMode::Cut)),
            140 => {
                prefs = CameraMotionPrefs::REDUCED;
                None
            }
            150 => {
                prefs = CameraMotionPrefs::FULL;
                Some(zoom(ZoomStop::Ratio(1.25), ZoomMode::Cut))
            }
            175 => Some(CameraCommand::ZoomReset {
                mode: ZoomMode::Cut,
            }),
            _ => None,
        };
        if let Some(c) = command {
            rig.command(StampedCommand::now(c));
        }
        // Walk right to the level edge and back, then down.
        if (20..80).contains(&tick) {
            pos.x += 10.0;
        } else if (120..135).contains(&tick) {
            pos.x -= 20.0;
            pos.y += 8.0;
        }
        rig.step(&RigInput {
            tick,
            targets: &[CameraTarget::at_plane(pos)],
            view: view_now,
            prefs,
        });
    }
    let trace = rig.rig().trace().expect("trace enabled").to_text();
    (rig.into_log(), trace)
}

/// The trace of [`zoom_steps_log`].
pub fn zoom_steps() -> String {
    zoom_steps_log().1
}
