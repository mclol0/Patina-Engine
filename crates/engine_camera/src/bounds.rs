//! Bounds: rect state with blends, clamp limits from the view's exact half extents, the finite
//! soft band, and the quantized clamp per extents rule.

use glam::Vec2;
use serde::{Deserialize, Serialize};

use crate::config::BoundsExtents;
use crate::input::ViewInfo;
use crate::num::{clamp_f, grid_ceil, grid_floor, grid_round};

/// A bounds rect `(min, max)`.
pub(crate) type Rect = (Vec2, Vec2);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct BlendState {
    pub from: Rect,
    pub to: Rect,
    pub ticks: u16,
    pub elapsed: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub(crate) struct BoundsState {
    pub rect: Option<Rect>,
    pub blend: Option<BlendState>,
}

impl BoundsState {
    /// Advances a running blend by one tick.
    pub fn advance(&mut self) {
        let Some(b) = &mut self.blend else {
            return;
        };
        b.elapsed = b.elapsed.saturating_add(1);
        if b.elapsed >= b.ticks {
            self.rect = Some(b.to);
            self.blend = None;
            return;
        }
        let t = f32::from(b.elapsed) / f32::from(b.ticks);
        let lerp = |a: Vec2, c: Vec2| a + (c - a) * t;
        self.rect = Some((lerp(b.from.0, b.to.0), lerp(b.from.1, b.to.1)));
    }
}

/// Clamp limits of the allowed centre range for one view and rect.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct Limits {
    pub min: Vec2,
    pub max: Vec2,
    /// `min + h_lo` (unrounded).
    pub lo: Vec2,
    /// `max − h_hi` (unrounded).
    pub hi: Vec2,
    /// Per axis: the level is smaller than the view (the camera centres).
    pub small: [bool; 2],
    pub extents: BoundsExtents,
}

impl Limits {
    pub fn compute(rect: Rect, view: &ViewInfo, extents: BoundsExtents) -> Self {
        let (min, max) = rect;
        let (h_lo, h_hi) = view.half_extents(extents);
        let lo = Vec2::new(min.x + h_lo.x, min.y + h_lo.y);
        let hi = Vec2::new(max.x - h_hi.x, max.y - h_hi.y);
        let w = view.world_size();
        let small = match extents {
            BoundsExtents::Exact => [lo.x > hi.x, lo.y > hi.y],
            BoundsExtents::Symmetric => [max.x - min.x <= w.x, max.y - min.y <= w.y],
        };
        Self {
            min,
            max,
            lo,
            hi,
            small,
            extents,
        }
    }

    pub fn axis(&self, a: usize) -> AxisLimits {
        AxisLimits {
            min: self.min[a],
            max: self.max[a],
            lo: self.lo[a],
            hi: self.hi[a],
            small: self.small[a],
            extents: self.extents,
        }
    }
}

/// One axis of [`Limits`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct AxisLimits {
    pub min: f32,
    pub max: f32,
    pub lo: f32,
    pub hi: f32,
    pub small: bool,
    pub extents: BoundsExtents,
}

impl AxisLimits {
    /// Centre used when the level is smaller than the view.
    pub fn centre(&self) -> f32 {
        match self.extents {
            BoundsExtents::Exact => (self.lo + self.hi) * 0.5,
            BoundsExtents::Symmetric => (self.min + self.max) * 0.5,
        }
    }

    /// The soft band width actually used on this axis: `b`, but at most half the travel
    /// `(hi − lo) / 2`, so the lower and upper bands never overlap. Overlapping bands would
    /// make the output step backwards while the target moves forwards on a level only a little
    /// wider than the view.
    pub fn effective_band(&self, b: f32) -> f32 {
        b.min((self.hi - self.lo) * 0.5)
    }

    /// Unquantized clamp into `[lo − band, hi + band]` with the effective band (or the centre
    /// on a small level).
    pub fn clamp_state(&self, v: f32, band: f32) -> f32 {
        if self.small {
            self.centre()
        } else {
            let b = self.effective_band(band);
            clamp_f(v, self.lo - b, self.hi + b)
        }
    }

    /// The finite soft band of width `b` (limited to [`effective_band`](Self::effective_band)):
    /// C¹ at the band start, slope 0 at the edge, reaching the edge exactly once `u >= 2`.
    /// Monotonic non-decreasing in `p` for every travel.
    pub fn band(&self, p: f32, b: f32) -> f32 {
        if self.small {
            return p;
        }
        let b = self.effective_band(b);
        if b <= 0.0 {
            return p;
        }
        let uh = (p - (self.hi - b)) / b;
        if uh >= 2.0 {
            return self.hi;
        }
        if uh > 0.0 {
            return self.hi - b + b * (uh - uh * uh * 0.25);
        }
        let ul = ((self.lo + b) - p) / b;
        if ul >= 2.0 {
            return self.lo;
        }
        if ul > 0.0 {
            return self.lo + b - b * (ul - ul * ul * 0.25);
        }
        p
    }

    /// Quantized clamp of `p` on grid `g`. Returns `(centre, room_zero)`; `room_zero` marks an
    /// axis where the clamp cannot keep the view inside (the step centre has zero room on both
    /// sides, so shake uses `±overrun_px`; axes whose step centre has room on at least one side
    /// mirror at a zero-room wall, clamp to room, or drop to `0` if an interpolated swept span
    /// touches both walls).
    pub fn quantize(&self, p: f32, g: f32) -> (f32, bool) {
        match self.extents {
            BoundsExtents::Exact => {
                let lo = grid_ceil(self.lo, g);
                let hi = grid_floor(self.hi, g);
                if self.small || lo > hi {
                    (grid_round((self.lo + self.hi) * 0.5, g), true)
                } else {
                    (clamp_f(grid_round(p, g), lo, hi), false)
                }
            }
            BoundsExtents::Symmetric => {
                if self.small {
                    (grid_round((self.min + self.max) * 0.5, g), true)
                } else {
                    (grid_round(clamp_f(p, self.lo, self.hi), g), false)
                }
            }
        }
    }

    /// Clamp of an already-snapped centre (target-phase path) on grid `g`.
    pub fn clamp_snapped(&self, c: f32, g: f32) -> (f32, bool) {
        match self.extents {
            BoundsExtents::Exact => {
                let lo = grid_ceil(self.lo, g);
                let hi = grid_floor(self.hi, g);
                if self.small || lo > hi {
                    (grid_round((self.lo + self.hi) * 0.5, g), true)
                } else {
                    (clamp_f(c, lo, hi), false)
                }
            }
            BoundsExtents::Symmetric => self.quantize(c, g),
        }
    }
}
