//! The destruction journal and the save diff: what is sent, saved and replayed.
//!
//! Journal events are small and ordered, and they name structures, pieces and bonds by
//! stable ID, so their cost scales with what happens, not with building size. A save diff is
//! what a damaged structure needs to be rebuilt from its cooked data. Late join sends the
//! same diff: an intact structure costs a version check (its cooked content hash).
//!
//! Both have a fixed-width little-endian binary form: every field has a stated width,
//! collection counts are `u32`, and floats are IEEE bits. Decoding is bounded by named caps
//! and refuses truncated, oversized, unknown or trailing data with a structured [`Issue`].
//! The bytes are identical on 64-bit native and `wasm32`. Settled-rubble transforms join when
//! the 3D transform seam exists (see `docs/destruction.md`).
use crate::{
    ids::{BondId, PieceId, StructureId},
    model::{Issue, MAX_BONDS, MAX_PIECES, StructureDef},
};
use serde::{Deserialize, Serialize};

/// The binary format's version byte for journals.
pub const FORMAT_VERSION: u8 = 1;

/// The save diff's version byte: 2 adds loose pieces and bond wear. Version 1 diffs still
/// decode, with neither.
pub const DIFF_VERSION: u8 = 2;

/// What kind of damage an event applies. Extension kinds (cutting, fire, corrosion, magic,
/// or a game's own) use `Custom` with a game-chosen number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DamageKind {
    /// Sledgehammers and melee: focused impulse, local cracking.
    Melee,
    /// Chips and holes in light cover.
    Bullet,
    /// Pressure over an area.
    Explosive,
    /// Vehicles and heavy impacts.
    Impact,
    /// Falling debris feeding back into the graph.
    Debris,
    /// An extension damage type.
    Custom(u16),
}

impl DamageKind {
    fn code(self) -> u16 {
        match self {
            Self::Melee => 1,
            Self::Bullet => 2,
            Self::Explosive => 3,
            Self::Impact => 4,
            Self::Debris => 5,
            // Custom kinds live above the built-in range.
            Self::Custom(n) => 0x8000 | (n & 0x7fff),
        }
    }
    fn from_code(code: u16) -> Option<Self> {
        Some(match code {
            1 => Self::Melee,
            2 => Self::Bullet,
            3 => Self::Explosive,
            4 => Self::Impact,
            5 => Self::Debris,
            n if n & 0x8000 != 0 => Self::Custom(n & 0x7fff),
            _ => return None,
        })
    }
}

/// One journal event at a fixed tick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum JournalEvent {
    /// Damage the server accepted.
    Damage {
        tick: u64,
        structure: StructureId,
        piece: PieceId,
        kind: DamageKind,
        amount: f32,
        position: [f32; 3],
        direction: [f32; 3],
        /// Who or what caused it (a player, entity or tool ID chosen by the game).
        source: u64,
    },
    /// A bond broke.
    BondBroken {
        tick: u64,
        structure: StructureId,
        bond: BondId,
    },
    /// A connected island of pieces came loose as one body.
    Detached {
        tick: u64,
        structure: StructureId,
        island: Vec<PieceId>,
    },
    /// The structure went back to its cooked state.
    Reset { tick: u64, structure: StructureId },
}

/// Most events one journal message may hold (policy).
pub const MAX_EVENTS: u32 = 4096;

/// What a damaged structure needs to be rebuilt from its cooked data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SaveDiff {
    pub structure: StructureId,
    /// [`StructureDef::content_hash`] of the cooked structure the diff applies to.
    pub cooked_hash: u64,
    /// Broken bonds, sorted, without repeats.
    pub broken: Vec<BondId>,
    /// The journal position the diff includes, so reconnect resumes after it.
    pub journal_seq: u64,
    /// Pieces already reported as come loose, sorted, without repeats: a loaded structure
    /// does not report them again, and still reports islands that were pending.
    #[serde(default)]
    pub loose: Vec<PieceId>,
    /// Intact bonds carrying partial damage or sag strain, by bond, sorted: a loaded
    /// structure keeps sagging and failing where it left off.
    #[serde(default)]
    pub wear: Vec<BondWear>,
}

/// An intact bond's partial damage and creep ([`crate::Structure::strain`]).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BondWear {
    pub bond: BondId,
    /// Damage energy taken, joules: at least 0 and below the bond's toughness.
    pub damage_j: f64,
    /// Creep toward giving way: at least 0 and below 1.
    pub strain: f64,
}

