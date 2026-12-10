//! Deterministic round-robin scheduler for individual A* searches and shared flow fields.
use crate::{
    Cell, FlowField, FlowStatus, NavGrid, NavQuery, Path, Search, SearchStatus, Traversal, Waypoint,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Bound::{Excluded, Unbounded},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteKind {
    Individual,
    SharedGoal,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RouteStep {
    Pending,
    Unreachable,
    Arrived,
    Next(Waypoint),
}
#[derive(Clone, Debug, Ord, PartialOrd, Eq, PartialEq)]
enum JobKey {
    Individual(u64),
    Shared(Cell, Traversal),
}
enum Work {
    Search {
        search: Search,
        result: SearchStatus,
    },
    Flow {
        field: FlowField,
        status: FlowStatus,
    },
}
struct Job {
    users: u64,
    work: Work,
}
#[derive(Default)]
pub struct RouteQueue {
    agents: BTreeMap<u64, JobKey>,
    jobs: BTreeMap<JobKey, Job>,
    ready: BTreeSet<JobKey>,
    cursor: Option<JobKey>,
    revision: Option<u64>,
}
impl RouteQueue {
    /// Replacing or cancelling the last subscriber releases the shared field. Register a goal
    /// once per agent, then consult `next` as the agent moves.
    pub fn request(&mut self, grid: &NavGrid, agent: u64, query: NavQuery, kind: RouteKind) {
        let key = match kind {
            RouteKind::Individual => JobKey::Individual(agent),
            RouteKind::SharedGoal => JobKey::Shared(query.goal, query.traversal.clone()),
        };
        if kind == RouteKind::SharedGoal && self.agents.get(&agent) == Some(&key) {
            return;
        }
        self.cancel(agent);
        if let Some(job) = self.jobs.get_mut(&key) {
            job.users += 1;
        } else {
            let work = match kind {
                RouteKind::Individual => Work::Search {
                    search: Search::new(grid, query),
                    result: SearchStatus::Pending,
                },
                RouteKind::SharedGoal => Work::Flow {
                    field: FlowField::new(grid, query.goal, query.traversal),
                    status: FlowStatus::Pending,
                },
            };
            self.jobs.insert(key.clone(), Job { users: 1, work });
            self.ready.insert(key.clone());
        }
        self.agents.insert(agent, key);
    }
    pub fn cancel(&mut self, agent: u64) {
        let Some(key) = self.agents.remove(&agent) else {
            return;
        };
        let job = self.jobs.get_mut(&key).expect("agent is subscribed to job");
        job.users -= 1;
        if job.users == 0 {
            self.jobs.remove(&key);
            self.ready.remove(&key);
        }
    }
    pub fn job_count(&self) -> usize {
        self.jobs.len()
    }
    /// One global expansion cap per simulation tick. Ordering uses persistent agent IDs and
    /// canonical goal/profile values, independent of ECS iteration or subscription order.
    pub fn advance(&mut self, grid: &NavGrid, budget: u32) -> u32 {
        if self.revision != Some(grid.revision()) {
            self.ready = self.jobs.keys().cloned().collect();
            self.revision = Some(grid.revision());
            self.cursor = None;
        }
        let mut spent = 0;
        while spent < budget && !self.ready.is_empty() {
            let next = self
                .cursor
                .as_ref()
                .and_then(|last| self.ready.range((Excluded(last), Unbounded)).next())
                .or_else(|| self.ready.first())
                .cloned()
                .expect("ready set contains a job");
            let job = self.jobs.get_mut(&next).expect("ready job exists");
            let (cost, done) = match &mut job.work {
                Work::Search { search, result } => {
                    *result = search.advance(grid, 1);
                    (search.last_expansions(), *result != SearchStatus::Pending)
                }
                Work::Flow { field, status } => {
                    *status = field.advance(grid, 1);
                    (field.last_expansions(), *status == FlowStatus::Complete)
                }
            };
            spent += cost;
            if done {
                self.ready.remove(&next);
            }
            self.cursor = Some(next);
        }
        spent
    }
    /// Advance the queue after updating blockers. Pending covers regions that have not yet
    /// settled and paths waiting for a new grid revision.
    pub fn next(&self, grid: &NavGrid, agent: u64, cell: Cell) -> Option<RouteStep> {
        let job = self.jobs.get(self.agents.get(&agent)?)?;
        if self.revision != Some(grid.revision()) {
            return Some(RouteStep::Pending);
        }
        let step = match &job.work {
            Work::Flow { field, status } => {
                if field.revision() != grid.revision() {
                    RouteStep::Pending
                } else if let Some(edge) = field.next(cell) {
                    RouteStep::Next(Waypoint {
                        cell: edge.to,
                        link: edge.link.clone(),
                    })
                } else if field.distance(cell) == Some(0) {
                    RouteStep::Arrived
                } else if *status == FlowStatus::Complete {
                    RouteStep::Unreachable
                } else {
                    RouteStep::Pending
                }
            }
            Work::Search { result, .. } => match result {
                SearchStatus::Pending => RouteStep::Pending,
                SearchStatus::NoPath if !self.ready.contains(self.agents.get(&agent)?) => {
                    RouteStep::Unreachable
                }
                SearchStatus::Found(Path {
                    steps, revision, ..
                }) if *revision == grid.revision() => {
                    match steps.iter().position(|p| p.cell == cell) {
                        Some(i) => steps
                            .get(i + 1)
                            .cloned()
                            .map_or(RouteStep::Arrived, RouteStep::Next),
                        None => RouteStep::Unreachable,
                    }
                }
                _ => RouteStep::Pending,
            },
        };
        Some(step)
    }
}
