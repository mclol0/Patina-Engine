//! Destruction presets, their budgets, and the plan's measured target gates.
//!
//! Body caps are the plan's (sections 7 and 9). Multiplayer Safe's caps are the default for
//! networked games (decision 3, hub #2587) and are sized from the plan's bandwidth gate; see
//! [`MULTIPLAYER_SAFE_BODIES`]. The 2D Cover cap is not set, and Custom is the creator's. Analysis budgets are counted in work units (one piece visited by one analysis
//! pass), not time, so a budget behaves the same on every target. The default unit budget is
//! provisional until it is measured against the time gates in [`gates`].
use serde::{Deserialize, Serialize};

/// How much destruction a structure gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    /// Cracks, chips and local debris particles. No gameplay bodies; at most an event on the
    /// network.
    Cosmetic,
    /// Doors, fences, crates and wall panels break; the structure stays.
    Cover,
    /// Supports carry load, sections detach, buildings can collapse, rubble collides.
    Structural,
    /// Higher body and debris budgets, chain reactions, persistent rubble.
    FullCollapse,
    /// Server-authoritative, capped authoritative chunks, cosmetic debris local.
    MultiplayerSafe,
    /// Every number set by the creator, validated.
    Custom,
}

/// A preset's budgets on one device class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Budgets {
    /// Most authoritative rigid bodies the preset lets destruction keep active; `None` when
    /// the plan leaves the number to an open decision or the creator (Custom).
    pub active_bodies: Option<u32>,
    /// Analysis work units per fixed tick across all dirty structures.
    pub analysis_units_per_tick: u32,
}

/// Most authoritative moving bodies Multiplayer Safe keeps active, in 2D and 3D.
///
/// Sized from the plan's collapse bandwidth gate, 256 kbit/s (32 KiB/s) per client: one
/// quantized moving chunk (stable ID, position, rotation, velocity) is about 24 bytes, sent at
/// 20 Hz, so about 480 B/s each, and 64 of them use about 30 KiB/s. A creator who raises it
/// gets a bandwidth-cost warning. Measured against the gate when networking lands (Phase 4).
pub const MULTIPLAYER_SAFE_BODIES: u32 = 64;

/// Provisional analysis budget per tick on desktop and WebGPU, until measured.
pub const DEFAULT_ANALYSIS_UNITS_PER_TICK: u32 = 4096;
/// Provisional analysis budget per tick on WebGL2 and weak devices, until measured.
pub const WEAK_DEVICE_ANALYSIS_UNITS_PER_TICK: u32 = 2048;

impl Preset {
    /// Every preset, in a stable order.
    pub const ALL: [Self; 6] = [
        Self::Cosmetic,
        Self::Cover,
        Self::Structural,
        Self::FullCollapse,
        Self::MultiplayerSafe,
        Self::Custom,
    ];

    /// The preset's stable name, as stored in scenes and shown by tools.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cosmetic => "cosmetic",
            Self::Cover => "cover",
            Self::Structural => "structural",
            Self::FullCollapse => "full_collapse",
            Self::MultiplayerSafe => "multiplayer_safe",
            Self::Custom => "custom",
        }
    }

    /// Whether the preset runs the support-and-stress graph at all.
    #[must_use]
    pub fn structural(self) -> bool {
        !matches!(self, Self::Cosmetic | Self::Cover)
    }

    #[cfg(any(feature = "side-view-2d", feature = "structure-3d"))]
    fn budgets(self, desktop: Option<u32>, weak_device: bool) -> Budgets {
        let units = if weak_device {
            WEAK_DEVICE_ANALYSIS_UNITS_PER_TICK
        } else {
            DEFAULT_ANALYSIS_UNITS_PER_TICK
        };
        Budgets {
            active_bodies: desktop.map(|n| if weak_device { n / 2 } else { n }),
            analysis_units_per_tick: if self.structural() { units } else { 0 },
        }
    }

    /// 3D budgets (plan section 7): Cover 128, Structural 512, Full Collapse 1,024 and
    /// Multiplayer Safe 64 active authoritative bodies on desktop and WebGPU, half on WebGL2
    /// and weak devices.
    #[cfg(feature = "structure-3d")]
    #[must_use]
    pub fn budgets_3d(self, weak_device: bool) -> Budgets {
        let bodies = match self {
            Self::Cosmetic => Some(0),
            Self::Cover => Some(128),
            Self::Structural => Some(512),
            Self::FullCollapse => Some(1024),
            Self::MultiplayerSafe => Some(MULTIPLAYER_SAFE_BODIES),
            Self::Custom => None,
        };
        self.budgets(bodies, weak_device)
    }

    /// 2D side-view budgets (plan section 9): Structural 256, Full Collapse 512 and
    /// Multiplayer Safe 64 active bodies on desktop and WebGPU, half on weak devices.
    #[cfg(feature = "side-view-2d")]
    #[must_use]
    pub fn budgets_2d(self, weak_device: bool) -> Budgets {
        let bodies = match self {
            Self::Cosmetic => Some(0),
            Self::Structural => Some(256),
            Self::FullCollapse => Some(512),
            Self::MultiplayerSafe => Some(MULTIPLAYER_SAFE_BODIES),
            Self::Cover | Self::Custom => None,
        };
        self.budgets(bodies, weak_device)
    }
}

