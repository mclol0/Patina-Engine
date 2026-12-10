use crate::{ActionRegistry, Senses};
use engine_nav::Cell;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_NODES: usize = 128;
pub const MAX_KEYS: usize = 96;
pub(crate) fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.len() <= 96
}

/// Coordinates are integer world pixels. Keys retain their type across action calls.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Fact {
    Flag(bool),
    Number(i32),
    Point(Cell),
    Text(String),
}
pub type Blackboard = BTreeMap<String, Fact>;

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Predicate {
    Equals { key: String, value: Fact },
    AtLeast { key: String, value: i32 },
}
impl Predicate {
    pub(crate) fn check(&self, board: &Blackboard) -> bool {
        match self {
            Self::Equals { key, value } => board.get(key) == Some(value),
            Self::AtLeast { key, value } => {
                matches!(board.get(key), Some(Fact::Number(n)) if n >= value)
            }
        }
    }
    fn validate(&self, board: &Blackboard) -> Result<(), String> {
        if matches!(self, Self::Equals{value:Fact::Text(v),..} if v.len()>256) {
            return Err("predicate text exceeds 256 bytes".into());
        }
        let (key, want) = match self {
            Self::Equals { key, value } => (key, std::mem::discriminant(value)),
            Self::AtLeast { key, .. } => (key, std::mem::discriminant(&Fact::Number(0))),
        };
        if board
            .get(key)
            .is_some_and(|f| std::mem::discriminant(f) == want)
        {
            Ok(())
        } else {
            Err(format!("unknown or wrongly typed blackboard key {key}"))
        }
    }
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Weight {
    pub when: Predicate,
    pub add: i32,
}
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub child: String,
    pub base: i32,
    #[serde(default)]
    pub weights: Vec<Weight>,
}

/// Selectors and sequences are reactive by default. A sequence with `resume` enabled
/// resumes its running action until its parent switches branches. A utility tie chooses the first authored child.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Node {
    Selector {
        children: Vec<String>,
    },
    Sequence {
        children: Vec<String>,
        #[serde(default)]
        resume: bool,
    },
    Utility {
        choices: Vec<Choice>,
    },
    Condition {
        when: Predicate,
    },
    Action {
        action: String,
    },
}
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shift {
    pub at_minute: u16,
    pub activity: String,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Brain {
    pub root: String,
    pub nodes: BTreeMap<String, Node>,
    #[serde(default)]
    pub blackboard: Blackboard,
    #[serde(default)]
    pub senses: Senses,
    #[serde(default)]
    pub schedule: Vec<Shift>,
}

impl Brain {
    pub fn validate(&self) -> Result<(), String> {
        if self.nodes.is_empty() || self.nodes.len() > MAX_NODES {
            return Err("brain needs 1..=128 nodes".into());
        }
        if self.blackboard.len() > MAX_KEYS
            || self
                .blackboard
                .iter()
                .any(|(k, v)| !valid_name(k) || matches!(v,Fact::Text(t) if t.len()>256))
        {
            return Err("invalid blackboard key/value or more than 96 keys".into());
        }
        self.senses.validate()?;
        if self.schedule.len() > 64
            || self
                .schedule
                .windows(2)
                .any(|w| w[0].at_minute >= w[1].at_minute)
            || self
                .schedule
                .iter()
                .any(|s| s.at_minute >= 1440 || !valid_name(&s.activity))
        {
            return Err(
                "schedule needs distinct increasing minutes in 0..1440 and named activities".into(),
            );
        }
        let mut board = self.blackboard.clone();
        for (key, default) in crate::perception::defaults() {
            if board.insert(key.clone(), default).is_some() {
                return Err(format!("engine sensing owns blackboard key {key}"));
            }
        }
        let mut visited = BTreeSet::new();
        let mut stack = vec![(&self.root, 1_u8)];
        while let Some((id, depth)) = stack.pop() {
            if !valid_name(id) || !visited.insert(id) || depth > 32 {
                return Err(format!("duplicate, cyclic, or excessively deep node {id}"));
            }
            match self
                .nodes
                .get(id)
                .ok_or_else(|| format!("missing node {id}"))?
            {
                Node::Selector { children } | Node::Sequence { children, .. } => {
                    if children.is_empty() || children.len() > MAX_NODES {
                        return Err(format!("invalid children in {id}"));
                    }
                    stack.extend(children.iter().map(|c| (c, depth + 1)));
                }
                Node::Utility { choices } => {
                    if choices.is_empty() || choices.len() > 32 {
                        return Err(format!("utility {id} needs 1..=32 choices"));
                    }
                    for c in choices {
                        if c.weights.len() > 16 {
                            return Err(format!("too many weights in {id}"));
                        }
                        for w in &c.weights {
                            w.when.validate(&board)?;
                        }
                        stack.push((&c.child, depth + 1));
                    }
                }
                Node::Action { action } => {
                    if !valid_name(action) {
                        return Err(format!("invalid action in {id}"));
                    }
                }
                Node::Condition { when } => when.validate(&board)?,
            }
        }
        if visited.len() != self.nodes.len() {
            return Err("unreachable brain node".into());
        }
        Ok(())
    }

    /// Checks all game action bindings before any NPC can run.
    pub fn compile(self, actions: &ActionRegistry) -> Result<CompiledBrain, String> {
        self.validate()?;
        let mut bindings = ActionRegistry::default();
        for node in self.nodes.values() {
            if let Node::Action { action } = node {
                let handler = actions
                    .handlers
                    .get(action)
                    .ok_or_else(|| format!("unregistered game action {action}"))?;
                bindings.handlers.insert(action.clone(), handler.clone());
            }
        }
        Ok(CompiledBrain(std::sync::Arc::new(Program {
            data: self,
            actions: bindings,
        })))
    }
}
#[derive(Debug, Clone)]
pub struct CompiledBrain(pub(crate) std::sync::Arc<Program>);
#[derive(Debug)]
pub(crate) struct Program {
    pub data: Brain,
    pub actions: ActionRegistry,
}
