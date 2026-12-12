//! The side-view save record (`PDV1`): what a 2D world needs, beside each structure's
//! [`engine_destruction::SaveDiff`], to put its loose sections back. That means sections
//! falling and settled with their poses and motion, sections waiting for a slot in order, and
//! pieces gone. Fixed-width little-endian, `u32` counts, floats as IEEE bits, bounded
//! decoding; identical bytes on 64-bit native and `wasm32`.
//!
//! A restored world continues deterministically from the record on every target. A section
//! restored in mid-fall does not continue bit for bit as if it had never been saved: the
//! solver's contact caches are not part of a save. Settled rubble and standing pieces are
//! exact.
use crate::{PieceState, SideView2d, issue, px, solver_refused};
use engine_destruction::{Issue, PieceId, StructureId, model::MAX_PIECES};
use engine_physics_rapier2d::{BodyKind, DynamicsWorld};
use std::collections::BTreeSet;

const MAGIC: &[u8; 4] = b"PDV1";
/// The record's version byte.
pub const VIEW_SAVE_VERSION: u8 = 1;

/// A section that came loose, as it is.
#[derive(Debug, Clone, PartialEq)]
pub struct SectionSave {
    /// Its pieces, sorted, without repeats.
    pub pieces: Vec<PieceId>,
    /// Settled into fixed rubble, or still falling.
    pub settled: bool,
    /// Pixels and radians, as the 2D solver reports them.
    pub position: [f32; 2],
    pub rotation: f32,
    pub velocity: [f32; 2],
    pub angular_velocity: f32,
}

/// One structure's side view, saved.
#[derive(Debug, Clone, PartialEq)]
pub struct SideViewSave {
    pub structure: StructureId,
    /// [`SideView2d::changes`], so collision republishing resumes in step.
    pub changes: u64,
    /// By first piece.
    pub sections: Vec<SectionSave>,
    /// Sections waiting for a slot, in the order they will fall.
    pub waiting: Vec<Vec<PieceId>>,
    /// Pieces removed outright (a cap of 0 bodies), sorted.
    pub gone: Vec<PieceId>,
}

fn bad(path: String, expected: &str, got: String) -> Issue {
    issue(
        "destruction.bad_view_save",
        path,
        expected,
        got,
        "Load the record into a freshly built view of the same cooked structure.",
    )
}

impl SideView2d {
    /// Save this view: every loose section, with its pose and motion from `world`.
    pub fn save(&self, world: &DynamicsWorld) -> Result<SideViewSave, Issue> {
        let mut sections = Vec::new();
        for (settled, map) in [(false, &self.falling), (true, &self.rubble)] {
            for (id, (_, pieces)) in map {
                let s = world.state(id).ok_or_else(|| {
                    issue(
                        "destruction.solver_refused",
                        id.clone(),
                        "a section body in the world",
                        "no such body".into(),
                        "Save the view with the world it runs in.",
                    )
                })?;
                let mut pieces = pieces.clone();
                pieces.sort_unstable();
                sections.push(SectionSave {
                    pieces,
                    settled,
                    position: s.position,
                    // An angle a load can give back exactly.
                    rotation: DynamicsWorld::savable_angle(s.rotation),
                    velocity: if settled { [0.0; 2] } else { s.velocity },
                    angular_velocity: if settled { 0.0 } else { s.angular_velocity },
                });
            }
        }
        sections.sort_by_key(|s| s.pieces.first().copied());
        Ok(SideViewSave {
            structure: self.id,
            changes: self.changes,
            sections,
            waiting: self.waiting.iter().cloned().collect(),
            gone: self
                .state
                .iter()
                .filter(|(_, s)| **s == PieceState::Gone)
                .map(|(p, _)| *p)
                .collect(),
        })
    }

    /// Restore a saved view into this freshly built one, whose structure has had its
    /// [`engine_destruction::SaveDiff`] applied. Everything is checked first: a record for
    /// another structure, naming unknown or repeated pieces, a view that is not fresh,
    /// non-finite or out-of-range poses, or more falling sections than the cap allows, is
    /// refused and changes nothing.
    pub fn restore(&mut self, world: &mut DynamicsWorld, save: &SideViewSave) -> Result<(), Issue> {
        let checked = self.check_restore(save)?;
        self.apply_restore(world, save, checked)
    }

