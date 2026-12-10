use std::{
    cmp::Reverse,
    collections::{BTreeMap, BinaryHeap},
};

use crate::{Cell, NavGrid, Traversal};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NavQuery {
    pub start: Cell,
    pub goal: Cell,
    #[serde(default)]
    pub traversal: Traversal,
}

/// Each linked waypoint carries the authored traversal that reaches it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waypoint {
    pub cell: Cell,
    pub link: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Path {
    pub steps: Vec<Waypoint>,
    pub cost: u64,
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchStatus {
    Pending,
    Found(Path),
    NoPath,
}

type Entry = Reverse<(u64, u64, Cell)>;

/// Frame-budgeted A*. Each pop, including stale queue entries, consumes one unit of work.
/// A changed grid discards outdated predecessors and begins again at the authored start.
pub struct Search {
    query: NavQuery,
    revision: u64,
    open: BinaryHeap<Entry>,
    best: BTreeMap<Cell, u64>,
    parents: BTreeMap<Cell, (Cell, Option<String>)>,
    finished: Option<SearchStatus>,
    last: u32,
}
impl Search {
    pub fn new(grid: &NavGrid, query: NavQuery) -> Self {
        let mut search = Self {
            query,
            revision: grid.revision(),
            open: Default::default(),
            best: Default::default(),
            parents: Default::default(),
            finished: None,
            last: 0,
        };
        search.reset(grid);
        search
    }
    fn reset(&mut self, grid: &NavGrid) {
        self.revision = grid.revision();
        self.open.clear();
        self.best.clear();
        self.parents.clear();
        self.finished = None;
        let q = &self.query;
        if !grid.passable(q.start, &q.traversal) || !grid.passable(q.goal, &q.traversal) {
            self.finished = Some(SearchStatus::NoPath);
            return;
        }
        self.open.push(Reverse((
            estimate(grid, q.start, q.goal, q.traversal.diagonal),
            0,
            q.start,
        )));
        self.best.insert(q.start, 0);
    }
    pub fn last_expansions(&self) -> u32 {
        self.last
    }
    pub fn advance(&mut self, grid: &NavGrid, budget: u32) -> SearchStatus {
        if grid.revision() != self.revision {
            self.reset(grid);
        }
        self.last = 0;
        if let Some(result) = &self.finished {
            return result.clone();
        }
        while self.last < budget {
            let Some(Reverse((_, cost, at))) = self.open.pop() else {
                self.finished = Some(SearchStatus::NoPath);
                return SearchStatus::NoPath;
            };
            self.last += 1;
            if self.best.get(&at) != Some(&cost) {
                continue;
            }
            if at == self.query.goal {
                let mut steps = Vec::new();
                let mut cell = at;
                while let Some((parent, link)) = self.parents.get(&cell) {
                    steps.push(Waypoint {
                        cell,
                        link: link.clone(),
                    });
                    cell = *parent;
                }
                steps.push(Waypoint { cell, link: None });
                steps.reverse();
                let result = SearchStatus::Found(Path {
                    steps,
                    cost,
                    revision: self.revision,
                });
                self.finished = Some(result.clone());
                return result;
            }
            grid.edges(at, &self.query.traversal, |edge| {
                let Some(next) = cost.checked_add(u64::from(edge.cost)) else {
                    return;
                };
                if self.best.get(&edge.to).is_some_and(|best| *best <= next) {
                    return;
                }
                self.best.insert(edge.to, next);
                self.parents.insert(edge.to, (at, edge.link));
                let h = estimate(
                    grid,
                    edge.to,
                    self.query.goal,
                    self.query.traversal.diagonal,
                );
                self.open
                    .push(Reverse((next.saturating_add(h), next, edge.to)));
            });
        }
        SearchStatus::Pending
    }
}

fn estimate(grid: &NavGrid, from: Cell, to: Cell, diagonal: bool) -> u64 {
    // A cheap warp can beat any geometric lower bound. Dijkstra stays exact in that case.
    if grid.has_links() {
        return 0;
    }
    let dx = u64::from(from.0[0].abs_diff(to.0[0]));
    let dy = u64::from(from.0[1].abs_diff(to.0[1]));
    if diagonal {
        10 * dx.max(dy) + 4 * dx.min(dy)
    } else {
        10 * (dx + dy)
    }
}

impl Path {
    /// Pull a polyline through clear grid cells without cutting corners, leaving links and
    /// terrain-cost changes intact. The cost and full grid route remain available on the path.
    pub fn smoothed(&self, grid: &NavGrid, profile: &Traversal) -> Option<Vec<Waypoint>> {
        if self.revision != grid.revision() {
            return None;
        }
        let Some(first) = self.steps.first() else {
            return Some(Vec::new());
        };
        let mut result = vec![first.clone()];
        let mut anchor = 0;
        let mut run_end = 0;
        while anchor + 1 < self.steps.len() {
            let base = grid.tile(self.steps[anchor].cell)?;
            if run_end <= anchor {
                run_end = anchor;
                while let Some(next) = self.steps.get(run_end + 1) {
                    if next.link.is_some() || grid.tile(next.cell)? != base {
                        break;
                    }
                    run_end += 1;
                }
            }
            // Exponential lookahead keeps a long open corridor linear in the number of
            // tiles tested. Refine a failed probe to retain the furthest clear waypoint.
            let mut end = anchor + 1;
            let mut stride = 2usize;
            while end < run_end {
                let high = anchor.saturating_add(stride).min(run_end);
                let visible = |i: usize| {
                    line_clear(
                        grid,
                        profile,
                        self.steps[anchor].cell,
                        self.steps[i].cell,
                        base,
                    )
                };
                if visible(high) {
                    end = high;
                    stride = stride.saturating_mul(2);
                    continue;
                }
                let mut blocked = high;
                while end + 1 < blocked {
                    let middle = end + (blocked - end) / 2;
                    if visible(middle) {
                        end = middle;
                    } else {
                        blocked = middle;
                    }
                }
                break;
            }
            result.push(self.steps[end].clone());
            anchor = end;
        }
        Some(result)
    }
}

/// Supercover traversal between cell centers. When crossing a corner, both adjoining cells
/// must have sufficient clearance. Integer arithmetic keeps every target on the same route.
fn line_clear(
    grid: &NavGrid,
    profile: &Traversal,
    mut p: Cell,
    to: Cell,
    tile: crate::Tile,
) -> bool {
    if !profile.diagonal && p.0[0] != to.0[0] && p.0[1] != to.0[1] {
        return false;
    }
    let [x, y] = p.0;
    let [tx, ty] = to.0;
    let dx = u64::from(x.abs_diff(tx));
    let dy = u64::from(y.abs_diff(ty));
    let sx = (i64::from(tx) - i64::from(x)).signum() as i32;
    let sy = (i64::from(ty) - i64::from(y)).signum() as i32;
    let safe = |c: Cell| grid.tile(c) == Some(tile) && grid.passable(c, profile);
    // Compare distances to the next vertical and horizontal cell boundary in integer units.
    let mut ix = 0u64;
    let mut iy = 0u64;
    while p != to {
        let cross_x = u128::from(2 * ix + 1) * u128::from(dy);
        let cross_y = u128::from(2 * iy + 1) * u128::from(dx);
        let step_x = cross_x <= cross_y;
        let step_y = cross_y <= cross_x;
        if step_x
            && step_y
            && (!safe(Cell::new(p.0[0] + sx, p.0[1])) || !safe(Cell::new(p.0[0], p.0[1] + sy)))
        {
            return false;
        }
        if step_x {
            p.0[0] += sx;
            ix += 1;
        }
        if step_y {
            p.0[1] += sy;
            iy += 1;
        }
        if !safe(p) {
            return false;
        }
    }
    true
}
