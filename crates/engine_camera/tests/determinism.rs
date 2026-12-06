//! Determinism: spring coefficients and scenario traces equal the checked-in fixtures on every
//! target (Linux, Windows, macOS and wasm32-wasip1), stable text, serde round trips, small
//! generic fixtures, and no platform maths in the sources.

mod common;

use std::fmt::Write as _;

use common::{Driver, Mover, assert_fixture, scenarios, view};
use engine_camera::num::spring_decay;
use engine_camera::{
    BoundsTransition, CameraCommand, CameraRig, CameraRigConfig, CameraTrace, Engage, FollowConfig,
    FollowMode, KickEvent, KickPreset, LookaheadConfig, RigInput, RumbleEvent, RumblePreset, Shot,
    ShotFocus, ShotHold, ShotId, ShotMove, StampedCommand,
};
use glam::{IVec2, Vec2, Vec3};

const COEFFICIENTS: &str = include_str!("fixtures/coefficients.txt");
const README: &str = include_str!("fixtures/README.md");
const REPLAY_JSONL: &str = include_str!("fixtures/replay/synthetic_grid_walk.jsonl");
const REPLAY_TRACE: &str = include_str!("fixtures/replay/synthetic_grid_walk.trace");
const RECORDED_JSONL: &str = include_str!("fixtures/replay/recorded_grid_session_01.jsonl");
const RECORDED_TRACE: &str = include_str!("fixtures/replay/recorded_grid_session_01.trace");
/// The recorded stream's length and FNV-1a 64 hash (LF line endings). Every refresh from a new
/// downstream recording (T-137 P1b decision 13) updates both, with the CHANGELOG sizes.
const RECORDED_JSONL_LEN: usize = 321_753;
const RECORDED_JSONL_FNV1A64: u64 = 0x4f3c_4d37_b55d_e34b;

type Scenario = (&'static str, &'static str, fn() -> String);

const TRACES: [Scenario; 6] = [
    (
        "traces/follow_spring_walk.trace",
        include_str!("fixtures/traces/follow_spring_walk.trace"),
        scenarios::follow_spring_walk,
    ),
    (
        "traces/lookahead_grid_run.trace",
        include_str!("fixtures/traces/lookahead_grid_run.trace"),
        scenarios::lookahead_grid_run,
    ),
    (
        "traces/shake_catalogue.trace",
        include_str!("fixtures/traces/shake_catalogue.trace"),
        scenarios::shake_catalogue,
    ),
    (
        "traces/bounds_blend_odd_view.trace",
        include_str!("fixtures/traces/bounds_blend_odd_view.trace"),
        scenarios::bounds_blend_odd_view,
    ),
    (
        "traces/shots_stack.trace",
        include_str!("fixtures/traces/shots_stack.trace"),
        scenarios::shots_stack,
    ),
    (
        "traces/zoom_steps.trace",
        include_str!("fixtures/traces/zoom_steps.trace"),
        scenarios::zoom_steps,
    ),
];

fn coefficient_text() -> String {
    let steps = [
        1.0f32 / 60.0,
        std::time::Duration::from_secs_f64(1.0 / 60.0).as_secs_f32(),
        1.0 / 30.0,
        1.0 / 120.0,
    ];
    let mut s = String::from("patina-camera-coefficients v1\n# omega_bits h_bits e_bits\n");
    for h in steps {
        for i in 1..=240u32 {
            let omega = 0.25 * i as f32;
            let e = spring_decay(omega, h);
            let _ = writeln!(
                s,
                "{:08x} {:08x} {:08x}",
                omega.to_bits(),
                h.to_bits(),
                e.to_bits()
            );
        }
    }
    s
}

#[test]
fn coefficients_bit_equal_native_wasm() {
    assert_fixture("coefficients.txt", COEFFICIENTS, &coefficient_text());
}

#[test]
fn traces_match_fixtures() {
    for (rel, expected, build) in TRACES {
        assert_fixture(rel, expected, &build());
    }
}

