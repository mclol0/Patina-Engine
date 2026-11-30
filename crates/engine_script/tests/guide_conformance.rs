//! S1 Conformance & Language v1 verification suite (`SCRIPTING_DESIGN.md` & `testdata/patina-script/guide-trace.json`).

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::Arc;

use engine_core::jobs::JobPool;
use engine_script::{
    AccessFootprint, ActionDescriptor, BehaviorRegistry, ClientCueInbox, ExecutionLimits,
    InteractionIntent, ParamSpec, ScriptCardKind, ScriptRuntime, ScriptType, ScriptValue,
    TALKING_CHARACTER_TEMPLATE, apply_card_say_edit, build_cards_from_ast, compile_package,
    compile_pscript,
};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct GuideTraceFixture {
    format_version: u32,
    source: String,
    object: String,
    guide_instances: Vec<u64>,
    sessions: BTreeMap<String, u64>,
    worker_counts: Vec<usize>,
    checkpoint_after_tick: u64,
    redeliver_committed_cues_at_ticks: Vec<u64>,
    ticks: Vec<TraceTick>,
}

#[derive(Debug, Deserialize)]
struct TraceTick {
    tick: u64,
    intents: Vec<InteractionIntent>,
    expected_greeted: Vec<u64>,
    expected_dialogue: Vec<ExpectedCue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct ExpectedCue {
    from: u64,
    to: u64,
    text: String,
}

#[test]
fn guide_trace_conformance_multi_worker_checkpoint_and_redelivery() {
    let guide_src = include_str!("../../../testdata/patina-script/guide.pscript");
    let trace_json = include_str!("../../../testdata/patina-script/guide-trace.json");
    let fixture: GuideTraceFixture =
        serde_json::from_str(trace_json).expect("valid guide-trace.json");

    assert_eq!(fixture.format_version, 1);
    assert_eq!(fixture.source, "guide.pscript");
    assert_eq!(fixture.object, "Guide");

    let registry = BehaviorRegistry::with_patina_defaults();
    let compiled = compile_pscript("behaviors/guide.pscript", guide_src, &registry);
    assert!(
        compiled.is_ok(),
        "guide.pscript must compile cleanly: {:?}",
        compiled.diagnostics
    );
    let artifact = compiled.artifact.expect("compiled Guide artifact");

    // Verify pure single-thread (`None`) and all fixture `worker_counts` (`1, 2, 4`)!
    let mut modes: Vec<Option<usize>> = vec![None];
    for &wc in &fixture.worker_counts {
        modes.push(Some(wc));
    }

    for worker_opt in modes {
        let pool_opt = worker_opt.map(|wc| JobPool::with_workers(wc, 64));
        let mut rt = ScriptRuntime::new();
        rt.register_behavior(artifact.clone());
        for (sess, &player_id) in &fixture.sessions {
            rt.register_session(sess.clone(), player_id);
        }
        for &inst_id in &fixture.guide_instances {
            rt.spawn_instance(inst_id, "behaviors/guide.pscript", BTreeMap::new())
                .expect("spawn guide instance");
        }

        let mut saved_checkpoint = None;
        let mut post_checkpoint_outcomes = Vec::new();
        let mut inbox = ClientCueInbox::default();

        for step in &fixture.ticks {
            let out = rt.step_tick(step.tick, &step.intents, pool_opt.as_ref());
            assert!(
                out.diagnostics.is_empty(),
                "no runtime errors on tick {}: {:?}",
                step.tick,
                out.diagnostics
            );

            // Check `expected_greeted` across all guide instances.
            let actual_greeted: Vec<u64> = fixture
                .guide_instances
                .iter()
                .copied()
                .filter(|&id| rt.instance_state(id, "greeted") == Some(&ScriptValue::Bool(true)))
                .collect();
            assert_eq!(
                actual_greeted, step.expected_greeted,
                "greeted mismatch at tick {} (workers={worker_opt:?})",
                step.tick
            );

            // Check `expected_dialogue` in exact canonical order.
            let actual_cues: Vec<ExpectedCue> = out
                .dialogue
                .iter()
                .map(|c| ExpectedCue {
                    from: c.from,
                    to: c.to,
                    text: c.text.clone(),
                })
                .collect();
            assert_eq!(
                actual_cues, step.expected_dialogue,
                "dialogue mismatch at tick {} (workers={worker_opt:?})",
                step.tick
            );

            // Multi-worker tick 12 touches Guide 8 twice in the same tick -> conflict replay!
            if step.tick == 12 && worker_opt.unwrap_or(0) >= 2 {
                assert!(
                    out.speculative_replays >= 1,
                    "expected speculative conflict replay on Guide 8 at tick 12 with {worker_opt:?} workers"
                );
            }

            // Deliver cues to client inbox (redelivering twice on configured ticks!).
            for cue in &out.dialogue {
                assert!(
                    inbox.receive(cue),
                    "first delivery of cue {} must be accepted",
                    cue.delivery_id
                );
            }
            if fixture
                .redeliver_committed_cues_at_ticks
                .contains(&step.tick)
            {
                for cue in &out.dialogue {
                    assert!(
                        !inbox.receive(cue),
                        "duplicate redelivery of cue {} at tick {} must be ignored",
                        cue.delivery_id,
                        step.tick
                    );
                }
            }

            if step.tick == fixture.checkpoint_after_tick {
                saved_checkpoint = Some(
                    serde_json::to_string(&rt.checkpoint()).expect("serialize RuntimeCheckpoint"),
                );
            } else if step.tick > fixture.checkpoint_after_tick {
                post_checkpoint_outcomes.push((step.tick, out));
            }
        }

        // Alice (3): tick 10 ("Welcome...") + tick 12 ("The bridge...")
        assert_eq!(
            inbox.displayed_for(3),
            &["Welcome to the valley!", "The bridge is east of here."]
        );
        // Bea (4): tick 11 ("The bridge...") + tick 12 ("Welcome...")
        assert_eq!(
            inbox.displayed_for(4),
            &["The bridge is east of here.", "Welcome to the valley!"]
        );

        // Restore from tick-10 checkpoint and replay ticks 11..=13 -> must match uninterrupted run!
        let cp_json = saved_checkpoint.expect("captured checkpoint at tick 10");
        let restored_cp = serde_json::from_str(&cp_json).expect("deserialize RuntimeCheckpoint");
        let mut replay_rt = ScriptRuntime::new();
        replay_rt.register_behavior(artifact.clone());
        for (sess, &player_id) in &fixture.sessions {
            replay_rt.register_session(sess.clone(), player_id);
        }
        replay_rt
            .restore(restored_cp)
            .expect("restore matching checkpoint");

        let mut replay_outcomes = Vec::new();
        for step in fixture
            .ticks
            .iter()
            .filter(|s| s.tick > fixture.checkpoint_after_tick)
        {
            let out = replay_rt.step_tick(step.tick, &step.intents, pool_opt.as_ref());
            replay_outcomes.push((step.tick, out));
        }

        assert_eq!(replay_rt.instances(), rt.instances());
        for ((t1, o1), (t2, o2)) in post_checkpoint_outcomes.iter().zip(replay_outcomes.iter()) {
            assert_eq!(t1, t2);
            assert_eq!(o1.dialogue, o2.dialogue);
            assert_eq!(o1.commands, o2.commands);
        }
    }
}

#[test]
fn cards_and_text_projection_round_trips_losslessly() {
    let registry = BehaviorRegistry::with_patina_defaults();
    let initial = compile_pscript(
        "behaviors/rowan.pscript",
        TALKING_CHARACTER_TEMPLATE,
        &registry,
    );
    assert!(initial.is_ok(), "{:?}", initial.diagnostics);
    let ast = initial.ast.as_ref().expect("parsed AST");
    let groups = build_cards_from_ast(ast, TALKING_CHARACTER_TEMPLATE);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].trigger, "interact");

    // Locate the first nested `Say` card inside `if not greeted` and edit its line!
    let first_say_span = groups[0]
        .cards
        .iter()
        .find_map(|c| match &c.kind {
            ScriptCardKind::If { then_cards, .. } => {
                then_cards.iter().find_map(|tc| match &tc.kind {
                    ScriptCardKind::Say { literal_span, .. } => *literal_span,
                    _ => None,
                })
            }
            _ => None,
        })
        .expect("found Say card inside If");

    let updated_from_card = apply_card_say_edit(
        TALKING_CHARACTER_TEMPLATE,
        first_say_span,
        "Hello from Meadowbrook!",
    );
    // Header `#` comment and surrounding structure are preserved intact!
    assert!(updated_from_card.starts_with("# Greets visitors once"));
    assert!(updated_from_card.contains("say \"Hello from Meadowbrook!\" to player"));

    let manual_text = TALKING_CHARACTER_TEMPLATE.replace(
        "\"Welcome to Meadowbrook! The old bridge is east of here.\"",
        "\"Hello from Meadowbrook!\"",
    );
    assert_eq!(updated_from_card, manual_text);

    let c_card = compile_pscript("behaviors/rowan.pscript", &updated_from_card, &registry)
        .artifact
        .expect("card-edited compiles");
    let c_text = compile_pscript("behaviors/rowan.pscript", &manual_text, &registry)
        .artifact
        .expect("text-edited compiles");
    assert_eq!(c_card.artifact_hash, c_text.artifact_hash);
    assert_eq!(c_card.handlers, c_text.handlers);
}