/// How hard an explosion throws the sections it frees. A preset-level push, in metres and
/// joules, so 2D and 3D share it.
///
/// A section of mass `m` whose centre is `d` from the charge takes the kinetic energy
/// `fraction * amount * (1 - d / radius_m)`, so its speed is `sqrt(2 E / m)`, at most
/// `max_speed_mps`. It is thrown away from the charge, tipped up by `lift`. Only
/// [`DamageKind::Explosive`](crate::DamageKind::Explosive) hits push. Each section is
/// pushed once, as it comes loose.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BlastPush {
    /// Share of the charge's energy that becomes motion of a section at the charge.
    pub fraction: f32,
    /// Distance from the charge at which the push falls to nothing, metres.
    pub radius_m: f32,
    /// Upward share added to the outward direction before it is normalised.
    pub lift: f32,
    /// Fastest a push throws a section, metres per second. A policy cap.
    pub max_speed_mps: f32,
}

/// The push every preset with gameplay bodies uses until presets are tuned on measured scenes.
pub const DEFAULT_BLAST_PUSH: BlastPush = BlastPush {
    fraction: 0.01,
    radius_m: 3.0,
    lift: 0.3,
    max_speed_mps: MAX_BLAST_SPEED_MPS,
};

/// Fastest any blast push throws a section, metres per second: a policy cap, so a huge
/// charge throws debris hard but never at solver-breaking speed.
pub const MAX_BLAST_SPEED_MPS: f32 = 30.0;

impl BlastPush {
    /// The speed this push gives a section of `mass_kg` whose centre is `distance_m` from a
    /// charge of `amount_j`, metres per second: zero at or past `radius_m`, for a section
    /// without mass, or for anything not finite.
    #[must_use]
    pub fn speed_mps(&self, amount_j: f64, distance_m: f64, mass_kg: f64) -> f64 {
        let radius = f64::from(self.radius_m);
        let falloff = 1.0 - distance_m / radius;
        if !(falloff > 0.0 && mass_kg > 0.0 && amount_j > 0.0 && radius > 0.0) {
            return 0.0;
        }
        let energy = f64::from(self.fraction) * amount_j * falloff;
        let speed = (2.0 * energy / mass_kg).sqrt();
        if speed.is_finite() {
            speed.min(f64::from(self.max_speed_mps))
        } else {
            0.0
        }
    }
}

impl Preset {
    /// The preset's blast push: none for Cosmetic, which has no gameplay bodies.
    #[must_use]
    pub fn blast_push(self) -> Option<BlastPush> {
        match self {
            Self::Cosmetic => None,
            Self::Cover
            | Self::Structural
            | Self::FullCollapse
            | Self::MultiplayerSafe
            | Self::Custom => Some(DEFAULT_BLAST_PUSH),
        }
    }
}

#[cfg(test)]
mod blast_tests {
    use super::*;