#[test]
fn trace_text_round_trip() {
    for (_, _, build) in TRACES {
        let text = build();
        let records = CameraTrace::parse(&text).expect("parses");
        let mut again = CameraTrace::with_capacity(records.len());
        for r in &records {
            again.push(*r);
        }
        assert_eq!(again.to_text(), text);
        assert!(text.starts_with("patina-camera-trace v1\n# tick cx256 cy256 sx sy zoom shot\n"));
        assert!(text.ends_with('\n') && !text.contains('\r'));
    }
    let shots = scenarios::shots_stack();
    assert!(shots.lines().any(|l| l.ends_with(" -")), "no shot is '-'");
    assert!(
        shots.lines().any(|l| l.ends_with(" 2")),
        "a shot id is its number"
    );
    assert!(CameraTrace::parse("nope\n").is_err());
    assert!(CameraTrace::parse("patina-camera-trace v1\n1 2 3\n").is_err());
    // CRLF is tolerated.
    let crlf = shots.replace('\n', "\r\n");
    assert_eq!(
        CameraTrace::parse(&crlf).unwrap(),
        CameraTrace::parse(&shots).unwrap()
    );
}

fn busy_config() -> CameraRigConfig {
    CameraRigConfig {
        follow: FollowConfig {
            mode: FollowMode::Spring { omega: 9.0 },
            dead_zone: Vec2::new(3.0, 2.0),
            max_speed: Some(500.0),
            offset: Vec2::new(0.0, -16.0),
        },
        lookahead: LookaheadConfig {
            enabled: true,
            max_lead: Vec2::new(40.0, 24.0),
            engage: Engage::Steps {
                count: 2,
                window_ticks: 10,
            },
            ..LookaheadConfig::default()
        },
        ..CameraRigConfig::default()
    }
}

#[test]
fn rig_serde_round_trip_continues_identically() {
    let mut d = Driver::new(busy_config(), view(683, 384, 2, 2));
    d.cmd(CameraCommand::SetBounds {
        rect: Some((Vec2::new(-500.0, -400.0), Vec2::new(2500.0, 1800.0))),
        transition: BoundsTransition::Cut,
    });
    let mut m = Mover {
        pos: Vec2::new(300.0, 200.0),
    };
    d.cut(m.pos);
    let mut inputs = Vec::new();
    for i in 0..40 {
        let dir = if i % 9 < 5 { Vec2::X } else { Vec2::Y };
        inputs.extend(m.step_ticks(dir, 4.0, 8));
        inputs.extend(m.idle((i % 3) as u32));
    }
    let (head, tail) = inputs.split_at(150);
    for t in head {
        d.step(&[*t]);
    }
    d.cmd(CameraCommand::Kick(KickEvent {
        preset: KickPreset {
            x: vec![3, -2, 1, 0, 2, -1],
            y: vec![1, -1],
            hold_ticks: 3,
        },
        mirror_x: true,
    }));
    d.cmd(CameraCommand::Rumble(RumbleEvent {
        preset: RumblePreset::default(),
        trauma: 0.9,
        seed: 42,
    }));
    d.cmd(CameraCommand::PushShot(Shot {
        id: ShotId(5),
        focus: ShotFocus::Point(Vec3::new(700.0, 300.0, 12.0)),
        enter: ShotMove::Spring { omega: 7.0 },
        hold: ShotHold::Ticks(40),
        exit: ShotMove::Spring { omega: 9.0 },
        ..Shot::default()
    }));
    d.rig.command(StampedCommand::at(
        d.tick + 60,
        CameraCommand::SetBounds {
            rect: Some((Vec2::new(0.0, 0.0), Vec2::new(1200.0, 900.0))),
            transition: BoundsTransition::Blend { ticks: 25 },
        },
    ));
    for t in &tail[..5] {
        d.step(&[*t]);
    }
    let json = serde_json::to_string(&d.rig).expect("serialize");
    let mut copy: CameraRig = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(copy.pose(), d.rig.pose());
    let mut tick = d.tick;
    for t in tail[5..].iter().cycle().take(300) {
        tick += 1;
        let input = RigInput {
            tick,
            targets: std::slice::from_ref(t),
            view: d.view,
            prefs: d.prefs,
        };
        let a = d.rig.step(&input);
        let b = copy.step(&input);
        assert_eq!(a, b, "tick {tick}");
        assert_eq!(d.rig.sample(0.5), copy.sample(0.5));
    }
    assert_eq!(d.rig.stats(), copy.stats());
}

