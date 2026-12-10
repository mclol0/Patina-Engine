use super::*;
use egui::accesskit::{Action, ActionData, ActionRequest, NodeId, TreeId};

#[test]
fn editing_an_empty_tween_library_keeps_bad_json_in_the_draft_until_apply() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let registry = engine_scene::ComponentRegistry::with_engine_defaults();
    let field = registry
        .get("engine.tweens")
        .unwrap()
        .field("clips")
        .unwrap();
    let mut state = StudioUiInteraction::new();
    let baseline = json!({});
    let mut frame = |events: Vec<egui::Event>| {
        let mut applied = None;
        let mut output = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                applied = render_field_widget(
                    ui,
                    SceneEntityId(1),
                    "engine.tweens",
                    field,
                    &baseline,
                    &mut state,
                    &mut || 0,
                );
            },
        );
        output.textures_delta.clear();
        (output.platform_output.accesskit_update.unwrap(), applied)
    };
    let (tree, _) = frame(vec![]);
    let text = tree
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::MultilineTextInput)
        .unwrap()
        .0;
    let apply = tree
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Apply Named clips"))
        .unwrap()
        .0;
    let action = |id: NodeId, action, data| {
        egui::Event::AccessKitActionRequest(ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: id,
            data,
        })
    };
    let write = |v: &str| action(text, Action::SetValue, Some(ActionData::Value(v.into())));
    let click = || action(apply, Action::Click, None);
    for bad in ["{", r#"{"open":{"delay":0}}"#] {
        assert!(frame(vec![write(bad)]).1.is_none());
        assert!(frame(vec![click()]).1.is_none());
        assert!(
            frame(vec![])
                .0
                .nodes
                .iter()
                .any(|(_, n)| n.value() == Some(bad))
        );
    }
    let valid = r#"{"open":{"delay":6}}"#;
    assert!(frame(vec![write(valid)]).1.is_none());
    assert_eq!(
        frame(vec![click()]).1,
        Some((json!({"open":{"delay":6}}), None))
    );
}