struct Writer(Vec<u8>);
impl Writer {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.u32(v.to_bits());
    }
    fn f64(&mut self, v: f64) {
        self.u64(v.to_bits());
    }
    fn count(&mut self, n: usize, cap: u32, what: &str) -> Result<(), Issue> {
        let n = u32::try_from(n).ok().filter(|n| *n <= cap).ok_or_else(|| {
            Issue::new(
                "destruction.encode_too_large",
                what,
                format!("at most {cap}"),
                n.to_string(),
                "Split the data across messages.",
            )
        })?;
        self.u32(n);
        Ok(())
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    what: &'static str,
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Issue> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.bytes.len());
        let Some(end) = end else {
            return Err(Issue::new(
                "destruction.decode_truncated",
                format!("{}@{}", self.what, self.at),
                format!("{n} more bytes"),
                format!("{} left", self.bytes.len() - self.at),
                "The data was cut short; request it again.",
            ));
        };
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], Issue> {
        Ok(self.take(N)?.try_into().expect("took N bytes"))
    }
    fn u8(&mut self) -> Result<u8, Issue> {
        Ok(self.array::<1>()?[0])
    }
    fn u16(&mut self) -> Result<u16, Issue> {
        Ok(u16::from_le_bytes(self.array()?))
    }
    fn u32(&mut self) -> Result<u32, Issue> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    fn u64(&mut self) -> Result<u64, Issue> {
        Ok(u64::from_le_bytes(self.array()?))
    }
    fn f32(&mut self) -> Result<f32, Issue> {
        Ok(f32::from_bits(self.u32()?))
    }
    fn f64(&mut self) -> Result<f64, Issue> {
        Ok(f64::from_bits(self.u64()?))
    }
    fn v3(&mut self) -> Result<[f32; 3], Issue> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }
    /// A `u32` count, checked against `cap` and against the bytes left (each item is at
    /// least `item_bytes`), before anything is allocated.
    fn count(&mut self, cap: u32, item_bytes: usize, field: &str) -> Result<usize, Issue> {
        let n = self.u32()?;
        let left = u64::try_from(self.bytes.len() - self.at).unwrap_or(u64::MAX);
        let need = u64::from(n).checked_mul(u64::try_from(item_bytes).unwrap_or(u64::MAX));
        if n > cap || need.is_none_or(|need| need > left) {
            return Err(Issue::new(
                "destruction.decode_count",
                format!("{}.{field}", self.what),
                format!("at most {cap}, and no more than the bytes left"),
                n.to_string(),
                "The data is corrupt or from an incompatible build.",
            ));
        }
        usize::try_from(n).map_err(|_| {
            Issue::new(
                "destruction.decode_count",
                format!("{}.{field}", self.what),
                "a count this target can hold",
                n.to_string(),
                "The data is too large for this target.",
            )
        })
    }
    fn header(&mut self, magic: &[u8; 4]) -> Result<(), Issue> {
        self.header_of(magic, FORMAT_VERSION, FORMAT_VERSION)
            .map(|_| ())
    }
    /// The magic and a version from `oldest` to `newest`; returns the version.
    fn header_of(&mut self, magic: &[u8; 4], oldest: u8, newest: u8) -> Result<u8, Issue> {
        let got = self.array::<4>()?;
        let version = self.u8()?;
        if &got == magic && (oldest..=newest).contains(&version) {
            return Ok(version);
        }
        Err(Issue::new(
            "destruction.decode_header",
            self.what,
            format!(
                "{} version {oldest} to {newest}",
                String::from_utf8_lossy(magic)
            ),
            format!("{} version {version}", String::from_utf8_lossy(&got)),
            "Load it with the build that wrote it, or migrate it.",
        ))
    }
    fn end(&self) -> Result<(), Issue> {
        if self.at != self.bytes.len() {
            return Err(Issue::new(
                "destruction.decode_trailing",
                format!("{}@{}", self.what, self.at),
                "the end of the data",
                format!("{} more bytes", self.bytes.len() - self.at),
                "The data is corrupt or from an incompatible build.",
            ));
        }
        Ok(())
    }
}

const JOURNAL_MAGIC: &[u8; 4] = b"PDJ1";
const DIFF_MAGIC: &[u8; 4] = b"PDS1";