#[test]
fn single_inheritance_extends_super_and_transitive_artifact_hash() {
    let registry = BehaviorRegistry::with_patina_defaults();
    let base_v1 = r#"
object BaseGuide
  state visits: Int = 0

  proc welcome(who: Entity)
    say "Greetings, traveler." to who
  end

  on interact(player)
    set visits = visits + 1
    call welcome(who: player)
  end
end
"#;
    let child_src = r#"
object ElderGuide extends BaseGuide
  override proc welcome(who: Entity)
    call super.welcome(who: who)
    say "May the lantern light your path." to who
  end
end
"#;

    let mut pkg_v1 = BTreeMap::new();
    pkg_v1.insert("behaviors/base.pscript".to_owned(), base_v1.to_owned());
    pkg_v1.insert("behaviors/elder.pscript".to_owned(), child_src.to_owned());

    let compiled_v1 = compile_package(&pkg_v1, &registry);
    assert!(
        compiled_v1.diagnostics.is_empty(),
        "{:?}",
        compiled_v1.diagnostics
    );
    let elder_v1 = compiled_v1
        .artifacts
        .get("behaviors/elder.pscript")
        .expect("compiled ElderGuide")
        .clone();

    let mut rt = ScriptRuntime::new();
    rt.register_behavior(elder_v1.clone());
    rt.register_session("local", 1);
    rt.spawn_instance(50, "behaviors/elder.pscript", BTreeMap::new())
        .expect("spawn elder");

    let tick_out = rt.step_tick(
        1,
        &[InteractionIntent {
            session: "local".to_owned(),
            sequence: 1,
            target: 50,
        }],
        None,
    );
    assert_eq!(tick_out.dialogue.len(), 2);
    assert_eq!(tick_out.dialogue[0].text, "Greetings, traveler.");
    assert_eq!(
        tick_out.dialogue[1].text,
        "May the lantern light your path."
    );
    assert_eq!(rt.instance_state(50, "visits"), Some(&ScriptValue::Int(1)));

    // Editing parent `BaseGuide` must invalidate child `ElderGuide`'s `artifact_hash`!
    let base_v2 = base_v1.replace("Greetings, traveler.", "Hail, wanderer.");
    let mut pkg_v2 = pkg_v1.clone();
    pkg_v2.insert("behaviors/base.pscript".to_owned(), base_v2);
    let compiled_v2 = compile_package(&pkg_v2, &registry);
    let elder_v2 = compiled_v2
        .artifacts
        .get("behaviors/elder.pscript")
        .expect("compiled ElderGuide v2");
    assert_ne!(elder_v1.artifact_hash, elder_v2.artifact_hash);

    // Inheritance cycles must fail cleanly with a compile error!
    let mut cycle_pkg = BTreeMap::new();
    cycle_pkg.insert(
        "a.pscript".to_owned(),
        "object Alpha extends Beta\nend\n".to_owned(),
    );
    cycle_pkg.insert(
        "b.pscript".to_owned(),
        "object Beta extends Alpha\nend\n".to_owned(),
    );
    let cycle_res = compile_package(&cycle_pkg, &registry);
    assert!(
        cycle_res.diagnostics.iter().any(|d| d.code == "PS0107"),
        "expected cycle diagnostic PS0107, got {:?}",
        cycle_res.diagnostics
    );
}

