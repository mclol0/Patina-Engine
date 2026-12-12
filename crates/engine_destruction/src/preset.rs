//! Destruction presets, their budgets, and the plan's measured target gates.
//!
//! Body caps are the plan's (sections 7 and 9). A cap the plan leaves to an open decision is
//! `None` here, not a guess: Multiplayer Safe's caps wait on decision 3, and the 2D Cover cap
//! is not set. Analysis budgets are counted in work units (one piece visited by one analysis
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

    /// 3D budgets (plan section 7): Cover 128, Structural 512, Full Collapse 1,024 active
    /// authoritative bodies on desktop and WebGPU, half on WebGL2 and weak devices.
    #[cfg(feature = "structure-3d")]
    #[must_use]
    pub fn budgets_3d(self, weak_device: bool) -> Budgets {
        let bodies = match self {
            Self::Cosmetic => Some(0),
            Self::Cover => Some(128),
            Self::Structural => Some(512),
            Self::FullCollapse => Some(1024),
            Self::MultiplayerSafe | Self::Custom => None,
        };
        self.budgets(bodies, weak_device)
    }

    /// 2D side-view budgets (plan section 9): Structural 256 and Full Collapse 512 active
    /// bodies on desktop and WebGPU, half on weak devices.
    #[cfg(feature = "side-view-2d")]
    #[must_use]
    pub fn budgets_2d(self, weak_device: bool) -> Budgets {
        let bodies = match self {
            Self::Cosmetic => Some(0),
            Self::Structural => Some(256),
            Self::FullCollapse => Some(512),
            Self::Cover | Self::MultiplayerSafe | Self::Custom => None,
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
