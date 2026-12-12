//! Stable, fixed-width IDs. Save games, the destruction journal, late join and replays name
//! structures, pieces and bonds by these, never by index, address or allocation order.
use serde::{Deserialize, Serialize};
use std::fmt;

/// A destructible structure. It is the scene entity's stable ID that owns the structure, so
/// a structure is named the same way in scenes, saves and network messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct StructureId(pub u64);

/// A cooked piece of one structure: a wall section, column, slab, beam, or an anchor (ground,
/// foundation, indestructible structure). Unique within its structure, assigned at cook time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PieceId(pub u32);

/// A bond between two pieces of one structure. Unique within its structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BondId(pub u32);

impl fmt::Display for StructureId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "structure #{}", self.0)
    }
}
impl fmt::Display for PieceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "piece #{}", self.0)
    }
}
impl fmt::Display for BondId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "bond #{}", self.0)
    }
}
