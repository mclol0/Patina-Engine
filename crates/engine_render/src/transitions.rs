//! Screen transitions run in scene texels before compositing. UI stays legible during a cut.

use engine_core::{Color, web_time::Instant};
use std::time::Duration;

/// User-defined transition shapes are registered on the renderer's post registry.
#[derive(Debug, Clone, PartialEq)]
pub enum TransitionKind {
    Fade,
    Wipe,
    Mosaic { block_px: u32 },
    Flash,
    Custom(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionDirection {
    Cover,
    Reveal,
}

#[derive(Debug, Clone)]
pub struct ScreenTransition {
    pub(crate) kind: TransitionKind,
    pub(crate) color: Color,
    pub(crate) id: u64,
    direction: TransitionDirection,
    elapsed: Duration,
    duration: Duration,
}

impl ScreenTransition {
    /// Insert as a simulation resource. A completed cover holds until removed or replaced.
    /// A flash always starts covered and decays once.
    pub fn new(
        kind: TransitionKind,
        color: Color,
        direction: TransitionDirection,
        duration: Duration,
    ) -> Self {
        Self {
            kind,
            color,
            id: crate::post::next_generation(),
            direction,
            elapsed: Duration::ZERO,
            duration,
        }
    }

    pub fn advance(&mut self, delta: Duration) {
        self.elapsed = self.elapsed.saturating_add(delta).min(self.duration);
    }
    pub fn finished(&self) -> bool {
        self.elapsed >= self.duration
    }
    pub fn coverage(&self) -> f32 {
        let t = if self.finished() {
            1.0
        } else {
            (self.elapsed.as_secs_f64() / self.duration.as_secs_f64()) as f32
        };
        if self.kind == TransitionKind::Flash || self.direction == TransitionDirection::Reveal {
            1.0 - t
        } else {
            t
        }
    }
}

/// One limiter per renderer across all cameras, render-target changes, and flash requests.
/// At least 333,333,334 ns between onsets permits at most three in any rolling second.
#[derive(Default)]
pub(crate) struct FlashLimiter {
    last: Option<Instant>,
    request: Option<(u64, bool)>,
}
impl FlashLimiter {
    pub fn allow(&mut self, id: u64, now: Instant, enabled: bool) -> bool {
        if let Some((previous, accepted)) = self.request
            && previous == id
        {
            let allow = accepted && enabled;
            self.request = Some((id, allow));
            return allow;
        }
        let allow = enabled
            && self.last.is_none_or(|last| {
                now.saturating_duration_since(last) >= Duration::from_nanos(333_333_334)
            });
        if allow {
            self.last = Some(now);
        }
        self.request = Some((id, allow));
        allow
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flash_onsets_observe_sliding_window_even_when_requests_are_replaced() {
        let mut gate = FlashLimiter::default();
        let start = Instant::now();
        let mut accepted = Vec::new();
        for i in 0..2500 {
            let now = start + Duration::from_millis(i);
            if gate.allow(i, now, true) {
                accepted.push(i);
                assert!(gate.allow(i, now, true));
            }
        }
        assert_eq!(accepted[0..4], [0, 334, 668, 1002]);
        for span in accepted.windows(4) {
            assert!(span[3] - span[0] > 1000);
        }
        assert!(!gate.allow(3000, start + Duration::from_secs(3), false));
        assert!(!gate.allow(3000, start + Duration::from_secs(4), true));
    }

    #[test]
    fn transition_endpoints_and_zero_duration_cuts() {
        let mut cover = ScreenTransition::new(
            TransitionKind::Wipe,
            Color::BLACK,
            TransitionDirection::Cover,
            Duration::from_secs(2),
        );
        assert_eq!(cover.coverage(), 0.0);
        cover.advance(Duration::from_secs(1));
        assert_eq!(cover.coverage(), 0.5);
        cover.advance(Duration::MAX);
        assert_eq!(cover.coverage(), 1.0);
        let reveal = ScreenTransition::new(
            TransitionKind::Flash,
            Color::WHITE,
            TransitionDirection::Cover,
            Duration::ZERO,
        );
        assert_eq!(reveal.coverage(), 0.0);
    }
}