#[test]
fn diagnostics_quick_fixes_and_transient_timer_entity_rejection() {
    let registry = BehaviorRegistry::with_patina_defaults();

    // 1. Misspelled variable `playr` -> QuickFix `Change to player`
    let typo_var = r#"object TypoGuide
  on interact(player)
    say "Hi!" to playr
  end
end
"#;
    let res1 = compile_pscript("typo.pscript", typo_var, &registry);
    assert!(!res1.is_ok());
    let qf = res1.diagnostics[0]
        .quick_fix
        .as_ref()
        .expect("QuickFix suggested for `playr`");
    assert_eq!(qf.replacement, "player");
    let mut fixed = typo_var.to_owned();
    fixed.replace_range(qf.replace_span.start..qf.replace_span.end, &qf.replacement);
    assert!(compile_pscript("typo.pscript", &fixed, &registry).is_ok());

    // 2. Misspelled verb `patina.show_dialgue` -> QuickFix `Change to patina.show_dialogue`
    let typo_verb = r#"object VerbTypo
  on interact(player)
    do patina.show_dialgue(to: player, text: "Hi")
  end
end
"#;
    let res2 = compile_pscript("verb_typo.pscript", typo_verb, &registry);
    assert!(!res2.is_ok());
    let qf2 = res2.diagnostics[0]
        .quick_fix
        .as_ref()
        .expect("QuickFix suggested for verb");
    assert_eq!(qf2.replacement, "patina.show_dialogue");

    // 3. Transient `Entity` payload in `after ... ticks emit` must fail statically (`PS0105`)!
    let bad_timer = r#"object BadTimer
  signal follow_up(who: Entity)

  on interact(player)
    after 5 ticks emit follow_up(who: player)
  end

  on follow_up(who: Entity)
    say "Later!" to who
  end
end
"#;
    let res3 = compile_pscript("bad_timer.pscript", bad_timer, &registry);
    assert!(
        res3.diagnostics.iter().any(|d| d.code == "PS0105"),
        "expected PS0105 rejecting Entity in persisted timer, got {:?}",
        res3.diagnostics
    );
}

