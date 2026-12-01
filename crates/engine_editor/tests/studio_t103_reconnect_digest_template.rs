//! End-to-end acceptance suite for `T-103` Patina Studio Reconnect Digest creator template
//! proving all 10 `T-101` §8 acceptance checks, §5 byte-for-byte copy, §6 creator knobs,
//! `0` `SourceBacked` (`Raw`) card fallbacks, playable `"Reconnect Digest"` starter scene,
//! and `"Recipe: Reconnect Digest"` offline `F1` manual entry.

use std::collections::BTreeMap;

use engine_editor::{BehaviorTemplateKind, PendingDestructiveAction, StudioModal, StudioState};
use engine_scene::validate_scene;
use engine_script::{
    BehaviorRegistry, InteractionIntent, RECONNECT_DIGEST_TEMPLATE, ScriptCard, ScriptCardKind,
    ScriptRuntime, ScriptValue, build_cards_from_ast, compile_pscript, parse_pscript,
};
use glam::IVec2;

fn collect_cards_and_assert_no_raw(cards: &[ScriptCard], say_out: &mut Vec<String>) {
    for card in cards {
        assert!(
            !matches!(card.kind, ScriptCardKind::SourceBacked { .. }),
            "RECONNECT_DIGEST_TEMPLATE must have 0 Raw (SourceBacked) card fallbacks, found: {card:?}"
        );
        match &card.kind {
            ScriptCardKind::Say { text, .. } => say_out.push(text.clone()),
            ScriptCardKind::If {
                then_cards,
                else_cards,
                ..
            } => {
                collect_cards_and_assert_no_raw(then_cards, say_out);
                collect_cards_and_assert_no_raw(else_cards, say_out);
            }
            _ => {}
        }
    }
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

#[test]
fn t103_check_9_exact_section_5_copy_section_6_knobs_strict_ascii_85_and_game_agnostic() {
    let reg = BehaviorRegistry::with_patina_defaults();
    let forbidden_token_hashes: &[u64] = &[
        0xa08bf79c66c3594fu64,
        0x5b07f9d295909bbau64,
        0x0b09e27c5637b744u64,
        0x5be433cf2893727au64,
        0xa3762d8fd7bb4859u64,
        0x6edf15b821e1bcccu64,
        0x9d0b6a058e1fbd7au64,
        0x248623a8c12bc11bu64,
        0x28a1ff6a9a8e67a3u64,
        0x753fcaacfe96c98eu64,
        0x6c2923624ce6fb01u64,
        0xbe292f504bd365f1u64,
        0x402a06cc7e6d43e8u64,
        0x90a7cfa4e19b896cu64,
        0xc4bfd9ba8e659c21u64,
        0xbb7e95f5d044d09fu64,
        0xd6e851826dfb0aa6u64,
        0x3e365f776d9dc6d2u64,
        0xb76d1e3b712c8191u64,
        0x9932bd3e610204c5u64,
        0x4d28fd49288b60c3u64,
        0xd04aa3c189441303u64,
        0x7f9cc4b528b6e838u64,
    ];

    assert!(RECONNECT_DIGEST_TEMPLATE.is_ascii(), "must be strict ASCII");
    for lig in [">=", "<=", "!=", "->"] {
        assert!(
            !RECONNECT_DIGEST_TEMPLATE.contains(lig),
            "RECONNECT_DIGEST_TEMPLATE must remain free of Hack ligature pair `{lig}`"
        );
    }
    for line in RECONNECT_DIGEST_TEMPLATE.lines() {
        assert!(
            line.len() <= 85,
            "RECONNECT_DIGEST_TEMPLATE line exceeds 85 chars ({}): {line}",
            line.len()
        );
    }

    let lower = RECONNECT_DIGEST_TEMPLATE.to_ascii_lowercase();
    assert!(!lower.contains("lantern"));
    for tok in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
        if !tok.is_empty() {
            assert!(
                !forbidden_token_hashes.contains(&fnv1a64(tok.as_bytes())),
                "RECONNECT_DIGEST_TEMPLATE must remain 100% game-agnostic (found disallowed token `{tok}`)"
            );
        }
    }

    let (ast_opt, parse_diags) = parse_pscript(RECONNECT_DIGEST_TEMPLATE);
    assert!(parse_diags.is_empty(), "parse diagnostics: {parse_diags:?}");
    let ast = ast_opt.expect("AST present");
    let groups = build_cards_from_ast(&ast, RECONNECT_DIGEST_TEMPLATE);
    assert_eq!(groups.len(), 1);

    let mut say_lines = Vec::new();
    for g in &groups {
        collect_cards_and_assert_no_raw(&g.cards, &mut say_lines);
    }

    // §8 Check 9: All 6 §5 strings match byte for byte
    for exact_copy in [
        "While You Were Away",
        "Nothing needs you right now.",
        "No match for that ID. Check and retry.",
        "Still catching up - showing what we have.",
        "Back to where I left off",
        "Dismiss this? A reason helps the team.",
    ] {
        assert!(
            say_lines.iter().any(|s| s == exact_copy),
            "Missing byte-for-byte §5 template copy `{exact_copy}`"
        );
    }

    let compiled = compile_pscript("reconnect_digest.pscript", RECONNECT_DIGEST_TEMPLATE, &reg);
    assert!(
        compiled.diagnostics.is_empty(),
        "compile diagnostics: {:?}",
        compiled.diagnostics
    );
    let art = compiled.artifact.expect("compiled ReconnectDigest");

    // §6 Creator knobs exposed as Inspector-editable params
    for knob in [
        "project_name",
        "world_greeting",
        "world_source_1",
        "world_source_2",
        "world_source_3",
        "world_source_4",
        "world_source_5",
        "resume_target",
        "accent_color_token",
    ] {
        assert!(
            art.params.contains_key(knob),
            "Missing §6 creator knob param `{knob}`"
        );
    }
}

