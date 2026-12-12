//! The runtime save record (`PDR1`): everything a game save needs to bring a running
//! [`Destruction2d`] back in a fresh world. That is the runtime's tick and journal position,
//! then for each structure its [`SaveDiff`] (`PDS1`) and side-view record (`PDV1`).
//!
//! Layout, little-endian: `PDR1`, version `u8`, tick `u64`, journal length `u64`, journal
//! digest `u64`, structure count `u32`, then per structure a `u32` length and the diff's
//! bytes, and a `u32` length and the view record's bytes. Structures are in ascending ID
//! order. Version 2 then adds the explosive hits still waiting to push (a `u32` count, then
//! per hit its structure `u64`, position `3 x f32` and energy `f32`), by structure. Version 1
//! records, which had none, still load. Decoding is bounded by the bytes present; identical
//! bytes on 64-bit native and `wasm32`.
use super::{Destruction2d, PendingBlast};
use crate::save::SideViewSave;
use engine_destruction::{Issue, SaveDiff, StructureId};
use engine_physics_rapier2d::DynamicsWorld;
use std::collections::BTreeMap;

const MAGIC: &[u8; 4] = b"PDR1";
/// The record's version byte.
pub const RUNTIME_SAVE_VERSION: u8 = 2;
/// Bytes per pending blast: structure, position, energy.
const BLAST: usize = 8 + 12 + 4;
/// The fixed part: magic, version, tick, journal length and digest, structure count.
const HEADER: usize = 4 + 1 + 8 + 8 + 8 + 4;

/// A running [`Destruction2d`], saved.
#[derive(Debug, Clone, PartialEq)]
pub struct DestructionSave {
    /// Fixed ticks the runtime had stepped.
    pub tick: u64,
    /// Journal events so far and their digest ([`Destruction2d::journal`]).
    pub journal_len: u64,
    pub journal_digest: u64,
    /// Each standing structure's diff and side view, by ascending structure ID.
    pub structures: Vec<(SaveDiff, SideViewSave)>,
    /// Explosive hits still waiting to push the sections they free, by structure.
    pub blasts: Vec<PendingBlast>,
}

fn bad(path: String, expected: &str, got: String) -> Issue {
    Issue {
        code: "destruction.bad_save",
        path,
        expected: expected.into(),
        got,
        hint: "Load a save written by this game into the same scene, right after it starts.".into(),
    }
}

impl Destruction2d {
    /// Save every structure's damage and loose sections, with their poses from `sim`.
    pub fn save(&self, sim: &DynamicsWorld) -> Result<DestructionSave, Issue> {
        let mut structures = Vec::with_capacity(self.views.len());
        for (id, view) in &self.views {
            let Some(s) = self.set.get(*id) else {
                continue;
            };
            structures.push((s.save_diff(self.journal_len), view.save(sim)?));
        }
        Ok(DestructionSave {
            tick: self.tick,
            journal_len: self.journal_len,
            journal_digest: self.journal_digest,
            structures,
            blasts: self.pending_blasts(),
        })
    }

    /// Load `save` into this runtime, freshly started on the same scene in `sim`. Everything
    /// is checked first, changing nothing if refused: a runtime that has already stepped or
    /// been hit (`destruction.bad_save`), a structure not standing here or listed twice, and
    /// each structure's diff and view record as they refuse. Structures the save does not
    /// list stay as cooked. Collision is republished on the next step.
    pub fn restore(
        &mut self,
        sim: &mut DynamicsWorld,
        save: &DestructionSave,
    ) -> Result<(), Issue> {
        if self.tick != 0 || self.journal_len != 0 {
            return Err(bad(
                "destruction".into(),
                "a runtime that has not stepped or been hit",
                format!("tick {}, {} journal events", self.tick, self.journal_len),
            ));
        }
        let mut loaded = Vec::with_capacity(save.structures.len());
        let mut last: Option<StructureId> = None;
        for (i, (diff, view_save)) in save.structures.iter().enumerate() {
            let path = format!("save.structures[{i}]");
            if last.is_some_and(|l| l >= diff.structure) || view_save.structure != diff.structure {
                return Err(bad(
                    path,
                    "structures in ascending ID order, each diff with its own view",
                    format!("{} with view {}", diff.structure, view_save.structure),
                ));
            }
            last = Some(diff.structure);
            let (Some(structure), Some(view)) = (
                self.set.get(diff.structure),
                self.views.get(&diff.structure),
            ) else {
                return Err(bad(
                    path,
                    "a structure standing in this world",
                    format!("{}", diff.structure),
                ));
            };
            let mut s = structure.clone();
            s.apply_diff(diff)?;
            let checked = view.check_restore(view_save)?;
            loaded.push((s, checked));
        }
        let mut blasts: BTreeMap<StructureId, Vec<PendingBlast>> = BTreeMap::new();
        let mut last = None;
        for (i, b) in save.blasts.iter().enumerate() {
            let fine = b.position_m.iter().all(|v| v.is_finite())
                && b.amount_j.is_finite()
                && b.amount_j >= 0.0
                && last.is_none_or(|l| l <= b.structure)
                && self.pushes.contains_key(&b.structure);
            if !fine {
                return Err(bad(
                    format!("save.blasts[{i}]"),
                    "a finite explosive hit on a structure here that pushes, in structure order",
                    format!("{b:?}"),
                ));
            }
            last = Some(b.structure);
            blasts.entry(b.structure).or_default().push(*b);
        }
        // Checked: apply it.
        for ((s, checked), (_, view_save)) in loaded.into_iter().zip(&save.structures) {
            let id = s.id();
            self.set.insert(s);
            if let Some(view) = self.views.get_mut(&id) {
                view.apply_restore(sim, view_save, checked)?;
            }
        }
        self.tick = save.tick;
        self.journal_len = save.journal_len;
        self.journal_digest = save.journal_digest;
        self.published = None;
        self.blasts = if self.blast_push {
            blasts
        } else {
            BTreeMap::new()
        };
        Ok(())
    }
}

