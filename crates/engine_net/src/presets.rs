//! One-line game-named networking presets (`Net::single()`, `Net::coop()`, `Net::fps()`,
//! `Net::rollback()`, `Net::rts()`, `Net::turn_based()`, `Net::mmo()`, `Net::custom()`),
//! shared by Rust code, Studio preset cards, and MCP reflection (`engine.network_session`).
#![forbid(unsafe_code)]

use crate::traits::AuthorityModel;
use serde::{Deserialize, Serialize};

/// Independently selectable wire transport profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportKind {
    /// Offline in-process channel (single-player / deterministic local server).
    InProcess,
    /// Native QUIC on desktop, browser WebTransport on web, optional degraded `wss://` fallback.
    #[default]
    AutoQuicWebTransport,
    /// Explicit degraded `wss://` WebSocket over TLS fallback.
    WebSocketFallback,
    /// Game-supplied custom [`crate::traits::TransportAdapter`] implementation.
    Custom,
}

/// Independently selectable simulation mode strategy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SimModeKind {
    #[default]
    Single,
    Coop,
    Fps,
    Rollback,
    RtsLockstep,
    TurnBased,
    MmoSharded,
    Custom,
}

/// Independently selectable hosting topology.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostingKind {
    #[default]
    Offline,
    Listen,
    Dedicated,
    PeerToPeer,
    ShardedCluster,
}

/// Severity of a structured [`NetWarning`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WarningSeverity {
    Info,
    Warning,
    Error,
}

/// Actionable, agent- and human-readable diagnostic emitted by [`NetPresetConfig::warnings`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetWarning {
    pub code: String,
    pub field: String,
    pub severity: WarningSeverity,
    pub message: String,
    pub fix_hint: String,
}

/// Plain-English Studio/MCP preset card metadata generated from one single declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresetCard {
    pub id: &'static str,
    pub title: &'static str,
    pub mode: SimModeKind,
    pub summary: &'static str,
    pub honesty_note: &'static str,
}

/// Authoritative list of preset cards shared by Studio, MCP docs, and Rust builders.
pub const PRESET_CARDS: &[PresetCard] = &[
    PresetCard {
        id: "single",
        title: "Single player (offline)",
        mode: SimModeKind::Single,
        summary: "In-process local authority with zero wire cost; ready to upgrade to Co-op without rewriting gameplay.",
        honesty_note: "Runs the same simulation and command seams locally.",
    },
    PresetCard {
        id: "coop",
        title: "Co-op (2-8 players)",
        mode: SimModeKind::Coop,
        summary: "60 Hz server-authoritative simulation, 20 Hz snapshots, listen or dedicated host.",
        honesty_note: "Foundation seams shipped; ECS replication & full co-op soak arrive in Phase C.",
    },
    PresetCard {
        id: "fps",
        title: "FPS / Fast action (16-32 players)",
        mode: SimModeKind::Fps,
        summary: "60 Hz authoritative dedicated server, 30-60 Hz snapshots, visibility-filtered interest, bounded 200 ms rewind.",
        honesty_note: "Prediction and server rewind arrive in Phase D; competitive play requires dedicated hosting.",
    },
    PresetCard {
        id: "rollback",
        title: "Fighting / Action (Rollback, 2-4 players)",
        mode: SimModeKind::Rollback,
        summary: "60 Hz deterministic peer simulation with redundant inputs and checksum verification.",
        honesty_note: "Requires cross-platform determinism (Phase E); peers see full state.",
    },
    PresetCard {
        id: "rts",
        title: "RTS / Many-unit (Lockstep, 2-8 players)",
        mode: SimModeKind::RtsLockstep,
        summary: "60 Hz deterministic simulation driven by 10 Hz validated command turns.",
        honesty_note: "Every peer simulates the whole map; fog of war hides display only, not from a modified client.",
    },
    PresetCard {
        id: "turn_based",
        title: "Turn-based / Card / Tactics",
        mode: SimModeKind::TurnBased,
        summary: "Event-driven reliable validated moves with per-player filtered state and reconnect resume.",
        honesty_note: "Server validates every move and hides private hands from other clients.",
    },
    PresetCard {
        id: "mmo",
        title: "MMO-lite (Sharded zones)",
        mode: SimModeKind::MmoSharded,
        summary: "Sharded dedicated zones with spatial interest cells, priority rates (near 20 Hz / far 2-5 Hz), and 200 visible-entity cap.",
        honesty_note: "Thousands of players means multiple shards with published density limits (Phase F), not seamless meshing.",
    },
];

