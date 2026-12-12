//! Solver boundary: rapier3d handles never leave this module.
use crate::{
    BodyState3, FNV_BASIS, MAX_BODIES, Pair3, Piece3, Pose3, Refusal, Settings3, Shape3, fnv1a,
    mass,
};
use rapier3d::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

struct Entry {
    body: RigidBodyHandle,
    colliders: Vec<ColliderHandle>,
    fixed: bool,
}

/// A fixed-tick 3D world of destruction bodies.
pub struct Bodies3d {
    world: PhysicsWorld,
    entries: BTreeMap<String, Entry>,
    names: BTreeMap<(u32, u32), String>,
    tick: u64,
    contacts: BTreeSet<Pair3>,
    entered: Vec<Pair3>,
}

fn v3(v: [f32; 3]) -> Vector {
    Vector::new(v[0], v[1], v[2])
}

fn a3(v: Vector) -> [f32; 3] {
    [v.x, v.y, v.z]
}

impl Bodies3d {
    /// An empty world.
    pub fn new(settings: Settings3) -> Result<Self, Refusal> {
        settings.validate()?;
        let mut world = PhysicsWorld::new();
        world.gravity = v3(settings.gravity);
        world.integration_parameters.dt = 1.0 / f32::from(settings.fixed_hz);
        Ok(Self {
            world,
            entries: BTreeMap::new(),
            names: BTreeMap::new(),
            tick: 0,
            contacts: BTreeSet::new(),
            entered: Vec::new(),
        })
    }

    /// Spawn `piece` at `pose` moving at `velocity` m/s. Everything is checked first; a
    /// refused piece changes nothing. Fixed pieces never report contacts with each other, so
    /// a standing structure of touching pieces costs no narrow-phase work.
    pub fn spawn(
        &mut self,
        piece: &Piece3,
        pose: Pose3,
        velocity: [f32; 3],
    ) -> Result<(), Refusal> {
        piece.validate()?;
        let path = format!("bodies[{}]", piece.id);
        pose.validate(&format!("{path}.pose"))?;
        if !velocity.iter().all(|v| v.is_finite()) {
            return Err(Refusal::new(
                "physics3d.bad_pose",
                format!("{path}.velocity"),
                "finite metres per second",
                format!("{velocity:?}"),
                "Pass the section's velocity when it came loose.",
            ));
        }
        if self.entries.contains_key(&piece.id) {
            return Err(Refusal::new(
                "physics3d.duplicate_body",
                path,
                "an unused body ID",
                piece.id.clone(),
                "Remove the old body first, or use another ID.",
            ));
        }
        let count = u32::try_from(self.entries.len()).unwrap_or(u32::MAX);
        if count >= MAX_BODIES {
            return Err(Refusal::new(
                "physics3d.too_many_bodies",
                "bodies",
                format!("at most {MAX_BODIES} bodies"),
                count.to_string(),
                "Settle or remove rubble before spawning more.",
            ));
        }
        // Shapes and mass come from our own deterministic hull and mass properties
        // (crate::mass): the solver's own paths use platform trigonometry. One collider per
        // body, so the solver never combines mass properties either.
        let mut hulls = Vec::with_capacity(piece.parts.len());
        let mut shapes = Vec::with_capacity(piece.parts.len());
        for (i, part) in piece.parts.iter().enumerate() {
            let at = format!("{path}.parts[{i}].shape");
            let flat = || {
                Refusal::new(
                    "physics3d.flat_hull",
                    format!("{at}.points"),
                    "a convex mesh the solver accepts",
                    "a hull the solver refused",
                    "Give the fragment some thickness.",
                )
            };
            let shape = match &part.shape {
                Shape3::Box { half } => {
                    hulls.push(None);
                    SharedShape::cuboid(half[0], half[1], half[2])
                }
                Shape3::Hull { points } => {
                    let h = mass::hull(points, &at)?;
                    let pts: Vec<Vector> = h.points.iter().map(|p| v3(*p)).collect();
                    let shape = SharedShape::convex_mesh(pts, &h.triangles).ok_or_else(flat)?;
                    hulls.push(Some(h));
                    shape
                }
            };
            shapes.push((part.offset, shape));
        }
        let props = mass::mass_props(&piece.parts, &hulls).map_err(|mut r| {
            r.path = format!("{path}.{}", r.path);
            r
        })?;
        let [x, y, z, w] = props.frame;
        let frame = Rotation::from_xyzw(x, y, z, w).normalize();
        let (builder, com) = if let [(offset, shape)] = shapes.as_slice() {
            let c = props.com;
            (
                ColliderBuilder::new(shape.clone()).translation(v3(*offset)),
                [c[0] - offset[0], c[1] - offset[1], c[2] - offset[2]],
            )
        } else {
            let parts = shapes
                .into_iter()
                .map(|(o, s)| (Pose::from_translation(v3(o)), s))
                .collect();
            (
                ColliderBuilder::new(SharedShape::compound(parts)),
                props.com,
            )
        };
        let mut builder = builder
            .mass_properties(MassProperties::with_principal_inertia_frame(
                v3(com),
                props.mass_kg,
                v3(props.principal),
                frame,
            ))
            .friction(piece.friction);
        if piece.fixed {
            builder = builder.active_collision_types(
                ActiveCollisionTypes::all() - ActiveCollisionTypes::FIXED_FIXED,
            );
        }
        let [x, y, z, w] = pose.rotation;
        let rotation = Rotation::from_xyzw(x, y, z, w).normalize();
        let body = if piece.fixed {
            RigidBodyBuilder::fixed()
        } else {
            RigidBodyBuilder::dynamic().linvel(v3(velocity))
        }
        .pose(Pose::from_parts(v3(pose.position), rotation));
        let body = self.world.insert_body(body);
        let c = self.world.insert_collider(builder, Some(body));
        self.names.insert(c.into_raw_parts(), piece.id.clone());
        let colliders = vec![c];
        self.entries.insert(
            piece.id.clone(),
            Entry {
                body,
                colliders,
                fixed: piece.fixed,
            },
        );
        Ok(())
    }

