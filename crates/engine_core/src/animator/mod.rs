//! Deterministic named sprite states. Transition order is descending priority then authored
//! order, with at most one transition per fixed tick. Trigger edges latch until explicitly
//! cleared or used by the winning transition.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub initial: String,
    pub states: BTreeMap<String, State>,
    #[serde(default)]
    pub parameters: BTreeMap<String, Parameter>,
    #[serde(default)]
    pub transitions: Vec<Transition>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub clip: String,
    #[serde(default)]
    pub mode: Mode,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Authored,
    Loop,
    Once,
    PingPong,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Parameter {
    Bool {
        #[serde(default)]
        default: bool,
    },
    Int {
        #[serde(default)]
        default: i32,
    },
    Trigger,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    pub id: String,
    /// An omitted source allows interruption from any other state.
    #[serde(default)]
    pub from: Option<String>,
    pub to: String,
    #[serde(default)]
    pub priority: i16,
    #[serde(default)]
    pub min_ticks: u32,
    #[serde(default)]
    pub on_finished: bool,
    #[serde(default)]
    pub conditions: Vec<Condition>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Condition {
    Bool {
        parameter: String,
        equals: bool,
    },
    Int {
        parameter: String,
        op: Comparison,
        value: i32,
    },
    Trigger {
        parameter: String,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Comparison {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}
impl Comparison {
    fn test(self, a: i32, b: i32) -> bool {
        match self {
            Self::Eq => a == b,
            Self::Ne => a != b,
            Self::Lt => a < b,
            Self::Le => a <= b,
            Self::Gt => a > b,
            Self::Ge => a >= b,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Bool(bool),
    Int(i32),
}
pub fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|x| x.is_ascii_alphanumeric() || b"_.-".contains(&x))
}
impl Definition {
    pub fn validate(&self) -> Result<(), String> {
        if self.states.is_empty()
            || self.states.len() > 256
            || !self.states.contains_key(&self.initial)
        {
            return Err("initial must name one of 1..256 states".into());
        }
        if self.parameters.len() > 128 || self.transitions.len() > 1024 {
            return Err("animator exceeds 128 parameters or 1024 transitions".into());
        }
        for (id, state) in &self.states {
            if !valid_id(id)
                || state.clip.trim().is_empty()
                || state.clip.len() > 4096
                || state.clip.chars().any(char::is_control)
            {
                return Err(format!("invalid state ID or clip at states.{id}"));
            }
        }
        if let Some(id) = self.parameters.keys().find(|id| !valid_id(id)) {
            return Err(format!("invalid parameter ID {id}"));
        }
        let mut ids = BTreeSet::new();
        for t in &self.transitions {
            if !valid_id(&t.id) || !ids.insert(&t.id) {
                return Err(format!("invalid or duplicate transition ID {}", t.id));
            }
            if !self.states.contains_key(&t.to)
                || t.from
                    .as_ref()
                    .is_some_and(|s| !self.states.contains_key(s) || *s == t.to)
            {
                return Err(format!("unknown state or self-transition at {}", t.id));
            }
            if t.conditions.len() > 32 {
                return Err(format!("{} exceeds 32 conditions", t.id));
            }
            for c in &t.conditions {
                let (parameter, valid) = match c {
                    Condition::Bool { parameter, .. } => (
                        parameter,
                        matches!(self.parameters.get(parameter), Some(Parameter::Bool { .. })),
                    ),
                    Condition::Int { parameter, .. } => (
                        parameter,
                        matches!(self.parameters.get(parameter), Some(Parameter::Int { .. })),
                    ),
                    Condition::Trigger { parameter } => (
                        parameter,
                        matches!(self.parameters.get(parameter), Some(Parameter::Trigger)),
                    ),
                };
                if !valid {
                    return Err(format!(
                        "{} references missing or incompatible parameter {parameter}",
                        t.id
                    ));
                }
            }
        }
        Ok(())
    }
}
impl Default for Definition {
    fn default() -> Self {
        Self {
            initial: "idle".into(),
            states: [(
                "idle".into(),
                State {
                    clip: "default".into(),
                    mode: Mode::Loop,
                },
            )]
            .into(),
            parameters: BTreeMap::new(),
            transitions: Vec::new(),
        }
    }
}
#[derive(Clone, Debug)]
pub struct Controller(Arc<Compiled>);
#[derive(Debug)]
struct Compiled {
    definition: Definition,
    order: Vec<usize>,
}
impl Controller {
    pub fn new(definition: Definition) -> Result<Self, String> {
        definition.validate()?;
        let mut order: Vec<_> = (0..definition.transitions.len()).collect();
        order.sort_by_key(|i| std::cmp::Reverse(definition.transitions[*i].priority));
        Ok(Self(Arc::new(Compiled { definition, order })))
    }
    pub fn definition(&self) -> &Definition {
        &self.0.definition
    }
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Snapshot {
    pub tick: u64,
    pub state: String,
    pub state_ticks: u32,
    pub values: BTreeMap<String, Value>,
    pub pending: BTreeSet<String>,
    pub transition: Option<String>,
}
#[derive(Clone, Debug)]
pub struct Instance {
    controller: Controller,
    frame: Snapshot,
}
impl Instance {
    pub fn new(controller: Controller) -> Self {
        let def = controller.definition();
        let values = def
            .parameters
            .iter()
            .filter_map(|(k, p)| {
                Some((
                    k.clone(),
                    match p {
                        Parameter::Bool { default } => Value::Bool(*default),
                        Parameter::Int { default } => Value::Int(*default),
                        Parameter::Trigger => return None,
                    },
                ))
            })
            .collect();
        let frame = Snapshot {
            tick: 0,
            state: def.initial.clone(),
            state_ticks: 0,
            values,
            pending: BTreeSet::new(),
            transition: None,
        };
        Self { controller, frame }
    }
    pub fn controller(&self) -> &Controller {
        &self.controller
    }
    pub fn snapshot(&self) -> &Snapshot {
        &self.frame
    }
    pub fn state(&self) -> &State {
        &self.controller.definition().states[&self.frame.state]
    }
    pub fn set(&mut self, param: &str, value: Value) -> Result<(), String> {
        if matches!(
            (self.controller.definition().parameters.get(param), &value),
            (Some(Parameter::Bool { .. }), Value::Bool(_))
                | (Some(Parameter::Int { .. }), Value::Int(_))
        ) {
            self.frame.values.insert(param.into(), value);
            Ok(())
        } else {
            Err(format!("unknown parameter or mismatched type at {param}"))
        }
    }
    pub fn trigger(&mut self, param: &str) -> Result<(), String> {
        if !matches!(
            self.controller.definition().parameters.get(param),
            Some(Parameter::Trigger)
        ) {
            return Err(format!("expected trigger parameter {param}"));
        }
        self.frame.pending.insert(param.into());
        Ok(())
    }
    pub fn clear_trigger(&mut self, param: &str) -> Result<(), String> {
        if !matches!(
            self.controller.definition().parameters.get(param),
            Some(Parameter::Trigger)
        ) {
            return Err(format!("expected trigger parameter {param}"));
        }
        self.frame.pending.remove(param);
        Ok(())
    }
    /// Returns true when playback should restart, including on the first tick. A newly
    /// entered state's frame is presented for a full tick before testing transitions.
    pub fn step(&mut self, finished: bool) -> bool {
        let frame = &mut self.frame;
        frame.tick = frame.tick.saturating_add(1);
        frame.transition = None;
        if frame.tick == 1 {
            frame.state_ticks = 1;
            return true;
        }
        for i in &self.controller.0.order {
            let t = &self.controller.definition().transitions[*i];
            if t.to == frame.state
                || t.from.as_ref().is_some_and(|from| *from != frame.state)
                || frame.state_ticks < t.min_ticks
                || (t.on_finished && !finished)
            {
                continue;
            }
            if !t.conditions.iter().all(|c| match c {
                Condition::Bool { parameter, equals } => {
                    frame.values.get(parameter) == Some(&Value::Bool(*equals))
                }
                Condition::Int {
                    parameter,
                    op,
                    value,
                } => {
                    matches!(frame.values.get(parameter),Some(Value::Int(n)) if op.test(*n,*value))
                }
                Condition::Trigger { parameter } => frame.pending.contains(parameter),
            }) {
                continue;
            }
            for c in &t.conditions {
                if let Condition::Trigger { parameter } = c {
                    frame.pending.remove(parameter);
                }
            }
            frame.transition = Some(t.id.clone());
            frame.state.clone_from(&t.to);
            frame.state_ticks = 1;
            return true;
        }
        frame.state_ticks = frame.state_ticks.saturating_add(1);
        false
    }
}
