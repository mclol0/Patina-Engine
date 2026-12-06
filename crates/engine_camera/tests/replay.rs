//! Replays: recorded generic streams replayed through a fresh rig reproduce their traces
//! (natively and on wasm32-wasip1), and their JSON round-trips losslessly, also for sessions
//! that fed the rig non-finite values.

mod common;

use common::{assert_fixture, scenarios, synthetic};
use engine_camera::{
    BoundsTransition, CameraCommand, CameraMotionPrefs, CameraRig, CameraRigConfig, CameraTarget,
    FollowConfig, FollowMode, QuantizeConfig, REPLAY_FORMAT, REPLAY_VERSION, RecordedRig,
    ReplayEvent, ReplayHeader, RigInput, RumbleEvent, RumblePreset, ShakeConfig, Shot, ShotFocus,
    ShotId, ShotMove, StampedCommand, ViewInfo, ZoomConfig, ZoomMode, ZoomRequest, ZoomStop,
    replay,
};
use glam::{UVec2, Vec2, Vec3};

/// `(name, stream, expected trace)`: the synthetic stream, then a downstream game's recorded
/// scripted session (generic numbers only: whole-px positions, dyadic hints).
const FIXTURES: [(&str, &str, &str); 2] = [
    (
        "replay/synthetic_grid_walk",
        include_str!("fixtures/replay/synthetic_grid_walk.jsonl"),
        include_str!("fixtures/replay/synthetic_grid_walk.trace"),
    ),
    (
        "replay/recorded_grid_session_01",
        include_str!("fixtures/replay/recorded_grid_session_01.jsonl"),
        include_str!("fixtures/replay/recorded_grid_session_01.trace"),
    ),
];

/// The zoom scenario (`traces/zoom_steps.trace`, non-zero zoom rows) replays from its own JSON
/// lines, natively and on wasm32-wasip1: the stream round-trips (including a view with crop
/// data, `ViewInfo::crop`, the only field written when set), and the replay equals the live
/// trace and the fixture.
#[test]
fn zoom_scenario_replays_through_json_lines() {
    let (log, live) = scenarios::zoom_steps_log();
    let jsonl = synthetic::to_jsonl(&log);
    assert!(jsonl.matches("full_logical_size").count() > 1);
    let back = synthetic::from_jsonl(&jsonl);
    assert_eq!(synthetic::to_jsonl(&back), jsonl);
    let replayed = back.replay().to_text();
    assert_eq!(replayed, live);
    assert_eq!(replay(&back.header.config, &back.events).to_text(), live);
    assert_fixture(
        "traces/zoom_steps.trace",
        include_str!("fixtures/traces/zoom_steps.trace"),
        &replayed,
    );
    let zooms: Vec<u32> = replayed
        .lines()
        .skip(2)
        .map(|l| {
            l.split(' ')
                .nth(5)
                .expect("zoom column")
                .parse()
                .expect("zoom")
        })
        .collect();
    assert_eq!(zooms.len(), 200);
    for s in 1..=3 {
        assert!(zooms.contains(&s), "zoom steps {s} are traced");
    }
    assert!(zooms.iter().filter(|&&s| s > 0).count() > 60, "{zooms:?}");
}

#[test]
fn replay_fixtures_match_traces() {
    for (name, stream, trace) in FIXTURES {
        let log = synthetic::from_jsonl(stream);
        assert!(log.header.is_supported(), "{name}");
        assert_eq!(log.header.format, REPLAY_FORMAT);
        assert_eq!(log.header.version, REPLAY_VERSION);
        assert!(log.step_count() > 0);
        for e in &log.events {
            if let ReplayEvent::Step(r) = e {
                for t in &r.targets {
                    assert_eq!(t.position, t.position.round(), "{name}: whole px positions");
                }
            }
        }
        let got = log.replay().to_text();
        assert_fixture(&format!("{name}.trace"), trace, &got);
        assert_eq!(
            replay(&log.header.config, &log.events).to_text(),
            got,
            "{name}"
        );
    }
}

#[test]
fn synthetic_stream_matches_fixture() {
    let (log, live) = synthetic::synthetic_grid_walk();
    let jsonl = synthetic::to_jsonl(&log);
    assert_fixture("replay/synthetic_grid_walk.jsonl", FIXTURES[0].1, &jsonl);
    // The live trace of the recorded rig equals a replay of its own log.
    assert_eq!(log.replay().to_text(), live);
    assert!(
        (550..=700).contains(&log.step_count()),
        "{}",
        log.step_count()
    );
    for e in &log.events {
        if let ReplayEvent::Step(r) = e {
            for t in &r.targets {
                assert_eq!(t.position, t.position.round(), "whole px positions");
                if let Some(h) = t.velocity_hint {
                    let m = h.abs().max_element();
                    assert!(m == 2.0 || m == 4.0, "dyadic hints: {h:?}");
                }
            }
        }
    }
}

