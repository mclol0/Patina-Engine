//! Deterministic generator of the `synthetic_grid_walk` replay stream (generic numbers only):
//! 32 px grid steps at 2 and 4 px/tick with 1-2 tick gaps and turns, a stop longer than the gap
//! hold, a resize to an odd view, bounds cut and blend, three kicks and a rumble, a shot, a cut,
//! a `Configure` that turns the lead on, and a reduced-motion segment.

use engine_camera::{
    BoundsTransition, CameraCommand, CameraMotionPrefs, CameraRigConfig, CameraTarget, Engage,
    FollowConfig, KickEvent, KickPreset, LookaheadConfig, RecordedRig, ReplayLog, RigInput,
    RumbleEvent, RumblePreset, Shot, ShotFocus, ShotHold, ShotId, ShotMove, StampedCommand,
    StopPolicy, ViewInfo,
};
use glam::{UVec2, Vec2, Vec3};

fn base_config() -> CameraRigConfig {
    CameraRigConfig {
        follow: FollowConfig {
            offset: Vec2::new(0.0, -16.0),
            ..FollowConfig::default()
        },
        ..CameraRigConfig::default()
    }
}

fn lead_config() -> CameraRigConfig {
    CameraRigConfig {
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
                release_after_ticks: 60,
            },
        },
        ..base_config()
    }
}

fn view(w: u32, h: u32) -> ViewInfo {
    ViewInfo {
        logical_size: UVec2::new(w, h),
        scale: 2,
        scene_density: 2,
        camera_zoom: 1,
        texel_upscale: Some(1),
        fractional: false,
        crop: None,
    }
}

struct Gen {
    rig: RecordedRig,
    tick: u64,
    pos: Vec2,
    view: ViewInfo,
    prefs: CameraMotionPrefs,
}

impl Gen {
    fn step(&mut self, hint: Option<Vec2>, started: bool) {
        self.tick += 1;
        let t = [CameraTarget {
            position: self.pos.extend(0.0),
            screen: None,
            weight: 1.0,
            velocity_hint: hint,
            step_started: started,
        }];
        self.rig.step(&RigInput {
            tick: self.tick,
            targets: &t,
            view: self.view,
            prefs: self.prefs,
        });
        self.events_at(self.tick);
    }

    fn grid_step(&mut self, dir: Vec2, speed: f32) {
        let ticks = (32.0 / speed) as u32;
        for i in 0..ticks {
            self.pos += dir * speed;
            self.step(Some(dir * speed), i == 0);
        }
    }

    fn idle(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.step(None, false);
        }
    }

    fn cmd(&mut self, c: CameraCommand) {
        self.rig.command(StampedCommand::now(c));
    }

    /// Commands issued after the step of `tick`.
    fn events_at(&mut self, tick: u64) {
        let kick = |x: &[i8], y: &[i8], mirror_x| {
            CameraCommand::Kick(KickEvent {
                preset: KickPreset {
                    x: x.to_vec(),
                    y: y.to_vec(),
                    hold_ticks: 2,
                },
                mirror_x,
            })
        };
        match tick {
            40 => self.cmd(kick(&[1, 0, -1, 0], &[], false)),
            44 => self.cmd(kick(&[2, -1, 1, 0], &[], true)),
            90 => {
                self.view = view(683, 384);
                let v = self.view;
                self.cmd(CameraCommand::SetView(v));
            }
            120 => self.cmd(CameraCommand::SetBounds {
                rect: Some((Vec2::new(-64.0, -64.0), Vec2::new(1024.0, 768.0))),
                transition: BoundsTransition::Blend { ticks: 30 },
            }),
            170 => self.cmd(kick(&[4, -3, 2, -1, 1, 0], &[1, 0, -1, 0], false)),
            200 => self.cmd(CameraCommand::Rumble(RumbleEvent {
                preset: RumblePreset {
                    max_offset_px: Vec2::new(2.0, 2.0),
                    decay_per_tick: 0.0625,
                    bias: Vec2::new(0.5, 1.0),
                    step_ticks: 4,
                    exponent: 1,
                },
                trauma: 1.0,
                seed: 7,
            })),
            230 => self.cmd(CameraCommand::PushShot(Shot {
                id: ShotId(1),
                focus: ShotFocus::Point(Vec3::new(400.0, 300.0, 0.0)),
                enter: ShotMove::Ease {
                    ticks: 16,
                    curve: engine_camera::EaseCurve::SmoothStep,
                },
                hold: ShotHold::UntilReleased,
                exit: ShotMove::Ease {
                    ticks: 16,
                    curve: engine_camera::EaseCurve::Linear,
                },
                priority: 1,
                ..Shot::default()
            })),
            290 => self.cmd(CameraCommand::ReleaseShot(ShotId(1))),
            320 => {
                self.pos = Vec2::new(256.0, 192.0);
                self.cmd(CameraCommand::Cut {
                    focus: self.pos.extend(0.0),
                });
            }
            330 => self.cmd(CameraCommand::Configure(Box::new(lead_config()))),
            500 => self.prefs = CameraMotionPrefs::REDUCED,
            540 => self.prefs = CameraMotionPrefs::FULL,
            _ => {}
        }
    }
}