/// Encode journal events.
pub fn encode_journal(events: &[JournalEvent]) -> Result<Vec<u8>, Issue> {
    let mut w = Writer(Vec::new());
    w.0.extend_from_slice(JOURNAL_MAGIC);
    w.u8(FORMAT_VERSION);
    w.count(events.len(), MAX_EVENTS, "events")?;
    for e in events {
        match e {
            JournalEvent::Damage {
                tick,
                structure,
                piece,
                kind,
                amount,
                position,
                direction,
                source,
            } => {
                w.u8(1);
                w.u64(*tick);
                w.u64(structure.0);
                w.u32(piece.0);
                w.u16(kind.code());
                w.f32(*amount);
                for v in position.iter().chain(direction) {
                    w.f32(*v);
                }
                w.u64(*source);
            }
            JournalEvent::BondBroken {
                tick,
                structure,
                bond,
            } => {
                w.u8(2);
                w.u64(*tick);
                w.u64(structure.0);
                w.u32(bond.0);
            }
            JournalEvent::Detached {
                tick,
                structure,
                island,
            } => {
                w.u8(3);
                w.u64(*tick);
                w.u64(structure.0);
                w.count(island.len(), MAX_PIECES, "island")?;
                for p in island {
                    w.u32(p.0);
                }
            }
            JournalEvent::Reset { tick, structure } => {
                w.u8(4);
                w.u64(*tick);
                w.u64(structure.0);
            }
        }
    }
    Ok(w.0)
}

/// Decode journal events, refusing anything malformed.
pub fn decode_journal(bytes: &[u8]) -> Result<Vec<JournalEvent>, Issue> {
    let mut r = Reader {
        bytes,
        at: 0,
        what: "journal",
    };
    r.header(JOURNAL_MAGIC)?;
    // The smallest event (reset) is 17 bytes.
    let n = r.count(MAX_EVENTS, 17, "events")?;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let tag = r.u8()?;
        let tick = r.u64()?;
        let structure = StructureId(r.u64()?);
        out.push(match tag {
            1 => {
                let piece = PieceId(r.u32()?);
                let code = r.u16()?;
                let kind = DamageKind::from_code(code).ok_or_else(|| {
                    Issue::new(
                        "destruction.decode_damage_kind",
                        "journal.events.kind",
                        "1-5, or a custom kind with the high bit set",
                        code.to_string(),
                        "The data is from an incompatible build.",
                    )
                })?;
                JournalEvent::Damage {
                    tick,
                    structure,
                    piece,
                    kind,
                    amount: r.f32()?,
                    position: r.v3()?,
                    direction: r.v3()?,
                    source: r.u64()?,
                }
            }
            2 => JournalEvent::BondBroken {
                tick,
                structure,
                bond: BondId(r.u32()?),
            },
            3 => {
                let len = r.count(MAX_PIECES, 4, "island")?;
                let mut island = Vec::with_capacity(len);
                for _ in 0..len {
                    island.push(PieceId(r.u32()?));
                }
                JournalEvent::Detached {
                    tick,
                    structure,
                    island,
                }
            }
            4 => JournalEvent::Reset { tick, structure },
            other => {
                return Err(Issue::new(
                    "destruction.decode_event",
                    "journal.events",
                    "an event tag 1-4",
                    other.to_string(),
                    "The data is from an incompatible build.",
                ));
            }
        });
    }
    r.end()?;
    Ok(out)
}

impl SaveDiff {
    /// Encode the diff (version [`DIFF_VERSION`]).
    pub fn encode(&self) -> Result<Vec<u8>, Issue> {
        let mut w = Writer(Vec::new());
        w.0.extend_from_slice(DIFF_MAGIC);
        w.u8(DIFF_VERSION);
        w.u64(self.structure.0);
        w.u64(self.cooked_hash);
        w.u64(self.journal_seq);
        w.count(self.broken.len(), MAX_BONDS, "broken")?;
        for b in &self.broken {
            w.u32(b.0);
        }
        w.count(self.loose.len(), MAX_PIECES, "loose")?;
        for p in &self.loose {
            w.u32(p.0);
        }
        w.count(self.wear.len(), MAX_BONDS, "wear")?;
        for x in &self.wear {
            w.u32(x.bond.0);
            w.f64(x.damage_j);
            w.f64(x.strain);
        }
        Ok(w.0)
    }