#[test]
fn replay_fixture_floats_round_trip() {
    for (name, stream, _) in FIXTURES {
        let mut lines = stream.lines();
        let header_line = lines.next().expect("header");
        let header: ReplayHeader = serde_json::from_str(header_line).expect("header");
        assert_eq!(
            serde_json::to_string(&header).unwrap(),
            header_line,
            "{name}"
        );
        for (i, line) in lines.enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let ev: ReplayEvent = serde_json::from_str(line).expect("event");
            assert_eq!(
                serde_json::to_string(&ev).unwrap(),
                line,
                "{name} line {}",
                i + 2
            );
        }
    }
}

/// Re-recording each fixture's calls through a `RecordedRig` gives the same log, byte for byte
/// in JSON lines, and the same trace: the canonical recording form leaves finite values alone.
#[test]
fn recording_finite_streams_is_byte_identical() {
    for (name, stream, trace) in FIXTURES {
        let log = synthetic::from_jsonl(stream);
        let mut rec = RecordedRig::new(log.header.config.clone());
        rec.enable_trace(log.step_count());
        for e in &log.events {
            match e {
                ReplayEvent::Step(r) => {
                    rec.step(&r.as_input());
                }
                ReplayEvent::Command(c) => rec.command(c.clone()),
            }
        }
        let live = rec.rig().trace().expect("trace").to_text();
        assert_eq!(live, trace.replace("\r\n", "\n"), "{name}: trace");
        let again = rec.into_log();
        assert_eq!(again, log, "{name}: log");
        assert_eq!(
            synthetic::to_jsonl(&again),
            stream.replace("\r\n", "\n"),
            "{name}: JSON lines bytes"
        );
    }
}

fn target(position: Vec3) -> CameraTarget {
    CameraTarget {
        position,
        ..CameraTarget::default()
    }
}