/// Serializable, validated, fixed-width networking session configuration (`engine.network_session`).
///
/// Transport, simulation mode, and hosting are independently selectable axes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct NetPresetConfig {
    pub enabled: bool,
    pub mode: SimModeKind,
    pub transport: TransportKind,
    pub hosting: HostingKind,
    pub max_players: u32,
    pub sim_tick_hz: u16,
    pub snapshot_hz: u16,
    pub view_radius: f32,
    pub max_visible_entities: u32,
    pub rewind_budget_ms: u16,
    pub allow_ws_fallback: bool,
    pub allow_unencrypted_transport: bool,
    pub unencrypted_reason: String,
    pub max_down_kbps_budget: u32,
    pub schema_hash: u64,
}

impl Default for NetPresetConfig {
    fn default() -> Self {
        Net::single()
    }
}

/// One-line entry point for choosing a Patina networking preset (mirrors Studio cards & MCP).
pub struct Net;

impl Net {
    #[must_use]
    pub fn single() -> NetPresetConfig {
        NetPresetConfig {
            enabled: true,
            mode: SimModeKind::Single,
            transport: TransportKind::InProcess,
            hosting: HostingKind::Offline,
            max_players: 1,
            sim_tick_hz: 60,
            snapshot_hz: 0,
            view_radius: 0.0,
            max_visible_entities: 512,
            rewind_budget_ms: 0,
            allow_ws_fallback: false,
            allow_unencrypted_transport: false,
            unencrypted_reason: String::new(),
            max_down_kbps_budget: 0,
            schema_hash: 1,
        }
    }

    #[must_use]
    pub fn coop() -> NetPresetConfig {
        NetPresetConfig {
            enabled: true,
            mode: SimModeKind::Coop,
            transport: TransportKind::AutoQuicWebTransport,
            hosting: HostingKind::Listen,
            max_players: 4,
            sim_tick_hz: 60,
            snapshot_hz: 20,
            view_radius: 0.0,
            max_visible_entities: 256,
            rewind_budget_ms: 0,
            allow_ws_fallback: true,
            allow_unencrypted_transport: false,
            unencrypted_reason: String::new(),
            max_down_kbps_budget: 250,
            schema_hash: 1,
        }
    }

    #[must_use]
    pub fn fps() -> NetPresetConfig {
        NetPresetConfig {
            enabled: true,
            mode: SimModeKind::Fps,
            transport: TransportKind::AutoQuicWebTransport,
            hosting: HostingKind::Dedicated,
            max_players: 24,
            sim_tick_hz: 60,
            snapshot_hz: 30,
            view_radius: 256.0,
            max_visible_entities: 128,
            rewind_budget_ms: 200,
            allow_ws_fallback: false,
            allow_unencrypted_transport: false,
            unencrypted_reason: String::new(),
            max_down_kbps_budget: 300,
            schema_hash: 1,
        }
    }

    #[must_use]
    pub fn rollback() -> NetPresetConfig {
        NetPresetConfig {
            enabled: true,
            mode: SimModeKind::Rollback,
            transport: TransportKind::AutoQuicWebTransport,
            hosting: HostingKind::PeerToPeer,
            max_players: 2,
            sim_tick_hz: 60,
            snapshot_hz: 60,
            view_radius: 0.0,
            max_visible_entities: 64,
            rewind_budget_ms: 0,
            allow_ws_fallback: false,
            allow_unencrypted_transport: false,
            unencrypted_reason: String::new(),
            max_down_kbps_budget: 64,
            schema_hash: 1,
        }
    }

    #[must_use]
    pub fn rts() -> NetPresetConfig {
        NetPresetConfig {
            enabled: true,
            mode: SimModeKind::RtsLockstep,
            transport: TransportKind::AutoQuicWebTransport,
            hosting: HostingKind::Listen,
            max_players: 4,
            sim_tick_hz: 60,
            snapshot_hz: 10,
            view_radius: 0.0,
            max_visible_entities: 2000,
            rewind_budget_ms: 0,
            allow_ws_fallback: true,
            allow_unencrypted_transport: false,
            unencrypted_reason: String::new(),
            max_down_kbps_budget: 30,
            schema_hash: 1,
        }
    }