#[test]
fn atomic_rollback_on_failed_action_and_budget_cap() {
    let mut registry = BehaviorRegistry::with_patina_defaults();
    registry.register_action(ActionDescriptor {
        id: "world.unlock_gate".to_owned(),
        label: "Unlock Gate".to_owned(),
        help: "Unlocks a gate if its precondition passes.".to_owned(),
        params: vec![ParamSpec {
            name: "code".to_owned(),
            ty: ScriptType::Int,
            default_value: None,
            help: "Gate passkey.".to_owned(),
        }],
        example_pscript: "do world.unlock_gate(code: 1)".to_owned(),
        provider: "test.world 0.1".to_owned(),
        access: AccessFootprint::InstanceOnly,
        registered_by: "guide_conformance".to_owned(),
    });

    let src = r#"object Gatekeeper
  state attempts: Int = 0

  on interact(player)
    set attempts = attempts + 1
    say "Trying key..." to player
    do world.unlock_gate(code: 999)
  end
end
"#;
    let compiled = compile_pscript("gate.pscript", src, &registry)
        .artifact
        .expect("compiled Gatekeeper");

    let mut rt = ScriptRuntime::new();
    rt.register_behavior(compiled);
    rt.register_session("local", 1);
    rt.register_action_validator(
        "world.unlock_gate",
        Arc::new(|_inst, args| {
            if args.get("code") == Some(&ScriptValue::Int(42)) {
                Ok(())
            } else {
                Err("Wrong gate code".to_owned())
            }
        }),
    );
    rt.spawn_instance(10, "gate.pscript", BTreeMap::new())
        .expect("spawn gatekeeper");

    let out = rt.step_tick(
        1,
        &[InteractionIntent {
            session: "local".to_owned(),
            sequence: 1,
            target: 10,
        }],
        None,
    );
    assert_eq!(out.diagnostics.len(), 1);
    // Both `attempts` mutation AND queued `"Trying key..."` dialogue were rolled back!
    assert_eq!(
        rt.instance_state(10, "attempts"),
        Some(&ScriptValue::Int(0))
    );
    assert!(out.dialogue.is_empty());
    assert!(out.commands.is_empty());

    // Also verify instruction budget cap rolls back cleanly!
    let loop_like_src = r#"object DeepCalc
  state counter: Int = 0
  on interact(player)
    set counter = counter + 1
    let a = 1 + 2 + 3 + 4 + 5 + 6 + 7 + 8
    say "Done" to player
  end
end
"#;
    let deep_art = compile_pscript("deep.pscript", loop_like_src, &registry)
        .artifact
        .expect("compiled DeepCalc");
    let mut capped_rt = ScriptRuntime::new().with_limits(ExecutionLimits {
        max_instructions: 4,
        ..ExecutionLimits::default()
    });
    capped_rt.register_behavior(deep_art);
    capped_rt.register_session("local", 1);
    capped_rt
        .spawn_instance(11, "deep.pscript", BTreeMap::new())
        .expect("spawn deep");
    let capped_out = capped_rt.step_tick(
        1,
        &[InteractionIntent {
            session: "local".to_owned(),
            sequence: 1,
            target: 11,
        }],
        None,
    );
    assert_eq!(capped_out.diagnostics.len(), 1);
    assert_eq!(
        capped_rt.instance_state(11, "counter"),
        Some(&ScriptValue::Int(0))
    );
    assert!(capped_out.dialogue.is_empty());
}