/// The recorded log and the live trace text.
pub fn synthetic_grid_walk() -> (ReplayLog, String) {
    let mut g = Gen {
        rig: RecordedRig::new(base_config()),
        tick: 0,
        pos: Vec2::new(320.0, 240.0),
        view: view(640, 360),
        prefs: CameraMotionPrefs::FULL,
    };
    g.rig.enable_trace(1000);
    g.cmd(CameraCommand::SetView(g.view));
    g.cmd(CameraCommand::SetBounds {
        rect: Some((Vec2::ZERO, Vec2::new(1280.0, 960.0))),
        transition: BoundsTransition::Cut,
    });
    let p = g.pos;
    g.cmd(CameraCommand::Cut {
        focus: p.extend(0.0),
    });
    // Walk: 2 px/tick steps with 1-2 tick gaps and turns.
    let walk: [(Vec2, u32); 8] = [
        (Vec2::X, 3),
        (Vec2::Y, 2),
        (Vec2::X, 2),
        (Vec2::NEG_Y, 3),
        (Vec2::NEG_X, 2),
        (Vec2::Y, 4),
        (Vec2::X, 1),
        (Vec2::NEG_X, 2),
    ];
    let mut gap = 1;
    for (dir, steps) in walk {
        for _ in 0..steps {
            g.grid_step(dir, 2.0);
            g.idle(gap);
            gap = 3 - gap;
        }
    }
    g.idle(60 + 330u64.saturating_sub(g.tick) as u32);
    // Run: 4 px/tick steps (8 ticks) with 1-2 tick gaps, a turn, a stop, more steps.
    let run: [(Vec2, u32); 4] = [
        (Vec2::X, 5),
        (Vec2::Y, 3),
        (Vec2::NEG_X, 4),
        (Vec2::NEG_Y, 2),
    ];
    for (dir, steps) in run {
        for _ in 0..steps {
            g.grid_step(dir, 4.0);
            g.idle(gap);
            gap = 3 - gap;
        }
    }
    g.idle(40);
    for _ in 0..3 {
        g.grid_step(Vec2::X, 4.0);
        g.idle(1);
    }
    let left = 600u64.saturating_sub(g.tick) as u32;
    g.idle(left);
    let trace = g.rig.rig().trace().expect("trace").to_text();
    (g.rig.into_log(), trace)
}

/// The JSONL form: the header, then one event per line (LF, trailing newline).
pub fn to_jsonl(log: &ReplayLog) -> String {
    let mut s = serde_json::to_string(&log.header).expect("header json");
    s.push('\n');
    for e in &log.events {
        s.push_str(&serde_json::to_string(e).expect("event json"));
        s.push('\n');
    }
    s
}

/// Parses the JSONL form.
pub fn from_jsonl(text: &str) -> ReplayLog {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let header = serde_json::from_str(lines.next().expect("header line")).expect("header");
    let events = lines
        .map(|l| serde_json::from_str(l).expect("event line"))
        .collect();
    ReplayLog { header, events }
}