    /// Everything [`Self::restore`] checks, changing nothing; the sections to spawn.
    pub(crate) fn check_restore(&self, save: &SideViewSave) -> Result<CheckedRestore, Issue> {
        if save.structure != self.id {
            return Err(bad(
                "view_save.structure".into(),
                &format!("{}", self.id),
                format!("{}", save.structure),
            ));
        }
        if let Some((p, s)) = self.state.iter().find(|(_, s)| **s != PieceState::Intact) {
            return Err(bad(
                format!("view.pieces[{}]", p.0),
                "a freshly built view, every piece standing",
                format!("{s:?}"),
            ));
        }
        let mut seen = BTreeSet::new();
        let mut claim = |p: PieceId, path: String| {
            if !self.pieces.contains_key(&p) || !seen.insert(p) {
                return Err(bad(
                    path,
                    "a piece of this structure, named once",
                    p.0.to_string(),
                ));
            }
            Ok(())
        };
        let mut built = Vec::with_capacity(save.sections.len());
        let mut falling = 0u32;
        for (i, sec) in save.sections.iter().enumerate() {
            let path = format!("view_save.sections[{i}]");
            if sec.pieces.is_empty() || sec.pieces.windows(2).any(|w| w[0] >= w[1]) {
                return Err(bad(
                    format!("{path}.pieces"),
                    "sorted pieces, at least one",
                    format!("{:?}", sec.pieces),
                ));
            }
            for p in &sec.pieces {
                claim(*p, format!("{path}.pieces[{}]", p.0))?;
            }
            for (k, v) in sec
                .position
                .iter()
                .chain([&sec.rotation])
                .chain(&sec.velocity)
                .chain([&sec.angular_velocity])
                .enumerate()
            {
                px(f64::from(*v), || format!("{path}.motion[{k}]"))?;
            }
            if !sec.settled {
                falling += 1;
            }
            built.push(self.section_def(&sec.pieces)?);
        }
        if self.cap.is_some_and(|cap| falling > cap) {
            return Err(bad(
                "view_save.sections".into(),
                &format!("at most {} falling sections", self.cap.unwrap_or(0)),
                falling.to_string(),
            ));
        }
        for (i, island) in save.waiting.iter().enumerate() {
            if island.is_empty() {
                return Err(bad(
                    format!("view_save.waiting[{i}]"),
                    "a non-empty section",
                    "[]".into(),
                ));
            }
            for p in island {
                claim(*p, format!("view_save.waiting[{i}][{}]", p.0))?;
            }
        }
        for p in &save.gone {
            claim(*p, format!("view_save.gone[{}]", p.0))?;
        }
        Ok(CheckedRestore(built))
    }

    /// Apply a record [`Self::check_restore`] accepted.
    pub(crate) fn apply_restore(
        &mut self,
        world: &mut DynamicsWorld,
        save: &SideViewSave,
        checked: CheckedRestore,
    ) -> Result<(), Issue> {
        for (sec, (mut body, _)) in save.sections.iter().zip(checked.0) {
            let id = body.id.clone();
            for p in &sec.pieces {
                world.remove(&self.piece_body(*p));
            }
            if sec.settled {
                body.kind = BodyKind::Fixed;
            } else {
                body.velocity = sec.velocity;
            }
            world
                // Spawned so the body reports the saved angle back: a loaded game saves to
                // the same bytes.
                .spawn_compound(
                    &body,
                    sec.position,
                    DynamicsWorld::angle_to_restore(sec.rotation),
                )
                .map_err(|e| solver_refused(&id, e))?;
            let state = if sec.settled {
                world.set_fixed_pair_contacts(&id, false);
                PieceState::Rubble
            } else {
                world
                    .set_angular_velocity(&id, sec.angular_velocity)
                    .map_err(|e| solver_refused(&id, e))?;
                self.speed
                    .insert(id.clone(), (sec.velocity, sec.angular_velocity));
                PieceState::Falling
            };
            for p in &sec.pieces {
                self.state.insert(*p, state);
            }
            let entry = (body, sec.pieces.clone());
            if sec.settled {
                self.rubble.insert(id, entry);
            } else {
                self.falling.insert(id, entry);
            }
        }
        for island in &save.waiting {
            for p in island {
                self.state.insert(*p, PieceState::Waiting);
            }
            self.waiting.push_back(island.clone());
        }
        for p in &save.gone {
            world.remove(&self.piece_body(*p));
            self.state.insert(*p, PieceState::Gone);
        }
        self.changes = save.changes;
        Ok(())
    }
}

/// A side-view record checked against its view, ready to apply.
pub(crate) struct CheckedRestore(Vec<(engine_physics_rapier2d::CompoundBody2d, [f32; 2])>);

