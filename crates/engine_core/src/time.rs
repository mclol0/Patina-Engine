//! Fixed-step and variable-step frame clock.

use web_time::{Duration, Instant};

/// Tracks variable render frame deltas, fixed simulation steps, and pause state.
#[derive(Debug, Clone)]
pub struct Time {
    startup: Instant,
    last_tick: Instant,
    delta: Duration,
    fixed_step: Duration,
    accumulator: Duration,
    max_frame_delta: Duration,
    elapsed: Duration,
    frame_count: u64,
    fixed_tick_count: u64,
    #[cfg(feature = "accessibility")]
    fixed_speed_percent: u8,
    #[cfg(feature = "accessibility")]
    fixed_speed_remainder: u32,
    paused: bool,
    fps_smoothed: f32,
}

impl Time {
    /// Creates a `Time` resource with the given fixed simulation rate in Hz (e.g., `60.0`).
    pub fn new(fixed_hz: f64) -> Self {
        let now = Instant::now();
        let step_secs = if fixed_hz > 0.0 {
            1.0 / fixed_hz
        } else {
            1.0 / 60.0
        };
        Self {
            startup: now,
            last_tick: now,
            delta: Duration::ZERO,
            fixed_step: Duration::from_secs_f64(step_secs),
            accumulator: Duration::ZERO,
            max_frame_delta: Duration::from_millis(250),
            elapsed: Duration::ZERO,
            frame_count: 0,
            fixed_tick_count: 0,
            #[cfg(feature = "accessibility")]
            fixed_speed_percent: 100,
            #[cfg(feature = "accessibility")]
            fixed_speed_remainder: 0,
            paused: false,
            fps_smoothed: 60.0,
        }
    }

    /// Advances the clock to `Instant::now()`. When paused (e.g., hidden browser tab),
    /// resets `last_tick` and yields zero delta so simulation never jumps on resume.
    pub fn advance(&mut self) {
        let now = Instant::now();
        let raw = now.saturating_duration_since(self.last_tick);
        self.last_tick = now;
        self.advance_by(raw);
    }

    /// Advances the clock by an explicit duration (useful for deterministic unit tests).
    pub fn advance_by(&mut self, raw: Duration) {
        self.frame_count += 1;
        if self.paused {
            self.delta = Duration::ZERO;
            return;
        }
        let clamped = raw.min(self.max_frame_delta);
        self.delta = clamped;
        self.elapsed += clamped;
        #[cfg(feature = "accessibility")]
        let fixed_elapsed = {
            // Clamped frames are at most 250ms. Carry partial nanoseconds across frames.
            let scaled = clamped.as_nanos() * u128::from(self.fixed_speed_percent)
                + u128::from(self.fixed_speed_remainder);
            self.fixed_speed_remainder = (scaled % 100) as u32;
            Duration::from_nanos((scaled / 100) as u64)
        };
        #[cfg(not(feature = "accessibility"))]
        let fixed_elapsed = clamped;
        self.accumulator += fixed_elapsed;

        let dt = clamped.as_secs_f32();
        if dt > 0.000_01 {
            let instant_fps = 1.0 / dt;
            self.fps_smoothed = self.fps_smoothed * 0.9 + instant_fps * 0.1;
        }
    }

    /// Adjust fixed simulation speed while menus, input repeats, and presentation keep wall time.
    #[cfg(feature = "accessibility")]
    pub fn set_fixed_speed_percent(&mut self, percent: u8) -> Result<(), String> {
        if !(25..=100).contains(&percent) {
            return Err("fixed speed must be 25..100 percent".into());
        }
        self.fixed_speed_percent = percent;
        Ok(())
    }

    /// Consumes one fixed step from the accumulator if enough time has accumulated.
    pub fn consume_fixed_step(&mut self) -> bool {
        if !self.paused && self.accumulator >= self.fixed_step {
            self.accumulator -= self.fixed_step;
            self.fixed_tick_count += 1;
            true
        } else {
            false
        }
    }

    /// Variable frame delta in seconds.
    #[inline]
    pub fn delta_secs(&self) -> f32 {
        self.delta.as_secs_f32()
    }

    /// Fixed simulation step in seconds.
    #[inline]
    pub fn fixed_delta_secs(&self) -> f32 {
        self.fixed_step.as_secs_f32()
    }

    /// Variable frame delta as an exact `Duration` (zero while paused; clamped like
    /// [`delta_secs`](Self::delta_secs)).
    #[inline]
    pub fn delta(&self) -> Duration {
        self.delta
    }

    /// Fixed simulation step as an exact `Duration`.
    #[inline]
    pub fn fixed_delta(&self) -> Duration {
        self.fixed_step
    }

    /// Interpolation factor `[0.0, 1.0)` between the previous and current fixed steps.
    #[inline]
    pub fn fixed_alpha(&self) -> f32 {
        let step = self.fixed_step.as_secs_f32();
        if step > 0.0 {
            (self.accumulator.as_secs_f32() / step).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Total unpaused elapsed simulation time in seconds.
    #[inline]
    pub fn elapsed_secs(&self) -> f32 {
        self.elapsed.as_secs_f32()
    }

    /// Wall-clock duration since startup.
    #[inline]
    pub fn wall_elapsed(&self) -> Duration {
        self.startup.elapsed()
    }

    /// Rendered frame count since startup.
    #[inline]
    pub fn frame_count(&self) -> u64 {
        self.frame_count
    }

    /// Total fixed ticks executed since startup.
    #[inline]
    pub fn fixed_tick_count(&self) -> u64 {
        self.fixed_tick_count
    }

    /// Exponentially smoothed frames per second.
    #[inline]
    pub fn fps(&self) -> f32 {
        self.fps_smoothed
    }

    /// Pauses or resumes simulation advancement (e.g., when browser tab is hidden).
    pub fn set_paused(&mut self, paused: bool) {
        if self.paused && !paused {
            self.last_tick = Instant::now();
        }
        self.paused = paused;
    }

    /// Returns `true` if simulation time is currently paused.
    #[inline]
    pub fn is_paused(&self) -> bool {
        self.paused
    }
}

impl Default for Time {
    fn default() -> Self {
        Self::new(60.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_timestep_accumulates_and_interpolates() {
        let mut time = Time::new(60.0);
        time.advance_by(Duration::from_millis(25));
        assert!(time.consume_fixed_step());
        assert!(!time.consume_fixed_step());
        assert_eq!(time.fixed_tick_count(), 1);
        assert!(time.fixed_alpha() > 0.45 && time.fixed_alpha() < 0.55);
    }

    #[test]
    fn delta_and_fixed_delta_expose_exact_durations() {
        let mut time = Time::new(60.0);
        assert_eq!(time.delta(), Duration::ZERO);
        time.advance_by(Duration::from_millis(25));
        assert_eq!(time.delta(), Duration::from_millis(25));
        assert_eq!(time.fixed_delta(), Duration::from_secs_f64(1.0 / 60.0));
        // Clamped like `delta_secs`.
        time.advance_by(Duration::from_secs(5));
        assert_eq!(time.delta(), Duration::from_millis(250));
        time.set_paused(true);
        time.advance_by(Duration::from_millis(40));
        assert_eq!(time.delta(), Duration::ZERO);
        assert_eq!(time.fixed_delta(), Duration::from_secs_f64(1.0 / 60.0));
    }

    #[test]
    fn paused_time_does_not_advance_accumulator() {
        let mut time = Time::new(60.0);
        time.set_paused(true);
        time.advance_by(Duration::from_millis(100));
        assert!(!time.consume_fixed_step());
        assert_eq!(time.delta_secs(), 0.0);
    }
}
