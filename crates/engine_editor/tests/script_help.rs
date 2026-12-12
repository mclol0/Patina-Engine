//! Exercise Script Help & Edit-in-Text span selection through the same egui frame and accessibility actions as the desktop editor.
#![cfg(not(target_family = "wasm"))]

use egui::accesskit::{Action, ActionRequest, NodeId, Role, TreeId, TreeUpdate};
use egui::text_edit::TextEditState;
use egui::{Context, Event, Id, Key, Modifiers, Pos2, RawInput, Rect, TextureId, vec2};
use engine_editor::ui::{StudioUiInteraction, draw_studio_ui};
use engine_editor::{ScriptViewMode, StudioState};

struct HelpUi {
    ctx: Context,
    state: StudioState,
    interaction: StudioUiInteraction,
    width: f32,
}

impl HelpUi {
    fn new(width: f32, view: ScriptViewMode) -> Self {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let mut state = StudioState::new_with_sample();
        state.open_script_for_entity(state.selected_entity.unwrap(), "behaviors/guide.pscript");
        state.scripts.view_mode = view;
        Self {
            ctx,
            state,
            interaction: StudioUiInteraction::new(),
            width,
        }
    }

    fn frame(&mut self, events: Vec<Event>) -> TreeUpdate {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(self.width, 640.0))),
            events,
            ..Default::default()
        };
        let mut out = self.ctx.run_ui(raw, |root| {
            draw_studio_ui(
                root,
                &mut self.state,
                &mut self.interaction,
                TextureId::User(1),
                TextureId::User(2),
                1.0 / 60.0,
            );
        });
        out.textures_delta.clear();
        out.platform_output.accesskit_update.unwrap()
    }

    fn f1(&mut self) -> TreeUpdate {
        let events = [true, false].map(|pressed| Event::Key {
            key: Key::F1,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
        self.frame(events.into());
        self.frame(vec![])
    }

    fn action(&mut self, node: NodeId, action: Action) -> TreeUpdate {
        self.frame(vec![Event::AccessKitActionRequest(ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: node,
            data: None,
        })]);
        self.frame(vec![])
    }
}

fn by_label(tree: &TreeUpdate, label: &str) -> Option<NodeId> {
    tree.nodes
        .iter()
        .find_map(|(id, n)| (n.label() == Some(label)).then_some(*id))
}

#[test]
fn compact_help_opens_the_manual_and_runs_its_offline_example() {
    for width in [1024.0, 1179.0] {
        let mut ui = HelpUi::new(width, ScriptViewMode::Cards);
        let search = "Search the Patina Script manual";
        assert!(by_label(&ui.frame(vec![]), search).is_none());
        let open = ui.f1();
        assert!(by_label(&open, search).is_some());
        let run = by_label(&open, "Run manual example in disposable preview").unwrap();
        let source = ui.state.scripts.active_doc().unwrap().source.clone();
        ui.action(run, Action::Click);
        assert_eq!(
            ui.state
                .scripts
                .example_preview
                .as_ref()
                .unwrap()
                .latest_line
                .as_deref(),
            Some("Lovely weather for a walk!")
        );
        assert_eq!(ui.state.scripts.active_doc().unwrap().source, source);
        assert!(by_label(&ui.f1(), search).is_none());
    }
}

#[test]
fn closing_help_returns_keyboard_input_to_the_same_editor() {
    for (width, view, close_button) in [
        (1440., ScriptViewMode::Text, false),
        (1024., ScriptViewMode::Cards, true),
    ] {
        let mut ui = HelpUi::new(width, view);
        let mut closed = ui.frame(vec![]);
        if by_label(&closed, "Search the Patina Script manual").is_some() {
            closed = ui.f1();
        }
        let editor = closed
            .nodes
            .iter()
            .find_map(|(id, n)| {
                matches!(n.role(), Role::MultilineTextInput | Role::TextInput).then_some(*id)
            })
            .unwrap();
        assert_eq!(ui.action(editor, Action::Focus).focus, editor);
        let open = ui.f1();
        let search = by_label(&open, "Search the Patina Script manual").unwrap();
        let searching = ui.action(search, Action::Focus);
        assert_eq!(searching.focus, search);
        let closed = if close_button {
            ui.action(
                by_label(&searching, "Close offline Help panel").unwrap(),
                Action::Click,
            )
        } else {
            ui.f1()
        };
        assert_eq!(closed.focus, editor);
        ui.frame(vec![Event::Paste("focus-marker".into())]);
        assert!(
            ui.state
                .scripts
                .active_doc()
                .unwrap()
                .source
                .contains("focus-marker")
        );
    }
}