    /// Remove a body; whether there was one.
    pub fn remove(&mut self, id: &str) -> bool {
        let Some(e) = self.entries.remove(id) else {
            return false;
        };
        self.world.remove_body(e.body);
        for c in &e.colliders {
            self.names.remove(&c.into_raw_parts());
        }
        self.contacts.retain(|p| p.first != id && p.second != id);
        true
    }

    /// A body's state now.
    #[must_use]
    pub fn state(&self, id: &str) -> Option<BodyState3> {
        let b = self.world.bodies.get(self.entries.get(id)?.body)?;
        let r = b.rotation();
        Some(BodyState3 {
            pose: Pose3 {
                position: a3(b.translation()),
                rotation: [r.x, r.y, r.z, r.w],
            },
            velocity: a3(b.linvel()),
            angular_velocity: a3(b.angvel()),
            sleeping: b.is_sleeping(),
        })
    }

    /// Body IDs, in order.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    /// Fixed ticks stepped.
    #[must_use]
    pub fn tick(&self) -> u64 {
        self.tick
    }

    /// Push a dynamic body: kilogram metres per second, at its centre of mass.
    pub fn apply_impulse(&mut self, id: &str, impulse: [f32; 3]) -> Result<(), Refusal> {
        let path = format!("bodies[{id}]");
        let Some(e) = self.entries.get(id) else {
            return Err(Refusal::new(
                "physics3d.unknown_body",
                path,
                "a body in this world",
                id,
                "List bodies with ids().",
            ));
        };
        if e.fixed || !impulse.iter().all(|v| v.is_finite()) {
            return Err(Refusal::new(
                "physics3d.bad_impulse",
                path,
                "a dynamic body and a finite impulse",
                format!("fixed={} {impulse:?}", e.fixed),
                "Impulses move loose sections; standing pieces break through the support graph.",
            ));
        }
        self.world.bodies[e.body].apply_impulse(v3(impulse), true);
        Ok(())
    }

    /// Advance one fixed tick and refresh contacts.
    pub fn step(&mut self) {
        self.world.step();
        self.tick += 1;
        let mut next = BTreeSet::new();
        for pair in self
            .world
            .contact_pairs()
            .filter(|p| p.has_any_active_contact())
        {
            let (Some(a), Some(b)) = (
                self.names.get(&pair.collider1.into_raw_parts()),
                self.names.get(&pair.collider2.into_raw_parts()),
            ) else {
                continue;
            };
            if a == b {
                continue;
            }
            let (first, second) = if a < b { (a, b) } else { (b, a) };
            next.insert(Pair3 {
                first: first.clone(),
                second: second.clone(),
            });
        }
        self.entered.clear();
        self.entered
            .extend(next.difference(&self.contacts).cloned());
        self.contacts = next;
    }

    /// Pairs touching now, in order.
    #[must_use]
    pub fn contacts(&self) -> &BTreeSet<Pair3> {
        &self.contacts
    }

    /// Pairs that started touching on the last tick, in order.
    #[must_use]
    pub fn entered(&self) -> &[Pair3] {
        &self.entered
    }

    /// A fixed-width digest of every body's state, by ID: the tick, then per body its ID
    /// (u32 length and bytes), pose, velocities as f32 bits and whether it sleeps.
    #[must_use]
    pub fn digest(&self) -> u64 {
        let mut h = fnv1a(FNV_BASIS, &self.tick.to_le_bytes());
        for id in self.entries.keys() {
            let Some(s) = self.state(id) else { continue };
            // IDs are at most 128 bytes (valid_id).
            let len = u32::try_from(id.len()).unwrap_or(u32::MAX);
            h = fnv1a(h, &len.to_le_bytes());
            h = fnv1a(h, id.as_bytes());
            for x in s
                .pose
                .position
                .iter()
                .chain(&s.pose.rotation)
                .chain(&s.velocity)
                .chain(&s.angular_velocity)
            {
                h = fnv1a(h, &x.to_bits().to_le_bytes());
            }
            h = fnv1a(h, &[u8::from(s.sleeping)]);
        }
        h
    }
}
