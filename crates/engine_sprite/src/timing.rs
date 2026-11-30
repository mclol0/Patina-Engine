//! Tick snapping (ENGINE_REQUESTS #10): frame durations become whole fixed-step ticks once, so a
//! 125 ms frame at 60 Hz is always 8 ticks instead of alternating 7 and 8.

/// Whole ticks for a frame of `duration_ms` at `fixed_hz` steps per second: rounded to the
/// nearest tick (halves round up), never below one tick.
pub fn duration_to_ticks(duration_ms: u32, fixed_hz: f32) -> u32 {
    let hz = if fixed_hz.is_finite() && fixed_hz > 0.0 {
        f64::from(fixed_hz)
    } else {
        60.0
    };
    // The epsilon keeps exact halves (125 ms at 60 Hz = 7.5) rounding up even when the rate
    // carries float noise from a fixed delta (1 / 0.016666668 = 59.999996).
    let ticks = (f64::from(duration_ms) * hz / 1000.0 + 1e-4).round();
    (ticks as u32).max(1)
}

/// Ticks for a frame of `base_ticks` played at `speed`: `round(base / speed)`, at least one.
/// `None` when the speed stops playback (zero, negative or not finite).
pub fn scaled_ticks(base_ticks: u32, speed: f32) -> Option<u32> {
    if !speed.is_finite() || speed <= 0.0 {
        return None;
    }
    let ticks = (f64::from(base_ticks) / f64::from(speed)).round();
    Some((ticks.min(f64::from(u32::MAX)) as u32).max(1))
}

/// The fixed step rate from a fixed delta in seconds, rounded to 1/1000 Hz so `f32` noise
/// (`1 / 0.016666668`) reads as `60` (`60` when unknown).
pub fn fixed_hz_from_delta(fixed_delta_secs: f32) -> f32 {
    if fixed_delta_secs.is_finite() && fixed_delta_secs > 0.0 {
        ((1.0 / f64::from(fixed_delta_secs) * 1000.0).round() / 1000.0) as f32
    } else {
        60.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_snap_to_whole_ticks() {
        assert_eq!(duration_to_ticks(100, 60.0), 6);
        assert_eq!(duration_to_ticks(125, 60.0), 8); // 7.5 rounds up, every time
        assert_eq!(duration_to_ticks(116, 60.0), 7); // 6.96
        assert_eq!(duration_to_ticks(1, 60.0), 1); // never zero
        assert_eq!(duration_to_ticks(0, 60.0), 1);
        assert_eq!(duration_to_ticks(100, 30.0), 3);
        assert_eq!(duration_to_ticks(100, 0.0), 6); // bad rate falls back to 60 Hz
        // A 1/60 s fixed delta in f32 still means 60 Hz.
        let hz = fixed_hz_from_delta(1.0 / 60.0);
        assert_eq!(hz, 60.0);
        assert_eq!(duration_to_ticks(125, hz), 8);
        assert_eq!(duration_to_ticks(125, 59.999_996), 8);
    }

    #[test]
    fn speed_scales_whole_tick_lengths() {
        assert_eq!(scaled_ticks(8, 1.0), Some(8));
        assert_eq!(scaled_ticks(8, 2.0), Some(4));
        assert_eq!(scaled_ticks(8, 0.5), Some(16));
        assert_eq!(scaled_ticks(1, 4.0), Some(1));
        assert_eq!(scaled_ticks(8, 0.0), None);
        assert_eq!(scaled_ticks(8, f32::NAN), None);
    }
}
