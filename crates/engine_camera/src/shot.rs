//! Shot stack entries and move evaluation.

use glam::Vec2;
use serde::{Deserialize, Serialize};

use crate::command::{Shot, ShotMove, ShotReduced};
use crate::input::CameraMotionPrefs;
use crate::num::{SpringCoeffs, spring_step};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Phase {
    /// Pushed under the top shot; not shown yet.
    Pending,
    Entering,
    Holding,
    Exiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct ShotState {
    pub shot: Shot,
    pub phase: Phase,
    pub from: Vec2,
    pub pos: Vec2,
    pub vel: Vec2,
    pub elapsed: u32,
    pub last_target: Vec2,
    pub push_seq: u32,
    pub zoomed: bool,
}

/// The move actually used: reduced-motion `Cut` shots enter and exit by cut.
pub(crate) fn reduce(m: ShotMove, reduced: ShotReduced, prefs: &CameraMotionPrefs) -> ShotMove {
    if !prefs.sweeps && reduced == ShotReduced::Cut {
        ShotMove::Cut
    } else {
        m
    }
}

/// Result of advancing a move by one tick.
pub(crate) enum MoveStep {
    /// Still moving; the position for this tick.
    Moving(Vec2),
    /// Arrived (position == destination) at the end of an ease or a settled spring, so the
    /// camera reached the destination through the positions in between.
    Done,
    /// Arrived at once with nothing in between (position == destination): a `Cut` move, a
    /// spring whose `omega` is not finite or not positive (documented to move by cut), or a
    /// destination or state that stopped being finite. The rig treats it as a cut, so an
    /// interpolated frame never pans across the jump.
    Jumped,
}

/// Whether the resolved move `m` arrives at once: a `Cut`, or a spring whose `omega` is not
/// finite or not positive. (A move whose destination or state is not finite also arrives at
/// once; that depends on the positions, so it is not decided here.)
pub(crate) fn moves_by_cut(m: ShotMove) -> bool {
    match m {
        ShotMove::Cut => true,
        ShotMove::Spring { omega } => !(omega.is_finite() && omega > 0.0),
        ShotMove::Ease { .. } => false,
    }
}

impl ShotState {
    /// Advances `self.pos` along `m` toward `dest` by one tick (`from`, `elapsed`, `vel` state).
    /// A non-finite destination or state (an overflow) completes the move at once, so no shot
    /// is ever stuck moving toward NaN.
    pub fn advance(&mut self, m: ShotMove, dest: Vec2, h: f32, eps: f32) -> MoveStep {
        if !(dest.is_finite() && self.pos.is_finite() && self.from.is_finite()) {
            self.pos = dest;
            self.vel = Vec2::ZERO;
            return MoveStep::Jumped;
        }
        match m {
            ShotMove::Ease { ticks, curve } => {
                self.elapsed = self.elapsed.saturating_add(1);
                if self.elapsed >= u32::from(ticks) {
                    self.pos = dest;
                    return MoveStep::Done;
                }
                let t = self.elapsed as f32 / f32::from(ticks);
                let k = curve.eval(t);
                self.pos = self.from + (dest - self.from) * k;
                MoveStep::Moving(self.pos)
            }
            ShotMove::Spring { omega } if !moves_by_cut(m) => {
                let c = SpringCoeffs::new(omega, h);
                let (x, vx) = spring_step(self.pos.x, self.vel.x, dest.x, &c);
                let (y, vy) = spring_step(self.pos.y, self.vel.y, dest.y, &c);
                self.pos = Vec2::new(x, y);
                self.vel = Vec2::new(vx, vy);
                let settled = (x - dest.x).abs() < eps
                    && (y - dest.y).abs() < eps
                    && (vx * h).abs() < eps
                    && (vy * h).abs() < eps;
                if settled {
                    self.pos = dest;
                    self.vel = Vec2::ZERO;
                    MoveStep::Done
                } else {
                    MoveStep::Moving(self.pos)
                }
            }
            // A cut, or a spring whose `omega` is not finite or not positive.
            ShotMove::Cut | ShotMove::Spring { .. } => {
                self.pos = dest;
                MoveStep::Jumped
            }
        }
    }
}
