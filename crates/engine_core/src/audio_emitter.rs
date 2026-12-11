//! Authored, audio-device-free 2D spatial audio emitter configuration shared by `engine_scene`,
//! Studio, MCP, and `engine_audio`.
//!
//! All persisted fields use explicit fixed-width types so scene files, replays, and spatial gain
//! calculations are identical on 64-bit native desktop and 32-bit WebAssembly targets.

use glam::Vec2;
use serde::{Deserialize, Serialize};

/// Maximum simultaneous voices allowed per authored 2D audio emitter.
pub const MAX_AUDIO_EMITTER_POLYPHONY: u32 = 16;

/// Mixer bus selectable on an authored `engine.audio_emitter_2d` component.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioBusKind {
    Master,
    Music,
    #[default]
    Sfx,
    Voice,
}

impl AudioBusKind {
    /// Stable serialized slug used by Inspector dropdowns and MCP schemas.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Master => "master",
            Self::Music => "music",
            Self::Sfx => "sfx",
            Self::Voice => "voice",
        }
    }
}

/// Resource storing the active 2D spatial audio listener position `[x, y, h]` in world pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct AudioListener2d {
    pub position: [f32; 3],
}

impl AudioListener2d {
    /// Creates a listener at `(x, y)` on the ground plane (`h = 0`).
    pub const fn from_xy(x: f32, y: f32) -> Self {
        Self {
            position: [x, y, 0.0],
        }
    }
}

/// Authored 2D spatial or non-positional audio emitter component (`engine.audio_emitter_2d`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioEmitterConfig2d {
    /// Enables or mutes playback without removing the component.
    pub enabled: bool,
    /// Project-relative `.ogg` or `.wav` asset path (empty leaves emitter idle).
    pub sound: String,
    /// Mixer bus (`master`, `music`, `sfx`, `voice`).
    pub bus: AudioBusKind,
    /// Linear gain multiplier (`0.0..=2.0`).
    pub volume: f32,
    /// Base playback pitch ratio (`0.25..=4.0`).
    pub pitch: f32,
    /// Random pitch variation in semitones (`0.0..=12.0`).
    pub pitch_variation: f32,
    /// Starts playback automatically when the entity spawns or becomes enabled.
    pub autoplay: bool,
    /// When `true`, attenuates with distance and applies equal-power stereo panning.
    pub spatial: bool,
    /// Full-volume radius around the emitter in world pixels (`>= 0`).
    pub near_px: f32,
    /// Silence radius around the emitter in world pixels (`> near_px`).
    pub far_px: f32,
    /// Emitter height offset `h` in world pixels.
    pub height_offset: f32,
    /// Maximum simultaneous voices for this emitter (`1..=16`).
    pub max_polyphony: u32,
}

impl Default for AudioEmitterConfig2d {
    fn default() -> Self {
        Self {
            enabled: true,
            sound: String::new(),
            bus: AudioBusKind::Sfx,
            volume: 1.0,
            pitch: 1.0,
            pitch_variation: 0.0,
            autoplay: true,
            spatial: true,
            near_px: 32.0,
            far_px: 240.0,
            height_offset: 0.0,
            max_polyphony: 2,
        }
    }
}

impl AudioEmitterConfig2d {
    /// Validates finite bounds, acoustic radii, polyphony, and relative asset path safety.
    pub fn validate(&self) -> Result<(), String> {
        if !self.volume.is_finite() || !(0.0..=2.0).contains(&self.volume) {
            return Err("volume must be finite within 0.0..=2.0".into());
        }
        if !self.pitch.is_finite() || !(0.25..=4.0).contains(&self.pitch) {
            return Err("pitch must be finite within 0.25..=4.0".into());
        }
        if !self.pitch_variation.is_finite() || !(0.0..=12.0).contains(&self.pitch_variation) {
            return Err("pitch_variation must be finite within 0.0..=12.0".into());
        }
        if !self.near_px.is_finite() || self.near_px < 0.0 {
            return Err("near_px must be finite and >= 0.0".into());
        }
        if !self.far_px.is_finite() || self.far_px <= self.near_px {
            return Err("far_px must be finite and strictly greater than near_px".into());
        }
        if !self.height_offset.is_finite() {
            return Err("height_offset must be finite".into());
        }
        if self.max_polyphony == 0 || self.max_polyphony > MAX_AUDIO_EMITTER_POLYPHONY {
            return Err(format!(
                "max_polyphony must be in 1..={MAX_AUDIO_EMITTER_POLYPHONY}"
            ));
        }
        validate_optional_sound_path(&self.sound)?;
        Ok(())
    }