#[test]
fn t103_checks_1_to_8_and_10_runtime_ordering_survival_act_dismiss_broadcast_search_trail_sync_resume()
 {
    let reg = BehaviorRegistry::with_patina_defaults();
    let art = compile_pscript("reconnect_digest.pscript", RECONNECT_DIGEST_TEMPLATE, &reg)
        .artifact
        .expect("compiled ReconnectDigest");

    // Check 1 & Check 2: Fixed §2 5-section ordering (Needs You oldest-first, Mentions, Progress,
    // World newest-first capped at 5, Resume) AND Needs You survives open/close + full restart!
    {
        let mut rt = ScriptRuntime::new();
        rt.register_behavior(art.clone());
        rt.register_session("local", 1);
        let mut params = BTreeMap::new();
        params.insert("mode".to_owned(), ScriptValue::Int(1));
        params.insert("designated_items".to_owned(), ScriptValue::Int(2));
        params.insert("world_extra_overflow".to_owned(), ScriptValue::Int(4));
        rt.spawn_instance(10, "reconnect_digest.pscript", params)
            .unwrap();

        let open_1 = rt.step_tick(
            1,
            &[InteractionIntent {
                session: "local".to_owned(),
                sequence: 1,
                target: 10,
            }],
            None,
        );
        assert!(
            open_1.commands.is_empty(),
            "Check 10: 0 flags/rewards/unlocks on view"
        );
        let lines: Vec<&str> = open_1.dialogue.iter().map(|d| d.text.as_str()).collect();
        let i_needs = lines.iter().position(|&s| s == "1. Needs You").unwrap();
        let i_ment = lines.iter().position(|&s| s == "2. Mentions").unwrap();
        let i_prog = lines.iter().position(|&s| s == "3. Progress").unwrap();
        let i_world = lines.iter().position(|&s| s == "4. World").unwrap();
        let i_res = lines.iter().position(|&s| s == "5. Resume").unwrap();
        assert!(
            i_needs < i_ment && i_ment < i_prog && i_prog < i_world && i_world < i_res,
            "Check 1: Sections must render in exact fixed §2 order: {lines:?}"
        );
        // Oldest item (#101) strictly before #102
        let i_101 = lines
            .iter()
            .position(|&s| s == "Needs You #101: Oldest request waiting.")
            .unwrap();
        let i_102 = lines
            .iter()
            .position(|&s| s == "Needs You #102: Second request waiting.")
            .unwrap();
        assert!(i_101 < i_102, "Oldest Needs You item must render first");
        // World entries between `4. World` and `5. Resume` are newest-first (`source_5` .. `source_1`) and capped at 5
        let world_slice = &lines[i_world + 1..i_res];
        assert_eq!(
            world_slice.len(),
            5,
            "World section must be capped at 5 items even when overflow > 0"
        );
        assert_eq!(world_slice[0], "Square notice board updated.");
        assert_eq!(world_slice[4], "East bridge timber repaired.");
        assert_eq!(lines.last().copied(), Some("Back to where I left off"));

        // Check 2: Survives close/reopen AND full RuntimeCheckpoint JSON restart!
        let saved_json = serde_json::to_string(&rt.checkpoint()).expect("serialize checkpoint");
        let restored_ckpt = serde_json::from_str(&saved_json).expect("deserialize checkpoint");
        let mut restarted_rt = ScriptRuntime::new();
        restarted_rt.register_behavior(art.clone());
        restarted_rt.register_session("local", 1);
        restarted_rt
            .restore(restored_ckpt)
            .expect("restore checkpoint after full restart");

        let open_after_restart = restarted_rt.step_tick(
            2,
            &[InteractionIntent {
                session: "local".to_owned(),
                sequence: 2,
                target: 10,
            }],
            None,
        );
        let after_lines: Vec<&str> = open_after_restart
            .dialogue
            .iter()
            .map(|d| d.text.as_str())
            .collect();
        assert_eq!(
            lines, after_lines,
            "Check 2: Needs You must survive open/close and a full restart unchanged"
        );
    }

    // Check 3: Act and dismiss-with-reason each clear EXACTLY 1 item (and dismiss without reason prompts & clears 0!)
    {
        let mut rt = ScriptRuntime::new();
        rt.register_behavior(art.clone());
        rt.register_session("local", 1);

        // Act (`mode = 2`) clears 1 item (0 -> 1)
        let mut act_params = BTreeMap::new();
        act_params.insert("mode".to_owned(), ScriptValue::Int(2));
        act_params.insert("designated_items".to_owned(), ScriptValue::Int(2));
        rt.spawn_instance(10, "reconnect_digest.pscript", act_params)
            .unwrap();
        let a1 = rt.step_tick(
            1,
            &[InteractionIntent {
                session: "local".to_owned(),
                sequence: 1,
                target: 10,
            }],
            None,
        );
        assert!(a1.commands.is_empty());
        assert_eq!(
            rt.checkpoint().instances[&10].state.get("needs_cleared"),
            Some(&ScriptValue::Int(1)),
            "Check 3a: Act must clear exactly 1 item"
        );

        // Dismiss without reason (`mode = 3, has_dismiss_reason = false`) prompts & clears 0!
        let mut no_reason = BTreeMap::new();
        no_reason.insert("mode".to_owned(), ScriptValue::Int(3));
        no_reason.insert("has_dismiss_reason".to_owned(), ScriptValue::Bool(false));
        rt.spawn_instance(11, "reconnect_digest.pscript", no_reason)
            .unwrap();
        let d0 = rt.step_tick(
            2,
            &[InteractionIntent {
                session: "local".to_owned(),
                sequence: 2,
                target: 11,
            }],
            None,
        );
        assert_eq!(
            d0.dialogue[0].text,
            "Dismiss this? A reason helps the team."
        );
        assert_eq!(
            rt.checkpoint().instances[&11].state.get("needs_cleared"),
            Some(&ScriptValue::Int(0)),
            "Dismiss without reason must clear 0 items"
        );

        // Dismiss with reason (`mode = 3, has_dismiss_reason = true`) clears 1 item; 2nd clear empties queue!
        let mut with_reason = BTreeMap::new();
        with_reason.insert("mode".to_owned(), ScriptValue::Int(3));
        with_reason.insert("designated_items".to_owned(), ScriptValue::Int(1));
        with_reason.insert("has_dismiss_reason".to_owned(), ScriptValue::Bool(true));
        rt.spawn_instance(12, "reconnect_digest.pscript", with_reason)
            .unwrap();
        let _ = rt.step_tick(
            3,
            &[InteractionIntent {
                session: "local".to_owned(),
                sequence: 3,
                target: 12,
            }],
            None,
        );
        assert_eq!(
            rt.checkpoint().instances[&12].state.get("needs_cleared"),
            Some(&ScriptValue::Int(1)),
            "Check 3b: Dismiss with reason must clear exactly 1 item"
        );
        let empty_now = rt.step_tick(
            4,
            &[InteractionIntent {
                session: "local".to_owned(),
                sequence: 4,
                target: 12,
            }],
            None,
        );
        assert_eq!(empty_now.dialogue[0].text, "Nothing needs you right now.");
    }

    // Check 4: A plain broadcast (`designated_responder = false`) NEVER enters Needs You
    {
        let mut rt = ScriptRuntime::new();
        rt.register_behavior(art.clone());
        rt.register_session("local", 1);
        let mut b_params = BTreeMap::new();
        b_params.insert("mode".to_owned(), ScriptValue::Int(4));
        b_params.insert("designated_responder".to_owned(), ScriptValue::Bool(false));
        rt.spawn_instance(20, "reconnect_digest.pscript", b_params)
            .unwrap();
        let before = rt.checkpoint();
        let b_out = rt.step_tick(
            1,
            &[InteractionIntent {
                session: "local".to_owned(),
                sequence: 1,
                target: 20,
            }],
            None,
        );
        assert_eq!(
            b_out.dialogue[0].text,
            "Plain broadcast routed to World only."
        );
        assert!(!b_out.dialogue[0].text.contains("Needs You"));
        assert_eq!(
            before.instances[&20].state,
            rt.checkpoint().instances[&20].state
        );
    }

    // Check 5: Exact-ID search finds known item (#101); near-miss/bad ID (#10, #999) shows ONLY §5 miss line
    {
        let mut rt = ScriptRuntime::new();
        rt.register_behavior(art.clone());
        rt.register_session("local", 1);

        let mut hit_params = BTreeMap::new();
        hit_params.insert("mode".to_owned(), ScriptValue::Int(5));
        hit_params.insert("search_id".to_owned(), ScriptValue::Int(101));
        rt.spawn_instance(30, "reconnect_digest.pscript", hit_params)
            .unwrap();

        for (inst_id, bad_id) in [(31_u64, 10_i64), (32_u64, 999_i64)] {
            let mut miss_params = BTreeMap::new();
            miss_params.insert("mode".to_owned(), ScriptValue::Int(5));
            miss_params.insert("search_id".to_owned(), ScriptValue::Int(bad_id));
            rt.spawn_instance(inst_id, "reconnect_digest.pscript", miss_params)
                .unwrap();
        }

        let hit = rt.step_tick(
            1,
            &[InteractionIntent {
                session: "local".to_owned(),
                sequence: 1,
                target: 30,
            }],
            None,
        );
        assert_eq!(hit.dialogue.len(), 1);
        assert_eq!(hit.dialogue[0].text, "Match #101: Oldest request waiting.");

        for (seq, inst_id) in [(2_u64, 31_u64), (3_u64, 32_u64)] {
            let miss = rt.step_tick(
                seq,
                &[InteractionIntent {
                    session: "local".to_owned(),
                    sequence: seq,
                    target: inst_id,
                }],
                None,
            );
            assert_eq!(
                miss.dialogue.len(),
                1,
                "Check 5: Bad ID must show the §5 miss line and nothing else"
            );
            assert_eq!(
                miss.dialogue[0].text,
                "No match for that ID. Check and retry."
            );
            assert!(miss.commands.is_empty());
        }
    }

    // Check 6: Trail view opens full thread in order WITHOUT moving `digest_cursor` (or any state/flags)
    {
        let mut rt = ScriptRuntime::new();
        rt.register_behavior(art.clone());
        rt.register_session("local", 1);
        let mut t_params = BTreeMap::new();
        t_params.insert("mode".to_owned(), ScriptValue::Int(6));
        rt.spawn_instance(40, "reconnect_digest.pscript", t_params)
            .unwrap();

        let before = rt.checkpoint();
        let t_out = rt.step_tick(
            1,
            &[InteractionIntent {
                session: "local".to_owned(),
                sequence: 1,
                target: 40,
            }],
            None,
        );
        let trail_lines: Vec<&str> = t_out.dialogue.iter().map(|d| d.text.as_str()).collect();
        assert_eq!(
            trail_lines,
            vec![
                "Trail #101-1: Timber order posted.",
                "Trail #101-2: Direct reply on thread #101.",
            ]
        );
        assert!(
            t_out.commands.is_empty(),
            "Check 10: 0 flags/rewards on trail view"
        );
        assert_eq!(
            before.instances[&40].state.get("digest_cursor"),
            rt.checkpoint().instances[&40].state.get("digest_cursor"),
            "Check 6: Trail view must never move the digest cursor"
        );
        assert_eq!(
            before.instances[&40].state,
            rt.checkpoint().instances[&40].state
        );
    }

    // Check 7: Partial-sync state shows exact line first, then fills on next check
    {
        let mut rt = ScriptRuntime::new();
        rt.register_behavior(art.clone());
        rt.register_session("local", 1);
        let mut s_params = BTreeMap::new();
        s_params.insert("mode".to_owned(), ScriptValue::Int(8));
        rt.spawn_instance(50, "reconnect_digest.pscript", s_params)
            .unwrap();

        let p1 = rt.step_tick(
            1,
            &[InteractionIntent {
                session: "local".to_owned(),
                sequence: 1,
                target: 50,
            }],
            None,
        );
        assert_eq!(p1.dialogue.len(), 1);
        assert_eq!(
            p1.dialogue[0].text,
            "Still catching up - showing what we have."
        );
        assert!(p1.commands.is_empty());

        let p2 = rt.step_tick(
            2,
            &[InteractionIntent {
                session: "local".to_owned(),
                sequence: 2,
                target: 50,
            }],
            None,
        );
        let filled: Vec<&str> = p2.dialogue.iter().map(|d| d.text.as_str()).collect();
        assert_eq!(filled.first().copied(), Some("While You Were Away"));
        assert_eq!(filled.last().copied(), Some("Back to where I left off"));
        assert!(p2.commands.is_empty());
    }

    // Check 8: Resume returns to `resume_target` (last safe moment), once!
    {
        let mut rt = ScriptRuntime::new();
        rt.register_behavior(art);
        rt.register_session("local", 1);
        let mut r_params = BTreeMap::new();
        r_params.insert("mode".to_owned(), ScriptValue::Int(7));
        r_params.insert(
            "resume_target".to_owned(),
            ScriptValue::Text("Orchard Gate Safe Bench".to_owned()),
        );
        rt.spawn_instance(60, "reconnect_digest.pscript", r_params)
            .unwrap();

        let r1 = rt.step_tick(
            1,
            &[InteractionIntent {
                session: "local".to_owned(),
                sequence: 1,
                target: 60,
            }],
            None,
        );
        let r1_lines: Vec<&str> = r1.dialogue.iter().map(|d| d.text.as_str()).collect();
        assert_eq!(
            r1_lines,
            vec!["Back to where I left off", "Orchard Gate Safe Bench"]
        );
        assert!(r1.commands.is_empty());

        let r2 = rt.step_tick(
            2,
            &[InteractionIntent {
                session: "local".to_owned(),
                sequence: 2,
                target: 60,
            }],
            None,
        );
        assert_eq!(r2.dialogue.len(), 1);
        assert_eq!(r2.dialogue[0].text, "Already at last safe moment.");
    }
}

