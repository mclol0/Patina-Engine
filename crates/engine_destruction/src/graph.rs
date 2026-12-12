//! The support-and-stress graph: load carried from every piece to the anchors.
//!
//! Nodes are pieces and anchors; edges are bonds. The analysis:
//!
//! 1. **Support paths.** A breadth-first pass from the anchors over intact bonds gives each
//!    piece its distance in bonds to the nearest anchor. A piece's supports are its bonds to
//!    pieces one step closer. Pieces with no path are unsupported, and are grouped into
//!    connected islands: each island comes loose as one body first, not one body per piece.
//! 2. **Load.** Pieces are visited farthest first. Each carries its own weight at its centre
//!    of mass plus what the pieces it holds up pass to it at their contact points. The load
//!    is split between its supports as a rigid plate on springs (stiffness = contact area):
//!    every support takes an equal-pressure share plus a share of the moment about the
//!    supports' centroid. A share that comes out negative is uplift, carried in tension.
//!    Eccentricity the supports cannot balance between them (one support, or supports in a
//!    line with the load off it) is bending each support must carry itself.
//! 3. **Stress.** Each support's force is split, along the bond's normal, into compression or
//!    tension, plus shear across the contact; with any bending, its utilisation is the worst
//!    of force over capacity in each mode. Above 1 the bond is overloaded.
//!
//! A slab on four corner pillars puts a quarter of its weight on each in compression. The
//! same slab on one corner pillar asks that pillar's joint to resist the slab's weight times
//! the distance to its centre in bending, which concrete cannot, so the bond is overloaded:
//! connectivity alone does not hold a floor up.
//!
//! The model is game physics: readable, tuneable and fast, not civil engineering. It uses no
//! solver and no up axis, and sums in a fixed order with only `+ - * /` and `sqrt`, so the
//! same structure gives bit-identical results on every target. [`Analyzer`] runs it in
//! budgeted steps across ticks, and [`StructureSet`] only analyses structures marked dirty.
use crate::{
    ids::{BondId, PieceId, StructureId},
    journal::{BondWear, DamageKind, JournalEvent, SaveDiff},
    model::{Issue, Role, StructureDef},
    vector::{V3, add, cross, dot, length, scale, sub},
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

const UNREACHED: u32 = u32::MAX;

/// A bond breaks after taking damage energy equal to its tensile capacity times this
/// distance, metres: a game number, so a brick joint takes a few sledgehammer blows and a
/// concrete column many.
pub const TOUGHNESS_M: f64 = 1.0e-3;

/// Ticks an overloaded bond at twice its capacity takes to give way (one second at 60 Hz).
/// A bond at utilisation `u > 1` gains `(u - 1) / SAG_TICKS` strain per tick and breaks at 1,
/// so a cut support sags for a moment ("the floor thinks about it") before it fails.
pub const SAG_TICKS: u32 = 60;

/// Most strain rate, in multiples of `1 / SAG_TICKS` per tick: even a hopeless overload
/// takes `SAG_TICKS / MAX_SAG_RATE` ticks (a quarter second at 60 Hz) to fail.
pub const MAX_SAG_RATE: f64 = 4.0;

/// One hit on a structure, as the server accepted it.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Hit {
    /// The piece that was struck.
    pub piece: PieceId,
    pub kind: DamageKind,
    /// Damage energy, joules.
    pub amount: f32,
    pub position: [f32; 3],
    pub direction: [f32; 3],
    /// Who or what caused it, chosen by the game.
    pub source: u64,
}

impl DamageKind {
    /// How far from the hit a damage type reaches, metres. Each intact bond within reach
    /// takes the hit's energy scaled down linearly with distance.
    #[must_use]
    pub fn reach_m(self) -> f64 {
        match self {
            Self::Bullet => 0.05,
            Self::Melee | Self::Custom(_) => 0.3,
            Self::Debris => 0.4,
            Self::Impact => 0.6,
            Self::Explosive => 1.5,
        }
    }
}

#[derive(Debug, Clone)]
struct Piece {
    id: PieceId,
    anchor: bool,
    weight_n: f64,
    centre: V3,
}

#[derive(Debug, Clone)]
struct Bond {
    id: BondId,
    a: u32,
    b: u32,
    contact: V3,
    normal: V3,
    area_m2: f64,
    compression_n: f64,
    tension_n: f64,
    shear_n: f64,
    moment_nm: f64,
    /// Damage energy the bond takes before it breaks, joules.
    toughness_j: f64,
    /// Damage energy taken so far, joules.
    damage_j: f64,
    /// Creep under overload so far: the bond gives way at 1 ([`SAG_TICKS`]).
    strain: f64,
    intact: bool,
}

/// A structure ready for analysis: pieces and bonds as flat arrays sorted by ID, with each
/// piece's bonds in ID order.
#[derive(Debug, Clone)]
pub struct Structure {
    id: StructureId,
    /// Unit vector along gravity (pointing down).
    down: V3,
    /// Two unit vectors spanning the plane across gravity.
    across: [V3; 2],
    pieces: Vec<Piece>,
    bonds: Vec<Bond>,
    /// `offsets[i]..offsets[i + 1]` indexes `adjacent` for piece `i`.
    offsets: Vec<u32>,
    adjacent: Vec<u32>,
    revision: u64,
    cooked_hash: u64,
    /// Pieces already reported as come loose, by slot.
    loose: Vec<bool>,
}

