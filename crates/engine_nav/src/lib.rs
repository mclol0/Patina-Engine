#![forbid(unsafe_code)]
//! Deterministic, integer-cost grid navigation for 2D games. Tile coordinates are signed.
//! A step costs 10 units along an axis and 14 diagonally, times its destination terrain cost.
//! Named links have their own cost and direction. Search ties use cell coordinates.
#[cfg(feature = "agents")]
pub mod agent;
mod clearance;
mod flow;
mod grid;
mod queue;
mod search;

pub use grid::{Bounds, Cell, CostProfile, Edge, Link, NavGrid, NavSource, Tile, Traversal};
pub use search::{NavQuery, Path, Search, SearchStatus, Waypoint};

pub use flow::{FlowField, FlowStatus};
pub use queue::{RouteKind, RouteQueue, RouteStep};
