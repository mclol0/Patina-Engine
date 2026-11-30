//! Small data-friendly value types shared by the front-end [`Audio`](crate::Audio) API and the
//! [`Mixer`](crate::Mixer).

use engine_assets::{AudioAsset, Handle};
use serde::{Deserialize, Serialize};

/// Mixer bus. Every voice plays on one bus; its gain is `master × bus × voice`
/// (a voice on [`Bus::Master`] only gets the master gain).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Bus {
    /// Final output gain applied to every other bus.
    Master,
    /// Background music and stingers.
    Music,
    /// Sound effects and UI blips.
    #[default]
    Sfx,
    /// Dialogue voice and barks.
    Voice,
}

impl Bus {
    /// Every bus, in index order.
    pub const ALL: [Self; 4] = [Self::Master, Self::Music, Self::Sfx, Self::Voice];

    /// Stable index `0..4` (`Master`, `Music`, `Sfx`, `Voice`).
    pub const fn index(self) -> usize {
        match self {
            Self::Master => 0,
            Self::Music => 1,
            Self::Sfx => 2,
            Self::Voice => 3,
        }
    }
}

/// Parameters for a one-shot sound effect ([`Audio::play_sfx`](crate::Audio::play_sfx)).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SfxParams {
    /// Linear gain (default `1.0`).
    pub volume: f32,
    /// Playback-rate ratio (default `1.0`; `2.0` is one octave up and twice as fast).
    pub pitch: f32,
    /// Random pitch offset in semitones, uniformly drawn from `±pitch_variation`
    /// (default `0.0`).
    pub pitch_variation: f32,
    /// Bus to play on (default [`Bus::Sfx`]).
    pub bus: Bus,
    /// Maximum simultaneous voices of the same sound; the oldest is stolen beyond it
    /// (default `4`, at least `1`).
    pub max_polyphony: u32,
}

impl Default for SfxParams {
    fn default() -> Self {
        Self {
            volume: 1.0,
            pitch: 1.0,
            pitch_variation: 0.0,
            bus: Bus::Sfx,
            max_polyphony: 4,
        }
    }
}

/// A fade length for music changes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Fade {
    /// Duration in seconds (`0` cuts immediately).
    pub secs: f32,
}

impl Fade {
    /// The default music crossfade: 600 ms.
    pub const DEFAULT: Self = Self { secs: 0.6 };
    /// No fade: cut immediately.
    pub const NONE: Self = Self { secs: 0.0 };

    /// A fade of `ms` milliseconds.
    pub const fn millis(ms: u32) -> Self {
        Self {
            secs: ms as f32 / 1000.0,
        }
    }
}

impl Default for Fade {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// What [`Audio::set_music`](crate::Audio::set_music) should play.
#[derive(Debug, Clone, PartialEq)]
pub enum MusicCue {
    /// A named music state registered with
    /// [`Audio::define_music_state`](crate::Audio::define_music_state) (for example `"battle"`).
    State(String),
    /// A specific track.
    Track(Handle<AudioAsset>),
    /// Fade the music out.
    Silence,
}

impl From<&str> for MusicCue {
    fn from(state: &str) -> Self {
        Self::State(state.to_owned())
    }
}

impl From<String> for MusicCue {
    fn from(state: String) -> Self {
        Self::State(state)
    }
}

impl From<Handle<AudioAsset>> for MusicCue {
    fn from(track: Handle<AudioAsset>) -> Self {
        Self::Track(track)
    }
}

impl From<&Handle<AudioAsset>> for MusicCue {
    fn from(track: &Handle<AudioAsset>) -> Self {
        Self::Track(track.clone())
    }
}

/// Parameters for a stinger: a short one-shot cue that ducks the music while it plays
/// ([`Audio::play_stinger`](crate::Audio::play_stinger)).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StingerParams {
    /// Linear gain of the stinger (default `1.0`).
    pub volume: f32,
    /// Music gain multiplier while the stinger plays (default `0.3`; `0.0` silences the music
    /// like a pause). The music ramps back to full when the stinger ends.
    pub duck_to: f32,
    /// Bus of the stinger itself (default [`Bus::Music`]).
    pub bus: Bus,
}

impl Default for StingerParams {
    fn default() -> Self {
        Self {
            volume: 1.0,
            duck_to: 0.3,
            bus: Bus::Music,
        }
    }
}

/// Identifies one playing (or queued) voice, for [`Audio::stop_voice`](crate::Audio::stop_voice).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VoiceId(pub u64);

/// State of the audio output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AudioStatus {
    /// The output device is being opened.
    #[default]
    Starting,
    /// Audio is playing through a device.
    Running {
        /// Output sample rate in Hz.
        sample_rate: u32,
        /// Output channel count.
        channels: u16,
    },
    /// Web only: the `AudioContext` waits for the first user gesture to resume.
    Locked,
    /// No output device (CI, headless, disabled, or the device failed): everything runs
    /// silently.
    Silent,
}

/// Per-bus volumes (linear gains, default `1.0`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BusVolumes {
    /// Master gain.
    pub master: f32,
    /// Music bus gain.
    pub music: f32,
    /// Sound-effect bus gain.
    pub sfx: f32,
    /// Voice bus gain.
    pub voice: f32,
}

impl Default for BusVolumes {
    fn default() -> Self {
        Self {
            master: 1.0,
            music: 1.0,
            sfx: 1.0,
            voice: 1.0,
        }
    }
}

impl BusVolumes {
    /// Gain of `bus`.
    pub const fn get(&self, bus: Bus) -> f32 {
        match bus {
            Bus::Master => self.master,
            Bus::Music => self.music,
            Bus::Sfx => self.sfx,
            Bus::Voice => self.voice,
        }
    }

    /// Sets the gain of `bus`.
    pub fn set(&mut self, bus: Bus, volume: f32) {
        match bus {
            Bus::Master => self.master = volume,
            Bus::Music => self.music = volume,
            Bus::Sfx => self.sfx = volume,
            Bus::Voice => self.voice = volume,
        }
    }
}
