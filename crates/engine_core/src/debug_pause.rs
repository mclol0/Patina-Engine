//! Dedicated debugger pause state (`ADR-0011` `S1`), separate from window-occlusion pause so
//! restoring window focus/visibility never inadvertently resumes a paused debug session.

use crate::resources::Resources;
use crate::time::Time;

/// Simulation freeze state controlled by the in-context debugger (`F9`).
///
/// Lives in `engine_core` so `engine_platform` (`Occluded` / visibility changes),
/// `engine_input` (`gilrs` / web gamepad drop), and `engine_debug` share a single source of truth
/// without circular crate dependencies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DebugPause {
    paused: bool,
    pause_epoch: u64,
    paused_at_frame: u64,
    paused_at_fixed_tick: u64,
    time_was_paused_before_debug: bool,
    capture_pending: bool,
}

impl DebugPause {
    /// Creates an unpaused `DebugPause` resource.
    pub const fn new() -> Self {
        Self {
            paused: false,
            pause_epoch: 0,
            paused_at_frame: 0,
            paused_at_fixed_tick: 0,
            time_was_paused_before_debug: false,
            capture_pending: false,
        }
    }

    /// Monotonic counter incremented on each pause entry (`1, 2, ...`; `0` before first pause).
    #[inline]
    pub const fn pause_epoch(&self) -> u64 {
        self.pause_epoch
    }

    /// Returns `true` while the debugger has frozen simulation time.
    #[inline]
    pub const fn is_paused(&self) -> bool {
        self.paused
    }

    /// Convenience helper checking whether `res` contains an active [`DebugPause`].
    #[inline]
    pub fn is_active(res: &Resources) -> bool {
        res.get::<Self>().is_some_and(Self::is_paused)
    }

    /// Frame counter (`Time::frame_count`) recorded when the current pause began.
    #[inline]
    pub const fn paused_at_frame(&self) -> u64 {
        self.paused_at_frame
    }

    /// Fixed-step tick counter (`Time::fixed_tick_count`) recorded when the current pause began.
    #[inline]
    pub const fn paused_at_fixed_tick(&self) -> u64 {
        self.paused_at_fixed_tick
    }

    /// Returns `true` once per pause entry so the render-side clean-frame capture runs once.
    #[inline]
    pub const fn is_capture_pending(&self) -> bool {
        self.capture_pending
    }

    /// Marks the clean-frame capture for the current pause as completed.
    #[inline]
    pub fn clear_capture_pending(&mut self) {
        self.capture_pending = false;
    }

    /// Requests a fresh clean-frame capture while paused.
    #[inline]
    pub fn request_capture(&mut self) {
        if self.paused {
            self.capture_pending = true;
        }
    }

    /// Enters debugger pause and freezes `time` (`Time::set_paused(true)`).
    pub fn pause(&mut self, time: Option<&mut Time>) {
        if self.paused {
            return;
        }
        let (was_paused, frame, tick) = match time {
            Some(t) => {
                let was = t.is_paused();
                let fc = t.frame_count();
                let ft = t.fixed_tick_count();
                t.set_paused(true);
                (was, fc, ft)
            }
            None => (false, 0, 0),
        };
        self.paused = true;
        self.pause_epoch = self.pause_epoch.wrapping_add(1).max(1);
        self.time_was_paused_before_debug = was_paused;
        self.paused_at_frame = frame;
        self.paused_at_fixed_tick = tick;
        self.capture_pending = true;
    }

    /// Leaves debugger pause, keeping `time` paused if `window_occluded` is `true` or if `time`
    /// was already paused before [`Self::pause`] was called.
    pub fn resume(&mut self, time: Option<&mut Time>, window_occluded: bool) {
        if !self.paused {
            return;
        }
        self.paused = false;
        self.capture_pending = false;
        let keep_paused = window_occluded || self.time_was_paused_before_debug;
        self.time_was_paused_before_debug = false;
        if let Some(t) = time {
            t.set_paused(keep_paused);
        }
    }

    /// Toggles debugger pause and returns the new `is_paused()` value.
    pub fn toggle(&mut self, time: Option<&mut Time>, window_occluded: bool) -> bool {
        if self.paused {
            self.resume(time, window_occluded);
        } else {
            self.pause(time);
        }
        self.paused
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_and_resume_preserve_occlusion_and_prior_pause_state() {
        let mut time = Time::new(60.0);
        let mut dp = DebugPause::new();
        assert!(!dp.is_paused());
        assert!(!time.is_paused());

        assert!(dp.toggle(Some(&mut time), false));
        assert!(dp.is_paused());
        assert!(dp.is_capture_pending());
        assert!(time.is_paused());
        dp.clear_capture_pending();
        assert!(!dp.is_capture_pending());

        // Resuming while window is occluded keeps Time paused.
        dp.resume(Some(&mut time), true);
        assert!(!dp.is_paused());
        assert!(time.is_paused());

        // Unocclude Time, then test prior game pause preservation.
        time.set_paused(true);
        dp.pause(Some(&mut time));
        assert!(dp.is_paused());
        dp.resume(Some(&mut time), false);
        assert!(time.is_paused(), "prior game pause must be preserved");
    }
}
