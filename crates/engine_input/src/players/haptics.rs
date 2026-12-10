//! Authored two-motor envelopes. The highest active priority wins and tied motors take the maximum.
use serde::{Deserialize, Serialize};
use std::sync::Arc;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MotorKey {
    pub tick: u32,
    pub strong: f32,
    pub weak: f32,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HapticPattern {
    pub duration_ticks: u32,
    pub priority: i16,
    pub keys: Vec<MotorKey>,
}
impl HapticPattern {
    pub fn validate(&self) -> Result<(), String> {
        if self.duration_ticks == 0
            || self.duration_ticks > 36_000
            || self.keys.is_empty()
            || self.keys.len() > 256
            || self.keys[0].tick != 0
        {
            return Err("pattern needs a finite duration and key at tick zero".into());
        }
        let mut prev = None;
        for k in &self.keys {
            if prev.is_some_and(|v| v >= k.tick)
                || k.tick >= self.duration_ticks
                || [k.strong, k.weak]
                    .iter()
                    .any(|v| !v.is_finite() || !(0.0..=1.).contains(v))
            {
                return Err("invalid haptic key ordering or motor level".into());
            }
            prev = Some(k.tick)
        }
        Ok(())
    }
    fn sample(&self, tick: u32) -> [f32; 2] {
        let n = self.keys.partition_point(|k| k.tick <= tick);
        let a = &self.keys[n - 1];
        let Some(b) = self.keys.get(n) else {
            return [a.strong, a.weak];
        };
        let t = (tick - a.tick) as f32 / (b.tick - a.tick) as f32;
        [
            a.strong + (b.strong - a.strong) * t,
            a.weak + (b.weak - a.weak) * t,
        ]
    }
}
#[derive(Default)]
pub struct Haptics {
    active: Vec<(usize, u64, Arc<HapticPattern>)>,
}
impl Haptics {
    pub fn play(
        &mut self,
        slot: usize,
        tick: u64,
        pattern: Arc<HapticPattern>,
    ) -> Result<(), String> {
        pattern.validate()?;
        if slot >= super::MAX_PLAYERS || self.active.len() >= 64 {
            return Err("invalid slot or too many active haptic patterns".into());
        }
        self.active.push((slot, tick, pattern));
        Ok(())
    }
    pub fn stop(&mut self, slot: usize) {
        self.active.retain(|(s, _, _)| *s != slot)
    }
    pub fn levels(
        &mut self,
        tick: u64,
        intensity: [f32; super::MAX_PLAYERS],
    ) -> [[f32; 2]; super::MAX_PLAYERS] {
        self.active
            .retain(|(_, start, p)| tick.saturating_sub(*start) < u64::from(p.duration_ticks));
        let mut max = [None; super::MAX_PLAYERS];
        let mut out = [[0.0_f32; 2]; super::MAX_PLAYERS];
        for (s, start, p) in &self.active {
            let Some(age) = tick.checked_sub(*start) else {
                continue;
            };
            if max[*s].is_none_or(|v| p.priority > v) {
                max[*s] = Some(p.priority);
                out[*s] = [0.; 2]
            }
            if max[*s] == Some(p.priority) {
                for (v, level) in out[*s].iter_mut().zip(p.sample(age as u32)) {
                    *v = v.max(level)
                }
            }
        }
        for (motors, gain) in out.iter_mut().zip(intensity) {
            for v in motors {
                *v *= if gain.is_finite() {
                    gain.clamp(0., 1.)
                } else {
                    0.
                }
            }
        }
        out
    }
}
