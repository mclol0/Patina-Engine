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

/// One piece anywhere: its structure and its ID within it. This is how every seam outside a
/// structure names a piece: render input for structural pieces and settled rubble, the
/// journal, saves and network records. It is the pair, never one packed integer, because
/// a `u64` structure plus a `u32` piece do not fit in one `u64` without loss. Cosmetic
/// shards have no piece key; they are seeded from the journal event and never saved or sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PieceKey {
    pub structure: StructureId,
    pub piece: PieceId,
}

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
