//! Shake sources: authored kicks and held rumbles in whole quanta, the rumble floor, the rate
//! limit with merging, and the per-level transforms.

use glam::IVec2;
use serde::{Deserialize, Serialize};

use crate::command::{KickEvent, RumbleEvent, RumblePreset};
use crate::input::ShakeLevel;
use crate::num::{hash32, int_pow};
use crate::{MAX_SHAKE_SOURCES, MAX_STARTS_PER_S_CAP, MIN_KICK_HOLD_TICKS};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct KickState {
    pub seq_start_tick: u64,
    pub x: Vec<i8>,
    pub y: Vec<i8>,
    pub hold: u8,
    pub mirror: bool,
}

impl KickState {
    /// Index of the sequence value shown at `tick`, kept in `u64`: casting it to `usize` first
    /// would wrap on 32-bit targets (`wasm32`) after a tick jump of `2^32` or more and restart
    /// an expired kick there only.
    fn index(&self, tick: u64) -> u64 {
        tick.saturating_sub(self.seq_start_tick) / u64::from(self.hold.max(1))
    }

    fn len(&self) -> usize {
        self.x.len().max(self.y.len())
    }

    /// The sequence index at `tick` while the kick is running, else `None` (expired).
    fn live_index(&self, tick: u64) -> Option<usize> {
        usize::try_from(self.index(tick))
            .ok()
            .filter(|i| *i < self.len())
    }

    fn remaining_peak(&self, tick: u64) -> i32 {
        let Some(i) = self.live_index(tick) else {
            return 0;
        };
        self.x
            .iter()
            .skip(i)
            .chain(self.y.iter().skip(i))
            .map(|v| i32::from(*v).abs())
            .max()
            .unwrap_or(0)
    }

    fn value(&self, tick: u64, level: ShakeLevel) -> Option<IVec2> {
        let i = self.live_index(tick)?;
        let x = kick_axis(&self.x, i, level);
        let y = kick_axis(&self.y, i, level);
        Some(IVec2::new(if self.mirror { -x } else { x }, y))
    }
}

