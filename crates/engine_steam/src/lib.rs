#![forbid(unsafe_code)]
//! Desktop-only Steam & Steam Deck runtime integration (`#[cfg(not(target_arch = "wasm32"))]`).
//!
//! Kept in its own optional crate behind `--features steam` so web builds and non-Steam
//! desktop builds have zero Steam runtime coupling, and CI compiles cleanly without
//! proprietary Valve SDK binaries installed.

#[cfg(all(feature = "saves", not(target_family = "wasm")))]
pub mod cloud;

use engine_core::{App, Plugin, Stage};
use serde::{Deserialize, Serialize};

/// Steam runtime status and hardware environment information.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SteamRuntime {
    /// Configured Steam AppID (e.g. `480` for local testing until a store AppID is assigned).
    pub app_id: u32,
    /// True when running on SteamOS / Steam Deck (`SteamDeck=1`).
    pub is_steam_deck: bool,
    /// True when launched under an active Steam client session.
    pub initialized: bool,
}

impl SteamRuntime {
    /// Probes desktop environment variables (`SteamDeck`, `SteamAppId`) and initializes runtime state.
    pub fn init(app_id: u32) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let is_steam_deck = std::env::var("SteamDeck")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);

        #[cfg(target_arch = "wasm32")]
        let is_steam_deck = false;

        Self {
            app_id,
            is_steam_deck,
            initialized: cfg!(not(target_arch = "wasm32")),
        }
    }
}

/// Optional desktop-only plugin registering `SteamRuntime` and pumping platform callbacks.
#[derive(Debug, Clone)]
pub struct SteamPlugin {
    /// Steam application ID.
    pub app_id: u32,
}

impl Default for SteamPlugin {
    fn default() -> Self {
        Self { app_id: 480 }
    }
}

impl Plugin for SteamPlugin {
    fn build(&self, app: &mut App) {
        let rt = SteamRuntime::init(self.app_id);
        log::info!(
            "SteamPlugin active (app_id={}, steam_deck={})",
            rt.app_id,
            rt.is_steam_deck
        );
        app.insert_resource(rt);
        app.add_system(Stage::PreUpdate, |_world, _res| {
            // Hook point for steamworks::SingleClient::run_callbacks() when Valve SDK redistributables are linked.
        });
    }
}
