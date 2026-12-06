//! Per-frame UI input, spatial focus navigation and touch hit-target sizing.

use glam::{IVec2, UVec2};

use crate::geometry::IRect;
use crate::node::UiId;

/// A focus navigation direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NavDirection {
    /// Towards smaller y.
    Up,
    /// Towards larger y.
    Down,
    /// Towards smaller x.
    Left,
    /// Towards larger x.
    Right,
}

impl NavDirection {
    /// Unit vector of the direction (+Y down).
    pub fn vector(self) -> IVec2 {
        match self {
            Self::Up => IVec2::new(0, -1),
            Self::Down => IVec2::new(0, 1),
            Self::Left => IVec2::new(-1, 0),
            Self::Right => IVec2::new(1, 0),
        }
    }
}

/// The kind of pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PointerKind {
    /// A mouse (hover exists; exact hit-testing).
    #[default]
    Mouse,
    /// A finger (no hover; small widgets get enlarged hit targets).
    Touch,
}

/// Pointer state for one frame, in UI pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PointerInput {
    /// Position in UI pixels.
    pub position: IVec2,
    /// Mouse or touch.
    pub kind: PointerKind,
    /// Button / finger is down at the end of this frame.
    ///
    /// Hand-built inputs for a press that stays held (`just_pressed && !just_released`) must set
    /// `down = true` (whereas a press-and-release click in one frame sets `just_pressed = true`,
    /// `just_released = true`, `down = false`); when `!down && !just_released`,
    /// [`crate::UiTree::update`] treats any pending press or touch scroll drag as cancelled.
    pub down: bool,
    /// Went down this frame.
    pub just_pressed: bool,
    /// Went up this frame.
    pub just_released: bool,
    /// Moved this frame.
    pub moved: bool,
}

/// Everything the UI reacts to in one frame. `UiPlugin` builds it from `engine_input`'s
/// `ActionMap` / `InputState` and the platform's raw pointer events; tests and custom loops
/// can fill it directly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UiInput {
    /// A navigation step (key / d-pad press or auto-repeat).
    pub nav: Option<NavDirection>,
    /// Confirm was pressed.
    pub confirm: bool,
    /// Cancel was pressed.
    pub cancel: bool,
    /// Pointer state, when a pointer is present.
    pub pointer: Option<PointerInput>,
    /// Wheel steps this frame (+Y = content moves up, i.e. scroll down).
    pub scroll: IVec2,
}

/// Minimum touch hit-target length in UI pixels (request #20):
/// `max(design_px, ceil(css_px × device_pixel_ratio / ui_scale))`.
///
/// `css_px` is the platform rule (44 CSS px on iOS / the web), `device_pixel_ratio` converts it
/// to physical pixels and the UI scale converts those to UI pixels.
pub fn touch_target_size(
    design_px: u32,
    css_px: f32,
    device_pixel_ratio: f64,
    ui_scale: u32,
) -> u32 {
    let scale = f64::from(ui_scale.max(1));
    let dpr = if device_pixel_ratio.is_finite() && device_pixel_ratio > 0.0 {
        device_pixel_ratio
    } else {
        1.0
    };
    let css = if css_px.is_finite() {
        f64::from(css_px.max(0.0))
    } else {
        0.0
    };
    let needed = (css * dpr / scale).ceil() as u32;
    design_px.max(needed)
}

/// The touch hit rectangle of a widget: `rect` grown around its centre to at least
/// [`touch_target_size`] on each axis. The art is not enlarged, only the hit area.
pub fn touch_hit_rect(rect: IRect, css_px: f32, device_pixel_ratio: f64, ui_scale: u32) -> IRect {
    let min = UVec2::new(
        touch_target_size(rect.size.x, css_px, device_pixel_ratio, ui_scale),
        touch_target_size(rect.size.y, css_px, device_pixel_ratio, ui_scale),
    );
    rect.grow_to_at_least(min)
}

fn axis_overlap(a0: i32, a1: i32, b0: i32, b1: i32) -> bool {
    a0 < b1 && b0 < a1
}