fn kick_axis(seq: &[i8], i: usize, level: ShakeLevel) -> i32 {
    let v = seq.get(i).map_or(0, |v| i32::from(*v));
    if level != ShakeLevel::Low {
        return v;
    }
    if seq.iter().position(|s| *s != 0) == Some(i) {
        v.signum() * (v.abs() / 2).max(1)
    } else {
        v / 2
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct RumbleState {
    pub preset: RumblePreset,
    pub tau_base: f32,
    pub tau_base_tick: u64,
    /// A merged trauma that takes over at the start of the knot at its tick.
    pub next_base: Option<(f32, u64)>,
    pub seed: u64,
}

impl RumbleState {
    fn knot(&self, start: u64, tick: u64) -> (u64, u64) {
        let step = u64::from(self.preset.step_ticks.max(1));
        let k = tick.saturating_sub(start) / step;
        (k, start + k * step)
    }

    fn tau_at(base: f32, base_tick: u64, decay: f32, at: u64) -> f32 {
        base - decay * (at.saturating_sub(base_tick) as f32)
    }

    /// Trauma of the knot containing `tick` (promotes a pending merge).
    fn tau(&mut self, start: u64, tick: u64) -> (u64, f32) {
        let (k, knot_start) = self.knot(start, tick);
        if let Some((b, t)) = self.next_base
            && knot_start >= t
        {
            self.tau_base = b;
            self.tau_base_tick = t;
            self.next_base = None;
        }
        let tau = Self::tau_at(
            self.tau_base,
            self.tau_base_tick,
            self.preset.decay_per_tick,
            knot_start,
        );
        (k, tau)
    }

    fn merge(&mut self, start: u64, tick: u64, trauma: f32) {
        let (_, knot_start) = self.knot(start, tick);
        let next = knot_start.saturating_add(u64::from(self.preset.step_ticks.max(1)));
        let (base, base_tick) = self
            .next_base
            .unwrap_or((self.tau_base, self.tau_base_tick));
        let tau_next = Self::tau_at(base, base_tick, self.preset.decay_per_tick, next);
        self.next_base = Some((tau_next.max(trauma), next));
    }
}

/// Value of one rumble knot in quanta.
pub(crate) fn rumble_value(
    preset: &RumblePreset,
    seed: u64,
    knot: u64,
    tau: f32,
    quantum: f32,
    level: ShakeLevel,
) -> IVec2 {
    let tp = int_pow(tau, preset.exponent);
    let axis = |a: u32, max_offset: f32, bias: f32| {
        let h = hash32(seed, a, knot as u32);
        let m = 0.5 + ((h >> 9) as f32) * (1.0 / 16_777_216.0);
        let sg = if h & 1 == 0 { 1.0 } else { -1.0 };
        let v = ((sg * m) * ((max_offset * bias) * tp) / quantum).round() as i32;
        if level == ShakeLevel::Low {
            v.clamp(-1, 1)
        } else {
            v
        }
    };
    IVec2::new(
        axis(0, preset.max_offset_px.x, preset.bias.x),
        axis(1, preset.max_offset_px.y, preset.bias.y),
    )
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum SourceKind {
    Kick(KickState),
    Rumble(RumbleState),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ShakeSource {
    pub id: u32,
    pub start_tick: u64,
    pub kind: SourceKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct FloorState {
    pub trauma: f32,
    pub preset: RumblePreset,
    pub start_tick: u64,
    pub refreshed_tick: u64,
    pub held_knot: u64,
    pub held_trauma: f32,
}

/// What happened to a shake request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShakeOutcome {
    Started,
    Merged,
    Dropped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ShakeState {
    pub sources: Vec<ShakeSource>,
    pub floor: Option<FloorState>,
    pub starts: [Option<u64>; MAX_STARTS_PER_S_CAP as usize],
    pub next_start: u8,
    /// The summed (capped) value last shown.
    #[serde(default)]
    pub shown: IVec2,
    /// Tick `shown` was first shown (`None`: it may change at once).
    #[serde(default)]
    pub shown_since: Option<u64>,
}

impl Default for ShakeState {
    fn default() -> Self {
        Self {
            sources: Vec::with_capacity(MAX_SHAKE_SOURCES),
            floor: None,
            starts: [None; MAX_STARTS_PER_S_CAP as usize],
            next_start: 0,
            shown: IVec2::ZERO,
            shown_since: None,
        }
    }
}

/// Rate-limit parameters for one request.
pub(crate) struct StartGate {
    pub tick: u64,
    pub max_starts: u8,
    pub ticks_per_s: u64,
}

impl ShakeState {
    pub fn clear(&mut self) {
        self.sources.clear();
        self.floor = None;
        self.shown = IVec2::ZERO;
        self.shown_since = None;
    }

    pub fn reset_timing(&mut self) {
        self.clear();
        self.starts = [None; MAX_STARTS_PER_S_CAP as usize];
        self.next_start = 0;
    }

    fn try_start(&mut self, gate: &StartGate) -> bool {
        let recent = self
            .starts
            .iter()
            .flatten()
            .filter(|s| gate.tick.saturating_sub(**s) < gate.ticks_per_s)
            .count();
        if recent >= usize::from(gate.max_starts) {
            return false;
        }
        let i = usize::from(self.next_start) % self.starts.len();
        self.starts[i] = Some(gate.tick);
        self.next_start = ((i + 1) % self.starts.len()) as u8;
        true
    }

    pub fn kick(&mut self, ev: KickEvent, id: u32, gate: &StartGate) -> ShakeOutcome {
        let preset = ev.preset.sanitized();
        let tick = gate.tick;
        if preset.x.is_empty() && preset.y.is_empty() {
            return ShakeOutcome::Dropped;
        }
        if self.sources.len() < MAX_SHAKE_SOURCES && self.try_start(gate) {
            self.sources.push(ShakeSource {
                id,
                start_tick: tick,
                kind: SourceKind::Kick(KickState {
                    seq_start_tick: tick,
                    x: preset.x,
                    y: preset.y,
                    hold: preset.hold_ticks,
                    mirror: ev.mirror_x,
                }),
            });
            return ShakeOutcome::Started;
        }
        // Merge into the strongest active kick.
        let mut best: Option<(usize, i32)> = None;
        for (i, s) in self.sources.iter().enumerate() {
            if let SourceKind::Kick(k) = &s.kind
                && k.live_index(tick).is_some()
            {
                let peak = k.remaining_peak(tick);
                if best.is_none_or(|(_, p)| peak > p) {
                    best = Some((i, peak));
                }
            }
        }
        let Some((i, peak)) = best else {
            return ShakeOutcome::Dropped;
        };
        if preset.peak() > peak
            && let SourceKind::Kick(k) = &mut self.sources[i].kind
        {
            k.seq_start_tick = tick;
            k.x = preset.x;
            k.y = preset.y;
            k.hold = preset.hold_ticks;
            k.mirror = ev.mirror_x;
        }
        ShakeOutcome::Merged
    }

    pub fn rumble(&mut self, ev: RumbleEvent, id: u32, gate: &StartGate) -> ShakeOutcome {
        let preset = ev.preset.sanitized();
        let tick = gate.tick;
        if !ev.trauma.is_finite() || ev.trauma <= 0.0 {
            return ShakeOutcome::Dropped;
        }
        if self.sources.len() < MAX_SHAKE_SOURCES && self.try_start(gate) {
            self.sources.push(ShakeSource {
                id,
                start_tick: tick,
                kind: SourceKind::Rumble(RumbleState {
                    preset,
                    tau_base: ev.trauma,
                    tau_base_tick: tick,
                    next_base: None,
                    seed: ev.seed,
                }),
            });
            return ShakeOutcome::Started;
        }
        let mut best: Option<(usize, f32)> = None;
        for (i, s) in self.sources.iter_mut().enumerate() {
            let start = s.start_tick;
            if let SourceKind::Rumble(r) = &mut s.kind {
                let (_, tau) = r.tau(start, tick);
                if tau > 0.0 && best.is_none_or(|(_, t)| tau > t) {
                    best = Some((i, tau));
                }
            }
        }
        let Some((i, _)) = best else {
            return ShakeOutcome::Dropped;
        };
        let start = self.sources[i].start_tick;
        if let SourceKind::Rumble(r) = &mut self.sources[i].kind {
            r.merge(start, tick, ev.trauma);
        }
        ShakeOutcome::Merged
    }

    pub fn floor(&mut self, trauma: f32, preset: RumblePreset, gate: &StartGate) -> ShakeOutcome {
        let preset = preset.sanitized();
        if !trauma.is_finite() || trauma <= 0.0 {
            return ShakeOutcome::Dropped;
        }
        let tick = gate.tick;
        match &mut self.floor {
            Some(f) => {
                f.trauma = if f.refreshed_tick == tick {
                    f.trauma.max(trauma)
                } else {
                    trauma
                };
                f.refreshed_tick = tick;
                f.preset = preset;
                ShakeOutcome::Merged
            }
            None => {
                if !self.try_start(gate) {
                    return ShakeOutcome::Dropped;
                }
                self.floor = Some(FloorState {
                    trauma,
                    preset,
                    start_tick: tick,
                    refreshed_tick: tick,
                    held_knot: 0,
                    held_trauma: trauma,
                });
                ShakeOutcome::Started
            }
        }
    }

    /// Summed shake at `tick` (expired sources are removed), clamped to `cap`, and held: a new
    /// summed value is shown only once the previous one has been shown for
    /// [`MIN_KICK_HOLD_TICKS`] ticks, so overlapping sources, rumble knots and merged kicks never
    /// show a value for a single tick (the rule holds for the sum, not only per source).
    pub fn evaluate(&mut self, tick: u64, level: ShakeLevel, quantum: f32, cap: IVec2) -> IVec2 {
        let mut sum = IVec2::ZERO;
        let mut add = |v: IVec2| {
            sum = IVec2::new(sum.x.saturating_add(v.x), sum.y.saturating_add(v.y));
        };
        self.sources.retain_mut(|s| match &mut s.kind {
            SourceKind::Kick(k) => match k.value(tick, level) {
                Some(v) => {
                    add(v);
                    true
                }
                None => false,
            },
            SourceKind::Rumble(r) => {
                let (k, tau) = r.tau(s.start_tick, tick);
                if tau <= 0.0 {
                    return false;
                }
                add(rumble_value(&r.preset, r.seed, k, tau, quantum, level));
                true
            }
        });
        if self.floor.is_some_and(|f| f.refreshed_tick != tick) {
            self.floor = None;
        }
        if let Some(f) = &mut self.floor {
            let step = u64::from(f.preset.step_ticks.max(1));
            let k = tick.saturating_sub(f.start_tick) / step;
            if k != f.held_knot {
                f.held_knot = k;
                f.held_trauma = f.trauma;
            }
            add(rumble_value(
                &f.preset,
                f.start_tick,
                k,
                f.held_trauma,
                quantum,
                level,
            ));
        }
        let capped = IVec2::new(sum.x.clamp(-cap.x, cap.x), sum.y.clamp(-cap.y, cap.y));
        self.hold_output(tick, capped)
    }

    /// The hold on the summed output (deterministic, no allocation).
    fn hold_output(&mut self, tick: u64, value: IVec2) -> IVec2 {
        if value == self.shown {
            return value;
        }
        let free = self
            .shown_since
            .is_none_or(|since| tick.saturating_sub(since) >= u64::from(MIN_KICK_HOLD_TICKS));
        if free {
            self.shown = value;
            self.shown_since = Some(tick);
        }
        self.shown
    }

    pub fn source_count(&self) -> usize {
        self.sources.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The index stays in `u64`: a tick `2^33` past the start is past the end of the sequence
    /// on every target (a `usize` cast would wrap to 0 on 32-bit `wasm32` and restart it).
    #[test]
    fn kick_index_does_not_wrap() {
        let k = KickState {
            seq_start_tick: 10,
            x: vec![3, -2],
            y: vec![1],
            hold: 2,
            mirror: false,
        };
        assert_eq!(k.index(10 + (1 << 33)), 1 << 32);
        assert_eq!(k.live_index(11), Some(0));
        assert_eq!(k.live_index(12), Some(1));
        assert_eq!(k.live_index(14), None);
        for tick in [10 + (1u64 << 33), 10 + (1 << 33) + 1, u64::MAX] {
            assert_eq!(k.value(tick, ShakeLevel::Full), None, "tick {tick}");
            assert_eq!(k.remaining_peak(tick), 0, "tick {tick}");
        }
        assert_eq!(k.remaining_peak(10), 3);
        assert_eq!(k.value(12, ShakeLevel::Full), Some(IVec2::new(-2, 0)));
    }
}