fn index(i: usize) -> u32 {
    // Bounded by MAX_PIECES and 2 * MAX_BONDS, both far below u32::MAX.
    u32::try_from(i).expect("structure sizes are capped below u32::MAX")
}
fn at(i: u32) -> usize {
    usize::try_from(i).expect("u32 fits usize on supported targets")
}

impl Structure {
    /// Build from a cooked definition; fails with the definition's [`StructureDef::check`]
    /// issues.
    pub fn new(def: &StructureDef) -> Result<Self, Vec<Issue>> {
        let issues = def.check();
        if !issues.is_empty() {
            return Err(issues);
        }
        let g = length(def.gravity);
        let down = scale(def.gravity, 1.0 / g);
        // Any axis not parallel to gravity gives the plane across it.
        let seed = if down[0].abs() <= down[1].abs() && down[0].abs() <= down[2].abs() {
            [1.0, 0.0, 0.0]
        } else if down[1].abs() <= down[2].abs() {
            [0.0, 1.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        };
        let u = cross(down, seed);
        let u = scale(u, 1.0 / length(u));
        let v = cross(down, u);

        let mut order: Vec<_> = def.pieces.iter().collect();
        order.sort_by_key(|p| p.id);
        let pieces: Vec<Piece> = order
            .iter()
            .map(|p| Piece {
                id: p.id,
                anchor: p.role == Role::Anchor,
                weight_n: if p.role == Role::Anchor {
                    0.0
                } else {
                    p.mass_kg * g
                },
                centre: p.centre_of_mass,
            })
            .collect();
        let slot: BTreeMap<PieceId, u32> = pieces
            .iter()
            .enumerate()
            .map(|(i, p)| (p.id, index(i)))
            .collect();
        let mut bond_defs: Vec<_> = def.bonds.iter().collect();
        bond_defs.sort_by_key(|b| b.id);
        let bonds: Vec<Bond> = bond_defs
            .iter()
            .map(|b| {
                let m = &def.materials[usize::from(b.material)];
                // Square-contact section modulus: area * side / 6.
                let side = b.area_m2.sqrt();
                Bond {
                    id: b.id,
                    a: slot[&b.a],
                    b: slot[&b.b],
                    contact: b.contact,
                    normal: b.normal,
                    area_m2: b.area_m2,
                    compression_n: m.compressive_pa * b.area_m2,
                    tension_n: m.tensile_pa * b.area_m2,
                    shear_n: m.shear_pa * b.area_m2,
                    moment_nm: m.tensile_pa * b.area_m2 * side / 6.0,
                    toughness_j: m.tensile_pa * b.area_m2 * TOUGHNESS_M,
                    damage_j: 0.0,
                    strain: 0.0,
                    intact: true,
                }
            })
            .collect();
        let pieces_len = pieces.len();
        let mut lists = vec![Vec::new(); pieces.len()];
        for (i, b) in bonds.iter().enumerate() {
            lists[at(b.a)].push(index(i));
            lists[at(b.b)].push(index(i));
        }
        let mut offsets = Vec::with_capacity(pieces.len() + 1);
        let mut adjacent = Vec::with_capacity(bonds.len() * 2);
        offsets.push(0);
        for list in lists {
            adjacent.extend(list);
            offsets.push(index(adjacent.len()));
        }
        Ok(Self {
            id: def.id,
            down,
            across: [u, v],
            pieces,
            bonds,
            offsets,
            adjacent,
            revision: 0,
            cooked_hash: def.content_hash(),
            loose: vec![false; pieces_len],
        })
    }

    #[must_use]
    pub fn id(&self) -> StructureId {
        self.id
    }

    /// Changes whenever a bond breaks; an analysis of an older revision is stale.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    fn bond_slot(&self, id: BondId) -> Option<usize> {
        self.bonds.binary_search_by_key(&id, |b| b.id).ok()
    }

    /// [`StructureDef::content_hash`] of the cooked data this structure was built from.
    #[must_use]
    pub fn cooked_hash(&self) -> u64 {
        self.cooked_hash
    }

    /// What a save or a late joiner needs to rebuild this structure's damage, at journal
    /// position `journal_seq`.
    #[must_use]
    pub fn save_diff(&self, journal_seq: u64) -> SaveDiff {
        SaveDiff {
            structure: self.id,
            cooked_hash: self.cooked_hash,
            broken: self
                .bonds
                .iter()
                .filter(|b| !b.intact)
                .map(|b| b.id)
                .collect(),
            journal_seq,
            loose: self
                .pieces
                .iter()
                .zip(&self.loose)
                .filter(|(_, loose)| **loose)
                .map(|(p, _)| p.id)
                .collect(),
            wear: self
                .bonds
                .iter()
                .filter(|b| b.intact && (b.damage_j > 0.0 || b.strain > 0.0))
                .map(|b| BondWear {
                    bond: b.id,
                    damage_j: b.damage_j,
                    strain: b.strain,
                })
                .collect(),
        }
    }