struct Writer(Vec<u8>);
impl Writer {
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.u32(v.to_bits());
    }
    fn count(&mut self, n: usize, what: &str) -> Result<(), Issue> {
        let n = u32::try_from(n)
            .ok()
            .filter(|n| *n <= MAX_PIECES)
            .ok_or_else(|| {
                issue(
                    "destruction.encode_too_large",
                    what.into(),
                    &format!("at most {MAX_PIECES}"),
                    n.to_string(),
                    "A structure has at most that many pieces.",
                )
            })?;
        self.u32(n);
        Ok(())
    }
    fn pieces(&mut self, pieces: &[PieceId], what: &str) -> Result<(), Issue> {
        self.count(pieces.len(), what)?;
        for p in pieces {
            self.u32(p.0);
        }
        Ok(())
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}
impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], Issue> {
        let end = self.at.checked_add(N).filter(|e| *e <= self.bytes.len());
        let Some(end) = end else {
            return Err(bad(
                format!("view_save@{}", self.at),
                &format!("{N} more bytes"),
                format!("{} left", self.bytes.len() - self.at),
            ));
        };
        let mut out = [0u8; N];
        out.copy_from_slice(&self.bytes[self.at..end]);
        self.at = end;
        Ok(out)
    }
    fn u32(&mut self) -> Result<u32, Issue> {
        Ok(u32::from_le_bytes(self.take()?))
    }
    fn u64(&mut self) -> Result<u64, Issue> {
        Ok(u64::from_le_bytes(self.take()?))
    }
    fn f32(&mut self) -> Result<f32, Issue> {
        Ok(f32::from_bits(self.u32()?))
    }
    /// A `u32` count within [`MAX_PIECES`] and the bytes left (each item at least
    /// `item_bytes`), checked before anything is allocated.
    fn count(&mut self, item_bytes: u64, what: &str) -> Result<usize, Issue> {
        let n = self.u32()?;
        let left = u64::try_from(self.bytes.len() - self.at).unwrap_or(u64::MAX);
        if n > MAX_PIECES || u64::from(n).saturating_mul(item_bytes) > left {
            return Err(bad(
                format!("view_save.{what}"),
                &format!("at most {MAX_PIECES}, and no more than the bytes left"),
                n.to_string(),
            ));
        }
        usize::try_from(n).map_err(|_| {
            bad(
                format!("view_save.{what}"),
                "a count this target holds",
                n.to_string(),
            )
        })
    }
    fn pieces(&mut self, what: &str) -> Result<Vec<PieceId>, Issue> {
        let n = self.count(4, what)?;
        (0..n).map(|_| self.u32().map(PieceId)).collect()
    }
}

impl SideViewSave {
    /// Encode the record.
    pub fn encode(&self) -> Result<Vec<u8>, Issue> {
        let mut w = Writer(Vec::new());
        w.0.extend_from_slice(MAGIC);
        w.0.push(VIEW_SAVE_VERSION);
        w.0.extend_from_slice(&self.structure.0.to_le_bytes());
        w.0.extend_from_slice(&self.changes.to_le_bytes());
        w.count(self.sections.len(), "sections")?;
        for s in &self.sections {
            w.pieces(&s.pieces, "sections.pieces")?;
            w.0.push(u8::from(s.settled));
            for v in s
                .position
                .iter()
                .chain([&s.rotation])
                .chain(&s.velocity)
                .chain([&s.angular_velocity])
            {
                w.f32(*v);
            }
        }
        w.count(self.waiting.len(), "waiting")?;
        for island in &self.waiting {
            w.pieces(island, "waiting.pieces")?;
        }
        w.pieces(&self.gone, "gone")?;
        Ok(w.0)
    }

    /// Decode a record, refusing anything truncated, oversized, unknown or trailing.
    pub fn decode(bytes: &[u8]) -> Result<Self, Issue> {
        let mut r = Reader { bytes, at: 0 };
        let magic: [u8; 4] = r.take()?;
        let [version] = r.take()?;
        if &magic != MAGIC || version != VIEW_SAVE_VERSION {
            return Err(issue(
                "destruction.decode_header",
                "view_save".into(),
                &format!("PDV1 version {VIEW_SAVE_VERSION}"),
                format!("{} version {version}", String::from_utf8_lossy(&magic)),
                "Load it with the build that wrote it, or migrate it.",
            ));
        }
        let structure = StructureId(r.u64()?);
        let changes = r.u64()?;
        // The smallest section is a count, one piece, a flag and six floats: 33 bytes.
        let n = r.count(33, "sections")?;
        let mut sections = Vec::with_capacity(n);
        for _ in 0..n {
            let pieces = r.pieces("sections.pieces")?;
            let [flag] = r.take()?;
            if flag > 1 {
                return Err(bad(
                    "view_save.sections.settled".into(),
                    "0 or 1",
                    flag.to_string(),
                ));
            }
            let mut f = [0.0f32; 6];
            for v in &mut f {
                *v = r.f32()?;
            }
            sections.push(SectionSave {
                pieces,
                settled: flag == 1,
                position: [f[0], f[1]],
                rotation: f[2],
                velocity: [f[3], f[4]],
                angular_velocity: f[5],
            });
        }
        let n = r.count(4, "waiting")?;
        let waiting = (0..n)
            .map(|_| r.pieces("waiting.pieces"))
            .collect::<Result<_, _>>()?;
        let gone = r.pieces("gone")?;
        if r.at != bytes.len() {
            return Err(issue(
                "destruction.decode_trailing",
                format!("view_save@{}", r.at),
                "the end of the data",
                format!("{} more bytes", bytes.len() - r.at),
                "The data is corrupt or from an incompatible build.",
            ));
        }
        Ok(Self {
            structure,
            changes,
            sections,
            waiting,
            gone,
        })
    }
}