#[test]
fn edit_in_text_reveals_and_selects_actual_source_span() {
    let mut ui = HelpUi::new(1440.0, ScriptViewMode::Cards);
    // Add a procedure call statement (`call helper(who: player)`) so Cards view renders a SourceBacked `Edit in Text` button!
    let custom_src = r#"object Guide
  proc helper(who: Entity)
    say "Hi!" to who
  end

  on interact(player)
    call helper(who: player)
  end
end
"#;
    ui.state.update_active_script_source(custom_src.to_owned());
    let cards_tree = ui.frame(vec![]);
    let edit_in_text_btn = by_label(&cards_tree, "Edit in Text").expect("Edit in Text button");

    let text_tree = ui.action(edit_in_text_btn, Action::Click);
    assert_eq!(ui.state.scripts.view_mode, ScriptViewMode::Text);

    let editor_id = Id::unique("patina_pscript_text_editor");
    assert_eq!(ui.ctx.memory(|m| m.focused()), Some(editor_id));

    let te_state = TextEditState::load(&ui.ctx, editor_id).expect("TextEditState stored");
    let char_range = te_state.cursor.char_range().expect("CCursorRange selected");
    let [lo, hi] = char_range.sorted_cursors();
    let lo_idx: usize = lo.index.into();
    let hi_idx: usize = hi.index.into();
    let selected_slice: String = custom_src
        .chars()
        .skip(lo_idx)
        .take(hi_idx - lo_idx)
        .collect();
    assert_eq!(selected_slice, "call helper(who: player)");

    // Pasting while selected replaces the exact source-backed statement!
    let _ = text_tree;
    ui.frame(vec![Event::Paste(
        "say \"Replaced cleanly!\" to player".into(),
    )]);
    let updated = ui.state.scripts.active_doc().unwrap().source.clone();
    assert!(updated.contains("say \"Replaced cleanly!\" to player"));
    assert!(!updated.contains("call helper(who: player)"));
}

#[test]
fn camera_shake_card_shows_its_label_and_its_manual_example_runs() {
    let mut ui = HelpUi::new(1440.0, ScriptViewMode::Cards);
    let src = r#"object Guide
  on interact(player)
    do patina.camera_shake(to: player, preset: "tremor")
    say "Hold on!" to player
  end
end
"#;
    ui.state.update_active_script_source(src.to_owned());
    let tree = ui.frame(vec![]);
    let caption = "Shake the camera · to: player, preset: \"tremor\"";
    assert!(
        tree.nodes.iter().any(|(_, n)| n.value() == Some(caption)),
        "the action card shows the registered label"
    );
    assert!(
        !tree
            .nodes
            .iter()
            .any(|(_, n)| n.value().is_some_and(|v| v.starts_with("Action · "))),
        "a registered action no longer shows the generic caption"
    );

    // Display-only: the card's one control is Edit in Text, which selects the statement.
    let edit = by_label(&tree, "Edit in Text").expect("Edit in Text on the action card");
    ui.action(edit, Action::Click);
    assert_eq!(ui.state.scripts.view_mode, ScriptViewMode::Text);
    let editor_id = Id::unique("patina_pscript_text_editor");
    let te_state = TextEditState::load(&ui.ctx, editor_id).expect("TextEditState stored");
    let [lo, hi] = te_state
        .cursor
        .char_range()
        .expect("selection")
        .sorted_cursors();
    let (lo, hi): (usize, usize) = (lo.index.into(), hi.index.into());
    let selected: String = src.chars().skip(lo).take(hi - lo).collect();
    assert_eq!(
        selected,
        "do patina.camera_shake(to: player, preset: \"tremor\")"
    );
    assert_eq!(ui.state.scripts.active_doc().unwrap().source, src);

    // The F1 manual lists the action, and its example runs in the disposable preview.
    ui.state.scripts.open_help_for_symbol("patina.camera_shake");
    assert_eq!(
        ui.state.scripts.selected_manual_symbol,
        "patina.camera_shake"
    );
    ui.state
        .scripts
        .run_selected_manual_example()
        .expect("the example runs");
    assert_eq!(
        ui.state
            .scripts
            .example_preview
            .as_ref()
            .unwrap()
            .latest_line
            .as_deref(),
        Some("The old bell booms and the ground shudders.")
    );
    assert_eq!(ui.state.scripts.active_doc().unwrap().source, src);
}

/// While the draft does not parse, the Cards view keeps the last good cards (stale). The camera
/// card keeps its label: the card records `do` versus `call` when it is built.
#[test]
fn stale_camera_shake_card_keeps_its_label() {
    let mut ui = HelpUi::new(1440.0, ScriptViewMode::Cards);
    let src = r#"object Guide
  on interact(player)
    do patina.camera_shake(to: player, preset: "tremor")
    say "Hold on!" to player
  end
end
"#;
    let caption = "Shake the camera · to: player, preset: \"tremor\"";
    let shows = |tree: &TreeUpdate, pred: &dyn Fn(&str) -> bool| {
        tree.nodes.iter().any(|(_, n)| n.value().is_some_and(pred))
    };
    ui.state.update_active_script_source(src.to_owned());
    ui.frame(vec![]);
    let tree = ui.frame(vec![]);
    assert!(!ui.state.scripts.active_doc().unwrap().cards_stale);
    assert!(shows(&tree, &|v| v == caption));

    ui.state.update_active_script_source(format!("oops\n{src}"));
    ui.frame(vec![]);
    let tree = ui.frame(vec![]);
    let doc = ui.state.scripts.active_doc().unwrap();
    assert!(
        doc.cards_stale && doc.compile.ast.is_none(),
        "the draft does not parse"
    );
    assert!(
        shows(&tree, &|v| v.contains("Cards region stale")),
        "the stale banner shows"
    );
    assert!(
        shows(&tree, &|v| v == caption),
        "a stale card keeps its label"
    );
    assert!(
        !shows(&tree, &|v| v.starts_with("Action · ")),
        "no fallback to the generic caption"
    );
}