#[test]
fn timers_save_restore_despawn_and_hot_reload_migration() {
    let registry = BehaviorRegistry::with_patina_defaults();
    let v1_src = r#"object Beacon
  state lit: Bool = false
  state pulses: Int = 0
  signal pulse(amount: Int)

  on interact(player)
    set lit = true
    after 3 ticks emit pulse(amount: 2)
  end

  on pulse(amount: Int)
    set pulses = pulses + amount
  end
end
"#;
    let art_v1 = compile_pscript("beacon.pscript", v1_src, &registry)
        .artifact
        .expect("compiled Beacon v1");

    let mut rt = ScriptRuntime::new();
    rt.register_behavior(art_v1.clone());
    rt.register_session("local", 1);
    rt.spawn_instance(20, "beacon.pscript", BTreeMap::new())
        .expect("spawn 20");
    rt.spawn_instance(21, "beacon.pscript", BTreeMap::new())
        .expect("spawn 21");

    // Trigger both beacons at tick 10 -> timers due at tick 13.
    rt.step_tick(
        10,
        &[
            InteractionIntent {
                session: "local".to_owned(),
                sequence: 1,
                target: 20,
            },
            InteractionIntent {
                session: "local".to_owned(),
                sequence: 2,
                target: 21,
            },
        ],
        None,
    );
    // Despawn 21 at tick 11 -> cancels 21's pending timer!
    rt.despawn_instance(21);
    rt.step_tick(11, &[], None);
    let cp = rt.checkpoint();

    let mut restored = ScriptRuntime::new();
    restored.register_behavior(art_v1);
    restored
        .restore(cp)
        .expect("restore matching beacon checkpoint");

    // Tick 12: not due yet.
    restored.step_tick(12, &[], None);
    assert_eq!(
        restored.instance_state(20, "pulses"),
        Some(&ScriptValue::Int(0))
    );

    // Tick 13: fires once at original `due_tick == 13`!
    restored.step_tick(13, &[], None);
    assert_eq!(
        restored.instance_state(20, "pulses"),
        Some(&ScriptValue::Int(2))
    );
    restored.step_tick(14, &[], None);
    assert_eq!(
        restored.instance_state(20, "pulses"),
        Some(&ScriptValue::Int(2))
    );

    // Compatible hot-reload: keeps `lit == true` and `pulses == 2`, initializes new `color_idx = 5`.
    let v2_compatible = r#"object Beacon
  state lit: Bool = false
  state pulses: Int = 0
  state color_idx: Int = 5
  signal pulse(amount: Int)

  on interact(player)
    set lit = true
  end

  on pulse(amount: Int)
    set pulses = pulses + amount
  end
end
"#;
    let art_v2 = compile_pscript("beacon.pscript", v2_compatible, &registry)
        .artifact
        .expect("compiled Beacon v2");
    restored
        .hot_reload_behavior(art_v2)
        .expect("compatible hot-reload succeeds");
    assert_eq!(
        restored.instance_state(20, "lit"),
        Some(&ScriptValue::Bool(true))
    );
    assert_eq!(
        restored.instance_state(20, "pulses"),
        Some(&ScriptValue::Int(2))
    );
    assert_eq!(
        restored.instance_state(20, "color_idx"),
        Some(&ScriptValue::Int(5))
    );

    // Incompatible hot-reload (`lit` changed from `Bool` to `Int`) must be rejected cleanly!
    let v3_incompatible = v2_compatible
        .replace("state lit: Bool = false", "state lit: Int = 0")
        .replace("set lit = true", "set lit = 1");
    let art_v3 = compile_pscript("beacon.pscript", &v3_incompatible, &registry)
        .artifact
        .expect("compiled Beacon v3");
    assert!(restored.hot_reload_behavior(art_v3).is_err());
    // Existing live state remains untouched!
    assert_eq!(
        restored.instance_state(20, "lit"),
        Some(&ScriptValue::Bool(true))
    );
}

