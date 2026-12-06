//! Shared test helpers (generic numbers only). Every fixture is embedded with `include_str!`,
//! so the same tests run natively and on `wasm32-wasip1` (no filesystem there).
#![allow(dead_code)]

pub mod scenarios;
pub mod synthetic;

use engine_camera::{
    CameraCommand, CameraMotionPrefs, CameraPose, CameraRig, CameraRigConfig, CameraTarget,
    RigInput, StampedCommand, ViewInfo,
};
use glam::{UVec2, Vec2, Vec3};

/// The 60 Hz step.
pub const H60: f32 = 1.0 / 60.0;

/// A view of `w × h` logical px at composite scale `scale` and density `density` on the integer
/// path (`texel_upscale` is `S / D` when whole).
pub fn view(w: u32, h: u32, scale: u32, density: u32) -> ViewInfo {
    ViewInfo {
        logical_size: UVec2::new(w, h),
        scale,
        scene_density: density,
        camera_zoom: 1,
        texel_upscale: scale.is_multiple_of(density).then_some(scale / density),
        fractional: false,
        crop: None,
    }
}

/// 640×360 at S 2, D 1.
pub fn view640() -> ViewInfo {
    view(640, 360, 2, 1)
}

/// A ground-plane target at `p` with an optional per-tick velocity hint.
pub fn target(p: Vec2, hint: Option<Vec2>, step_started: bool) -> CameraTarget {
    CameraTarget {
        position: p.extend(0.0),
        screen: None,
        weight: 1.0,
        velocity_hint: hint,
        step_started,
    }
}

/// Steps a rig with an incrementing tick, a fixed view and preferences.
pub struct Driver {
    pub rig: CameraRig,
    pub tick: u64,
    pub view: ViewInfo,
    pub prefs: CameraMotionPrefs,
}

impl Driver {
    /// A rig told about `view` at once (`SetView`), so commands before the first step clamp
    /// against the right extents.
    pub fn new(config: CameraRigConfig, view: ViewInfo) -> Self {
        let mut rig = CameraRig::new(config);
        rig.command(StampedCommand::now(CameraCommand::SetView(view)));
        Self {
            rig,
            tick: 0,
            view,
            prefs: CameraMotionPrefs::FULL,
        }
    }

    pub fn step(&mut self, targets: &[CameraTarget]) -> CameraPose {
        self.tick += 1;
        self.rig.step(&RigInput {
            tick: self.tick,
            targets,
            view: self.view,
            prefs: self.prefs,
        })
    }

    /// One step with a single plane target at `p`.
    pub fn step_at(&mut self, p: Vec2) -> CameraPose {
        self.step(&[CameraTarget::at_plane(p)])
    }

    pub fn cmd(&mut self, c: CameraCommand) {
        self.rig.command(StampedCommand::now(c));
    }

    pub fn cut(&mut self, p: Vec2) {
        self.cmd(CameraCommand::Cut {
            focus: Vec3::new(p.x, p.y, 0.0),
        });
    }
}

/// Grid-step driver: a discrete mover that walks `ticks`-tick steps of `speed` px/tick with a
/// velocity hint and a step-start flag on the first tick of each step.
pub struct Mover {
    pub pos: Vec2,
}

impl Mover {
    /// Ticks of one step: `(target, hint)` per tick; the first has `step_started`.
    pub fn step_ticks(&mut self, dir: Vec2, speed: f32, ticks: u32) -> Vec<CameraTarget> {
        let mut out = Vec::new();
        for i in 0..ticks {
            self.pos += dir * speed;
            out.push(target(self.pos, Some(dir * speed), i == 0));
        }
        out
    }

    /// Idle ticks (no hint).
    pub fn idle(&self, ticks: u32) -> Vec<CameraTarget> {
        (0..ticks).map(|_| target(self.pos, None, false)).collect()
    }
}

/// xorshift64* (no `rand` crate).
pub struct XorShift(pub u64);

impl XorShift {
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform in `[0, 1)`.
    pub fn unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / 16_777_216.0
    }

    /// Uniform integer in `[lo, hi]`.
    pub fn range(&mut self, lo: i64, hi: i64) -> i64 {
        lo + (self.next_u64() % ((hi - lo + 1) as u64)) as i64
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.range(0, items.len() as i64 - 1) as usize]
    }

    pub fn coin(&mut self) -> bool {
        self.next_u64() & 1 == 0
    }
}

/// Compares fixture text (CRLF-normalized). With `ENGINE_CAMERA_BLESS=1` (native only) a
/// mismatch rewrites the fixture under `tests/fixtures/<rel>` instead of failing.
pub fn assert_fixture(rel: &str, expected: &str, actual: &str) {
    let norm = |s: &str| s.replace("\r\n", "\n");
    let (expected, actual) = (norm(expected), norm(actual));
    if expected == actual {
        return;
    }
    #[cfg(not(target_os = "wasi"))]
    if std::env::var("ENGINE_CAMERA_BLESS").is_ok_and(|v| v == "1") {
        let path = format!("{}/tests/fixtures/{rel}", env!("CARGO_MANIFEST_DIR"));
        std::fs::write(&path, actual.as_bytes()).expect("write blessed fixture");
        eprintln!("blessed {path}");
        return;
    }
    let first = expected
        .lines()
        .zip(actual.lines())
        .position(|(a, b)| a != b)
        .unwrap_or(expected.lines().count().min(actual.lines().count()));
    let ctx = |s: &str| {
        s.lines()
            .skip(first.saturating_sub(3))
            .take(7)
            .collect::<Vec<_>>()
            .join("\n")
    };
    panic!(
        "fixture {rel} differs at line {} ({} vs {} lines)\nexpected:\n{}\nactual:\n{}",
        first + 1,
        expected.lines().count(),
        actual.lines().count(),
        ctx(&expected),
        ctx(&actual)
    );
}
