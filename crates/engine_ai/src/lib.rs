//! GPU-free, fixed-tick NPC decisions. Games register actions by stable name and call
//! the same tick entry point for each NPC on native, replay and web.
#![forbid(unsafe_code)]
mod brain;
mod perception;
#[cfg(feature = "town-example")]
pub mod preview;
mod runtime;
#[cfg(feature = "town-example")]
pub mod town;
pub use brain::*;
pub use perception::*;
pub use runtime::*;

// JSON consumers include browsers. Preserve full-width stable IDs and simulation ticks.
mod decimal {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};
    pub fn serialize<S: Serializer>(v: &u64, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(v)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
        let s = String::deserialize(d)?;
        let n: u64 = s.parse().map_err(D::Error::custom)?;
        if n.to_string() != s {
            return Err(D::Error::custom("expected canonical decimal ID or tick"));
        }
        Ok(n)
    }
}

mod plugin;
pub use plugin::{AiInputs, AiPlugin, BrainDiagnostic, Observer, SightTarget, step_brains};
