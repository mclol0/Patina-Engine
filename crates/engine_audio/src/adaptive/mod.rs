//! Sample-clocked stems. The mixer advances the score independently of game update cadence.
//! A score's assets are supplied by the game, so the same data works in offline renders and
//! both real device backends.
mod acoustics;
use crate::Sound;
pub(crate) use acoustics::{LowPass, Room, WindRain};
pub use acoustics::{ReverbZone, VoiceAcoustics, WeatherAmbience, footstep_surface};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// Integer millibeats per minute allow fractional tempos without accumulating frame drift.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MusicClock {
    rate: u32,
    tempo: u32,
    meter: u8,
    frame: u64,
}
impl MusicClock {
    pub fn new(sample_rate: u32, milli_bpm: u32, beats_per_bar: u8) -> Result<Self, String> {
        if sample_rate == 0
            || !(10_000..=480_000).contains(&milli_bpm)
            || !(1..=32).contains(&beats_per_bar)
        {
            return Err(
                "score needs a valid sample rate, tempo (10–480 BPM) and meter (1–32)".into(),
            );
        }
        Ok(Self {
            rate: sample_rate,
            tempo: milli_bpm,
            meter: beats_per_bar,
            frame: 0,
        })
    }
    pub fn frame(self) -> u64 {
        self.frame
    }
    pub fn beat(self) -> u64 {
        ((u128::from(self.frame) * u128::from(self.tempo)) / (u128::from(self.rate) * 60_000))
            .min(u128::from(u64::MAX)) as u64
    }
    pub fn bar(self) -> u64 {
        self.beat() / u64::from(self.meter)
    }
    pub fn bar_frame(self, bar: u64) -> u64 {
        (u128::from(bar) * u128::from(self.rate) * 60_000 * u128::from(self.meter))
            .div_ceil(u128::from(self.tempo))
            .min(u128::from(u64::MAX)) as u64
    }
    pub fn next_bar_frame(self) -> u64 {
        let bar = self.bar();
        if self.bar_frame(bar) == self.frame {
            self.frame
        } else {
            self.bar_frame(bar.saturating_add(1))
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StemSet {
    pub milli_bpm: u32,
    pub beats_per_bar: u8,
    pub loop_bars: u8,
    /// Ordered source IDs. A state's gain vector uses this order.
    pub stems: Vec<String>,
    pub states: BTreeMap<String, Vec<f32>>,
}
/// Decoded short synchronized loops. Longer music can still use the existing packet stream.
#[derive(Debug)]
pub struct AdaptiveScore {
    definition: StemSet,
    stems: Vec<Arc<Sound>>,
}
impl AdaptiveScore {
    pub fn bind(
        definition: StemSet,
        mut resolve: impl FnMut(&str) -> Option<Arc<Sound>>,
    ) -> Result<Self, String> {
        MusicClock::new(1, definition.milli_bpm, definition.beats_per_bar)?;
        if !(1..=64).contains(&definition.loop_bars)
            || !(1..=8).contains(&definition.stems.len())
            || definition.states.is_empty()
            || definition.states.len() > 64
        {
            return Err("score needs 1–64 loop bars, 1–8 stems and 1–64 states".into());
        }
        let mut names = BTreeSet::new();
        let mut stems = Vec::new();
        let mut bytes = 0;
        for key in &definition.stems {
            if key.is_empty() || key.len() > 256 || !names.insert(key) {
                return Err("invalid or repeated stem ID".into());
            }
            let s = resolve(key).ok_or_else(|| format!("missing score stem {key}"))?;
            let clock = MusicClock::new(
                s.sample_rate,
                definition.milli_bpm,
                definition.beats_per_bar,
            )?;
            let frames = clock.bar_frame(u64::from(definition.loop_bars));
            if !(1..=2).contains(&s.channels)
                || s.frames() == 0
                || s.frames().abs_diff(frames) > 1
                || !s.gain.is_finite()
                || s.gain < 0.
                || s.samples.len() % usize::from(s.channels) != 0
            {
                return Err(format!(
                    "stem {key} must contain {frames} whole musical frames (±1) at its source rate"
                ));
            }
            bytes = usize::checked_add(bytes, s.samples.len().saturating_mul(4))
                .filter(|&n| n <= 32 << 20)
                .ok_or("resident score exceeds 32 MiB")?;
            if s.samples.iter().any(|v| !v.is_finite()) {
                return Err(format!("nonfinite audio in stem {key}"));
            }
            stems.push(s);
        }
        for (name, gains) in &definition.states {
            if name.is_empty()
                || name.len() > 128
                || gains.len() != stems.len()
                || gains
                    .iter()
                    .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
            {
                return Err(format!("invalid gain vector for score state {name}"));
            }
        }
        Ok(Self { definition, stems })
    }
    pub fn has_state(&self, state: &str) -> bool {
        self.definition.states.contains_key(state)
    }
}
#[derive(Debug)]
pub(crate) struct ScorePlayer {
    score: Arc<AdaptiveScore>,
    clock: MusicClock,
    gains: [f32; 8],
    target: [f32; 8],
    pending: Option<(u64, [f32; 8], u32)>,
    // A single rational musical phase prevents stems rounded at different source rates drifting apart.
    phase: u64,
    period: u64,
    ramp: u32,
    releasing: bool,
}
impl ScorePlayer {
    pub(crate) fn new(rate: u32, score: Arc<AdaptiveScore>, initial: &str) -> Option<Self> {
        let clock = MusicClock::new(
            rate,
            score.definition.milli_bpm,
            score.definition.beats_per_bar,
        )
        .ok()?;
        let v = score.definition.states.get(initial)?;
        let mut gains = [0.; 8];
        gains[..v.len()].copy_from_slice(v);
        let period = u64::from(rate)
            * 60_000
            * u64::from(score.definition.beats_per_bar)
            * u64::from(score.definition.loop_bars);
        Some(Self {
            score,
            clock,
            gains,
            target: gains,
            pending: None,
            phase: 0,
            period,
            ramp: 0,
            releasing: false,
        })
    }
    pub(crate) fn request(&mut self, state: &str, fade_ms: u16) {
        if self.releasing {
            return;
        }
        if let Some(g) = self.score.definition.states.get(state) {
            let mut gains = [0.; 8];
            gains[..g.len()].copy_from_slice(g);
            let fade = (u64::from(self.clock.rate) * u64::from(fade_ms) / 1000)
                .min(u64::from(u32::MAX)) as u32;
            self.pending = Some((self.clock.next_bar_frame(), gains, fade));
        }
    }
    pub(crate) fn release(&mut self, frames: u32) {
        if self.releasing && self.ramp <= frames {
            return;
        }
        self.pending = None;
        self.releasing = true;
        self.target = [0.; 8];
        self.ramp = frames;
        if frames == 0 {
            self.gains = [0.; 8]
        }
    }
    pub(crate) fn finished(&self) -> bool {
        self.releasing && self.ramp == 0
    }
    pub(crate) fn clock(&self) -> MusicClock {
        self.clock
    }
    pub(crate) fn sample(&mut self) -> [f32; 2] {
        if let Some((at, gains, fade)) = self.pending
            && at <= self.clock.frame
        {
            self.target = gains;
            self.ramp = fade;
            if fade == 0 {
                self.gains = gains
            }
            self.pending = None;
        }
        let mut pair = [0.; 2];
        let phase = self.phase as f64 / self.period as f64;
        for (i, s) in self.score.stems.iter().enumerate() {
            if self.ramp != 0 {
                self.gains[i] += (self.target[i] - self.gains[i]) / self.ramp as f32;
            }
            let count = s.frames();
            let ch = usize::from(s.channels);
            let position = phase * count as f64;
            let frame = (position as u64).min(count - 1);
            let next = (frame + 1) % count;
            let blend = position.fract() as f32;
            for (c, out) in pair.iter_mut().enumerate() {
                let c = c.min(ch - 1);
                let a = s.samples[frame as usize * ch + c];
                let b = s.samples[next as usize * ch + c];
                *out += (a + (b - a) * blend) * s.gain * self.gains[i];
            }
        }
        self.phase = (self.phase + u64::from(self.clock.tempo)) % self.period;
        self.ramp = self.ramp.saturating_sub(1);
        self.clock.frame = self.clock.frame.saturating_add(1);
        pair
    }
}
