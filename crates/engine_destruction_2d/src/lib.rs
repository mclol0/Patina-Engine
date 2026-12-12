//! Side-view destruction on the optional 2D solver (destruction 2D A).
//!
//! A structure cooked in metres, `x` right and `y` up, stands in a [`DynamicsWorld`] whose
//! pixels run `y` down. Each intact piece is a fixed body. When the support graph reports an
//! island loose ([`JournalEvent::Detached`]), the island's fixed bodies are replaced by one
//! dynamic compound body, so a section falls as one piece, not fifty. At most the preset's
//! active-body cap fall at once. Islands over the cap wait in journal order and keep their
//! fixed bodies, so nothing vanishes under a player. Debris that falls asleep settles into
//! fixed rubble, which frees its slot and stays until the structure is removed (decision 7).
//!
//! Body IDs are stable and come from piece IDs, never from allocation order:
//! - an intact piece is `destruct-{structure}-p{piece}`;
//! - a falling or settled section is `destruct-{structure}-c{its lowest piece}`.
//!
//! Everything iterates in ID or journal order, so the same journal gives the same bodies on
//! every target.
#![forbid(unsafe_code)]
#[cfg(feature = "ecs")]
pub mod runtime;
use engine_destruction::{
    Budgets, Issue, JournalEvent, PieceId, PieceShape, Role, StructureDef, StructureId,
};
use engine_physics_rapier2d::{
    BodyKind, Collider2d, CompoundBody2d, DynamicsWorld, PART_MASS_KG, Part2d, RigidBody2d, Shape,
};
use std::collections::{BTreeMap, VecDeque};

/// Largest pixel coordinate or size the bridge hands the solver.
pub const MAX_PX: f64 = 1_000_000.0;

/// Where a piece is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PieceState {
    /// Part of the standing structure: a fixed body of its own.
    Intact,
    /// Loose, but over the active-body cap: still a fixed body, waiting for a slot.
    Waiting,
    /// Part of a dynamic section that is falling.
    Falling,
    /// Part of a settled, fixed section.
    Rubble,
    /// Loose under a cap of zero (cosmetic presets): no longer collides.
    Gone,
}

impl PieceState {
    /// The debug colour Studio's gizmos and MCP's captures both draw: intact pieces stone
    /// grey, waiting amber, falling orange, rubble brown.
    #[must_use]
    pub fn debug_colour(self) -> [u8; 4] {
        match self {
            Self::Intact => [168, 168, 160, 255],
            Self::Waiting => [230, 180, 60, 255],
            Self::Falling => [250, 120, 40, 255],
            Self::Rubble | Self::Gone => [130, 96, 64, 255],
        }
    }
}

/// One box of a body, for drawing: half extents and offset from the body, in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawBox {
    pub half: [f32; 2],
    pub offset: [f32; 2],
}

/// A body this view spawned, as it is now, for Studio gizmos and MCP captures.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawBody {
    pub id: String,
    /// Intact, Waiting, Falling or Rubble.
    pub state: PieceState,
    pub position: [f32; 2],
    pub rotation: f32,
    pub boxes: Vec<DrawBox>,
}

struct Piece {
    centre_m: [f64; 3],
    half_m: [f64; 3],
    mass_kg: f64,
}

/// One structure's pieces in a 2D solver world.
pub struct SideView2d {
    id: StructureId,
    origin_px: [f64; 2],
    ppm: f64,
    cap: Option<u32>,
    pieces: BTreeMap<PieceId, Piece>,
    state: BTreeMap<PieceId, PieceState>,
    /// Falling sections by body ID: the body as spawned, and its pieces.
    falling: BTreeMap<String, (CompoundBody2d, Vec<PieceId>)>,
    waiting: VecDeque<Vec<PieceId>>,
    rubble: BTreeMap<String, (CompoundBody2d, Vec<PieceId>)>,
}

fn issue(code: &'static str, path: String, expected: &str, got: String, hint: &str) -> Issue {
    Issue {
        code,
        path,
        expected: expected.into(),
        got,
        hint: hint.into(),
    }
}

/// `v` as an `f32` pixel value, refused if it is not finite or beyond [`MAX_PX`].
fn px(v: f64, path: impl FnOnce() -> String) -> Result<f32, Issue> {
    if !(v.is_finite() && v.abs() <= MAX_PX) {
        return Err(issue(
            "destruction.out_of_range_2d",
            path(),
            "within 1,000,000 px of the world origin",
            v.to_string(),
            "Move the structure nearer the origin, or use fewer pixels per metre.",
        ));
    }
    #[allow(
        clippy::cast_possible_truncation,
        reason = "bounded to 1e6 above, so this rounds to the nearest f32 and cannot overflow"
    )]
    Ok(v as f32)
}

