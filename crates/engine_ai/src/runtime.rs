use crate::{AgentSenses, AiFrame, Blackboard, Brain, CompiledBrain, Fact, Node, Perception};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub const HISTORY: usize = 16;
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Success,
    Failure,
    Running,
}

/// Game handlers can persist typed game facts. Sensing keys belong to the engine.
/// A handler can emit a movement/talk/etc. intent by returning Running; the game
/// reads the selected action from the decision at its normal fixed-step boundary.
pub struct ActionContext<'a> {
    pub tick: u64,
    pub agent: u64,
    board: &'a mut Blackboard,
    defaults: &'a Blackboard,
}
impl ActionContext<'_> {
    pub fn board(&self) -> &Blackboard {
        self.board
    }
    pub fn set(&mut self, key: &str, value: Fact) -> Result<(), String> {
        if self
            .defaults
            .get(key)
            .is_none_or(|v| std::mem::discriminant(&value) != std::mem::discriminant(v))
            || matches!(&value,Fact::Text(t) if t.len()>256)
        {
            return Err(format!(
                "undeclared, reserved or wrongly typed action fact {key}"
            ));
        }
        self.board.insert(key.into(), value);
        Ok(())
    }
}
pub(crate) type Handler = std::sync::Arc<dyn Fn(&mut ActionContext) -> Status + Send + Sync>;
#[derive(Default)]
pub struct ActionRegistry {
    pub(crate) handlers: BTreeMap<String, Handler>,
}
impl std::fmt::Debug for ActionRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.handlers.keys()).finish()
    }
}
impl ActionRegistry {
    pub fn register(
        &mut self,
        name: &str,
        f: impl Fn(&mut ActionContext) -> Status + Send + Sync + 'static,
    ) -> Result<(), String> {
        if !crate::brain::valid_name(name) || self.handlers.contains_key(name) {
            return Err(format!("invalid or duplicate game action {name}"));
        }
        self.handlers.insert(name.into(), std::sync::Arc::new(f));
        Ok(())
    }
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct Score {
    pub utility: String,
    pub child: String,
    pub score: i32,
}
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct NodeResult {
    pub node: String,
    pub status: Status,
}
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    #[serde(with = "crate::decimal")]
    pub tick: u64,
    pub status: Status,
    pub node: String,
    pub last_action: Option<String>,
    pub scores: Vec<Score>,
    /// Completed node visits in evaluation order, including failed selector branches.
    pub trace: Vec<NodeResult>,
    pub visited: u16,
}
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct InspectorFrame {
    #[serde(with = "crate::decimal")]
    pub entity: u64,
    pub blackboard: Blackboard,
    pub perception: Perception,
    pub recent: Vec<Decision>,
}

pub struct BrainState {
    compiled: CompiledBrain,
    board: Blackboard,
    perception: Perception,
    running_sequences: BTreeMap<String, usize>,
    history: VecDeque<Decision>,
    entity: Option<u64>,
}
impl BrainState {
    pub fn new(brain: &CompiledBrain) -> Self {
        let mut board = brain.0.data.blackboard.clone();
        board.extend(crate::perception::defaults());
        Self {
            compiled: brain.clone(),
            board,
            perception: Perception::default(),
            running_sequences: BTreeMap::new(),
            history: VecDeque::new(),
            entity: None,
        }
    }
    pub fn board(&self) -> &Blackboard {
        &self.board
    }
    pub fn last_decision(&self) -> Option<&Decision> {
        self.history.back()
    }
    pub fn inspect(&self) -> Option<InspectorFrame> {
        Some(InspectorFrame {
            entity: self.entity?,
            blackboard: self.board.clone(),
            perception: self.perception.clone(),
            recent: self.history.iter().cloned().collect(),
        })
    }
    pub fn tick(&mut self, frame: &AiFrame, agent: &AgentSenses) -> Result<&Decision, String> {
        if self.entity.is_some_and(|id| id != agent.body.id)
            || self
                .history
                .back()
                .is_some_and(|last| last.tick >= frame.tick)
        {
            return Err("brain state requires the same NPC and increasing fixed ticks".into());
        }
        if [frame.targets.len(), frame.sounds.len(), frame.damage.len()]
            .into_iter()
            .any(|n| n > 256)
        {
            return Err("sensing input exceeds 256 entries per category".into());
        }
        let brain = &self.compiled.0.data;
        self.entity = Some(agent.body.id);
        self.perception
            .update(frame, agent, brain.senses, &brain.schedule, &mut self.board);
        let mut out = Decision {
            tick: frame.tick,
            status: Status::Failure,
            node: brain.root.clone(),
            last_action: None,
            scores: Vec::new(),
            trace: Vec::new(),
            visited: 0,
        };
        let mut run = Evaluation {
            brain,
            actions: &self.compiled.0.actions,
            ctx: ActionContext {
                tick: frame.tick,
                agent: agent.body.id,
                board: &mut self.board,
                defaults: &brain.blackboard,
            },
            running: &mut self.running_sequences,
            active: BTreeSet::new(),
            out: &mut out,
        };
        let status = run.evaluate(&brain.root);
        run.running.retain(|id, _| run.active.contains(id));
        out.status = status;
        if self.history.len() == HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(out);
        Ok(self.history.back().expect("just pushed"))
    }
}

struct Evaluation<'a> {
    brain: &'a Brain,
    actions: &'a ActionRegistry,
    ctx: ActionContext<'a>,
    running: &'a mut BTreeMap<String, usize>,
    active: BTreeSet<String>,
    out: &'a mut Decision,
}
impl Evaluation<'_> {
    fn evaluate(&mut self, id: &str) -> Status {
        self.out.visited += 1;
        let result = match &self.brain.nodes[id] {
            Node::Action { action } => {
                self.out.node = id.into();
                self.out.last_action = Some(action.clone());
                self.actions.handlers[action](&mut self.ctx)
            }
            Node::Condition { when } => {
                self.out.node = id.into();
                if when.check(self.ctx.board) {
                    Status::Success
                } else {
                    Status::Failure
                }
            }
            Node::Selector { children } => {
                let mut status = Status::Failure;
                for child in children {
                    status = self.evaluate(child);
                    if status != Status::Failure {
                        break;
                    }
                }
                status
            }
            Node::Sequence { children, resume } => {
                let mut status = Status::Success;
                let start = self.running.get(id).copied().unwrap_or_default();
                for (i, child) in children.iter().enumerate().skip(start) {
                    status = self.evaluate(child);
                    if *resume && status == Status::Running {
                        self.running.insert(id.into(), i);
                        self.active.insert(id.into());
                    }
                    if status != Status::Success {
                        break;
                    }
                }
                status
            }
            Node::Utility { choices } => {
                let mut best = None;
                for choice in choices {
                    let sum = choice
                        .weights
                        .iter()
                        .filter(|w| w.when.check(self.ctx.board))
                        .fold(i64::from(choice.base), |a, w| a + i64::from(w.add));
                    let score = sum.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
                    self.out.scores.push(Score {
                        utility: id.into(),
                        child: choice.child.clone(),
                        score,
                    });
                    if best.is_none_or(|(_, s)| score > s) {
                        best = Some((&choice.child, score));
                    }
                }
                self.evaluate(best.expect("validated utility has children").0)
            }
        };
        self.out.trace.push(NodeResult {
            node: id.into(),
            status: result,
        });
        result
    }
}
