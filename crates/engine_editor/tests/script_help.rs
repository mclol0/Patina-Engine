//! Exercise Script Help & Edit-in-Text span selection through the same egui frame and accessibility actions as the desktop editor.
#![cfg(not(target_arch = "wasm32"))]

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
