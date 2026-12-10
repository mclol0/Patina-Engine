use super::{AccessTree, Bridge, Input, Request, Role};
use accesskit::{
    Action, ActionData, ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler, Live,
    Node, NodeId, Rect, TreeId, TreeInfo, TreeUpdate,
};
use std::collections::BTreeMap;
const ROOT: NodeId = NodeId(u64::MAX);
impl AccessTree {
    pub fn native_tree(&self) -> TreeUpdate {
        let mut nodes = BTreeMap::new();
        let mut root = Node::new(accesskit::Role::Window);
        root.set_label(self.title.as_str());
        nodes.insert(ROOT, root);
        for n in &self.nodes {
            let Ok(id) = n.id.parse::<u64>() else {
                continue;
            };
            let id = NodeId(id);
            let mut node = Node::new(match n.role {
                Role::Button => accesskit::Role::Button,
                Role::Label => accesskit::Role::Label,
                Role::TextInput => accesskit::Role::TextInput,
                Role::Dialog => accesskit::Role::Dialog,
                Role::Status => accesskit::Role::Status,
                Role::Progress => accesskit::Role::ProgressIndicator,
                Role::Image => accesskit::Role::Image,
                Role::Group => accesskit::Role::Group,
            });
            node.set_label(n.label.as_str());
            if !n.value.is_empty() || n.role == Role::TextInput {
                node.set_value(n.value.as_str());
            }
            if let Some([value, max]) = n.range {
                node.set_min_numeric_value(0.);
                node.set_max_numeric_value(max);
                node.set_numeric_value(value);
            }
            let [x0, y0, x1, y1] = n.bounds;
            node.set_bounds(Rect { x0, y0, x1, y1 });
            if !n.enabled {
                node.set_disabled();
            }
            if n.enabled && n.focusable {
                node.add_action(Action::Focus);
            }
            if n.enabled && n.role == Role::Button {
                node.add_action(Action::Click);
            }
            if n.enabled && n.role == Role::TextInput {
                node.add_action(Action::SetValue);
            }
            if n.role == Role::Status {
                node.set_live(Live::Polite);
            }
            let parent = n
                .parent
                .as_ref()
                .and_then(|p| p.parse().ok())
                .map(NodeId)
                .unwrap_or(ROOT);
            if let Some(p) = nodes.get_mut(&parent) {
                p.push_child(id);
            }
            nodes.insert(id, node);
        }
        TreeUpdate {
            nodes: nodes.into_iter().collect(),
            tree: Some(TreeInfo::new(ROOT)),
            tree_id: TreeId::ROOT,
            focus: self
                .focused
                .as_ref()
                .and_then(|id| id.parse().ok())
                .map(NodeId)
                .unwrap_or(ROOT),
        }
    }
}
impl ActivationHandler for Bridge {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.snapshot().1.map(|t| t.native_tree())
    }
}
impl ActionHandler for Bridge {
    fn do_action(&mut self, r: ActionRequest) {
        let input = match (r.action, r.data) {
            (Action::Focus, _) => Input::Focus,
            (Action::Click, _) => Input::Activate,
            (Action::SetValue, Some(ActionData::Value(v))) => Input::SetValue {
                value: v.into_string(),
            },
            _ => return,
        };
        self.send(Request {
            id: r.target_node.0.to_string(),
            input,
        });
    }
}
impl DeactivationHandler for Bridge {
    fn deactivate_accessibility(&mut self) {}
}
pub(crate) struct Desktop {
    pub adapter: accesskit_winit::Adapter,
    pub bridge: Bridge,
    revision: u64,
    ime: bool,
    keyboard: Keyboard,
}
impl Desktop {
    pub fn new(
        event_loop: &winit::event_loop::ActiveEventLoop,
        w: &winit::window::Window,
        bridge: Bridge,
    ) -> Self {
        let adapter = accesskit_winit::Adapter::with_direct_handlers(
            event_loop,
            w,
            bridge.clone(),
            bridge.clone(),
            bridge.clone(),
        );
        Self {
            adapter,
            bridge,
            revision: 0,
            ime: false,
            keyboard: Keyboard::default(),
        }
    }
    pub fn sync(&mut self, w: &winit::window::Window) {
        let (rev, tree) = self.bridge.snapshot();
        if rev == self.revision {
            return;
        }
        self.revision = rev;
        if let Some(t) = tree {
            self.adapter.update_if_active(|| t.native_tree());
            let field = t.focused.as_ref().and_then(|id| {
                t.nodes
                    .iter()
                    .find(|n| &n.id == id && n.role == Role::TextInput)
            });
            let enabled = field.is_some();
            if self.ime != enabled {
                w.set_ime_allowed(enabled);
                self.ime = enabled;
            }
            if let Some(n) = field {
                let [x, y, r, b] = n.bounds;
                w.set_ime_cursor_area(
                    winit::dpi::PhysicalPosition::new(x, y),
                    winit::dpi::PhysicalSize::new((r - x).max(1.) as u32, (b - y).max(1.) as u32),
                );
            }
        }
    }
    pub fn input(&mut self, e: &winit::event::WindowEvent) -> bool {
        self.keyboard.input(&self.bridge, e)
    }
}
#[derive(Default)]
struct Keyboard {
    shift: bool,
    composing: bool,
}
impl Keyboard {
    fn input(&mut self, bridge: &Bridge, e: &winit::event::WindowEvent) -> bool {
        use winit::{
            event::{ElementState, Ime, WindowEvent},
            keyboard::{Key, NamedKey},
        };
        if let WindowEvent::ModifiersChanged(modifiers) = e {
            self.shift = modifiers.state().shift_key();
            return false;
        }
        if let WindowEvent::KeyboardInput { event, .. } = e
            && event.logical_key == Key::Named(NamedKey::Tab)
        {
            let Some(id) = bridge.snapshot().1.and_then(|s| s.focused.clone()) else {
                return false;
            };
            if event.state == ElementState::Pressed && !event.repeat {
                bridge.send(Request {
                    id,
                    input: if self.shift {
                        Input::FocusPrevious
                    } else {
                        Input::FocusNext
                    },
                });
            }
            return true;
        }
        let Some(id) = bridge.focused_text() else {
            self.composing = false;
            return false;
        };
        let input = match e {
            WindowEvent::Ime(Ime::Preedit(text, _)) => {
                self.composing = !text.is_empty();
                Input::Preedit { text: text.clone() }
            }
            WindowEvent::Ime(Ime::Commit(text)) => {
                self.composing = false;
                Input::Commit { text: text.clone() }
            }
            WindowEvent::Ime(Ime::Disabled) | WindowEvent::Focused(false) => {
                self.composing = false;
                Input::CancelComposition
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if self.composing {
                    return true;
                }
                match &event.logical_key {
                    Key::Named(NamedKey::ArrowLeft) => Input::Left,
                    Key::Named(NamedKey::ArrowRight) => Input::Right,
                    Key::Named(NamedKey::Home) => Input::Home,
                    Key::Named(NamedKey::End) => Input::End,
                    Key::Named(NamedKey::Backspace) => Input::Backspace,
                    Key::Named(NamedKey::Delete) => Input::Delete,
                    _ => match event.text.as_deref() {
                        Some(s) if !s.is_empty() && !s.chars().any(char::is_control) => {
                            Input::Commit { text: s.into() }
                        }
                        _ => return false,
                    },
                }
            }
            _ => return false,
        };
        bridge.send(Request { id, input });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_access::AccessNode;
    use winit::event::{Ime, WindowEvent};
    #[test]
    fn input_method_preedit_commit_and_cancel_reach_the_focused_game_field() {
        let bridge = Bridge::default();
        let mut keys = Keyboard::default();
        let preedit = WindowEvent::Ime(Ime::Preedit("か".into(), Some((0, 3))));
        assert!(!keys.input(&bridge, &preedit));
        bridge.publish(AccessTree {
            title: "Game".into(),
            focused: Some("9".into()),
            nodes: vec![AccessNode {
                id: "9".into(),
                parent: None,
                role: Role::TextInput,
                label: "Name".into(),
                value: "".into(),
                enabled: true,
                focusable: true,
                bounds: [0., 0., 100., 20.],
                range: None,
            }],
        });
        assert!(keys.input(&bridge, &preedit));
        assert!(keys.input(&bridge, &WindowEvent::Ime(Ime::Commit("海".into()))));
        assert!(keys.input(&bridge, &WindowEvent::Ime(Ime::Disabled)));
        assert_eq!(
            bridge
                .drain()
                .into_iter()
                .map(|r| r.input)
                .collect::<Vec<_>>(),
            vec![
                Input::Preedit { text: "か".into() },
                Input::Commit { text: "海".into() },
                Input::CancelComposition
            ]
        );
    }
}