    /// Decode a diff of version 1 or 2, refusing anything malformed or unsorted.
    pub fn decode(bytes: &[u8]) -> Result<Self, Issue> {
        let mut r = Reader {
            bytes,
            at: 0,
            what: "save_diff",
        };
        let version = r.header_of(DIFF_MAGIC, 1, DIFF_VERSION)?;
        let structure = StructureId(r.u64()?);
        let cooked_hash = r.u64()?;
        let journal_seq = r.u64()?;
        let n = r.count(MAX_BONDS, 4, "broken")?;
        let mut broken = Vec::with_capacity(n);
        for _ in 0..n {
            let b = BondId(r.u32()?);
            sorted(broken.last().map(|l: &BondId| l.0), b.0, "save_diff.broken")?;
            broken.push(b);
        }
        let mut loose = Vec::new();
        let mut wear = Vec::new();
        if version >= 2 {
            let n = r.count(MAX_PIECES, 4, "loose")?;
            loose.reserve_exact(n);
            for _ in 0..n {
                let p = PieceId(r.u32()?);
                sorted(loose.last().map(|l: &PieceId| l.0), p.0, "save_diff.loose")?;
                loose.push(p);
            }
            let n = r.count(MAX_BONDS, 20, "wear")?;
            wear.reserve_exact(n);
            for _ in 0..n {
                let bond = BondId(r.u32()?);
                sorted(
                    wear.last().map(|l: &BondWear| l.bond.0),
                    bond.0,
                    "save_diff.wear",
                )?;
                wear.push(BondWear {
                    bond,
                    damage_j: r.f64()?,
                    strain: r.f64()?,
                });
            }
        }
        r.end()?;
        Ok(Self {
            structure,
            cooked_hash,
            broken,
            journal_seq,
            loose,
            wear,
        })
    }
}

fn sorted(last: Option<u32>, next: u32, path: &str) -> Result<(), Issue> {
    if last.is_some_and(|last| last >= next) {
        return Err(Issue::new(
            "destruction.decode_unsorted",
            path,
            "IDs in increasing order without repeats",
            next.to_string(),
            "The data is corrupt.",
        ));
    }
    Ok(())
}

impl StructureDef {
    /// A content hash of the cooked structure over fixed-width fields in ID order, so the
    /// same cooked data hashes the same on every target, whatever order it was listed in.
    #[must_use]
    pub fn content_hash(&self) -> u64 {
        let mut h = crate::graph::Fnv::default();
        h.u64(self.structure_id());
        for v in self.gravity {
            h.u64(v.to_bits());
        }
        h.len(self.materials.len());
        for m in &self.materials {
            h.len(m.name.len());
            h.bytes(m.name.as_bytes());
            for v in [m.density_kg_m3, m.compressive_pa, m.tensile_pa, m.shear_pa] {
                h.u64(v.to_bits());
            }
        }
        let mut pieces: Vec<_> = self.pieces.iter().collect();
        pieces.sort_by_key(|p| p.id);
        h.len(pieces.len());
        for p in pieces {
            h.u32(p.id.0);
            h.bytes(&[u8::from(p.role == crate::model::Role::Anchor)]);
            h.bytes(&p.material.to_le_bytes());
            h.u64(p.mass_kg.to_bits());
            for v in p.centre_of_mass {
                h.u64(v.to_bits());
            }
        }
        let mut bonds: Vec<_> = self.bonds.iter().collect();
        bonds.sort_by_key(|b| b.id);
        h.len(bonds.len());
        for b in bonds {
            h.u32(b.id.0);
            h.u32(b.a.0);
            h.u32(b.b.0);
            for v in b.contact.iter().chain(&b.normal) {
                h.u64(v.to_bits());
            }
            h.u64(b.area_m2.to_bits());
            h.bytes(&b.material.to_le_bytes());
        }
        // Shapes come last, and only when there are any, so structures cooked before pieces
        // had shapes keep their hash. The section is tagged and counted.
        let mut shaped: Vec<_> = self
            .pieces
            .iter()
            .filter_map(|p| Some((p.id, p.shape.as_ref()?)))
            .collect();
        if !shaped.is_empty() {
            shaped.sort_by_key(|(id, _)| *id);
            h.bytes(b"shapes");
            h.len(shaped.len());
            for (id, shape) in shaped {
                h.u32(id.0);
                match shape {
                    crate::model::PieceShape::Box { half_m } => {
                        h.bytes(&[0]);
                        for v in half_m {
                            h.u64(v.to_bits());
                        }
                    }
                }
            }
        }
        h.finish()
    }

    fn structure_id(&self) -> u64 {
        self.id.0
    }
}
