//! Evaluate CPU frame and system budgets against a bounded capture from a named machine profile.
use super::{FrameReport, MAX_FRAMES};
use crate::Stage;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CpuBudget {
    pub profile: String,
    pub min_frames: u32,
    pub frame_p95_us: u64,
    /// All slots with the same registered name contribute their total CPU time on each active frame.
    pub systems: BTreeMap<String, u64>,
}
#[derive(Debug, Serialize)]
pub struct Timing {
    pub samples: u32,
    pub p50_us: u64,
    pub p95_us: u64,
    pub max_us: u64,
}
#[derive(Debug, Serialize)]
pub struct SystemTiming {
    pub stage: Stage,
    pub slot: u32,
    pub name: String,
    pub calls: u64,
    pub active_frames: Timing,
}
#[derive(Debug, Serialize)]
pub struct BudgetCapture {
    pub profile: String,
    pub first_frame: u64,
    pub last_frame: u64,
    pub frame: Timing,
    pub systems: Vec<SystemTiming>,
    pub breaches: Vec<String>,
}
fn summarize(mut ns: Vec<u64>) -> Timing {
    ns.sort_unstable();
    let n = ns.len();
    let us = |i: usize| ns.get(i).copied().unwrap_or(0).div_ceil(1_000);
    Timing {
        samples: n as u32,
        p50_us: us(n.div_ceil(2).saturating_sub(1)),
        p95_us: us((n * 95).div_ceil(100).saturating_sub(1)),
        max_us: us(n.saturating_sub(1)),
    }
}
impl CpuBudget {
    pub fn evaluate(&self, frames: &VecDeque<FrameReport>) -> Result<BudgetCapture, String> {
        if self.profile.trim().is_empty()
            || self.profile.len() > 128
            || self.min_frames == 0
            || self.min_frames as usize > MAX_FRAMES
            || self.frame_p95_us == 0
            || self.systems.len() > super::MAX_SCOPES
            || self
                .systems
                .iter()
                .any(|(n, v)| n.is_empty() || n.len() > 256 || *v == 0)
        {
            return Err("invalid CPU budget profile, sample count or limits".into());
        }
        if frames.len() < self.min_frames as usize || frames.len() > MAX_FRAMES {
            return Err(format!(
                "expected {}..={MAX_FRAMES} completed frames, found {}",
                self.min_frames,
                frames.len()
            ));
        }
        let mut systems = BTreeMap::<(Stage, u32, &str), (u64, Vec<u64>)>::new();
        let mut named = BTreeMap::<&str, Vec<u64>>::new();
        let mut breaches = Vec::new();
        let mut missing = BTreeSet::new();
        let mut prior = None;
        for frame in frames {
            if prior.is_some_and(|n: u64| n.checked_add(1) != Some(frame.frame)) {
                return Err("CPU capture contains duplicate or skipped frame numbers".into());
            }
            prior = Some(frame.frame);
            if frame.omitted_calls > 0 {
                missing.insert(frame.frame);
            }
            let mut totals = BTreeMap::<&str, u64>::new();
            for s in &frame.systems {
                let (calls, times) = systems.entry((s.stage, s.slot, s.name)).or_default();
                *calls = calls.saturating_add(u64::from(s.calls));
                times.push(s.total_ns);
                if self.systems.contains_key(s.name) {
                    let total = totals.entry(s.name).or_default();
                    *total = total.saturating_add(s.total_ns);
                }
            }
            for (name, ns) in totals {
                named.entry(name).or_default().push(ns)
            }
        }
        let frame = summarize(frames.iter().map(|f| f.elapsed_ns).collect());
        if frame.p95_us > self.frame_p95_us {
            breaches.push(format!(
                "frame p95 measured {} us, limit {} us",
                frame.p95_us, self.frame_p95_us
            ));
        }
        if !missing.is_empty() {
            breaches.push(format!(
                "{} frames omitted scope measurements",
                missing.len()
            ));
        }
        for (name, limit) in &self.systems {
            let Some(samples) = named.remove(name.as_str()) else {
                breaches.push(format!("required system {name} did not run"));
                continue;
            };
            let p95 = summarize(samples).p95_us;
            if p95 > *limit {
                breaches.push(format!("{name} p95 measured {p95} us, limit {limit} us"));
            }
        }
        Ok(BudgetCapture {
            profile: self.profile.clone(),
            first_frame: frames[0].frame,
            last_frame: frames[frames.len() - 1].frame,
            frame,
            breaches,
            systems: systems
                .into_iter()
                .map(|((stage, slot, name), (calls, times))| SystemTiming {
                    stage,
                    slot,
                    name: name.into(),
                    calls,
                    active_frames: summarize(times),
                })
                .collect(),
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(not(target_family = "wasm"))]
    use crate::{App, AppConfig, profiling::FrameProfiler};
    #[test]
    #[cfg(not(target_family = "wasm"))]
    fn real_slow_system_and_missing_scope_fail_a_complete_capture() {
        let mut app = App::new(AppConfig {
            worker_threads: Some(1),
            ..Default::default()
        });
        app.insert_resource(FrameProfiler::default());
        app.add_named_system(Stage::Update, "town.step", |_, _| {
            std::thread::sleep(std::time::Duration::from_millis(2))
        });
        for _ in 0..7 {
            app.tick_frame_with_dt(std::time::Duration::from_millis(16));
        }
        let frames = app.resources.get::<FrameProfiler>().unwrap().reports();
        let profile = CpuBudget {
            profile: "regression".into(),
            min_frames: 7,
            frame_p95_us: 500_000,
            systems: BTreeMap::from([("town.step".into(), 100), ("absent".into(), 2000)]),
        };
        let result = profile.evaluate(frames).unwrap();
        assert_eq!(result.systems[0].calls, 7);
        assert_eq!(result.breaches.len(), 2);
        assert!(
            result
                .breaches
                .iter()
                .any(|b| b.contains("town.step p95 measured"))
        );
    }
    #[test]
    fn nearest_rank_rounds_conservatively() {
        let t = summarize((1..=20).map(|v| v * 1000 + 1).collect());
        assert_eq!((t.samples, t.p50_us, t.p95_us, t.max_us), (20, 11, 20, 21));
    }
}
