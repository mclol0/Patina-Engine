//! Seekable fixed-tick cutscenes. Authoring order is retained for cues on the same tick.
//! Audio is a transient edge. A stateful script signal is marked required to run on skip.
#![forbid(unsafe_code)]
mod player;
use engine_core::{WeatherFront, message::Message, tween::Ease};
use glam::Vec2;
pub use player::*;
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;

pub const MAX_TICKS: u32 = 36_000;
pub const MAX_CLIPS: usize = 2048;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timeline {
    pub duration: u32,
    pub tracks: Vec<Track>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Track {
    Transform {
        actor: String,
        clips: Vec<Motion>,
    },
    Sprite {
        actor: String,
        clips: Vec<Key<String>>,
    },
    Camera {
        clips: Vec<CameraShot>,
    },
    Weather {
        clips: Vec<Key<Vec<WeatherFront>>>,
    },
    Subtitle {
        clips: Vec<Subtitle>,
    },
    Audio {
        clips: Vec<Key<String>>,
    },
    Script {
        clips: Vec<Signal>,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key<T> {
    pub at: u32,
    pub value: T,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Motion {
    pub at: u32,
    pub ticks: NonZeroU32,
    pub from: Vec2,
    pub to: Vec2,
    pub ease: Ease,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CameraShot {
    pub at: u32,
    pub ticks: NonZeroU32,
    pub focus: Vec2,
    #[serde(default)]
    pub enter_ticks: u16,
    #[serde(default)]
    pub exit_ticks: u16,
    #[serde(default)]
    pub priority: u8,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Subtitle {
    pub at: u32,
    pub ticks: NonZeroU32,
    pub message: Message,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signal {
    pub at: u32,
    pub actor: String,
    pub trigger: String,
    #[serde(default)]
    pub required: bool,
}