#[test]
fn restore_hash_integrity_and_no_handler_preserves_state_and_rng() {
    let registry = BehaviorRegistry::with_patina_defaults();

    // 1. Object WITH persistent state + RNG and NO `on interact` handler:
    //    dispatching `interact` (both single-thread and multi-worker `JobPool`) must NOT wipe `state` or `rng_state`!
    let passive_src = r#"object PassiveLantern
  state lit: Bool = true
  state charges: Int = 7
end
"#;
    let passive_art = compile_pscript("lantern.pscript", passive_src, &registry)
        .artifact
        .expect("compiled PassiveLantern");

    for pool_opt in [None, Some(JobPool::with_workers(2, 16))] {
        let mut rt = ScriptRuntime::new();
        rt.register_behavior(passive_art.clone());
        rt.register_session("local", 1);
        rt.spawn_instance(42, "lantern.pscript", BTreeMap::new())
            .unwrap();
        let before_inst = rt.instances().get(&42).cloned().unwrap();

        let out = rt.step_tick(
            1,
            &[InteractionIntent {
                session: "local".to_owned(),
                sequence: 1,
                target: 42,
            }],
            pool_opt.as_ref(),
        );
        assert!(out.diagnostics.is_empty());
        let after_inst = rt.instances().get(&42).cloned().unwrap();
        assert_eq!(after_inst.state, before_inst.state);
        assert_eq!(after_inst.rng_state, before_inst.rng_state);
        assert_eq!(after_inst.write_version, before_inst.write_version);
    }

    // 2. Checkpoint hash integrity: strict `restore` rejects binding an old checkpoint's `compiled_hash`
    //    to modified code registered at the same path, while `migrate_checkpoint` migrates compatible
    //    revisions (updating `compiled_hash`) and rejects removed fields or type changes!
    let mut rt1 = ScriptRuntime::new();
    rt1.register_behavior(passive_art);
    rt1.spawn_instance(42, "lantern.pscript", BTreeMap::new())
        .unwrap();
    let cp_v1 = rt1.checkpoint();

    let modified_compatible_src = r#"object PassiveLantern
  state lit: Bool = true
  state charges: Int = 7
  state brightness: Int = 100
end
"#;
    let mod_art = compile_pscript("lantern.pscript", modified_compatible_src, &registry)
        .artifact
        .unwrap();

    let mut rt_mismatch = ScriptRuntime::new();
    rt_mismatch.register_behavior(mod_art.clone());
    // Strict `restore` refuses silent hash mismatch!
    assert!(rt_mismatch.restore(cp_v1.clone()).is_err());
    assert!(rt_mismatch.instances().is_empty());

    // Explicit `migrate_checkpoint` succeeds, preserves `lit`/`charges`, initializes `brightness = 100`,
    // and updates `compiled_hash` to `mod_art.artifact_hash`!
    rt_mismatch
        .migrate_checkpoint(cp_v1.clone())
        .expect("compatible migration succeeds");
    let migrated_inst = rt_mismatch.instances().get(&42).unwrap();
    assert_eq!(migrated_inst.compiled_hash, mod_art.artifact_hash);
    assert_eq!(
        migrated_inst.state.get("charges"),
        Some(&ScriptValue::Int(7))
    );
    assert_eq!(
        migrated_inst.state.get("brightness"),
        Some(&ScriptValue::Int(100))
    );

    // Removed saved field (`charges` dropped) must fail `migrate_checkpoint` too!
    let dropped_field_src = r#"object PassiveLantern
  state lit: Bool = true
end
"#;
    let dropped_art = compile_pscript("lantern.pscript", dropped_field_src, &registry)
        .artifact
        .unwrap();
    let mut rt_dropped = ScriptRuntime::new();
    rt_dropped.register_behavior(dropped_art);
    assert!(rt_dropped.migrate_checkpoint(cp_v1).is_err());

    // 3. Changing an existing `param` type (`greeting: Int = 5` -> `greeting: Text = "Welcome!"`)
    //    must fail BOTH `hot_reload_behavior` AND `migrate_checkpoint` while preserving the prior version!
    let param_int_src = r#"object ParamGuide
  param greeting: Int = 5
end
"#;
    let param_txt_src = r#"object ParamGuide
  param greeting: Text = "Welcome!"
  on interact(player)
    say greeting to player
  end
end
"#;
    let p_int_art = compile_pscript("param_guide.pscript", param_int_src, &registry)
        .artifact
        .unwrap();
    let p_txt_art = compile_pscript("param_guide.pscript", param_txt_src, &registry)
        .artifact
        .unwrap();

    let mut rt_param = ScriptRuntime::new();
    rt_param.register_behavior(p_int_art.clone());
    rt_param
        .spawn_instance(77, "param_guide.pscript", BTreeMap::new())
        .unwrap();
    let cp_param_int = rt_param.checkpoint();

    assert!(rt_param.hot_reload_behavior(p_txt_art.clone()).is_err());
    assert_eq!(
        rt_param.instances().get(&77).unwrap().compiled_hash,
        p_int_art.artifact_hash
    );

    let mut rt_param_mig = ScriptRuntime::new();
    rt_param_mig.register_behavior(p_txt_art);
    assert!(rt_param_mig.migrate_checkpoint(cp_param_int).is_err());
    assert!(rt_param_mig.instances().is_empty());
}
