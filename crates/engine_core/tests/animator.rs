#![cfg(feature = "animator")]
use engine_core::{animator::*, digest::sha256_hex};

fn graph() -> Definition {
    serde_json::from_str(include_str!("../../../testdata/animator/courier.json")).unwrap()
}
#[test]
fn replay_keeps_losing_edges_and_exits_on_the_next_fixed_tick() {
    let mut def = graph();
    def.parameters.insert("disarm".into(), Parameter::Trigger);
    let mut alternative = def.transitions[0].clone();
    alternative.id = "intercept".into();
    alternative.to = "walk".into();
    alternative.conditions = vec![Condition::Trigger {
        parameter: "disarm".into(),
    }];
    def.transitions.insert(1, alternative);
    let mut s = Instance::new(Controller::new(def).unwrap());
    let mut trace = Vec::new();
    for tick in 1..=6000 {
        match tick % 15 {
            2 => {
                s.set("moving", Value::Bool(true)).unwrap();
                s.trigger("wave").unwrap();
                s.trigger("disarm").unwrap();
            }
            3 => {
                assert!(s.snapshot().pending.contains("disarm"));
                s.clear_trigger("disarm").unwrap();
            }
            9 => s.set("moving", Value::Bool(false)).unwrap(),
            _ => {}
        }
        let finished = s.snapshot().state == "signal" && s.snapshot().state_ticks >= 5;
        s.step(finished);
        if tick % 15 == 2 {
            assert_eq!(s.snapshot().state, "signal");
            assert_eq!(s.snapshot().transition.as_deref(), Some("signal"));
            assert!(!s.snapshot().pending.contains("wave"));
        }
        if tick % 15 == 7 {
            assert_eq!(s.snapshot().state, "walk");
        }
        serde_json::to_writer(&mut trace, s.snapshot()).unwrap();
        trace.push(b'\n');
    }
    let digest = sha256_hex(&trace);
    assert_eq!(
        digest,
        "b921ae8ee20d2c9232345eb7997bdf3e397493e512d47953fa1b0357aa4bca2e"
    );
}
#[test]
fn validation_and_minimum_residence_hold_on_bad_types_and_reference_errors() {
    let mut def = graph();
    def.transitions[1].min_ticks = 3;
    let mut s = Instance::new(Controller::new(def.clone()).unwrap());
    assert!(s.set("moving", Value::Int(1)).is_err() && s.trigger("moving").is_err());
    s.set("moving", Value::Bool(true)).unwrap();
    for _ in 0..3 {
        s.step(false);
        assert_eq!(s.snapshot().state, "idle");
    }
    assert!(s.step(false));
    assert_eq!(s.snapshot().state, "walk");
    def.transitions[0].to = "absent".into();
    assert!(def.validate().is_err());
    let mut bad = graph();
    bad.parameters.remove("energy");
    assert!(bad.validate().is_err());
    let mut bad = graph();
    bad.transitions.push(bad.transitions[0].clone());
    assert!(bad.validate().is_err());
}
