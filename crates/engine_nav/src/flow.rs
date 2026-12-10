//! Reverse Dijkstra field shared by agents with the same goal and traversal rules.
use crate::{Cell, Edge, NavGrid, Traversal};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BinaryHeap},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowStatus {
    Pending,
    Complete,
}
struct Record {
    distance: u64,
    next: Option<Edge>,
    settled: bool,
}

pub struct FlowField {
    goal: Cell,
    traversal: Traversal,
    revision: u64,
    frontier: BinaryHeap<Reverse<(u64, Cell)>>,
    records: BTreeMap<Cell, Record>,
    last: u32,
}
impl FlowField {
    pub fn new(grid: &NavGrid, goal: Cell, traversal: Traversal) -> Self {
        let mut field = Self {
            goal,
            traversal,
            revision: grid.revision(),
            frontier: Default::default(),
            records: Default::default(),
            last: 0,
        };
        field.reset(grid);
        field
    }
    fn reset(&mut self, grid: &NavGrid) {
        self.revision = grid.revision();
        self.frontier.clear();
        self.records.clear();
        if grid.passable(self.goal, &self.traversal) {
            self.records.insert(
                self.goal,
                Record {
                    distance: 0,
                    next: None,
                    settled: false,
                },
            );
            self.frontier.push(Reverse((0, self.goal)));
        }
    }
    /// Each heap pop consumes one unit, including superseded distance entries. Already settled
    /// cells have usable exact routes while the rest of the map is being processed.
    pub fn advance(&mut self, grid: &NavGrid, budget: u32) -> FlowStatus {
        self.last = 0;
        if self.revision != grid.revision() {
            self.reset(grid);
        }
        while self.last < budget {
            let Some(Reverse((distance, at))) = self.frontier.pop() else {
                break;
            };
            self.last += 1;
            let record = self
                .records
                .get_mut(&at)
                .expect("frontier entry has a distance");
            if distance != record.distance || record.settled {
                continue;
            }
            record.settled = true;
            grid.predecessors(at, &self.traversal, |edge| {
                let from = edge.to;
                let Some(candidate) = distance.checked_add(u64::from(edge.cost)) else {
                    return;
                };
                let step = Edge {
                    to: at,
                    cost: edge.cost,
                    link: edge.link,
                };
                if let Some(old) = self.records.get(&from)
                    && candidate >= old.distance
                {
                    return;
                }
                self.records.insert(
                    from,
                    Record {
                        distance: candidate,
                        next: Some(step),
                        settled: false,
                    },
                );
                self.frontier.push(Reverse((candidate, from)));
            });
        }
        if self.frontier.is_empty() {
            FlowStatus::Complete
        } else {
            FlowStatus::Pending
        }
    }
    pub fn goal(&self) -> Cell {
        self.goal
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn last_expansions(&self) -> u32 {
        self.last
    }
    /// None until settled, at the goal, or when unreachable. `distance` distinguishes the goal.
    pub fn next(&self, cell: Cell) -> Option<&Edge> {
        self.records.get(&cell).filter(|r| r.settled)?.next.as_ref()
    }
    pub fn distance(&self, cell: Cell) -> Option<u64> {
        self.records
            .get(&cell)
            .filter(|r| r.settled)
            .map(|r| r.distance)
    }
}
