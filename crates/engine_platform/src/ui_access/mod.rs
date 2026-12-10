//! Platform-neutral retained menu semantics and assistive input. Browser and native hosts
//! present this same tree. IDs arrive in tools as decimal strings, preserving generations.
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Group,
    Button,
    Label,
    TextInput,
    Progress,
    Image,
    Dialog,
    Status,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AccessNode {
    pub id: String,
    pub parent: Option<String>,
    pub role: Role,
    pub label: String,
    pub value: String,
    pub enabled: bool,
    pub focusable: bool,
    pub bounds: [f64; 4],
    pub range: Option<[f64; 2]>,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AccessTree {
    pub title: String,
    pub nodes: Vec<AccessNode>,
    pub focused: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Input {
    Focus,
    Activate,
    SetValue { value: String },
    Preedit { text: String },
    Commit { text: String },
    Select { start: u32, end: u32 },
    CancelComposition,
    Backspace,
    Delete,
    Left,
    Right,
    Home,
    End,
    FocusNext,
    FocusPrevious,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub id: String,
    pub input: Input,
}
#[derive(Default)]
struct State {
    tree: Option<Arc<AccessTree>>,
    requests: Vec<Request>,
    revision: u64,
}
/// Shared between the game thread and platform action callbacks. No rendering or document
/// changes occur from a platform callback.
#[derive(Clone, Default)]
pub struct Bridge(Arc<Mutex<State>>);
impl Bridge {
    pub fn publish(&self, next: AccessTree) {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if s.tree.as_deref() != Some(&next) {
            s.tree = Some(Arc::new(next));
            s.revision = s.revision.wrapping_add(1);
        }
    }
    pub fn snapshot(&self) -> (u64, Option<Arc<AccessTree>>) {
        let s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        (s.revision, s.tree.clone())
    }
    pub fn send(&self, request: Request) {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        // Reconcile a native text control even when the game rejects an invalid replacement.
        if matches!(request.input, Input::SetValue { .. }) {
            state.revision = state.revision.wrapping_add(1);
        }
        state.requests.push(request);
    }
    pub fn drain(&self) -> Vec<Request> {
        std::mem::take(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()).requests)
    }
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn focused_text(&self) -> Option<String> {
        let (_, tree) = self.snapshot();
        let t = tree?;
        let id = t.focused.as_ref()?;
        t.nodes
            .iter()
            .find(|n| &n.id == id && n.role == Role::TextInput && n.enabled)
            .map(|n| n.id.clone())
    }
}
#[cfg(not(target_family = "wasm"))]
pub(crate) mod desktop;
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
pub(crate) mod web;
