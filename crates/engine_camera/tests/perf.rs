//! Budget: no per-tick allocation (capacity fingerprint, every target) and at most 10 µs per
//! step with 8 targets, 4 shake sources and 4 stacked shots (timing native only).

use engine_camera::{
    BoundsTransition, CameraCommand, CameraMotionPrefs, CameraRig, CameraRigConfig, CameraTarget,
    FocusMode, FollowConfig, FollowMode, KickEvent, KickPreset, RigInput, RumbleEvent,
    RumblePreset, ShakeConfig, Shot, ShotFocus, ShotHold, ShotId, ShotMove, StampedCommand,
    ViewInfo,
};
use glam::{IVec2, UVec2, Vec2, Vec3};

struct Bench {
    rig: CameraRig,
    tick: u64,
    view: ViewInfo,
}

impl Bench {
    fn new() -> Self {
        let cfg = CameraRigConfig {
            focus: FocusMode::Blend {
                keep_primary_inside: Some(0.6),
            },
            follow: FollowConfig {
                mode: FollowMode::Spring { omega: 10.0 },
                dead_zone: Vec2::new(4.0, 3.0),
                max_speed: Some(800.0),
                offset: Vec2::new(0.0, -16.0),
            },
            shake: ShakeConfig {
                cap_px: IVec2::splat(6),
                max_starts_per_s: 8,
                ..ShakeConfig::default()
            },
            ..CameraRigConfig::default()
        };
        let mut rig = CameraRig::new(cfg);
        rig.enable_trace(1024);
        rig.command(StampedCommand::now(CameraCommand::SetBounds {
            rect: Some((Vec2::new(-4000.0, -4000.0), Vec2::new(4000.0, 4000.0))),
            transition: BoundsTransition::Cut,
        }));
        for i in 0..4u32 {
            rig.command(StampedCommand::now(CameraCommand::PushShot(Shot {
                id: ShotId(i + 1),
                focus: ShotFocus::Target(i as u16),
                enter: ShotMove::Spring {
                    omega: 6.0 + i as f32,
                },
                hold: ShotHold::UntilReleased,
                priority: i as u8,
                ..Shot::default()
            })));
        }
        Self {
            rig,
            tick: 0,
            view: ViewInfo {
                logical_size: UVec2::new(640, 360),
                scale: 2,
                scene_density: 1,
                camera_zoom: 1,
                texel_upscale: Some(2),
                fractional: false,
                crop: None,
            },
        }
    }

    fn step(&mut self) {
        self.tick += 1;
        if self.tick.is_multiple_of(8) {
            self.rig
                .command(StampedCommand::now(CameraCommand::Kick(KickEvent {
                    preset: KickPreset {
                        x: vec![3, -2, 2, -1, 1, -1, 1, 0, 1, -1, 1, 0, 1, 0, -1, 0],
                        y: vec![1, -1, 1, 0],
                        hold_ticks: 2,
                    },
                    mirror_x: self.tick.is_multiple_of(16),
                })));
        }
        if self.tick.is_multiple_of(40) {
            self.rig
                .command(StampedCommand::now(CameraCommand::Rumble(RumbleEvent {
                    preset: RumblePreset::default(),
                    trauma: 1.0,
                    seed: self.tick,
                })));
        }
        let mut targets = [CameraTarget::default(); 8];
        for (i, tg) in targets.iter_mut().enumerate() {
            let k = i as f32;
            let phase = (self.tick % 4096) as f32 * 0.25;
            tg.position = Vec3::new(100.0 * k + phase, 50.0 * k - phase * 0.5, k);
            tg.weight = 1.0 + k;
            tg.velocity_hint = Some(Vec2::new(0.25, -0.125));
            tg.step_started = self.tick.is_multiple_of(16);
        }
        self.rig.step(&RigInput {
            tick: self.tick,
            targets: &targets,
            view: self.view,
            prefs: CameraMotionPrefs::FULL,
        });
    }
}

#[test]
fn step_budget_and_no_growth() {
    let mut b = Bench::new();
    for _ in 0..2000 {
        b.step();
    }
    let s = b.rig.snapshot();
    assert_eq!(s.shots, 4);
    assert!(s.shake_sources >= 3, "{}", s.shake_sources);
    let fingerprint = b.rig.capacity_fingerprint();
    for i in 0..20_000 {
        b.step();
        if i % 1000 == 0 {
            assert_eq!(b.rig.capacity_fingerprint(), fingerprint, "step {i}");
        }
    }
    assert_eq!(b.rig.capacity_fingerprint(), fingerprint);
    assert_eq!(b.rig.trace().map(|t| t.len()), Some(1024));

    #[cfg(not(target_os = "wasi"))]
    {
        let mut best = f64::INFINITY;
        for _ in 0..5 {
            let start = std::time::Instant::now();
            for _ in 0..4000 {
                b.step();
            }
            let per_step = start.elapsed().as_secs_f64() * 1.0e6 / 4000.0;
            best = best.min(per_step);
        }
        eprintln!("engine_camera step: {best:.3} µs (best of 5 × 4000)");
        assert!(best <= 10.0, "{best} µs per step");
    }
}