    #[test]
    fn a_blast_pushes_near_sections_hardest_and_never_past_its_cap() {
        let p = DEFAULT_BLAST_PUSH;
        // 60 kJ at the charge into a 45 kg brick: 1% is 600 J, so about 5.2 m/s.
        let near = p.speed_mps(60_000.0, 0.0, 45.0);
        assert!(
            (near - (2.0 * 600.0 / 45.0_f64).sqrt()).abs() < 1e-6,
            "{near}"
        );
        let mid = p.speed_mps(60_000.0, 1.5, 45.0);
        assert!(mid < near && mid > 0.0);
        assert_eq!(
            p.speed_mps(60_000.0, 3.0, 45.0),
            0.0,
            "nothing at the radius"
        );
        assert_eq!(p.speed_mps(60_000.0, 9.0, 45.0), 0.0);
        assert_eq!(
            p.speed_mps(1.0e30, 0.0, 45.0),
            f64::from(MAX_BLAST_SPEED_MPS)
        );
        for bad in [f64::NAN, f64::INFINITY, -1.0, 0.0] {
            assert_eq!(p.speed_mps(bad, 0.0, 45.0), 0.0, "{bad}");
            assert_eq!(p.speed_mps(60_000.0, 0.0, bad), 0.0, "{bad}");
        }
        assert_eq!(p.speed_mps(60_000.0, f64::NAN, 45.0), 0.0);
        assert_eq!(Preset::Cosmetic.blast_push(), None);
        assert_eq!(Preset::Structural.blast_push(), Some(DEFAULT_BLAST_PUSH));
    }
}

/// The plan's target gates (sections 7, 8 and 9). These are what reference scenes are
/// measured against on named hardware; they are targets, not claims about current Patina.
pub mod gates {
    /// Enabled with nothing breaking: CPU per frame for the system check, milliseconds.
    pub const IDLE_CHECK_MS: f64 = 0.05;
    /// Structural analysis in a normal damage tick, desktop and WebGPU, milliseconds.
    pub const ANALYSIS_NORMAL_MS: f64 = 1.0;
    /// Structural analysis hard cap, desktop and WebGPU, milliseconds.
    pub const ANALYSIS_CAP_MS: f64 = 2.0;
    /// Structural analysis in a normal damage tick, WebGL2 and weak devices, milliseconds.
    pub const ANALYSIS_NORMAL_MS_WEAK: f64 = 0.5;
    /// Structural analysis hard cap, WebGL2 and weak devices, milliseconds.
    pub const ANALYSIS_CAP_MS_WEAK: f64 = 1.0;
    /// 2D structural analysis in a normal damage tick, milliseconds.
    pub const ANALYSIS_NORMAL_MS_2D: f64 = 0.5;
    /// Destruction's share of physics at 60 Hz in the reference collapse, milliseconds.
    pub const PHYSICS_SHARE_MS: f64 = 3.0;
    /// The same on WebGL2 and weak devices, milliseconds.
    pub const PHYSICS_SHARE_MS_WEAK: f64 = 2.0;
    /// Draw calls the reference collapse may add, desktop and WebGPU.
    pub const COLLAPSE_EXTRA_DRAWS: u32 = 50;
    /// Draw calls the reference collapse may add on WebGL2.
    pub const COLLAPSE_EXTRA_DRAWS_WEBGL2: u32 = 30;
    /// Multiplayer Safe destruction bandwidth per client in ordinary play, kilobits per
    /// second.
    pub const BANDWIDTH_ORDINARY_KBPS: u32 = 32;
    /// Multiplayer Safe destruction bandwidth per client during a reference collapse,
    /// kilobits per second.
    pub const BANDWIDTH_COLLAPSE_KBPS: u32 = 256;
}

#[cfg(all(test, feature = "side-view-2d", feature = "structure-3d"))]
mod tests {
    use super::*;

    #[test]
    fn multiplayer_safe_caps_are_set_and_weak_devices_get_half() {
        for budgets in [
            Preset::MultiplayerSafe.budgets_3d(false),
            Preset::MultiplayerSafe.budgets_2d(false),
        ] {
            assert_eq!(budgets.active_bodies, Some(MULTIPLAYER_SAFE_BODIES));
        }
        assert_eq!(
            Preset::MultiplayerSafe.budgets_3d(true).active_bodies,
            Some(MULTIPLAYER_SAFE_BODIES / 2)
        );
        assert_eq!(
            Preset::Structural.budgets_3d(false).active_bodies,
            Some(512)
        );
        assert_eq!(Preset::Custom.budgets_3d(false).active_bodies, None);
        assert_eq!(
            Preset::Cosmetic.budgets_3d(false).analysis_units_per_tick,
            0
        );
        // The cap fits the collapse bandwidth gate at about 24 bytes per body at 20 Hz.
        let bytes_per_second = u64::from(MULTIPLAYER_SAFE_BODIES) * 24 * 20;
        assert!(bytes_per_second * 8 <= u64::from(gates::BANDWIDTH_COLLAPSE_KBPS) * 1000);
        for p in Preset::ALL {
            let json = serde_json::to_value(p).unwrap();
            assert_eq!(json, p.as_str());
        }
    }
}