/// A rig read back with serde sanitizes its configuration before it is used: hand-edited
/// negative shake caps and overrun no longer reach `i32::clamp` with `min > max` (a panic), and
/// a non-positive step falls back to the default.
#[test]
fn deserialized_rig_sanitizes_its_config() {
    for kick_first in [true, false] {
        let mut d = Driver::new(CameraRigConfig::default(), view(640, 360, 2, 1));
        // A level exactly the size of the view: no room, so shakes are clamped to the overrun.
        d.cmd(CameraCommand::SetBounds {
            rect: Some((Vec2::ZERO, Vec2::new(640.0, 360.0))),
            transition: BoundsTransition::Cut,
        });
        d.cut(Vec2::new(320.0, 180.0));
        d.step_at(Vec2::new(320.0, 180.0));
        let mut json = serde_json::to_value(&d.rig).expect("serialize");
        json["config"]["shake"]["cap_px"] = serde_json::json!([-1, -1]);
        json["config"]["shake"]["overrun_px"] = serde_json::json!([-3, -2]);
        json["config"]["step_secs"] = serde_json::json!(-1.0);
        let mut rig: CameraRig = serde_json::from_value(json).expect("deserialize");
        let kick = CameraCommand::Kick(KickEvent {
            preset: KickPreset {
                x: vec![3, -2, 1],
                y: vec![2],
                hold_ticks: 2,
            },
            mirror_x: false,
        });
        let input = |tick| RigInput {
            tick,
            targets: &[],
            view: d.view,
            prefs: d.prefs,
        };
        if kick_first {
            rig.command(StampedCommand::now(kick.clone()));
        } else {
            rig.step(&input(2));
        }
        let cfg = rig.config();
        assert_eq!(cfg.shake.cap_px, IVec2::ZERO);
        assert_eq!(cfg.shake.overrun_px, IVec2::ZERO);
        assert_eq!(cfg.step_secs, CameraRigConfig::default().step_secs);
        rig.command(StampedCommand::now(kick));
        for tick in 3..10 {
            let pose = rig.step(&input(tick));
            assert_eq!(pose.shake, IVec2::ZERO, "tick {tick}");
            assert_eq!(pose.center, Vec2::new(320.0, 180.0));
        }
    }
}