impl SideView2d {
    /// Stand `def` in `world` with its origin at `origin_px`, one fixed body per structural
    /// piece. Every structural piece needs a shape. Refuses, spawning nothing, a structure
    /// that fails [`StructureDef::check`] or does not fit the solver.
    pub fn build(
        world: &mut DynamicsWorld,
        def: &StructureDef,
        origin_px: [f32; 2],
        budgets: Budgets,
    ) -> Result<Self, Issue> {
        if let Some(first) = def.check().into_iter().next() {
            return Err(first);
        }
        if !(def.gravity[0] == 0.0 && def.gravity[2] == 0.0 && def.gravity[1] < 0.0) {
            return Err(issue(
                "destruction.not_side_view",
                "gravity".into(),
                "gravity along -y, as recipes cook it",
                format!("{:?}", def.gravity),
                "A side view stands structures cooked with y up.",
            ));
        }
        let mut view = Self {
            id: def.id,
            origin_px: origin_px.map(f64::from),
            ppm: f64::from(world.settings().pixels_per_metre),
            cap: budgets.active_bodies,
            pieces: BTreeMap::new(),
            state: BTreeMap::new(),
            falling: BTreeMap::new(),
            waiting: VecDeque::new(),
            rubble: BTreeMap::new(),
        };
        for (i, p) in def.pieces.iter().enumerate() {
            if p.role != Role::Structural {
                continue;
            }
            let Some(PieceShape::Box { half_m }) = &p.shape else {
                return Err(issue(
                    "destruction.shapeless_piece",
                    format!("pieces[{i}].shape"),
                    "a shape on every structural piece",
                    "none".into(),
                    "Recook the structure; recipes give every piece a shape.",
                ));
            };
            view.pieces.insert(
                p.id,
                Piece {
                    centre_m: p.centre_of_mass,
                    half_m: *half_m,
                    mass_kg: p.mass_kg,
                },
            );
            view.state.insert(p.id, PieceState::Intact);
        }
        // Spawn only after every piece is known to fit, and undo a partial spawn.
        let ids: Vec<PieceId> = view.pieces.keys().copied().collect();
        for (n, id) in ids.iter().enumerate() {
            if let Err(e) = view.spawn_fixed(world, *id) {
                for done in &ids[..n] {
                    world.remove(&view.piece_body(*done));
                }
                return Err(e);
            }
        }
        Ok(view)
    }

    /// The structure this view stands.
    #[must_use]
    pub fn id(&self) -> StructureId {
        self.id
    }

    /// The fixed body of an intact or waiting piece.
    #[must_use]
    pub fn piece_body(&self, piece: PieceId) -> String {
        format!("destruct-{}-p{}", self.id.0, piece.0)
    }

    /// The body of a loose section, named by its lowest piece.
    #[must_use]
    pub fn section_body(&self, first: PieceId) -> String {
        format!("destruct-{}-c{}", self.id.0, first.0)
    }

    /// Where `piece` is in its life; `None` for anchors and unknown pieces.
    #[must_use]
    pub fn state(&self, piece: PieceId) -> Option<PieceState> {
        self.state.get(&piece).copied()
    }

    /// Structural pieces still part of the structure.
    #[must_use]
    pub fn intact(&self) -> u32 {
        let n = self
            .state
            .values()
            .filter(|s| **s == PieceState::Intact)
            .count();
        u32::try_from(n).unwrap_or(u32::MAX)
    }

    /// Sections falling now, counted against the cap.
    #[must_use]
    pub fn active(&self) -> u32 {
        u32::try_from(self.falling.len()).unwrap_or(u32::MAX)
    }

    /// Loose sections waiting for a slot.
    #[must_use]
    pub fn waiting(&self) -> u32 {
        u32::try_from(self.waiting.len()).unwrap_or(u32::MAX)
    }

    /// Settled sections.
    #[must_use]
    pub fn rubble(&self) -> u32 {
        u32::try_from(self.rubble.len()).unwrap_or(u32::MAX)
    }

    /// Falling and settled section bodies, by ID.
    pub fn sections(&self) -> impl Iterator<Item = (&str, BodyKind)> {
        self.falling
            .keys()
            .map(|k| (k.as_str(), BodyKind::Dynamic))
            .chain(self.rubble.keys().map(|k| (k.as_str(), BodyKind::Fixed)))
    }

    /// `at_px`, a world position in pixels, in this structure's metres (`y` up).
    #[must_use]
    pub fn to_metres(&self, at_px: [f32; 2]) -> [f64; 2] {
        [
            (f64::from(at_px[0]) - self.origin_px[0]) / self.ppm,
            -(f64::from(at_px[1]) - self.origin_px[1]) / self.ppm,
        ]
    }