    /// Apply a save diff to this structure as cooked. Refuses, changing nothing, a diff for
    /// another structure, for different cooked data, or naming a bond it does not have.
    pub fn apply_diff(&mut self, diff: &SaveDiff) -> Result<(), Issue> {
        if diff.structure != self.id || diff.cooked_hash != self.cooked_hash {
            return Err(Issue::new(
                "destruction.diff_mismatch",
                "save_diff",
                format!("{} with cooked hash {:#018x}", self.id, self.cooked_hash),
                format!(
                    "{} with cooked hash {:#018x}",
                    diff.structure, diff.cooked_hash
                ),
                "Recook or migrate the save; the structure changed since it was saved.",
            ));
        }
        let slots = diff
            .broken
            .iter()
            .map(|&b| {
                self.bond_slot(b).ok_or_else(|| {
                    Issue::new(
                        "destruction.unknown_bond",
                        format!("save_diff.broken[id={}]", b.0),
                        format!("a bond of {}", self.id),
                        "no such bond",
                        "The save is corrupt or from other cooked data.",
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let loose = diff
            .loose
            .iter()
            .map(|&p| {
                self.piece_slot(p).ok_or_else(|| {
                    Issue::new(
                        "destruction.unknown_piece",
                        format!("save_diff.loose[id={}]", p.0),
                        format!("a piece of {}", self.id),
                        "no such piece",
                        "The save is corrupt or from other cooked data.",
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut wear = Vec::with_capacity(diff.wear.len());
        for w in &diff.wear {
            let path = format!("save_diff.wear[bond={}]", w.bond.0);
            let Some(i) = self
                .bond_slot(w.bond)
                .filter(|_| !diff.broken.contains(&w.bond))
            else {
                return Err(Issue::new(
                    "destruction.unknown_bond",
                    path,
                    format!("an intact bond of {}", self.id),
                    "no such bond, or one the diff breaks",
                    "The save is corrupt or from other cooked data.",
                ));
            };
            let toughness = self.bonds[i].toughness_j;
            let ok = w.damage_j.is_finite()
                && (0.0..toughness).contains(&w.damage_j)
                && w.strain.is_finite()
                && (0.0..1.0).contains(&w.strain);
            if !ok {
                return Err(Issue::new(
                    "destruction.bad_wear",
                    path,
                    format!("damage 0 to below {toughness} J and strain 0 to below 1"),
                    format!("damage {} J, strain {}", w.damage_j, w.strain),
                    "The save is corrupt: a bond that far gone would have broken.",
                ));
            }
            wear.push((i, *w));
        }
        // Everything is checked: apply it.
        for i in slots {
            if std::mem::replace(&mut self.bonds[i].intact, false) {
                self.revision = self.revision.wrapping_add(1);
            }
        }
        for i in loose {
            self.loose[i] = true;
        }
        for (i, w) in wear {
            self.bonds[i].damage_j = w.damage_j;
            self.bonds[i].strain = w.strain;
        }
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }

    /// Whether `bond` is still intact; `None` if the structure has no such bond.
    #[must_use]
    pub fn is_intact(&self, bond: BondId) -> Option<bool> {
        self.bond_slot(bond).map(|i| self.bonds[i].intact)
    }

    /// Break `bond`. Returns whether it was intact.
    pub fn break_bond(&mut self, bond: BondId) -> Result<bool, Issue> {
        let Some(i) = self.bond_slot(bond) else {
            return Err(Issue::new(
                "destruction.unknown_bond",
                format!("bonds[id={}]", bond.0),
                format!("a bond of {}", self.id),
                "no such bond",
                "Read the structure's bonds first.",
            ));
        };
        let was = std::mem::replace(&mut self.bonds[i].intact, false);
        if was {
            self.revision = self.revision.wrapping_add(1);
        }
        Ok(was)
    }

    /// Apply one hit at fixed tick `tick`. Bonds within the damage type's reach take damage,
    /// and those past their toughness break. Returns the journal events in order: the damage,
    /// then each bond broken, by ID. Refuses, changing nothing, a hit on an unknown piece or
    /// with a non-finite or negative amount or position.
    pub fn damage(&mut self, tick: u64, hit: &Hit) -> Result<Vec<JournalEvent>, Issue> {
        if self.piece_slot(hit.piece).is_none() {
            return Err(Issue::new(
                "destruction.unknown_piece",
                format!("hit.piece[id={}]", hit.piece.0),
                format!("a piece of {}", self.id),
                "no such piece",
                "Hit a piece the structure has.",
            ));
        }
        let finite = |v: &[f32; 3]| v.iter().all(|c| c.is_finite());
        if !(hit.amount.is_finite()
            && hit.amount >= 0.0
            && finite(&hit.position)
            && finite(&hit.direction))
        {
            return Err(Issue::new(
                "destruction.hit_invalid",
                "hit",
                "a finite, non-negative amount and finite position and direction",
                format!("amount {}, position {:?}", hit.amount, hit.position),
                "The game must send finite damage; check the weapon or impact code.",
            ));
        }
        let mut events = vec![JournalEvent::Damage {
            tick,
            structure: self.id,
            piece: hit.piece,
            kind: hit.kind,
            amount: hit.amount,
            position: hit.position,
            direction: hit.direction,
            source: hit.source,
        }];
        let at = hit.position.map(f64::from);
        let reach = hit.kind.reach_m();
        let amount = f64::from(hit.amount);
        let mut broke = false;
        for bond in &mut self.bonds {
            if !bond.intact {
                continue;
            }
            let d = length(sub(bond.contact, at));
            if d >= reach {
                continue;
            }
            bond.damage_j += amount * (1.0 - d / reach);
            if bond.damage_j >= bond.toughness_j {
                bond.intact = false;
                broke = true;
                events.push(JournalEvent::BondBroken {
                    tick,
                    structure: self.id,
                    bond: bond.id,
                });
            }
        }
        if broke {
            self.revision = self.revision.wrapping_add(1);
        }
        Ok(events)
    }

    /// The islands `analysis` found that have not come loose before, as journal events, and
    /// marks their pieces loose. `analysis` must be of this structure's current revision;
    /// otherwise nothing is reported and `None` is returned.
    pub fn detach(&mut self, tick: u64, analysis: &Analysis) -> Option<Vec<JournalEvent>> {
        if analysis.structure != self.id || analysis.revision != self.revision {
            return None;
        }
        let mut events = Vec::new();
        for island in &analysis.islands {
            let fresh: Vec<PieceId> = island
                .iter()
                .copied()
                .filter(|p| self.piece_slot(*p).is_some_and(|i| !self.loose[i]))
                .collect();
            if fresh.is_empty() {
                continue;
            }
            for p in &fresh {
                if let Some(i) = self.piece_slot(*p) {
                    self.loose[i] = true;
                }
            }
            events.push(JournalEvent::Detached {
                tick,
                structure: self.id,
                island: fresh,
            });
        }
        Some(events)
    }

    /// Progressive failure: break the single worst overloaded bond `analysis` found (ties
    /// go to the lower bond ID) and return its journal event, or no events when every bond
    /// holds. Breaking one bond per analysis lets loads re-solve after each failure, so a cut
    /// support makes the structure fail one joint at a time over a few ticks instead of
    /// shattering at once. `analysis` must be of the current revision; otherwise `None`.
    pub fn fail_overloaded(&mut self, tick: u64, analysis: &Analysis) -> Option<Vec<JournalEvent>> {
        if analysis.structure != self.id || analysis.revision != self.revision {
            return None;
        }
        let Some(worst) = analysis
            .overloaded()
            .filter(|l| self.is_intact(l.bond) == Some(true))
            .max_by(|a, b| {
                a.utilisation
                    .total_cmp(&b.utilisation)
                    .then(b.bond.cmp(&a.bond))
            })
        else {
            return Some(Vec::new());
        };
        let bond = worst.bond;
        // The bond exists and is intact, so this breaks it and bumps the revision.
        let _ = self.break_bond(bond);
        Some(vec![JournalEvent::BondBroken {
            tick,
            structure: self.id,
            bond,
        }])
    }

    /// Creep: every intact bond `analysis` found overloaded gains strain by how far over it
    /// is ([`SAG_TICKS`], [`MAX_SAG_RATE`]); then the most strained bond at 1 or more, ties to
    /// the lower ID, breaks. Call once per fixed tick while the analysis is current. Returns
    /// the journal event, or no events while everything still holds or only sags; `None` if
    /// `analysis` is stale.
    pub fn creep(&mut self, tick: u64, analysis: &Analysis) -> Option<Vec<JournalEvent>> {
        if analysis.structure != self.id || analysis.revision != self.revision {
            return None;
        }
        let per_tick = 1.0 / f64::from(SAG_TICKS);
        let mut worst: Option<(f64, BondId)> = None;
        for load in analysis.overloaded() {
            let Some(i) = self.bond_slot(load.bond) else {
                continue;
            };
            let bond = &mut self.bonds[i];
            if !bond.intact {
                continue;
            }
            bond.strain += (load.utilisation - 1.0).min(MAX_SAG_RATE) * per_tick;
            if bond.strain >= 1.0
                && worst
                    .is_none_or(|(s, id)| bond.strain > s || (bond.strain == s && load.bond < id))
            {
                worst = Some((bond.strain, load.bond));
            }
        }
        let Some((_, bond)) = worst else {
            return Some(Vec::new());
        };
        // The bond exists and is intact, so this breaks it and bumps the revision.
        let _ = self.break_bond(bond);
        Some(vec![JournalEvent::BondBroken {
            tick,
            structure: self.id,
            bond,
        }])
    }

    /// How far `bond` has crept toward giving way, 0 to 1 ([`Self::creep`]); `None` if there
    /// is no such bond.
    #[must_use]
    pub fn strain(&self, bond: BondId) -> Option<f64> {
        self.bond_slot(bond).map(|i| self.bonds[i].strain)
    }

    /// Damage energy `bond` has taken and can take, joules; `None` if there is no such bond.
    #[must_use]
    pub fn bond_damage(&self, bond: BondId) -> Option<(f64, f64)> {
        self.bond_slot(bond)
            .map(|i| (self.bonds[i].damage_j, self.bonds[i].toughness_j))
    }

    fn piece_slot(&self, piece: PieceId) -> Option<usize> {
        self.pieces.binary_search_by_key(&piece, |p| p.id).ok()
    }

    /// The whole analysis in one go.
    #[must_use]
    pub fn analyze(&self) -> Analysis {
        let mut analyzer = Analyzer::new(self);
        loop {
            if let Some(done) = analyzer.step(self, u32::MAX) {
                return done;
            }
        }
    }

    fn neighbours(&self, piece: u32) -> impl Iterator<Item = (usize, u32)> + '_ {
        let range = at(self.offsets[at(piece)])..at(self.offsets[at(piece) + 1]);
        self.adjacent[range].iter().filter_map(move |&b| {
            let bond = &self.bonds[at(b)];
            bond.intact
                .then(|| (at(b), if bond.a == piece { bond.b } else { bond.a }))
        })
    }

    fn plane(&self, p: V3) -> [f64; 2] {
        [dot(p, self.across[0]), dot(p, self.across[1])]
    }
}

/// How a bond is loaded at its worst.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LoadMode {
    Compression,
    Tension,
    Shear,
    Bending,
}

/// The load one supporting bond carries.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct BondLoad {
    pub bond: BondId,
    pub compression_n: f64,
    pub tension_n: f64,
    pub shear_n: f64,
    pub moment_nm: f64,
    /// The worst of each force over the bond's capacity for it; above 1 is overloaded.
    pub utilisation: f64,
    pub mode: LoadMode,
}

/// The result of analysing one revision of a structure.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Analysis {
    pub structure: StructureId,
    pub revision: u64,
    /// Every intact bond that carries load toward an anchor, by bond ID.
    pub loads: Vec<BondLoad>,
    /// Pieces with no path of intact bonds to an anchor, by ID.
    pub unsupported: Vec<PieceId>,
    /// The unsupported pieces grouped into connected islands, each sorted, ordered by their
    /// first piece: each comes loose as one body.
    pub islands: Vec<Vec<PieceId>>,
    /// Work units the analysis took: one per piece visited by each pass.
    pub work: u64,
}

impl Analysis {
    /// Bonds whose load exceeds what they can carry.
    pub fn overloaded(&self) -> impl Iterator<Item = &BondLoad> {
        self.loads.iter().filter(|l| l.utilisation > 1.0)
    }

    /// The load on `bond`, if it carries any.
    #[must_use]
    pub fn load(&self, bond: BondId) -> Option<&BondLoad> {
        self.loads
            .binary_search_by_key(&bond, |l| l.bond)
            .ok()
            .map(|i| &self.loads[i])
    }

    /// A fixed-width digest of the result: identical bytes give identical digests on every
    /// target. Lengths and IDs are hashed at their schema widths, floats by their bits.
    #[must_use]
    pub fn digest(&self) -> u64 {
        let mut h = Fnv::default();
        h.u64(self.structure.0);
        h.u64(self.revision);
        h.len(self.loads.len());
        for l in &self.loads {
            h.u32(l.bond.0);
            for v in [
                l.compression_n,
                l.tension_n,
                l.shear_n,
                l.moment_nm,
                l.utilisation,
            ] {
                h.u64(v.to_bits());
            }
            h.bytes(&[l.mode as u8]);
        }
        h.len(self.unsupported.len());
        for p in &self.unsupported {
            h.u32(p.0);
        }
        h.len(self.islands.len());
        for island in &self.islands {
            h.len(island.len());
            for p in island {
                h.u32(p.0);
            }
        }
        h.0
    }
}

/// FNV-1a over fixed-width bytes.
pub(crate) struct Fnv(u64);
impl Default for Fnv {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}
impl Fnv {
    pub(crate) fn finish(&self) -> u64 {
        self.0
    }
    pub(crate) fn bytes(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= u64::from(*b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    pub(crate) fn u32(&mut self, v: u32) {
        self.bytes(&v.to_le_bytes());
    }
    pub(crate) fn u64(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }
    pub(crate) fn len(&mut self, n: usize) {
        self.u64(u64::try_from(n).unwrap_or(u64::MAX));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Paths,
    Loads,
    Islands,
}

/// An analysis in progress, advanced a budget of work units at a time. Splitting the work
/// across ticks gives exactly the result of doing it at once.
#[derive(Debug, Clone)]
pub struct Analyzer {
    revision: u64,
    phase: Phase,
    distance: Vec<u32>,
    /// Pieces in breadth-first order from the anchors.
    visited: Vec<u32>,
    cursor: usize,
    /// Load passed to each piece from the pieces it holds up: total, and total times its
    /// contact points.
    incoming: Vec<(f64, V3)>,
    loads: Vec<Option<BondLoad>>,
    island_of: Vec<bool>,
    islands: Vec<Vec<PieceId>>,
    work: u64,
}

impl Analyzer {
    /// Start analysing the structure's current revision.
    #[must_use]
    pub fn new(s: &Structure) -> Self {
        let mut distance = vec![UNREACHED; s.pieces.len()];
        let mut visited = Vec::new();
        for (i, p) in s.pieces.iter().enumerate() {
            if p.anchor {
                distance[i] = 0;
                visited.push(index(i));
            }
        }
        Self {
            revision: s.revision,
            phase: Phase::Paths,
            distance,
            visited,
            cursor: 0,
            incoming: vec![(0.0, [0.0; 3]); s.pieces.len()],
            loads: vec![None; s.bonds.len()],
            island_of: vec![false; s.pieces.len()],
            islands: Vec::new(),
            work: 0,
        }
    }

    /// Work units done so far.
    #[must_use]
    pub fn work(&self) -> u64 {
        self.work
    }

    /// Advance by at most `budget` work units (at least one, so it always progresses).
    /// Returns the finished analysis, or `None` if more steps are needed. If the structure
    /// changed since the analysis started, it starts over on the new revision.
    pub fn step(&mut self, s: &Structure, budget: u32) -> Option<Analysis> {
        if self.revision != s.revision {
            *self = Self::new(s);
        }
        let mut left = budget.max(1);
        while left > 0 {
            match self.phase {
                Phase::Paths => {
                    let Some(&piece) = self.visited.get(self.cursor) else {
                        self.phase = Phase::Loads;
                        self.cursor = self.visited.len();
                        continue;
                    };
                    let next = self.distance[at(piece)] + 1;
                    for (_, other) in s.neighbours(piece) {
                        if self.distance[at(other)] == UNREACHED {
                            self.distance[at(other)] = next;
                            self.visited.push(other);
                        }
                    }
                    self.cursor += 1;
                }
                Phase::Loads => {
                    if self.cursor == 0 {
                        self.phase = Phase::Islands;
                        continue;
                    }
                    self.cursor -= 1;
                    let piece = self.visited[self.cursor];
                    if !s.pieces[at(piece)].anchor {
                        self.carry(s, piece);
                    }
                }
                Phase::Islands => {
                    let Some(start) = (self.cursor..s.pieces.len())
                        .find(|&i| self.distance[i] == UNREACHED && !self.island_of[i])
                    else {
                        return Some(self.finish(s));
                    };
                    self.cursor = start;
                    // An island is gathered whole: one unit per piece, counted inside.
                    let pieces = self.island(s, index(start));
                    left = left.saturating_sub(u32::try_from(pieces).unwrap_or(u32::MAX));
                    continue;
                }
            }
            self.work = self.work.saturating_add(1);
            left -= 1;
        }
        None
    }

    fn island(&mut self, s: &Structure, start: u32) -> usize {
        let mut members = vec![start];
        self.island_of[at(start)] = true;
        let mut i = 0;
        while let Some(&piece) = members.get(i) {
            for (_, other) in s.neighbours(piece) {
                if !self.island_of[at(other)] {
                    self.island_of[at(other)] = true;
                    members.push(other);
                }
            }
            i += 1;
        }
        self.work = self
            .work
            .saturating_add(u64::try_from(members.len()).unwrap_or(u64::MAX));
        let mut ids: Vec<_> = members.iter().map(|&p| s.pieces[at(p)].id).collect();
        ids.sort_unstable();
        self.islands.push(ids);
        members.len()
    }

    fn finish(&mut self, s: &Structure) -> Analysis {
        let unsupported = s
            .pieces
            .iter()
            .enumerate()
            .filter(|(i, _)| self.distance[*i] == UNREACHED)
            .map(|(_, p)| p.id)
            .collect();
        Analysis {
            structure: s.id,
            revision: s.revision,
            loads: self.loads.iter().flatten().copied().collect(),
            unsupported,
            islands: std::mem::take(&mut self.islands),
            work: self.work,
        }
    }

    /// Split everything `piece` carries between its supports and pass it on.
    fn carry(&mut self, s: &Structure, piece: u32) {
        let p = &s.pieces[at(piece)];
        let (passed, passed_moment) = self.incoming[at(piece)];
        let total = p.weight_n + passed;
        // Where the load acts: the weighted mean of the piece's centre and the contact points
        // of what it holds up.
        let centre = if total == 0.0 {
            p.centre
        } else {
            scale(add(scale(p.centre, p.weight_n), passed_moment), 1.0 / total)
        };
        let below = self.distance[at(piece)] - 1;
        let supports: Vec<(usize, u32)> = s
            .neighbours(piece)
            .filter(|&(_, other)| self.distance[at(other)] == below)
            .collect();

        // A rigid plate on springs in the plane across gravity, stiffness = contact area.
        let stiffness: f64 = supports.iter().map(|&(b, _)| s.bonds[b].area_m2).sum();
        let mut centroid = [0.0; 2];
        for &(b, _) in &supports {
            let q = s.plane(s.bonds[b].contact);
            let k = s.bonds[b].area_m2;
            centroid = [centroid[0] + k * q[0], centroid[1] + k * q[1]];
        }
        centroid = [centroid[0] / stiffness, centroid[1] / stiffness];
        let offset = |q: [f64; 2]| [q[0] - centroid[0], q[1] - centroid[1]];
        let (mut ixx, mut ixy, mut iyy) = (0.0, 0.0, 0.0);
        for &(b, _) in &supports {
            let d = offset(s.plane(s.bonds[b].contact));
            let k = s.bonds[b].area_m2;
            ixx += k * d[0] * d[0];
            ixy += k * d[0] * d[1];
            iyy += k * d[1] * d[1];
        }
        let e = offset(s.plane(centre));
        // The part of the eccentricity the supports balance between them (through the
        // pseudo-inverse of their second moment) and the part they cannot.
        let (shares, residual) = balance([ixx, ixy, iyy], e, stiffness);
        let bending = total * (residual[0] * residual[0] + residual[1] * residual[1]).sqrt();
        let bending_capacity: f64 = supports.iter().map(|&(b, _)| s.bonds[b].moment_nm).sum();

        for &(b, other) in &supports {
            let bond = &s.bonds[b];
            let d = offset(s.plane(bond.contact));
            let k = bond.area_m2;
            let share = total * k * (1.0 / stiffness + d[0] * shares[0] + d[1] * shares[1]);
            let into = &mut self.incoming[at(other)];
            *into = (into.0 + share, add(into.1, scale(bond.contact, share)));

            // The force on the support, along gravity, against the bond's normal from this
            // piece toward the support.
            let normal = if bond.a == piece {
                bond.normal
            } else {
                scale(bond.normal, -1.0)
            };
            let force = scale(s.down, share);
            let axial = dot(force, normal);
            let shear = length(sub(force, scale(normal, axial)));
            let moment = if bending_capacity > 0.0 {
                bending * bond.moment_nm / bending_capacity
            } else {
                bending
            };
            let (compression, tension) = if axial >= 0.0 {
                (axial, 0.0)
            } else {
                (0.0, -axial)
            };
            let ratios = [
                (compression / bond.compression_n, LoadMode::Compression),
                (tension / bond.tension_n, LoadMode::Tension),
                (shear / bond.shear_n, LoadMode::Shear),
                (moment / bond.moment_nm, LoadMode::Bending),
            ];
            let (utilisation, mode) =
                ratios
                    .into_iter()
                    .fold((0.0, LoadMode::Compression), |best, r| {
                        if r.0 > best.0 { r } else { best }
                    });
            self.loads[b] = Some(BondLoad {
                bond: bond.id,
                compression_n: compression,
                tension_n: tension,
                shear_n: shear,
                moment_nm: moment,
                utilisation,
                mode,
            });
        }
    }
}

/// For the second moment `[ixx, ixy, iyy]` of supports with total stiffness `stiffness` and a
/// load eccentricity `e`, the per-unit-load moment coefficients (each support's share is
/// `k * (1 / stiffness + d . coefficients)`) and the eccentricity left unbalanced.
fn balance(i: [f64; 3], e: [f64; 2], stiffness: f64) -> ([f64; 2], [f64; 2]) {
    let [a, b, c] = i;
    let mean = (a + c) / 2.0;
    let spread = (((a - c) / 2.0) * ((a - c) / 2.0) + b * b).sqrt();
    let (big, small) = (mean + spread, mean - spread);
    // Supports closer together than a micrometre do not balance a moment.
    let tolerance = stiffness * 1.0e-12;
    if big <= tolerance {
        return ([0.0, 0.0], e);
    }
    if small > tolerance {
        let det = a * c - b * b;
        return (
            [(c * e[0] - b * e[1]) / det, (a * e[1] - b * e[0]) / det],
            [0.0, 0.0],
        );
    }
    // Supports in a line: only eccentricity along the line is balanced.
    let w = if b != 0.0 {
        [b, big - a]
    } else if a >= c {
        [1.0, 0.0]
    } else {
        [0.0, 1.0]
    };
    let n = (w[0] * w[0] + w[1] * w[1]).sqrt();
    let w = [w[0] / n, w[1] / n];
    let along = w[0] * e[0] + w[1] * e[1];
    (
        [w[0] * along / big, w[1] * along / big],
        [e[0] - w[0] * along, e[1] - w[1] * along],
    )
}

/// Every destructible structure in a world, analysed only when marked dirty, within a work
/// budget per tick. A quiet world does no work.
#[derive(Debug, Default)]
pub struct StructureSet {
    structures: BTreeMap<StructureId, Entry>,
    dirty: BTreeSet<StructureId>,
}

#[derive(Debug)]
struct Entry {
    structure: Structure,
    analyzer: Option<Analyzer>,
    latest: Option<Analysis>,
    /// Whether [`StructureSet::settle`] has acted on `latest`.
    settled: bool,
    /// Whether `latest` found intact bonds overloaded, so they creep every tick.
    sagging: bool,
}

impl StructureSet {
    /// Add (or replace) a structure; it is analysed on the next ticks.
    pub fn insert(&mut self, structure: Structure) {
        let id = structure.id();
        self.structures.insert(
            id,
            Entry {
                structure,
                analyzer: None,
                latest: None,
                settled: false,
                sagging: false,
            },
        );
        self.dirty.insert(id);
    }

    /// Load a save diff into structure `diff.structure`, which must be as cooked: it is
    /// analysed afresh on the next ticks, so a sagging joint resumes creeping on the tick it
    /// would have. Refused, changing nothing, as [`Structure::apply_diff`] refuses, or for a
    /// structure not in the set.
    pub fn apply_diff(&mut self, diff: &SaveDiff) -> Result<(), Issue> {
        let mut loaded = self.entry(diff.structure)?.structure.clone();
        loaded.apply_diff(diff)?;
        self.insert(loaded);
        Ok(())
    }

    /// Apply a hit to structure `id` at `tick` (see [`Structure::damage`]) and mark it dirty
    /// if a bond broke.
    pub fn damage(
        &mut self,
        id: StructureId,
        tick: u64,
        hit: &Hit,
    ) -> Result<Vec<JournalEvent>, Issue> {
        let e = self.entry(id)?;
        let events = e.structure.damage(tick, hit)?;
        if events
            .iter()
            .any(|e| matches!(e, JournalEvent::BondBroken { .. }))
        {
            self.dirty.insert(id);
        }
        Ok(events)
    }

    /// Call once per fixed tick. For each finished analysis, lowest structure ID first: once,
    /// report the islands that came loose ([`Structure::detach`]); then, every tick while it
    /// finds intact bonds overloaded, let them creep ([`Structure::creep`]). A bond that gives
    /// way marks the structure dirty for the next analysis. A structure that holds, or whose
    /// analysis is pending, costs nothing here.
    pub fn settle(&mut self, tick: u64) -> Vec<JournalEvent> {
        let mut out = Vec::new();
        for (id, e) in &mut self.structures {
            if e.settled && !e.sagging {
                continue;
            }
            let Some(analysis) = e
                .latest
                .as_ref()
                .filter(|a| a.revision == e.structure.revision())
            else {
                continue;
            };
            if !e.settled {
                e.settled = true;
                out.extend(e.structure.detach(tick, analysis).unwrap_or_default());
                e.sagging = analysis
                    .overloaded()
                    .any(|l| e.structure.is_intact(l.bond) == Some(true));
            }
            if !e.sagging {
                continue;
            }
            let failed = e.structure.creep(tick, analysis).unwrap_or_default();
            if !failed.is_empty() {
                e.sagging = false;
                self.dirty.insert(*id);
            }
            out.extend(failed);
        }
        out
    }

    /// Whether structure `id`'s current revision has been analysed and settled: its loose
    /// islands are reported. A hit that breaks a bond makes this false until then.
    #[must_use]
    pub fn is_settled(&self, id: StructureId) -> bool {
        self.structures.get(&id).is_some_and(|e| {
            e.settled
                && e.latest
                    .as_ref()
                    .is_some_and(|a| a.revision == e.structure.revision())
        })
    }

    fn entry(&mut self, id: StructureId) -> Result<&mut Entry, Issue> {
        self.structures.get_mut(&id).ok_or_else(|| {
            Issue::new(
                "destruction.unknown_structure",
                format!("structures[{}]", id.0),
                "a structure in this world",
                "no such structure",
                "Mark the entity destructible first.",
            )
        })
    }

    #[must_use]
    pub fn get(&self, id: StructureId) -> Option<&Structure> {
        self.structures.get(&id).map(|e| &e.structure)
    }

    /// The latest finished analysis of `id`, if it is current.
    #[must_use]
    pub fn analysis(&self, id: StructureId) -> Option<&Analysis> {
        let e = self.structures.get(&id)?;
        e.latest
            .as_ref()
            .filter(|a| a.revision == e.structure.revision())
    }

    /// Structures waiting for analysis.
    #[must_use]
    pub fn dirty(&self) -> usize {
        self.dirty.len()
    }

    /// Break a bond and mark its structure dirty.
    pub fn break_bond(&mut self, id: StructureId, bond: BondId) -> Result<bool, Issue> {
        let Some(e) = self.structures.get_mut(&id) else {
            return Err(Issue::new(
                "destruction.unknown_structure",
                format!("structures[{}]", id.0),
                "a structure in this world",
                "no such structure",
                "Mark the entity destructible first.",
            ));
        };
        let broke = e.structure.break_bond(bond)?;
        if broke {
            self.dirty.insert(id);
        }
        Ok(broke)
    }

    /// Analyse dirty structures, lowest ID first, spending at most `budget` work units
    /// (unless one step needs a unit to progress). Returns the units spent.
    pub fn tick(&mut self, budget: u32) -> u64 {
        let mut spent = 0u64;
        while let Some(&id) = self.dirty.first() {
            let left = u64::from(budget).saturating_sub(spent);
            if left == 0 {
                break;
            }
            let e = self
                .structures
                .get_mut(&id)
                .expect("dirty structures exist");
            let analyzer = e
                .analyzer
                .get_or_insert_with(|| Analyzer::new(&e.structure));
            let before = analyzer.work();
            let done = analyzer.step(&e.structure, u32::try_from(left).unwrap_or(u32::MAX));
            spent = spent.saturating_add(analyzer.work().saturating_sub(before));
            if let Some(analysis) = done {
                e.latest = Some(analysis);
                e.settled = false;
                e.analyzer = None;
                self.dirty.remove(&id);
            } else {
                break;
            }
        }
        spent
    }
}