/// Words that may appear in the fixtures: format words, and the serde field and variant names
/// split at `_` (generic schema vocabulary only).
const SCHEMA_WORDS: &[&str] = &[
    "patina",
    "camera",
    "trace",
    "replay",
    "coefficients",
    "v",
    "tick",
    "cx",
    "cy",
    "sx",
    "sy",
    "zoom",
    "shot",
    "omega",
    "bits",
    "h",
    "e",
    "true",
    "false",
    "null",
    "format",
    "version",
    "config",
    "step",
    "secs",
    "focus",
    "follow",
    "mode",
    "dead",
    "max",
    "speed",
    "offset",
    "lookahead",
    "enabled",
    "lead",
    "ticks",
    "engage",
    "gap",
    "hold",
    "slew",
    "stop",
    "shake",
    "quantum",
    "px",
    "cap",
    "overrun",
    "starts",
    "per",
    "s",
    "bounds",
    "soft",
    "band",
    "extents",
    "quantize",
    "rest",
    "moving",
    "ratio",
    "interpolate",
    "Primary",
    "Blend",
    "keep",
    "primary",
    "inside",
    "Lock",
    "Spring",
    "Steps",
    "count",
    "window",
    "Speed",
    "min",
    "Hold",
    "release",
    "after",
    "Release",
    "delay",
    "Exact",
    "Symmetric",
    "SubPixel",
    "SceneTexel",
    "WholePx",
    "Step",
    "Command",
    "targets",
    "position",
    "screen",
    "weight",
    "velocity",
    "hint",
    "started",
    "view",
    "logical",
    "size",
    "scale",
    "scene",
    "density",
    "texel",
    "upscale",
    "fractional",
    "prefs",
    "sweeps",
    "blend",
    "Off",
    "Low",
    "Full",
    "at",
    "command",
    "Cut",
    "PushShot",
    "ReleaseShot",
    "Kick",
    "Rumble",
    "RumbleFloor",
    "trauma",
    "preset",
    "Zoom",
    "ZoomReset",
    "SetBounds",
    "rect",
    "transition",
    "SetView",
    "Configure",
    "x",
    "y",
    "mirror",
    "decay",
    "bias",
    "exponent",
    "seed",
    "Ratio",
    "Stepped",
    "id",
    "enter",
    "exit",
    "priority",
    "reduced",
    "bypass",
    "Point",
    "Target",
    "Ease",
    "curve",
    "Linear",
    "EaseOut",
    "power",
    "SmoothStep",
    "Ticks",
    "UntilReleased",
    "Keep",
    "PanOnly",
    "Drop",
    "zone",
    "E",
];

/// The README's prose vocabulary (it describes provenance in generic words only).
const README_WORDS: &[&str] = &[
    "a",
    "and",
    "are",
    "as",
    "at",
    "be",
    "bless",
    "by",
    "can",
    "changes",
    "checked",
    "ci",
    "compare",
    "compares",
    "copied",
    "deterministic",
    "downstream",
    "each",
    "embedded",
    "engine",
    "every",
    "expected",
    "file",
    "files",
    "fixtures",
    "for",
    "from",
    "game",
    "games",
    "generator",
    "generic",
    "grid",
    "in",
    "include",
    "is",
    "it",
    "its",
    "jsonl",
    "line",
    "lines",
    "md",
    "names",
    "native",
    "no",
    "numbers",
    "of",
    "on",
    "one",
    "only",
    "or",
    "os",
    "rewrites",
    "rs",
    "run",
    "runs",
    "same",
    "scenario",
    "scenarios",
    "scripted",
    "session",
    "sibling",
    "str",
    "stream",
    "synthetic",
    "targets",
    "test",
    "tests",
    "text",
    "the",
    "them",
    "they",
    "this",
    "to",
    "txt",
    "under",
    "wasi",
    "wasm",
    "wasmtime",
    "when",
    "with",
    "writes",
    "walk",
    "common",
    "readme",
    "rig",
    "traces",
    "recorded",
    "later",
    "added",
    "table",
    "fixture",
    "per",
    "lf",
    "endings",
    "env",
    "never",
    "sets",
    "so",
    "these",
    "must",
    "match",
    "bit",
    "unix",
    "windows",
    "macos",
    "linux",
    "pacings",
    "frame",
    "keep",
    "only",
    "rebless",
    "regenerate",
    "intended",
    "change",
    "review",
    "diff",
    "wasip",
    "against",
    "exp",
    "libm",
    "determinism",
    "resize",
    "kicks",
    "motion",
    "may",
    "another",
    "pair",
    "row",
    "cargo",
    "p",
    "then",
    "gitattributes",
    "an",
    "decay",
];

fn letter_runs(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_ascii_alphabetic())
        .filter(|w| !w.is_empty())
}

