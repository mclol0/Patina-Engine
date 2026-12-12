//! Shared timing for the ignored destruction measurements. Each scene times its own fixed
//! ticks and reports one `MEASURE` line per metric, so native, `wasm32-wasip1` and the
//! browser runner (`tools/destruction_verify/measure.mjs`) report alike. Timing never feeds
//! a simulation: it wraps calls the scene makes anyway, and every run checks the scene's pin.
#![allow(dead_code, reason = "each measurement uses the parts it needs")]
use std::time::Instant;

/// Runs of each measured scene.
pub const RUNS: usize = 5;

/// Run `f` and return its result and the milliseconds it took.
pub fn time<T>(f: impl FnOnce() -> T) -> (T, f64) {
    let t = Instant::now();
    let out = f();
    (out, t.elapsed().as_secs_f64() * 1000.0)
}

/// One run's per-tick samples, milliseconds.
#[derive(Default, Clone)]
pub struct Samples(pub Vec<f64>);

impl Samples {
    pub fn push(&mut self, ms: f64) {
        self.0.push(ms);
    }
    fn sorted(&self) -> Vec<f64> {
        let mut v = self.0.clone();
        v.sort_by(f64::total_cmp);
        v
    }
    pub fn mean(&self) -> f64 {
        if self.0.is_empty() {
            return 0.0;
        }
        #[allow(clippy::cast_precision_loss, reason = "a few thousand samples")]
        let n = self.0.len() as f64;
        self.0.iter().sum::<f64>() / n
    }
    /// The 99th percentile, nearest rank.
    pub fn p99(&self) -> f64 {
        let v = self.sorted();
        if v.is_empty() {
            return 0.0;
        }
        let rank = (v.len() * 99).div_ceil(100).max(1);
        v[rank - 1]
    }
    pub fn worst(&self) -> f64 {
        self.0.iter().copied().fold(0.0, f64::max)
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    match v.len() {
        0 => 0.0,
        n if n % 2 == 1 => v[n / 2],
        n => (v[n / 2 - 1] + v[n / 2]) / 2.0,
    }
}

/// Report a per-tick metric over several runs: the median of each run's mean and p99, and
/// the worst tick of all runs. `gate` is `(name, ms, which)`, compared against the median
/// mean (`"mean"`), median p99 (`"p99"`) or worst tick (`"worst"`).
pub fn report(scene: &str, metric: &str, runs: &[Samples], gate: Option<(&str, f64, &str)>) {
    let mean = median(runs.iter().map(Samples::mean).collect());
    let p99 = median(runs.iter().map(Samples::p99).collect());
    let worst = runs.iter().map(Samples::worst).fold(0.0, f64::max);
    let ticks = runs.first().map_or(0, |r| r.0.len());
    let verdict = gate.map_or(String::new(), |(name, ms, which)| {
        let got = match which {
            "mean" => mean,
            "p99" => p99,
            _ => worst,
        };
        let word = if got < ms { "under" } else { "OVER" };
        format!("; {which} {got:.4} ms {word} {name} {ms} ms")
    });
    println!(
        "MEASURE {scene} | {metric} | runs {} x {ticks} ticks | mean {mean:.4} ms | p99 {p99:.4} ms | worst {worst:.4} ms{verdict}",
        runs.len()
    );
}

/// Report a one-off figure measured once per run (the median and best of the runs).
pub fn report_once(scene: &str, metric: &str, runs: &[f64], gate: Option<(&str, f64)>) {
    let med = median(runs.to_vec());
    let best = runs.iter().copied().fold(f64::MAX, f64::min);
    let verdict = gate.map_or(String::new(), |(name, ms)| {
        let word = if med < ms { "under" } else { "OVER" };
        format!("; median {word} {name} {ms} ms")
    });
    println!(
        "MEASURE {scene} | {metric} | runs {} | median {med:.6} ms | best {best:.6} ms{verdict}",
        runs.len()
    );
}