/// A session that fed the rig NaN and infinity (targets, hints, cuts, shots, rumbles, zoom,
/// bounds and a configuration) is saved as JSON lines, read back and replayed to the same trace
/// and the same counters.
#[test]
fn non_finite_recording_round_trips_as_json() {
    let nan = f32::NAN;
    let inf = f32::INFINITY;
    let config = CameraRigConfig {
        follow: FollowConfig {
            mode: FollowMode::Spring { omega: 9.0 },
            ..FollowConfig::default()
        },
        shake: ShakeConfig {
            max_starts_per_s: 8,
            ..ShakeConfig::default()
        },
        ..CameraRigConfig::default()
    };
    let view = ViewInfo {
        logical_size: UVec2::new(640, 360),
        scale: 2,
        scene_density: 1,
        camera_zoom: 1,
        texel_upscale: Some(2),
        fractional: false,
        crop: None,
    };
    let prefs = CameraMotionPrefs::FULL;
    let mut rec = RecordedRig::new(config.clone());
    rec.enable_trace(256);
    let now = StampedCommand::now;
    rec.command(now(CameraCommand::SetView(view)));
    rec.command(now(CameraCommand::Cut { focus: Vec3::ZERO }));
    let rumble = RumblePreset {
        max_offset_px: Vec2::new(nan, 3.0),
        decay_per_tick: inf,
        bias: Vec2::new(1.0, -inf),
        ..RumblePreset::default()
    };
    let bad_config = CameraRigConfig {
        step_secs: nan,
        follow: FollowConfig {
            mode: FollowMode::Spring { omega: nan },
            offset: Vec2::new(inf, 4.0),
            max_speed: Some(nan),
            ..FollowConfig::default()
        },
        shake: ShakeConfig {
            quantum_px: inf,
            ..ShakeConfig::default()
        },
        quantize: QuantizeConfig {
            rest_quantum_px: Some(nan),
            ..QuantizeConfig::default()
        },
        zoom: ZoomConfig {
            max_ratio: nan,
            ticks_per_step: 3,
        },
        ..config.clone()
    };
    for tick in 1..=120u64 {
        let p = Vec3::new(10.0 * (tick % 17) as f32, 3.0 * (tick % 5) as f32, 0.0);
        let targets: Vec<CameraTarget> = match tick % 6 {
            0 => vec![target(Vec3::new(nan, 0.0, 0.0))],
            1 => vec![target(Vec3::new(0.0, inf, 0.0)), target(p)],
            2 => vec![CameraTarget {
                weight: inf,
                ..target(p)
            }],
            3 => vec![CameraTarget {
                velocity_hint: Some(Vec2::new(nan, 1.0)),
                screen: Some(Vec2::new(p.x, -inf)),
                ..target(p)
            }],
            4 => vec![CameraTarget {
                velocity_hint: Some(Vec2::new(inf, 1.0)),
                step_started: true,
                ..target(p)
            }],
            _ => vec![target(p)],
        };
        rec.step(&RigInput {
            tick,
            targets: &targets,
            view,
            prefs,
        });
        match tick {
            5 => rec.command(now(CameraCommand::Cut {
                focus: Vec3::new(nan, 1.0, 0.0),
            })),
            8 => rec.command(StampedCommand::at(
                20,
                CameraCommand::Cut {
                    focus: Vec3::new(0.0, -inf, 0.0),
                },
            )),
            10 => rec.command(now(CameraCommand::PushShot(Shot {
                id: ShotId(1),
                focus: ShotFocus::Point(Vec3::new(nan, 0.0, 0.0)),
                ..Shot::default()
            }))),
            12 => rec.command(now(CameraCommand::PushShot(Shot {
                id: ShotId(2),
                focus: ShotFocus::Target(0),
                offset: Vec2::new(0.0, inf),
                ..Shot::default()
            }))),
            14 => rec.command(now(CameraCommand::PushShot(Shot {
                id: ShotId(3),
                focus: ShotFocus::Point(Vec3::new(200.0, 100.0, 0.0)),
                enter: ShotMove::Spring { omega: nan },
                exit: ShotMove::Spring { omega: inf },
                zoom: Some(ZoomRequest {
                    stop: ZoomStop::Ratio(nan),
                    mode: ZoomMode::Cut,
                }),
                ..Shot::default()
            }))),
            30 => rec.command(now(CameraCommand::ReleaseShot(ShotId(3)))),
            34 => rec.command(now(CameraCommand::Rumble(RumbleEvent {
                preset: rumble,
                trauma: 1.0,
                seed: 3,
            }))),
            36 => rec.command(now(CameraCommand::Rumble(RumbleEvent {
                preset: RumblePreset::default(),
                trauma: nan,
                seed: 4,
            }))),
            40..=44 => rec.command(now(CameraCommand::RumbleFloor {
                trauma: if tick == 42 { inf } else { 0.5 },
                preset: rumble,
            })),
            50 => rec.command(now(CameraCommand::Zoom(ZoomRequest {
                stop: ZoomStop::Ratio(inf),
                mode: ZoomMode::Cut,
            }))),
            60 => rec.command(now(CameraCommand::SetBounds {
                rect: Some((Vec2::new(nan, 0.0), Vec2::splat(500.0))),
                transition: BoundsTransition::Cut,
            })),
            62 => rec.command(now(CameraCommand::SetBounds {
                rect: Some((Vec2::ZERO, Vec2::splat(1500.0))),
                transition: BoundsTransition::Cut,
            })),
            64 => rec.command(now(CameraCommand::SetBounds {
                rect: Some((Vec2::ZERO, Vec2::new(inf, 900.0))),
                transition: BoundsTransition::Blend { ticks: 10 },
            })),
            70 => rec.command(now(CameraCommand::Configure(Box::new(bad_config.clone())))),
            _ => {}
        }
    }
    let live_trace = rec.rig().trace().expect("trace").to_text();
    let live_stats = rec.rig().stats();
    assert!(live_stats.commands_dropped >= 2, "{live_stats:?}");
    let log = rec.into_log();
    let text = synthetic::to_jsonl(&log);
    let back = synthetic::from_jsonl(&text);
    assert_eq!(back, log, "the log reads back unchanged");
    assert_eq!(synthetic::to_jsonl(&back), text);
    assert_eq!(back.replay().to_text(), live_trace, "same trace");
    // The counters agree too (`last_zoom` keeps the recorded ratio, so it is left out).
    let mut rig = CameraRig::new(back.header.config.clone());
    for e in &back.events {
        match e {
            ReplayEvent::Step(r) => {
                rig.step(&r.as_input());
            }
            ReplayEvent::Command(c) => rig.command(c.clone()),
        }
    }
    let s = rig.stats();
    assert_eq!(
        (
            s.steps,
            s.shake_starts,
            s.shake_merged,
            s.shake_dropped,
            s.commands_dropped,
            s.zooms_skipped
        ),
        (
            live_stats.steps,
            live_stats.shake_starts,
            live_stats.shake_merged,
            live_stats.shake_dropped,
            live_stats.commands_dropped,
            live_stats.zooms_skipped
        )
    );
    assert_eq!(rig.config(), &bad_config.sanitized());
    // The canonical invalid target, `(0, f32::MAX, -f32::MAX)`, survives the JSON round trip
    // exactly (and stays invalid).
    let unframeable = Vec3::new(0.0, f32::MAX, -f32::MAX);
    let canonical = back
        .events
        .iter()
        .filter_map(|e| match e {
            ReplayEvent::Step(r) => r.targets.first(),
            ReplayEvent::Command(_) => None,
        })
        .filter(|t| t.position == unframeable)
        .count();
    assert_eq!(canonical, 4 * 20, "one per invalid primary target");
    assert!(back.events.iter().all(|e| match e {
        ReplayEvent::Step(r) => r.targets.iter().all(|t| t.is_valid() || t.screen.is_none()),
        ReplayEvent::Command(_) => true,
    }));
}