    #[must_use]
    pub fn turn_based() -> NetPresetConfig {
        NetPresetConfig {
            enabled: true,
            mode: SimModeKind::TurnBased,
            transport: TransportKind::AutoQuicWebTransport,
            hosting: HostingKind::Dedicated,
            max_players: 4,
            sim_tick_hz: 20,
            snapshot_hz: 5,
            view_radius: 0.0,
            max_visible_entities: 256,
            rewind_budget_ms: 0,
            allow_ws_fallback: true,
            allow_unencrypted_transport: false,
            unencrypted_reason: String::new(),
            max_down_kbps_budget: 5,
            schema_hash: 1,
        }
    }

    #[must_use]
    pub fn mmo() -> NetPresetConfig {
        NetPresetConfig {
            enabled: true,
            mode: SimModeKind::MmoSharded,
            transport: TransportKind::AutoQuicWebTransport,
            hosting: HostingKind::ShardedCluster,
            max_players: 200,
            sim_tick_hz: 30,
            snapshot_hz: 20,
            view_radius: 120.0,
            max_visible_entities: 200,
            rewind_budget_ms: 0,
            allow_ws_fallback: true,
            allow_unencrypted_transport: false,
            unencrypted_reason: String::new(),
            max_down_kbps_budget: 200,
            schema_hash: 1,
        }
    }

    #[must_use]
    pub fn custom() -> NetPresetConfig {
        NetPresetConfig {
            mode: SimModeKind::Custom,
            transport: TransportKind::Custom,
            ..Self::coop()
        }
    }

    /// Constructs a preset by canonical string slug (used by Studio preset cards and MCP).
    pub fn from_slug(slug: &str) -> Option<NetPresetConfig> {
        match slug {
            "single" => Some(Self::single()),
            "coop" => Some(Self::coop()),
            "fps" => Some(Self::fps()),
            "rollback" => Some(Self::rollback()),
            "rts" | "rts_lockstep" => Some(Self::rts()),
            "turn_based" => Some(Self::turn_based()),
            "mmo" | "mmo_sharded" => Some(Self::mmo()),
            "custom" => Some(Self::custom()),
            _ => None,
        }
    }
}

impl NetPresetConfig {
    #[must_use]
    pub const fn players(mut self, max_players: u32) -> Self {
        self.max_players = max_players;
        self
    }

    #[must_use]
    pub const fn dedicated(mut self) -> Self {
        self.hosting = HostingKind::Dedicated;
        self
    }

    #[must_use]
    pub const fn listen(mut self) -> Self {
        self.hosting = HostingKind::Listen;
        self
    }

    #[must_use]
    pub const fn competitive(mut self) -> Self {
        self.hosting = HostingKind::Dedicated;
        self.snapshot_hz = 60;
        self.allow_ws_fallback = false;
        self.max_down_kbps_budget = 550;
        self
    }

    #[must_use]
    pub const fn view_radius(mut self, radius: f32) -> Self {
        self.view_radius = radius;
        self
    }

    #[must_use]
    pub const fn visible_entities(mut self, count: u32) -> Self {
        self.max_visible_entities = count;
        self
    }

    #[must_use]
    pub const fn transport(mut self, transport: TransportKind) -> Self {
        self.transport = transport;
        self
    }

    #[must_use]
    pub const fn allow_ws_fallback(mut self, allow: bool) -> Self {
        self.allow_ws_fallback = allow;
        self
    }

    #[must_use]
    pub fn allow_unencrypted_transport(mut self, reason: impl Into<String>) -> Self {
        self.allow_unencrypted_transport = true;
        self.unencrypted_reason = reason.into();
        self
    }

    #[must_use]
    pub const fn authority_model(&self) -> AuthorityModel {
        match self.mode {
            SimModeKind::Rollback | SimModeKind::RtsLockstep => AuthorityModel::DeterministicPeer,
            _ => AuthorityModel::ServerAuthoritative,
        }
    }

    /// Strict validation of bounds, independent axis coherence, and security acknowledgements.
    pub fn validate(&self) -> Result<(), String> {
        if self.max_players == 0 || self.max_players > 10_000 {
            return Err("max_players must be in 1..=10000".into());
        }
        if self.sim_tick_hz == 0 || self.sim_tick_hz > 240 {
            return Err("sim_tick_hz must be in 1..=240".into());
        }
        if self.snapshot_hz > self.sim_tick_hz {
            return Err("snapshot_hz cannot exceed sim_tick_hz".into());
        }
        if !self.view_radius.is_finite() || self.view_radius < 0.0 || self.view_radius > 1_000_000.0
        {
            return Err("view_radius must be finite and in 0..=1_000_000".into());
        }
        if self.max_visible_entities == 0 || self.max_visible_entities > 10_000 {
            return Err("max_visible_entities must be in 1..=10000".into());
        }
        if self.rewind_budget_ms > 500 {
            return Err("rewind_budget_ms exceeds hard 500 ms lag-compensation ceiling".into());
        }
        if self.allow_unencrypted_transport && self.unencrypted_reason.trim().is_empty() {
            return Err(
                "allow_unencrypted_transport requires a non-empty unencrypted_reason naming why"
                    .into(),
            );
        }
        if self.unencrypted_reason.len() > 256
            || self.unencrypted_reason.chars().any(char::is_control)
        {
            return Err("invalid unencrypted_reason".into());
        }
        if self.hosting == HostingKind::Offline && self.transport != TransportKind::InProcess {
            return Err("offline hosting must use in_process transport".into());
        }
        Ok(())
    }