#[test]
fn camera_fixtures_are_small_generic() {
    let traces: Vec<&str> = TRACES.iter().map(|(_, t, _)| *t).collect();
    let total = COEFFICIENTS.len()
        + README.len()
        + REPLAY_JSONL.len()
        + REPLAY_TRACE.len()
        + RECORDED_JSONL.len()
        + RECORDED_TRACE.len()
        + traces.iter().map(|t| t.len()).sum::<usize>();
    // About 300 KB of engine-generated fixtures plus one recorded downstream stream of at most
    // about 350 KB.
    assert!(total <= 640 * 1024, "fixtures are {total} bytes");
    // 352 KiB (was 330 KiB): the downstream recording grew with a scripted hit beat (T-137 P1b
    // erratum E1). Test data only; the 640 KiB total above is unchanged.
    assert!(
        RECORDED_JSONL.len() + RECORDED_TRACE.len() <= 352 * 1024,
        "the recorded stream is {} bytes",
        RECORDED_JSONL.len() + RECORDED_TRACE.len()
    );
    // Coefficients: header, then hex triples only.
    let mut lines = COEFFICIENTS.lines();
    assert_eq!(lines.next(), Some("patina-camera-coefficients v1"));
    assert_eq!(lines.next(), Some("# omega_bits h_bits e_bits"));
    for l in lines {
        let parts: Vec<&str> = l.split(' ').collect();
        assert_eq!(parts.len(), 3, "{l}");
        for p in parts {
            assert!(
                p.len() == 8 && p.chars().all(|c| c.is_ascii_hexdigit()),
                "{l}"
            );
        }
    }
    for text in traces.iter().chain([
        &REPLAY_TRACE,
        &REPLAY_JSONL,
        &RECORDED_TRACE,
        &RECORDED_JSONL,
    ]) {
        for w in letter_runs(text) {
            assert!(
                SCHEMA_WORDS.contains(&w),
                "unexpected word {w:?} in a fixture"
            );
        }
    }
    for w in letter_runs(README) {
        let lower = w.to_ascii_lowercase();
        assert!(
            README_WORDS.contains(&lower.as_str())
                || SCHEMA_WORDS.iter().any(|s| s.eq_ignore_ascii_case(&lower)),
            "unexpected word {w:?} in the fixture README"
        );
    }
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// The recorded stream is the downstream recording the engine copied, not just any stream that
/// replays to its own trace: an older or another self-consistent recording passes every replay
/// test. The trace is not pinned: `replay_fixtures_match_traces` ties it to this stream, and
/// bless may rewrite it after an intended rig change.
#[test]
fn recorded_stream_is_the_pinned_recording() {
    let stream = RECORDED_JSONL.replace("\r\n", "\n");
    let (len, hash) = (stream.len(), fnv1a64(stream.as_bytes()));
    assert_eq!(
        (len, hash),
        (RECORDED_JSONL_LEN, RECORDED_JSONL_FNV1A64),
        "replay/recorded_grid_session_01.jsonl is {len} bytes with FNV-1a 64 {hash:#018x}; \
         a refresh from a new downstream recording updates RECORDED_JSONL_LEN and \
         RECORDED_JSONL_FNV1A64"
    );
}

#[cfg(not(target_os = "wasi"))]
#[test]
fn source_uses_no_platform_math() {
    let forbidden = [
        ".exp(",
        ".exp2(",
        ".ln(",
        ".log2(",
        ".log10(",
        ".powf(",
        ".powi(",
        ".sin(",
        ".cos(",
        ".tan(",
        ".atan",
        ".mul_add(",
        ".hypot(",
        ".cbrt(",
        "HashMap",
        "HashSet",
        "Instant",
        "SystemTime",
    ];
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut stack = vec![dir];
    let mut files = 0;
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).expect("read src") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                files += 1;
                let text = std::fs::read_to_string(&path).expect("read source");
                for f in forbidden {
                    assert!(!text.contains(f), "{} uses {f}", path.display());
                }
            }
        }
    }
    assert!(files >= 10);
}
