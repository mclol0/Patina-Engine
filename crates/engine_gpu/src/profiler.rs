//! Honest GPU timestamp query profiler with explicit CPU-only fallback reporting.
//!
//! Per the lean graphics plan (§6 Capability answers), GPU pass timestamps are queried
//! ONLY when `capabilities.has_timestamps` is granted; otherwise timings are explicitly
//! labelled [`TimingSource::CpuOnly`] so callers never mistake CPU recording time for GPU time.

use serde::{Deserialize, Serialize};

/// Whether pass timings came from real hardware/driver GPU timestamp queries or CPU fallback.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TimingSource {
    /// Real GPU pass begin/end timestamps resolved from `wgpu::QuerySet`.
    GpuTimestamp,
    /// Adapter lacked `TIMESTAMP_QUERY` (or profiling was not requested); timings are CPU-only.
    CpuOnly,
}

/// Timing entry for one declared pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassTiming {
    /// Pass name label.
    pub pass_name: String,
    /// GPU execution duration in nanoseconds when [`TimingSource::GpuTimestamp`] is active.
    pub gpu_ns: Option<u64>,
    /// Source of this timing measurement.
    pub source: TimingSource,
}

/// Resolved per-frame pass timing report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrameTimings {
    /// Whether this frame used real GPU timestamp queries or CPU-only fallback.
    pub source: TimingSource,
    /// Timestamp tick period in nanoseconds reported by the GPU queue (`0.0` when CPU-only).
    pub timestamp_period_ns: f32,
    /// Recorded pass timings in submission order.
    pub passes: Vec<PassTiming>,
}

/// Converts raw `(begin_tick, end_tick)` GPU timestamp ticks and `period_ns` into nanoseconds
/// using checked saturating math (handles wraparound/inverted ticks safely without panicking).
#[must_use]
pub fn ticks_to_nanos(begin_tick: u64, end_tick: u64, period_ns: f32) -> u64 {
    if !period_ns.is_finite() || period_ns <= 0.0 || end_tick < begin_tick {
        return 0;
    }
    let delta = end_tick.saturating_sub(begin_tick);
    #[allow(clippy::cast_precision_loss)]
    let ns_f64 = (delta as f64) * f64::from(period_ns);
    if !ns_f64.is_finite() || ns_f64 <= 0.0 {
        return 0;
    }
    // Clamp positive finite nanosecond duration to u64::MAX before integer conversion.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let out = ns_f64.round().min(u64::MAX as f64) as u64;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_to_nanos_handles_valid_zero_inverted_and_non_finite_periods() {
        assert_eq!(ticks_to_nanos(100, 350, 1.0), 250);
        assert_eq!(ticks_to_nanos(100, 200, 12.5), 1250);
        assert_eq!(ticks_to_nanos(300, 100, 1.0), 0);
        assert_eq!(ticks_to_nanos(10, 20, f32::NAN), 0);
        assert_eq!(ticks_to_nanos(10, 20, -1.0), 0);
    }
}
