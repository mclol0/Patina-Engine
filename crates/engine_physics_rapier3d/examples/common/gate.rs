//! The determinism gate scene, shared by `tests/gate.rs` (native and wasm32-wasip1) and the
//! `gate_wasm` example (browsers): a standing wall of fixed pieces on a ground slab, and 48
//! loose sections (boxes, hulls and two-part bodies) dropped onto it with pushes.
//!
//! Every input is data: positions from a seeded integer generator, rotations from integer
//! quaternions normalized with `sqrt` (exact in IEEE 754), no `sin`/`cos`, so the inputs are
//! bit-identical on every target before the solver sees them.
use engine_physics_rapier3d::{Bodies3d, Part3, Piece3, Pose3, Settings3, Shape3, fnv1a};

pub const LOOSE: u32 = 48;
pub const WALL: u32 = 8;
pub const TICKS: u64 = 900;

/// What the gate compares across targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
    /// Digest of the final state.
    pub last: u64,
    /// Every 30th tick's digest, folded.
    pub trail: u64,
    /// Contact pairs that started, summed over all ticks.
    pub entered: u64,
    /// Loose sections asleep at the end.
    pub asleep: u32,
}

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        // The top 32 bits: an exact u32.
        u32::try_from(self.0 >> 32).unwrap_or(0)
    }
    /// A value in `lo..lo + span` in steps of `span / 1024`, exactly representable in f32.
    fn pick(&mut self, lo: f32, span: f32) -> f32 {
        let step = u16::try_from(self.next() % 1024).unwrap_or(0);
        lo + span * f32::from(step) / 1024.0
    }
}

fn quat(q: [i8; 4]) -> [f32; 4] {
    let q = q.map(f32::from);
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    q.map(|x| x / n)
}

fn part(shape: Shape3, offset: [f32; 3], mass_kg: f32) -> Part3 {
    Part3 {
        shape,
        offset,
        mass_kg,
    }
}

fn wedge() -> Shape3 {
    Shape3::Hull {
        points: vec![
            [-0.3, -0.2, -0.25],
            [0.3, -0.2, -0.25],
            [-0.3, 0.25, -0.25],
            [-0.3, -0.2, 0.25],
            [0.3, -0.2, 0.25],
            [-0.3, 0.25, 0.25],
        ],
    }
}

fn shard() -> Shape3 {
    Shape3::Hull {
        points: vec![
            [0.0, 0.35, 0.0],
            [-0.25, -0.15, -0.2],
            [0.25, -0.15, -0.2],
            [0.0, -0.15, 0.3],
            [0.05, -0.2, 0.0],
        ],
    }
}

/// Build the scene.
#[must_use]
pub fn build() -> Bodies3d {
    let mut w = Bodies3d::new(Settings3::default()).expect("valid settings");
    let ground = Piece3 {
        id: "ground".into(),
        parts: vec![part(
            Shape3::Box {
                half: [20.0, 0.5, 20.0],
            },
            [0.0; 3],
            1.0,
        )],
        fixed: true,
        friction: 0.8,
    };
    w.spawn(&ground, Pose3::at([0.0, -0.5, 0.0]), [0.0; 3])
        .expect("ground");
    // A standing wall of touching fixed bricks: they never report contacts with each other.
    for i in 0..WALL {
        let brick = Piece3 {
            id: format!("wall-{i}"),
            parts: vec![part(
                Shape3::Box {
                    half: [0.5, 0.25, 0.2],
                },
                [0.0; 3],
                90.0,
            )],
            fixed: true,
            friction: 0.7,
        };
        let x = -2.0 + f32::from(u8::try_from(i % 4).unwrap_or(0));
        let y = 0.25 + 0.5 * f32::from(u8::try_from(i / 4).unwrap_or(0));
        w.spawn(&brick, Pose3::at([x, y, -3.0]), [0.0; 3])
            .expect("brick");
    }
    let mut rng = Lcg(0x5041_5449_4e41_3344);
    let rotations = [
        [0, 0, 0, 1],
        [1, 0, 0, 3],
        [0, 1, 1, 4],
        [2, -1, 0, 5],
        [1, 1, 1, 2],
    ];
    for i in 0..LOOSE {
        let shape_kind = i % 4;
        let parts = match shape_kind {
            0 => vec![part(
                Shape3::Box {
                    half: [0.3, 0.2, 0.25],
                },
                [0.0; 3],
                60.0,
            )],
            1 => vec![part(wedge(), [0.0; 3], 45.0)],
            2 => vec![part(shard(), [0.0; 3], 20.0)],
            _ => vec![
                part(
                    Shape3::Box {
                        half: [0.5, 0.15, 0.2],
                    },
                    [0.0; 3],
                    70.0,
                ),
                part(
                    Shape3::Box {
                        half: [0.15, 0.3, 0.2],
                    },
                    [0.35, 0.45, 0.0],
                    30.0,
                ),
            ],
        };
        let piece = Piece3 {
            id: format!("destruct-3-c{i}"),
            parts,
            fixed: false,
            friction: 0.6,
        };
        let x = rng.pick(-4.0, 8.0);
        let y = 1.5 + 0.5 * f32::from(u8::try_from(i).unwrap_or(0));
        let z = rng.pick(-2.0, 4.0);
        let r = rotations[usize::try_from(rng.next() % 5).unwrap_or(0)];
        let pose = Pose3 {
            position: [x, y, z],
            rotation: quat(r),
        };
        let v = [rng.pick(-1.0, 2.0), 0.0, rng.pick(-1.0, 2.0)];
        w.spawn(&piece, pose, v).expect("section");
    }
    w
}

/// Run the scene for [`TICKS`], pushing a few sections along the way.
#[must_use]
pub fn run() -> Outcome {
    let mut w = build();
    let mut trail = engine_physics_rapier3d::FNV_BASIS;
    let mut entered = 0u64;
    for tick in 1..=TICKS {
        if tick % 120 == 0 {
            for i in (0..LOOSE).step_by(7) {
                let _ = w.apply_impulse(&format!("destruct-3-c{i}"), [40.0, 120.0, -25.0]);
            }
        }
        w.step();
        entered += u64::try_from(w.entered().len()).unwrap_or(u64::MAX);
        if tick % 30 == 0 {
            trail = fnv1a(trail, &w.digest().to_le_bytes());
        }
    }
    let asleep = (0..LOOSE)
        .filter(|i| {
            w.state(&format!("destruct-3-c{i}"))
                .is_some_and(|s| s.sleeping)
        })
        .count();
    Outcome {
        last: w.digest(),
        trail,
        entered,
        asleep: u32::try_from(asleep).unwrap_or(u32::MAX),
    }
}
