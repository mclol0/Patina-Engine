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