impl DestructionSave {
    /// Encode the record (version [`RUNTIME_SAVE_VERSION`]).
    pub fn encode(&self) -> Result<Vec<u8>, Issue> {
        let count = |n: usize, path: &str| {
            u32::try_from(n).map_err(|_| bad(path.into(), "at most 2^32 - 1", n.to_string()))
        };
        let mut out = Vec::with_capacity(HEADER);
        out.extend_from_slice(MAGIC);
        out.push(RUNTIME_SAVE_VERSION);
        out.extend_from_slice(&self.tick.to_le_bytes());
        out.extend_from_slice(&self.journal_len.to_le_bytes());
        out.extend_from_slice(&self.journal_digest.to_le_bytes());
        out.extend_from_slice(&count(self.structures.len(), "save.structures")?.to_le_bytes());
        for (i, (diff, view)) in self.structures.iter().enumerate() {
            for (bytes, what) in [(diff.encode()?, "diff"), (view.encode()?, "view")] {
                let n = count(bytes.len(), &format!("save.structures[{i}].{what}"))?;
                out.extend_from_slice(&n.to_le_bytes());
                out.extend_from_slice(&bytes);
            }
        }
        out.extend_from_slice(&count(self.blasts.len(), "save.blasts")?.to_le_bytes());
        for b in &self.blasts {
            out.extend_from_slice(&b.structure.0.to_le_bytes());
            for v in [
                b.position_m[0],
                b.position_m[1],
                b.position_m[2],
                b.amount_j,
            ] {
                out.extend_from_slice(&v.to_bits().to_le_bytes());
            }
        }
        Ok(out)
    }

    /// Decode a record, refusing anything malformed, truncated, trailing or of another
    /// version before allocating for it.
    pub fn decode(bytes: &[u8]) -> Result<Self, Issue> {
        if bytes.len() < HEADER || &bytes[..4] != MAGIC {
            return Err(bad(
                "save".into(),
                "a PDR1 record",
                format!("{} bytes", bytes.len()),
            ));
        }
        let version = bytes[4];
        if !(1..=RUNTIME_SAVE_VERSION).contains(&version) {
            return Err(bad(
                "save.version".into(),
                &format!("version 1 to {RUNTIME_SAVE_VERSION}"),
                version.to_string(),
            ));
        }
        let u64_at = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().expect("8"));
        let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4"));
        let (tick, journal_len, journal_digest) = (u64_at(5), u64_at(13), u64_at(21));
        let count = u32_at(29);
        let mut at = HEADER;
        // Every structure takes at least its two length prefixes.
        let room = (bytes.len() - at) / 8;
        if usize::try_from(count).map_or(true, |n| n > room) {
            return Err(bad(
                "save.structures".into(),
                &format!("at most {room} structures in {} bytes", bytes.len()),
                count.to_string(),
            ));
        }
        let mut take = |path: String| -> Result<&[u8], Issue> {
            let end = at.checked_add(4).filter(|e| *e <= bytes.len());
            let Some(end) = end else {
                return Err(bad(path, "a length prefix", "the end of the record".into()));
            };
            let n = usize::try_from(u32_at(at)).unwrap_or(usize::MAX);
            let Some(stop) = end.checked_add(n).filter(|s| *s <= bytes.len()) else {
                return Err(bad(
                    path,
                    &format!("at most {} bytes", bytes.len() - end),
                    n.to_string(),
                ));
            };
            at = stop;
            Ok(&bytes[end..stop])
        };
        let mut structures = Vec::new();
        for i in 0..count {
            let diff = SaveDiff::decode(take(format!("save.structures[{i}].diff"))?)?;
            let view = SideViewSave::decode(take(format!("save.structures[{i}].view"))?)?;
            structures.push((diff, view));
        }
        let mut blasts = Vec::new();
        if version >= 2 {
            let Some(end) = at.checked_add(4).filter(|e| *e <= bytes.len()) else {
                return Err(bad(
                    "save.blasts".into(),
                    "a blast count",
                    "the end of the record".into(),
                ));
            };
            let n = u32_at(at);
            at = end;
            let room = (bytes.len() - at) / BLAST;
            if usize::try_from(n).map_or(true, |n| n > room) {
                return Err(bad(
                    "save.blasts".into(),
                    &format!("at most {room} blasts in the bytes left"),
                    n.to_string(),
                ));
            }
            for _ in 0..n {
                let f = |k: usize| f32::from_bits(u32_at(at + 8 + 4 * k));
                blasts.push(PendingBlast {
                    structure: StructureId(u64_at(at)),
                    position_m: [f(0), f(1), f(2)],
                    amount_j: f(3),
                });
                at += BLAST;
            }
        }
        if at != bytes.len() {
            return Err(bad(
                "save".into(),
                "no bytes after the last structure",
                format!("{} trailing bytes", bytes.len() - at),
            ));
        }
        Ok(Self {
            tick,
            journal_len,
            journal_digest,
            structures,
            blasts,
        })
    }
}