    /// `at_m`, in this structure's metres, as a world position in pixels; `None` outside
    /// the solver's range.
    #[must_use]
    pub fn to_px(&self, at_m: [f64; 2]) -> Option<[f32; 2]> {
        Some([
            px(self.origin_px[0] + at_m[0] * self.ppm, String::new).ok()?,
            px(self.origin_px[1] - at_m[1] * self.ppm, String::new).ok()?,
        ])
    }

    /// The structural piece whose centre is nearest `at_m`, ties to the lower ID.
    #[must_use]
    pub fn nearest_piece(&self, at_m: [f64; 2]) -> Option<PieceId> {
        self.pieces
            .iter()
            .map(|(id, p)| {
                let d = (p.centre_m[0] - at_m[0]).powi(2) + (p.centre_m[1] - at_m[1]).powi(2);
                (d, *id)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
            .map(|(_, id)| id)
    }

    /// Every body this view has in `world` now, intact pieces first, by ID.
    #[must_use]
    pub fn bodies(&self, world: &DynamicsWorld) -> Vec<DrawBody> {
        let mut out = Vec::new();
        for (id, state) in &self.state {
            if !matches!(state, PieceState::Intact | PieceState::Waiting) {
                continue;
            }
            let body = self.piece_body(*id);
            let (Some(pose), Some(p)) = (world.state(&body), self.pieces.get(id)) else {
                continue;
            };
            let half = [0, 1].map(|a| px(p.half_m[a] * self.ppm, String::new).unwrap_or(0.0));
            out.push(DrawBody {
                id: body,
                state: *state,
                position: pose.position,
                rotation: pose.rotation,
                boxes: vec![DrawBox {
                    half,
                    offset: [0.0; 2],
                }],
            });
        }
        for (sections, state) in [
            (&self.falling, PieceState::Falling),
            (&self.rubble, PieceState::Rubble),
        ] {
            for (id, (body, _)) in sections {
                let Some(pose) = world.state(id) else {
                    continue;
                };
                let boxes = body
                    .parts
                    .iter()
                    .filter_map(|part| match &part.collider.shape {
                        Shape::Box { half } => Some(DrawBox {
                            half: *half,
                            offset: part.collider.offset,
                        }),
                        _ => None,
                    })
                    .collect();
                out.push(DrawBody {
                    id: id.clone(),
                    state,
                    position: pose.position,
                    rotation: pose.rotation,
                    boxes,
                });
            }
        }
        out
    }

    /// Apply this structure's journal events: each detached island becomes a falling
    /// section, or waits if the cap is full. Other events and other structures are ignored.
    /// Refuses an island with a piece that is not intact, changing nothing for that island.
    pub fn apply(
        &mut self,
        world: &mut DynamicsWorld,
        events: &[JournalEvent],
    ) -> Result<(), Issue> {
        for e in events {
            let JournalEvent::Detached {
                structure, island, ..
            } = e
            else {
                continue;
            };
            if *structure != self.id {
                continue;
            }
            if let Some(p) = island
                .iter()
                .find(|p| self.state(**p) != Some(PieceState::Intact))
            {
                return Err(issue(
                    "destruction.piece_not_intact",
                    format!("island[{}]", p.0),
                    "pieces still standing",
                    format!("{:?}", self.state(*p)),
                    "Apply each Detached event once, in journal order.",
                ));
            }
            let mut island = island.clone();
            island.sort_unstable();
            if self.cap == Some(0) {
                for p in &island {
                    world.remove(&self.piece_body(*p));
                    self.state.insert(*p, PieceState::Gone);
                }
            } else if self.has_slot() {
                self.fall(world, &island)?;
            } else {
                for p in &island {
                    self.state.insert(*p, PieceState::Waiting);
                }
                self.waiting.push_back(island);
            }
        }
        Ok(())
    }

    /// Call after each [`DynamicsWorld::step`]: falling sections that are asleep settle into
    /// fixed rubble where they lie, and waiting sections take the freed slots in order.
    pub fn tick(&mut self, world: &mut DynamicsWorld) -> Result<(), Issue> {
        let asleep: Vec<String> = self
            .falling
            .keys()
            .filter(|id| world.state(id).is_some_and(|s| s.sleeping))
            .cloned()
            .collect();
        for id in asleep {
            let (Some(pose), Some((mut body, pieces))) =
                (world.state(&id), self.falling.remove(&id))
            else {
                continue;
            };
            world.remove(&id);
            body.kind = BodyKind::Fixed;
            body.velocity = [0.0; 2];
            world
                .spawn_compound(&body, pose.position, pose.rotation)
                .map_err(|e| solver_refused(&id, e))?;
            world.set_fixed_pair_contacts(&id, false);
            for p in &pieces {
                self.state.insert(*p, PieceState::Rubble);
            }
            self.rubble.insert(id, (body, pieces));
        }
        while self.has_slot() {
            let Some(island) = self.waiting.pop_front() else {
                break;
            };
            self.fall(world, &island)?;
        }
        Ok(())
    }

    /// Remove every body this view spawned, standing or loose. The view is spent.
    pub fn remove(self, world: &mut DynamicsWorld) {
        for (p, s) in &self.state {
            if matches!(s, PieceState::Intact | PieceState::Waiting) {
                world.remove(&self.piece_body(*p));
            }
        }
        for id in self.falling.keys().chain(self.rubble.keys()) {
            world.remove(id);
        }
    }

    fn has_slot(&self) -> bool {
        self.cap.is_none_or(|cap| self.active() < cap)
    }

    fn spawn_fixed(&self, world: &mut DynamicsWorld, id: PieceId) -> Result<(), Issue> {
        let p = &self.pieces[&id];
        let at = |a| format!("pieces[id={}].centre_of_mass[{a}]", id.0);
        let half = |a| format!("pieces[id={}].shape.half_m[{a}]", id.0);
        let body = RigidBody2d {
            id: self.piece_body(id),
            kind: BodyKind::Fixed,
            collider: Collider2d {
                shape: Shape::Box {
                    half: [
                        px(p.half_m[0] * self.ppm, || half(0))?,
                        px(p.half_m[1] * self.ppm, || half(1))?,
                    ],
                },
                ..Collider2d::default()
            },
            ..RigidBody2d::default()
        };
        let position = [
            px(self.origin_px[0] + p.centre_m[0] * self.ppm, || at(0))?,
            px(self.origin_px[1] - p.centre_m[1] * self.ppm, || at(1))?,
        ];
        world
            .spawn(&body, position, 0.0)
            .map_err(|e| solver_refused(&body.id, e))?;
        // Neighbouring intact pieces touch; only moving bodies need contacts with them.
        world.set_fixed_pair_contacts(&body.id, false);
        Ok(())
    }

    /// Replace `island`'s fixed bodies with one dynamic section at their centre of mass.
    fn fall(&mut self, world: &mut DynamicsWorld, island: &[PieceId]) -> Result<(), Issue> {
        let Some(first) = island.first().copied() else {
            return Ok(());
        };
        let mass: f64 = island.iter().map(|p| self.pieces[p].mass_kg).sum();
        let centre = [0, 1].map(|a| {
            island
                .iter()
                .map(|p| self.pieces[p].centre_m[a] * self.pieces[p].mass_kg)
                .sum::<f64>()
                / mass
        });
        let mut parts = Vec::with_capacity(island.len());
        for p in island {
            let piece = &self.pieces[p];
            let path = |what: &str| format!("pieces[id={}].{what}", p.0);
            let mass_kg = px(piece.mass_kg, || path("mass_kg"))?;
            if !PART_MASS_KG.contains(&mass_kg) {
                return Err(issue(
                    "destruction.out_of_range_2d",
                    path("mass_kg"),
                    "0.001 kg to 10,000 t for a falling piece",
                    piece.mass_kg.to_string(),
                    "Cook the structure with smaller pieces.",
                ));
            }
            parts.push(Part2d {
                collider: Collider2d {
                    shape: Shape::Box {
                        half: [
                            px(piece.half_m[0] * self.ppm, || path("shape.half_m[0]"))?,
                            px(piece.half_m[1] * self.ppm, || path("shape.half_m[1]"))?,
                        ],
                    },
                    offset: [
                        px((piece.centre_m[0] - centre[0]) * self.ppm, || {
                            path("centre_of_mass[0]")
                        })?,
                        px(-(piece.centre_m[1] - centre[1]) * self.ppm, || {
                            path("centre_of_mass[1]")
                        })?,
                    ],
                    ..Collider2d::default()
                },
                mass_kg,
            });
        }
        let id = self.section_body(first);
        let body = CompoundBody2d {
            id: id.clone(),
            kind: BodyKind::Dynamic,
            parts,
            velocity: [0.0; 2],
        };
        let position = [
            px(self.origin_px[0] + centre[0] * self.ppm, || {
                "island centre x".into()
            })?,
            px(self.origin_px[1] - centre[1] * self.ppm, || {
                "island centre y".into()
            })?,
        ];
        for p in island {
            world.remove(&self.piece_body(*p));
        }
        world
            .spawn_compound(&body, position, 0.0)
            .map_err(|e| solver_refused(&id, e))?;
        for p in island {
            self.state.insert(*p, PieceState::Falling);
        }
        self.falling.insert(id, (body, island.to_vec()));
        Ok(())
    }
}

fn solver_refused(id: &str, e: String) -> Issue {
    issue(
        "destruction.solver_refused",
        id.to_owned(),
        "a body the 2D solver accepts",
        e,
        "Check the piece sizes and the world's pixels per metre.",
    )
}