    /// Computes equal-power stereo gains `[left, right]` for an emitter at `emitter_xy` heard by
    /// `listener` using the exact same formula as `engine_audio::AudioEmitter2d::gains`.
    pub fn spatial_gains(&self, emitter_xy: Vec2, listener: [f32; 3]) -> [f32; 2] {
        if !self.enabled || !self.spatial {
            return [self.volume, self.volume];
        }
        if !self.near_px.is_finite() || !self.far_px.is_finite() {
            return [0.0; 2];
        }
        let pos = [emitter_xy.x, emitter_xy.y, self.height_offset];
        let [dx, dy, dh]: [f64; 3] =
            std::array::from_fn(|i| f64::from(pos[i]) - f64::from(listener[i]));
        let distance = (dx * dx + dy * dy + dh * dh).sqrt();
        let near = f64::from(self.near_px.max(0.0));
        let far = f64::from(self.far_px);
        if !distance.is_finite() || far <= near || distance >= far {
            return [0.0; 2];
        }
        let atten = 1.0 - ((distance - near) / (far - near)).max(0.0);
        let pan = (dx / distance.max(near).max(1.0)).clamp(-1.0, 1.0);
        [
            (atten * ((1.0 - pan) * 0.5).sqrt()) as f32,
            (atten * ((1.0 + pan) * 0.5).sqrt()) as f32,
        ]
    }
}

fn validate_optional_sound_path(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Ok(());
    }
    if path.len() > 512 {
        return Err("sound path exceeds 512 bytes".into());
    }
    if path.contains('\0') || path.starts_with('/') || path.starts_with('\\') || path.contains(':')
    {
        return Err("sound path must be a relative project path".into());
    }
    for seg in path.split(['/', '\\']) {
        if seg == ".." || seg == "." || seg.is_empty() {
            return Err("sound path contains an invalid relative segment".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_emitter_config_round_trips_and_matches_spatial_rolloff() {
        let cfg = AudioEmitterConfig2d {
            sound: "audio/campfire.wav".into(),
            near_px: 10.0,
            far_px: 50.0,
            ..Default::default()
        };
        assert!(cfg.validate().is_ok());

        let json = serde_json::to_string(&cfg).expect("serialize");
        let parsed: AudioEmitterConfig2d = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(parsed, cfg);

        let center = cfg.spatial_gains(Vec2::ZERO, [0.0, 0.0, 0.0]);
        assert_eq!(center[0], center[1]);
        assert!((center[0] * center[0] * 2.0 - 1.0).abs() < 1e-6);

        let right = cfg.spatial_gains(Vec2::new(30.0, 0.0), [0.0, 0.0, 0.0]);
        assert!(right[1] > right[0] && (right[1] - 0.5).abs() < 1e-6);

        let silent = cfg.spatial_gains(Vec2::new(60.0, 0.0), [0.0, 0.0, 0.0]);
        assert_eq!(silent, [0.0, 0.0]);
    }

    #[test]
    fn audio_emitter_config_validation_rejects_bad_radii_and_paths() {
        let bad_radii = AudioEmitterConfig2d {
            near_px: 100.0,
            far_px: 80.0,
            ..Default::default()
        };
        assert!(bad_radii.validate().is_err());

        let bad_path = AudioEmitterConfig2d {
            sound: "../secret.wav".into(),
            ..Default::default()
        };
        assert!(bad_path.validate().is_err());

        let bad_poly = AudioEmitterConfig2d {
            max_polyphony: 0,
            ..Default::default()
        };
        assert!(bad_poly.validate().is_err());
    }
}