/// Picks the best focus target from `from` towards `direction` among `candidates`.
///
/// A candidate qualifies when its centre lies strictly beyond `from`'s centre along the
/// direction. Candidates that overlap `from` on the cross axis are preferred; then the score
/// `distance along the direction + 2 × cross-axis distance between centres` decides; ties go
/// to the earlier candidate (tree order).
pub fn spatial_neighbor(
    from: IRect,
    direction: NavDirection,
    candidates: &[(UiId, IRect)],
) -> Option<UiId> {
    let fc = from.center2();
    let d = direction.vector();
    let mut best: Option<((bool, i64), UiId)> = None;
    for (id, rect) in candidates {
        let delta = rect.center2() - fc;
        let primary = i64::from(delta.dot(d));
        if primary <= 0 {
            continue;
        }
        let horizontal = d.x != 0;
        let secondary = i64::from(if horizontal { delta.y } else { delta.x }).abs();
        let overlap = if horizontal {
            axis_overlap(from.min.y, from.max().y, rect.min.y, rect.max().y)
        } else {
            axis_overlap(from.min.x, from.max().x, rect.min.x, rect.max().x)
        };
        let key = (!overlap, primary + 2 * secondary);
        if best.is_none_or(|(b, _)| key < b) {
            best = Some((key, *id));
        }
    }
    best.map(|(_, id)| id)
}

/// Wrap-around target: the candidate farthest in the opposite direction that overlaps `from`
/// on the cross axis (for example the first button of a row when pressing Right on the last).
pub fn wrap_neighbor(
    from: IRect,
    direction: NavDirection,
    candidates: &[(UiId, IRect)],
) -> Option<UiId> {
    let fc = from.center2();
    let d = direction.vector();
    let horizontal = d.x != 0;
    candidates
        .iter()
        .filter(|(_, rect)| {
            let overlap = if horizontal {
                axis_overlap(from.min.y, from.max().y, rect.min.y, rect.max().y)
            } else {
                axis_overlap(from.min.x, from.max().x, rect.min.x, rect.max().x)
            };
            overlap && (rect.center2() - fc).dot(d) < 0
        })
        .min_by_key(|(_, rect)| (rect.center2() - fc).dot(d))
        .map(|(id, _)| *id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(i: u32) -> UiId {
        UiId {
            index: i,
            generation: 0,
        }
    }

    #[test]
    fn touch_targets_follow_the_css_rule() {
        // 44 CSS px at DPR 3 with UI scale 3 -> 44 UI px.
        assert_eq!(touch_target_size(20, 44.0, 3.0, 3), 44);
        // 44 CSS px at DPR 2.625 (many Android phones), UI scale 4 -> ceil(28.875) = 29.
        assert_eq!(touch_target_size(16, 44.0, 2.625, 4), 29);
        // The design size wins when larger.
        assert_eq!(touch_target_size(50, 44.0, 1.0, 2), 50);
        // Desktop 1.25 DPR, scale 2: ceil(27.5) = 28.
        assert_eq!(touch_target_size(10, 44.0, 1.25, 2), 28);
        assert_eq!(touch_target_size(10, 44.0, f64::NAN, 0), 44);
        let hit = touch_hit_rect(IRect::new(100, 50, 16, 12), 44.0, 2.0, 4);
        assert_eq!(hit, IRect::new(97, 45, 22, 22));
    }

    #[test]
    fn spatial_navigation_prefers_aligned_and_near() {
        // A 3x2 grid of 10x10 cells with 2 px gaps, plus a wide button below.
        let cell = |c: i32, r: i32| IRect::new(c * 12, r * 12, 10, 10);
        let candidates: Vec<(UiId, IRect)> = vec![
            (id(0), cell(0, 0)),
            (id(1), cell(1, 0)),
            (id(2), cell(2, 0)),
            (id(3), cell(0, 1)),
            (id(4), cell(1, 1)),
            (id(5), cell(2, 1)),
            (id(6), IRect::new(0, 30, 34, 10)),
        ];
        let from = cell(1, 0);
        assert_eq!(
            spatial_neighbor(from, NavDirection::Right, &candidates),
            Some(id(2))
        );
        assert_eq!(
            spatial_neighbor(from, NavDirection::Left, &candidates),
            Some(id(0))
        );
        assert_eq!(
            spatial_neighbor(from, NavDirection::Down, &candidates),
            Some(id(4))
        );
        assert_eq!(spatial_neighbor(from, NavDirection::Up, &candidates), None);
        assert_eq!(
            spatial_neighbor(cell(2, 1), NavDirection::Down, &candidates),
            Some(id(6))
        );
        assert_eq!(
            spatial_neighbor(IRect::new(0, 30, 34, 10), NavDirection::Up, &candidates),
            Some(id(4))
        );
        // Wrap: Right on the last of a row goes to the first.
        assert_eq!(
            wrap_neighbor(cell(2, 0), NavDirection::Right, &candidates),
            Some(id(0))
        );
        assert_eq!(
            wrap_neighbor(cell(0, 0), NavDirection::Up, &candidates),
            Some(id(6))
        );
    }
}