    /// Structured plain-English honesty & security warnings shown identically in Rust, Studio, and MCP.
    #[must_use]
    pub fn warnings(&self) -> Vec<NetWarning> {
        let mut out = Vec::new();
        if self.mode == SimModeKind::Fps && self.hosting == HostingKind::Listen {
            out.push(NetWarning {
                code: "fps_listen_host_untrusted".into(),
                field: "hosting".into(),
                severity: WarningSeverity::Warning,
                message: "FPS with a player listen host gives the host zero delay and full authority; this cannot be ranked.".into(),
                fix_hint: "Set hosting to `dedicated` for competitive play, or keep listen hosting for friends-only matches.".into(),
            });
        }
        if self.mode == SimModeKind::RtsLockstep {
            out.push(NetWarning {
                code: "rts_fog_not_secret".into(),
                field: "mode".into(),
                severity: WarningSeverity::Info,
                message: "RTS lockstep simulates the whole map on every peer; fog of war hides display only, not from a modified client.".into(),
                fix_hint: "Switch to an authoritative mode (coop, fps, turn_based, or mmo) if hidden state must never reach peers.".into(),
            });
        }
        if self.mode == SimModeKind::MmoSharded && self.max_visible_entities > 200 {
            out.push(NetWarning {
                code: "mmo_density_budget".into(),
                field: "max_visible_entities".into(),
                severity: WarningSeverity::Warning,
                message: format!(
                    "MMO visible entity cap {} exceeds the default 200-entity shard density ceiling; bandwidth scales quadratically with visible players.",
                    self.max_visible_entities
                ),
                fix_hint: "Lower max_visible_entities to <= 200 or split the area into smaller spatial shards.".into(),
            });
        }
        if self.transport == TransportKind::WebSocketFallback {
            out.push(NetWarning {
                code: "ws_fallback_degraded".into(),
                field: "transport".into(),
                severity: WarningSeverity::Warning,
                message: "WebSocket fallback runs over TCP; one lost packet stalls newer state behind it.".into(),
                fix_hint: "Use `auto_quic_web_transport` as primary and reserve WebSocket for UDP-blocked fallback.".into(),
            });
        }
        if self.allow_unencrypted_transport {
            out.push(NetWarning {
                code: "unencrypted_transport_enabled".into(),
                field: "allow_unencrypted_transport".into(),
                severity: WarningSeverity::Warning,
                message: format!(
                    "Unencrypted transport explicitly enabled ({}). Wire traffic can be read or altered on untrusted networks.",
                    self.unencrypted_reason
                ),
                fix_hint: "Disable allow_unencrypted_transport before shipping outside controlled local tests.".into(),
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_expose_all_modes_with_independent_axes_and_plain_english_warnings() {
        for card in PRESET_CARDS {
            let cfg = Net::from_slug(card.id).expect("slug exists");
            assert!(cfg.validate().is_ok(), "preset {} failed validate", card.id);
        }
        let fps_listen = Net::fps().players(16).listen();
        assert!(fps_listen.validate().is_ok());
        assert!(
            fps_listen
                .warnings()
                .iter()
                .any(|w| w.code == "fps_listen_host_untrusted")
        );

        let mmo_dense = Net::mmo().visible_entities(1000);
        assert!(
            mmo_dense
                .warnings()
                .iter()
                .any(|w| w.code == "mmo_density_budget")
        );

        let bad_plain = NetPresetConfig {
            allow_unencrypted_transport: true,
            unencrypted_reason: String::new(),
            ..Net::coop()
        };
        assert!(bad_plain.validate().is_err());

        let rts = Net::rts();
        assert_eq!(rts.authority_model(), AuthorityModel::DeterministicPeer);
        assert!(
            rts.warnings()
                .iter()
                .any(|w| w.code == "rts_fog_not_secret")
        );
    }
}