#[test]
fn t103_reconnect_digest_scene_loads_cleanly_guards_dirty_edits_plays_and_exposes_f1_recipe() {
    let mut studio = StudioState::new_with_sample();

    studio.paint_tile_at(IVec2::new(0, 0), None).unwrap();
    assert!(studio.has_any_unsaved_changes());
    studio.request_open_digest_template();
    assert_eq!(
        studio.modal,
        Some(StudioModal::UnsavedChangesPrompt {
            pending: PendingDestructiveAction::OpenDigestTemplate
        })
    );
    studio.confirm_discard_and_continue().unwrap();

    assert_eq!(studio.doc.name, "Reconnect Digest");
    assert!(!studio.has_any_unsaved_changes());
    assert!(
        studio.problems.is_empty(),
        "Reconnect Digest must validate with Problems 0: {:?}",
        studio.problems
    );
    let scene_issues = validate_scene(&studio.doc, &studio.registry, &studio.prefabs, &[]);
    assert!(
        scene_issues.is_empty(),
        "Reconnect Digest must validate with 0 scene issues: {scene_issues:?}"
    );
    assert!(BehaviorTemplateKind::ALL.contains(&BehaviorTemplateKind::ReconnectDigest));
    assert!(BehaviorTemplateKind::ALL.len() >= 11);

    let manual = studio.scripts.behavior_registry.offline_manual();
    let entry = manual
        .iter()
        .find(|e| e.symbol == "Recipe: Reconnect Digest")
        .expect("missing offline F1 manual entry `Recipe: Reconnect Digest`");
    assert_eq!(entry.kind_badge, "Recipe");
    assert!(entry.summary.is_ascii());
    assert!(entry.signature.is_ascii());
    assert!(entry.example_pscript.is_ascii());
    for lig in [">=", "<=", "!=", "->"] {
        assert!(
            !entry.signature.contains(lig),
            "`Recipe: Reconnect Digest` signature contains Hack ligature pair `{lig}`"
        );
    }

    studio.scripts.selected_manual_symbol = "Recipe: Reconnect Digest".to_owned();
    studio.scripts.run_selected_manual_example().unwrap();
    assert_eq!(
        studio
            .scripts
            .example_preview
            .as_ref()
            .unwrap()
            .latest_line
            .as_deref(),
        Some("Back to where I left off")
    );

    let snapshot_before_play = studio.doc.clone();
    studio.start_play().unwrap();
    assert!(studio.pie.is_some());
    studio.step_play(1.0 / 60.0, glam::Vec2::new(1.0, 0.0));
    studio.stop_play();
    assert_eq!(studio.doc, snapshot_before_play);
    assert!(!studio.undo.is_dirty());
}
