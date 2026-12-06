//! Integer composite-scale zoom maths (C2 A): allowed scales `S'` are multiples of the render
//! density `D` with `S < S' <= S · max_ratio`, so every zoomed frame has the exact texel
//! upscale `S'/D`. Pure functions; the renderer's zoom render path consumes them through
//! `engine_render::ViewportLayout::zoom_scales` and `ViewportLayout::zoomed`.

use serde::{Deserialize, Serialize};

use crate::command::ZoomStop;
use crate::input::ViewInfo;

/// `D · (S/D + steps)`, or `None` on overflow.
pub fn zoomed_scale(scale: u32, density: u32, steps: u32) -> Option<u32> {
    let d = density.max(1);
    (scale.max(1) / d).checked_add(steps)?.checked_mul(d)
}

/// Iterator over the allowed zoomed scales `S'`, ascending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZoomScales {
    scale: u32,
    density: u32,
    limit: u32,
    next_step: u32,
}

impl Iterator for ZoomScales {
    type Item = u32;

    fn next(&mut self) -> Option<u32> {
        let s2 = zoomed_scale(self.scale, self.density, self.next_step)?;
        if s2 > self.limit {
            return None;
        }
        self.next_step += 1;
        Some(s2)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = usize::try_from(self.remaining()).unwrap_or(usize::MAX);
        (n, Some(n))
    }

    /// Arithmetic: no iteration, so a huge `scale` costs nothing.
    fn count(self) -> usize {
        usize::try_from(self.remaining()).unwrap_or(usize::MAX)
    }
}

impl ZoomScales {
    /// An iterator that yields nothing.
    pub fn empty() -> Self {
        Self {
            scale: 1,
            density: 1,
            limit: 0,
            next_step: 1,
        }
    }

    /// Number of scales still to come, computed without iterating. The yielded scales are
    /// `D · (S/D + k)` for `k = next_step, next_step + 1, …` while `<= limit`, so the last `k`
    /// is `floor(limit / D) − S/D` (none when that is below `next_step`). A product above
    /// `u32::MAX` is also above `limit`, so overflow ends the sequence at the same place.
    fn remaining(&self) -> u32 {
        let last = (self.limit / self.density).saturating_sub(self.scale / self.density);
        last.saturating_sub(self.next_step.saturating_sub(1))
    }
}

/// The allowed `S'` for composite scale `scale` and density `density`: `D·(S/D + 1)`,
/// `D·(S/D + 2)`, … while `<= floor(S · max_ratio + 0.001)` (`max_ratio` clamped to `[1, 8]`,
/// non-finite → 1). The `0.001` absorbs `f32` representation error.
pub fn allowed_zoom_scales(scale: u32, density: u32, max_ratio: f32) -> ZoomScales {
    let s = scale.max(1);
    let r = if max_ratio.is_finite() {
        max_ratio.clamp(1.0, 8.0)
    } else {
        1.0
    };
    let limit = (s as f32 * r + 1.0e-3).floor() as u32;
    ZoomScales {
        scale: s,
        density: density.max(1),
        limit,
        next_step: 1,
    }
}

/// Number of allowed zoom steps for `view` (0 on the fractional fallback). Computed
/// arithmetically (the rig calls it every step), so it costs the same for any `view.scale`.
pub fn zoom_step_count(view: &ViewInfo, max_ratio: f32) -> u32 {
    if view.fractional {
        return 0;
    }
    allowed_zoom_scales(view.scale, view.scene_density, max_ratio).remaining()
}

/// How a zoom request resolved against the current layout.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ZoomResolution {
    /// The request.
    pub stop: ZoomStop,
    /// Resolved step index (0 = unzoomed).
    pub steps: u32,
    /// Realised composite scale `S'` (`S` when `steps` is 0).
    pub scale: u32,
    /// The layout allows no step (fractional fallback or no multiple of `D` in range).
    pub skipped: bool,
}

/// Resolves `stop` against `view`:
/// - `Ratio(r)`: the allowed `S'` nearest `S · r`, ties to the smaller; `r <= 1` gives step 0;
/// - `Steps(n)`: `min(n, count)`.
///
/// Skipped (step 0) when the layout allows no step.
pub fn resolve_zoom(view: &ViewInfo, max_ratio: f32, stop: ZoomStop) -> ZoomResolution {
    let s = view.scale.max(1);
    let d = view.scene_density.max(1);
    let count = zoom_step_count(view, max_ratio);
    let unzoomed = |skipped| ZoomResolution {
        stop,
        steps: 0,
        scale: s,
        skipped,
    };
    if count == 0 {
        return unzoomed(true);
    }
    let steps = match stop {
        ZoomStop::Steps(n) => u32::from(n).min(count),
        ZoomStop::Ratio(r) => {
            if !r.is_finite() || r <= 1.0 {
                0
            } else {
                let want = s as f32 * r;
                let mut best = (0u32, f32::INFINITY);
                for (i, s2) in allowed_zoom_scales(s, d, max_ratio).enumerate() {
                    let err = (s2 as f32 - want).abs();
                    if err < best.1 {
                        best = (i as u32 + 1, err);
                    }
                }
                best.0
            }
        }
    };
    if steps == 0 {
        return unzoomed(false);
    }
    ZoomResolution {
        stop,
        steps,
        scale: zoomed_scale(s, d, steps).unwrap_or(s),
        skipped: false,
    }
}
