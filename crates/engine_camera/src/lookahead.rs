//! Velocity lookahead (lead): engagement, gap hold, slew-limited spring, stop policies.

use glam::{IVec2, Vec2};
use serde::{Deserialize, Serialize};

use crate::config::{Engage, LookaheadConfig, StopPolicy};
use crate::num::{SpringCoeffs, clamp_f, spring_step};

/// Per-tick inputs of the lead stage.
pub(crate) struct LeadInput {
    pub tick: u64,
    /// Raw velocity (hint or per-tick focus delta), px/tick.
    pub v_raw: Vec2,
    /// The primary target reported a step start this tick.
    pub step_started: bool,
    /// Last tick the focus moved, before this tick.
    pub prev_motion: Option<u64>,
    /// Rest quantum in world px (a residual lead below half of it, and no larger than the slew
    /// limit, snaps to 0).
    pub rest_quantum: f32,
}

/// Lead state.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub(crate) struct LeadState {
    pub l: Vec2,
    pub lv: Vec2,
    pub l_target: Vec2,
    pub chain: u8,
    pub last_dir: IVec2,
    pub held_v: Vec2,
    pub held_v_tick: Option<u64>,
    pub speed_ticks: u16,
    pub engaged: bool,
    pub stop_tick: Option<u64>,
}

/// One linear release step of a lead axis toward zero by `max_slew`: `(lead, velocity px/s)`.
/// A lead of at most `max_slew` reaches zero in this step, so the release ends exactly at zero
/// and never moves by more than `max_slew` per tick. (There is no separate snap under half a
/// rest quantum here: with a slew limit below half the quantum it would jump by more.)
fn linear_axis(l: f32, max_slew: f32, h: f32) -> (f32, f32) {
    let l1 = if l.abs() <= max_slew {
        0.0
    } else if l > 0.0 {
        l - max_slew
    } else {
        l + max_slew
    };
    (l1, (l1 - l) / h)
}

fn sign_i(v: f32) -> i32 {
    if v.abs() < 1.0e-6 {
        0
    } else if v > 0.0 {
        1
    } else {
        -1
    }
}

impl LeadState {
    /// Clears every time-based field (used when ticks go backwards).
    pub fn reset_timing(&mut self) {
        self.chain = 0;
        self.held_v_tick = None;
        self.speed_ticks = 0;
        self.engaged = false;
        self.stop_tick = None;
    }

    /// One lead step.
    pub fn step(&mut self, cfg: &LookaheadConfig, c: &SpringCoeffs, inp: &LeadInput) {
        let tick = inp.tick;
        // 1. Gap hold.
        let v_eff = if inp.v_raw != Vec2::ZERO {
            self.held_v = inp.v_raw;
            self.held_v_tick = Some(tick);
            inp.v_raw
        } else if self
            .held_v_tick
            .is_some_and(|t| tick.saturating_sub(t) <= u64::from(cfg.gap_hold_ticks))
        {
            self.held_v
        } else {
            Vec2::ZERO
        };
        // 2. Direction.
        let dir = IVec2::new(sign_i(v_eff.x), sign_i(v_eff.y));
        let moving = dir != IVec2::ZERO;
        // 3. Engagement.
        match cfg.engage {
            Engage::Steps {
                count,
                window_ticks,
            } => {
                if inp.step_started && moving {
                    let chained = dir == self.last_dir
                        && inp
                            .prev_motion
                            .is_some_and(|t| tick.saturating_sub(t) <= u64::from(window_ticks));
                    self.chain = if chained {
                        self.chain.saturating_add(1)
                    } else {
                        1
                    };
                    self.last_dir = dir;
                }
                if !moving {
                    self.chain = 0;
                }
                self.engaged = self.chain >= count.max(1);
            }
            Engage::Speed { min, ticks } => {
                self.speed_ticks = if moving && v_eff.length() >= min {
                    self.speed_ticks.saturating_add(1)
                } else {
                    0
                };
                self.engaged = self.speed_ticks > 0 && self.speed_ticks >= ticks;
            }
        }
        // 4. Reversal against the current lead.
        let lsign = IVec2::new(sign_i(self.l.x), sign_i(self.l.y));
        let reversal = (dir.x != 0 && lsign.x != 0 && dir.x != lsign.x)
            || (dir.y != 0 && lsign.y != 0 && dir.y != lsign.y);
        // 5. Lead target. A release (an unengaged lead going back to zero) is linear at
        // `max_slew` under `Hold` and the slew-capped spring ease under `Release`.
        let mut frozen = false;
        let linear_release = matches!(cfg.stop, StopPolicy::Hold { .. }) && !self.engaged;
        let target = if self.engaged {
            self.stop_tick = None;
            let raw = v_eff * cfg.lead_ticks;
            Vec2::new(
                clamp_f(raw.x, -cfg.max_lead.x, cfg.max_lead.x),
                clamp_f(raw.y, -cfg.max_lead.y, cfg.max_lead.y),
            )
        } else if reversal {
            self.stop_tick = None;
            Vec2::ZERO
        } else if !moving {
            let stopped_at = *self.stop_tick.get_or_insert(tick);
            let wait = match cfg.stop {
                StopPolicy::Hold {
                    release_after_ticks,
                } => release_after_ticks,
                StopPolicy::Release { delay_ticks } => delay_ticks,
            };
            if tick.saturating_sub(stopped_at) < u64::from(wait) {
                frozen = true;
                self.l
            } else {
                Vec2::ZERO
            }
        } else {
            self.stop_tick = None;
            Vec2::ZERO
        };
        // 6. Spring and slew (or the linear release).
        let half = inp.rest_quantum * 0.5;
        if frozen {
            self.lv = Vec2::ZERO;
        } else if linear_release {
            // Ends exactly at zero and never steps by more than the slew limit.
            let (lx, vx) = linear_axis(self.l.x, cfg.max_slew, c.h);
            let (ly, vy) = linear_axis(self.l.y, cfg.max_slew, c.h);
            self.l = Vec2::new(lx, ly);
            self.lv = Vec2::new(vx, vy);
            self.l_target = target;
            return;
        } else {
            let (lx, vx) = self.axis_step(self.l.x, self.lv.x, target.x, cfg.max_slew, c);
            let (ly, vy) = self.axis_step(self.l.y, self.lv.y, target.y, cfg.max_slew, c);
            self.l = Vec2::new(lx, ly);
            self.lv = Vec2::new(vx, vy);
        }
        // 7. Snap to zero: a residual lead under half a rest quantum, and no larger than the
        // slew limit, becomes exactly zero. The snap itself never moves by more than
        // `max_slew`; it adds to this tick's spring step, which is also at most `max_slew`.
        let snaps = |l: f32| l.abs() < half && l.abs() <= cfg.max_slew;
        if target.x == 0.0 && snaps(self.l.x) {
            self.l.x = 0.0;
            self.lv.x = 0.0;
        }
        if target.y == 0.0 && snaps(self.l.y) {
            self.l.y = 0.0;
            self.lv.y = 0.0;
        }
        self.l_target = target;
    }

    fn axis_step(
        &self,
        l: f32,
        lv: f32,
        target: f32,
        max_slew: f32,
        c: &SpringCoeffs,
    ) -> (f32, f32) {
        let (l1, mut lv1) = spring_step(l, lv, target, c);
        let mut d = l1 - l;
        if d.abs() > max_slew {
            d = if d > 0.0 { max_slew } else { -max_slew };
            lv1 = d / c.h;
        }
        (l + d, lv1)
    }
}
