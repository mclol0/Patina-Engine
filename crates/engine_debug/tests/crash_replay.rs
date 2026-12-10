//! A separate Rust process panics without unwinding through the parent test harness.
#![cfg(not(target_family = "wasm"))]
use engine_debug::{
    BuildProvenanceV1,
    crash::{CrashBundle, CrashPolicy, CrashRecorder, Field, Shape},
    generate_comment_id,
    replay::{ReplayGame, SessionHeader},
};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, process::Command};
fn policy() -> CrashPolicy {
    CrashPolicy {
        areas: &["harbor"],
        save: &[
            Field {
                key: "x",
                shape: Shape::Number,
            },
            Field {
                key: "auth_token",
                shape: Shape::Number,
            },
        ],
        settings: &[Field {
            key: "speed",
            shape: Shape::Number,
        }],
        input: &[Field {
            key: "walk",
            shape: Shape::Bool,
        }],
        intent: &[Field {
            key: "action",
            shape: Shape::Choice(&["switch"]),
        }],
    }
}
fn header() -> SessionHeader {
    SessionHeader {
        schema_version: 1,
        fixed_hz: 60,
        session_seed: 5,
        encounter_seed: 19,
        starting_unix_secs: 135,
        starting_area: "harbor".into(),
        build: BuildProvenanceV1::default(),
    }
}
struct Game {
    i: i64,
    speed: i64,
    at: u64,
}
impl ReplayGame for Game {
    fn step(&mut self, tick: u64, input: &Value, intents: &[Value]) -> Result<(), String> {
        assert_eq!(self.at + 1, tick);
        self.at = tick;
        if input["walk"] == true {
            self.i += self.speed
        }
        if intents.iter().any(|v| v["action"] == "switch") {
            self.i += 7
        }
        Ok(())
    }
    fn canonical_state(&self) -> Result<Value, String> {
        Ok(json!({"x":self.i,"tick":self.at}))
    }
}
const LAST: u64 = 3673;
const PRIVATE: &str = "private-customer-message-at-/home/artist/local-name";
#[test]
fn crash_child() {
    let Some(where_) = std::env::var_os("PATINA_TEST_LOCAL_CRASH") else {
        return;
    };
    let root = PathBuf::from(where_);
    let mut r = CrashRecorder::start(
        &root,
        header(),
        policy(),
        &json!({"x":17,"private_note":PRIVATE,"auth_token":90210}),
        &json!({"speed":2,"profile":PRIVATE}),
    )
    .unwrap();
    // The host terminates immediately on its first panic. The recorder has to publish
    // the complete bundle before that existing hook is invoked, without running Drop.
    std::panic::set_hook(Box::new(|_| std::process::exit(86)));
    r.arm().unwrap();
    let mut game = Game {
        i: 17,
        speed: 2,
        at: 0,
    };
    for tick in 1..=LAST {
        let input = json!({"walk":tick%4!=0,"typed_text":PRIVATE});
        let intents = if tick % 104 == 0 {
            vec![json!({"action":"switch","message":PRIVATE})]
        } else {
            vec![]
        };
        game.step(tick, &input, &intents).unwrap();
        r.record(
            tick,
            &input,
            &intents,
            || {
                if tick == 60 && std::env::var_os("PATINA_TEST_MID_CHECKPOINT").is_some() {
                    panic!("{PRIVATE}");
                }
                game.canonical_state()
            },
            || Ok(json!({"x":game.i,"identity":PRIVATE})),
        )
        .unwrap();
    }
    panic!("{PRIVATE}");
}
#[test]
fn actual_panic_reopens_after_rotation_and_replays_to_the_last_completed_tick() {
    let root = std::env::temp_dir().join(generate_comment_id(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    ));
    fs::create_dir(&root).unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crash_child", "--nocapture"])
        .env("PATINA_TEST_LOCAL_CRASH", &root)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(86));
    let dirs: Vec<_> = fs::read_dir(&root)
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.path())
        .collect();
    assert_eq!(dirs.len(), 1);
    let dir = &dirs[0];
    let bundle = CrashBundle::open(dir).unwrap();
    for file in fs::read_dir(dir).unwrap().flatten() {
        let raw = fs::read_to_string(file.path()).unwrap();
        for forbidden in [
            PRIVATE,
            "auth_token",
            "typed_text",
            "/home/",
            "crash_replay.rs",
            "crash_child",
            "private_note",
        ] {
            assert!(!raw.contains(forbidden), "{forbidden}");
        }
    }
    let summary = bundle.inspect();
    assert_eq!(summary["through_tick"], LAST.to_string());
    assert_eq!(summary["from_tick"], "3600");
    assert_eq!(
        summary["panic_site"]["file_hash"].as_str().unwrap().len(),
        64
    );
    assert!(!summary["stack_frame_hashes"].as_array().unwrap().is_empty());
    let (game, report) = bundle
        .verify(&policy(), |h, base, save, settings| {
            assert_eq!(h.encounter_seed, 19);
            assert_eq!(settings, &json!({"speed":2}));
            assert!(save.get("identity").is_none());
            Ok(Game {
                i: save["x"].as_i64().unwrap(),
                speed: 2,
                at: base,
            })
        })
        .unwrap();
    assert_eq!(report.simulated_ticks, 73);
    assert_eq!(report.verified_checkpoints, 1);
    assert_eq!(game.at, LAST);
    assert_eq!(
        game.i,
        17 + ((LAST - LAST / 4) * 2 + (LAST / 104) * 7) as i64
    );
    let marker = dir.join("crash.json");
    let receipt: Value = serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
    let journal = dir.join(format!("journal-{}.jsonl", receipt["slot"]));
    let original = fs::read(&journal).unwrap();
    let mut pending = original.clone();
    pending.extend_from_slice(b"partial next tick");
    fs::write(&journal, pending).unwrap();
    assert_eq!(CrashBundle::open(dir).unwrap().inspect(), summary);
    let mut changed = original.clone();
    changed[0] ^= 1;
    fs::write(&journal, changed).unwrap();
    assert!(CrashBundle::open(dir).is_err());
    fs::write(journal, original).unwrap();
    let mut malformed: Value = serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
    malformed["ticks"] = json!(u32::MAX);
    fs::write(marker, serde_json::to_vec(&malformed).unwrap()).unwrap();
    assert!(CrashBundle::open(dir).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn unsafe_fields_and_session_cap_fail_without_overwriting_prior_reports() {
    let root = std::env::temp_dir().join(generate_comment_id(40000));
    fs::create_dir(&root).unwrap();
    assert!(
        CrashRecorder::start(&root, header(), policy(), &json!({"x":PRIVATE}), &json!({})).is_err()
    );
    let mut h = header();
    h.starting_area = PRIVATE.into();
    assert!(CrashRecorder::start(&root, h, policy(), &json!({}), &json!({})).is_err());
    let mut sessions = Vec::new();
    for _ in 0..8 {
        sessions.push(
            CrashRecorder::start(&root, header(), policy(), &json!({"x":0}), &json!({})).unwrap(),
        );
    }
    assert!(CrashRecorder::start(&root, header(), policy(), &json!({}), &json!({})).is_err());
    let one = sessions.pop().unwrap();
    let previous = one.directory().to_owned();
    drop(one);
    assert!(!previous.exists());
    let mut rec = CrashRecorder::start(&root, header(), policy(), &json!({}), &json!({})).unwrap();
    assert!(
        rec.record(
            1,
            &json!({"walk":PRIVATE}),
            &[],
            || Ok(json!({})),
            || Ok(json!({}))
        )
        .is_err()
    );
    rec.record(
        1,
        &json!({"walk":false}),
        &[],
        || Ok(json!({})),
        || Ok(json!({})),
    )
    .unwrap();
    drop(rec);
    drop(sessions);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn panic_inside_digest_replays_previous_completed_tick() {
    let root = std::env::temp_dir().join(generate_comment_id(7890300));
    let proc = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crash_child"])
        .env("PATINA_TEST_LOCAL_CRASH", &root)
        .env("PATINA_TEST_MID_CHECKPOINT", "yes")
        .output()
        .unwrap();
    assert_eq!(proc.status.code(), Some(86));
    let report_dir = fs::read_dir(&root)
        .unwrap()
        .flatten()
        .find(|e| e.path().is_dir())
        .unwrap()
        .path();
    let b = CrashBundle::open(&report_dir).unwrap();
    assert_eq!(b.inspect()["through_tick"], "59");
    let (g, report) = b
        .verify(&policy(), |_, _, _, _| {
            Ok(Game {
                i: 17,
                speed: 2,
                at: 0,
            })
        })
        .unwrap();
    assert_eq!(report.simulated_ticks, 59);
    assert_eq!(g.i, 17 + (59 - 59 / 4) * 2);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn dense_intents_rotate_early_and_bound_each_journal() {
    let root = std::env::temp_dir().join(generate_comment_id(49300));
    let mut rec =
        CrashRecorder::start(&root, header(), policy(), &json!({"x":0}), &json!({})).unwrap();
    let mut rotations = 0;
    let intents = vec![json!({"action":"switch"}); 32];
    let start = std::time::Instant::now();
    for tick in 1..=2000 {
        rec.record(
            tick,
            &json!({"walk":true}),
            &intents,
            || Ok(json!({"x":tick})),
            || {
                rotations += 1;
                Ok(json!({"x":tick}))
            },
        )
        .unwrap();
    }
    let elapsed = start.elapsed().as_micros();
    assert!(rotations > 0);
    let mut total = 0;
    for slot in 0..=1 {
        let len = fs::metadata(rec.directory().join(format!("journal-{slot}.jsonl")))
            .unwrap()
            .len();
        assert!(len <= 1 << 20);
        total += len;
    }
    println!(
        "2,000 fixed ticks, 64,000 mapped intents, {rotations} rotations, {total} journal bytes, {elapsed} microseconds"
    );
    drop(rec);
    fs::remove_dir_all(root).unwrap();
}
