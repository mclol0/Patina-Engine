//! Contact (sky) occlusion ellipses (reference `footprint_parts`, `_contact`, `_contact_spec`,
//! `contact_mask`; ADR-0007 §6).
//!
//! A proxy object's contact ellipse spans the x-extent of its ground-touching casting parts plus
//! a pad; a flat object (no proxy) uses its sprite's opaque width. The ellipse rows are Pillow's
//! filled ellipse ([`crate::shadow::pillow_ellipse_rows`], the T-135 contact shape).

use super::IRect;
use crate::lighting::proxy::{PartShape, ProxyPart};
use crate::look::ShadowSettings;

/// Integer contact geometry: pad added to the width (half on each side), ellipse height, and the
/// top's offset from the foot line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContactGeometry {
    pub pad: i32,
    pub height: u32,
    pub offset_y: i32,
}

impl ContactGeometry {
    /// The reference values (pad 8, height 10, offset −6), which are `ShadowSettings`'
    /// defaults.
    pub const REFERENCE: Self = Self {
        pad: 8,
        height: 10,
        offset_y: -6,
    };

    /// From `ShadowSettings::contact_pad_x`, `contact_height` and `contact_offset_y`, which own
    /// the contact ellipse in every tier. `None` unless all three are whole numbers (the
    /// reference's contact maths is integer) and the height is at least 2: Pillow draws nothing
    /// for a 1×1 ellipse, which [`crate::shadow::pillow_ellipse_rows`] fills, so a height of 1
    /// with a one-texel width would leave the reference.
    pub fn from_shadow_settings(s: &ShadowSettings) -> Option<Self> {
        let whole = |v: f32| v.is_finite() && v.fract() == 0.0 && v.abs() < 1.0e6;
        if !(whole(s.contact_pad_x) && whole(s.contact_height) && whole(s.contact_offset_y)) {
            return None;
        }
        (s.contact_height >= 2.0).then_some(Self {
            pad: s.contact_pad_x as i32,
            height: s.contact_height as u32,
            offset_y: s.contact_offset_y as i32,
        })
    }
}

/// Contact ellipse placement: top-left texel and size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContactSpec {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
}

/// Whether a part's `H = 0` section exists (reference `ground_footprint_front` is not `None`).
pub fn touches_ground(shape: &PartShape) -> bool {
    match *shape {
        PartShape::Box { min, .. } => min.z <= 0.0,
        PartShape::Silhouette { h, .. } => h[0] <= 0.0,
        PartShape::Gable { .. } => true,
        PartShape::Cylinder { h, .. } | PartShape::Capsule { h, .. } => h[0] <= 0.0,
        PartShape::Ellipsoid { center, radii } => f64::from(center.z) - f64::from(radii.z) <= 0.0,
    }
}

/// Casting parts that touch the ground (the contact footprint `F_contact`).
pub fn footprint_parts(parts: &[ProxyPart]) -> impl Iterator<Item = &ProxyPart> {
    parts.iter().filter(|p| p.casts && touches_ground(&p.shape))
}

/// The x-extent `(min, max)` of the footprint parts' plan, in `f64`; `None` without footprint
/// parts (a flat object).
pub fn footprint_x(parts: &[ProxyPart]) -> Option<(f64, f64)> {
    let f = f64::from;
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    let mut any = false;
    for p in footprint_parts(parts) {
        let (a, b) = match p.shape {
            PartShape::Box { min, max } => (f(min.x), f(max.x)),
            PartShape::Silhouette { x, .. } => (f(x[0]), f(x[1])),
            PartShape::Gable { min, max, .. } => (f(min.x), f(max.x)),
            PartShape::Cylinder { center, radii, .. } => {
                (f(center.x) - f(radii.x), f(center.x) + f(radii.x))
            }
            PartShape::Capsule { center, radius, .. } => {
                (f(center.x) - f(radius), f(center.x) + f(radius))
            }
            PartShape::Ellipsoid { center, radii, .. } => {
                (f(center.x) - f(radii.x), f(center.x) + f(radii.x))
            }
        };
        lo = lo.min(a);
        hi = hi.max(b);
        any = true;
    }
    any.then_some((lo, hi))
}

/// Ellipse of a proxy object: width `round(x1 − x0) + pad` (half to even), left
/// `floor(foot.x + x0) − pad / 2` (floor division).
pub fn contact_from_footprint(x: (f64, f64), foot: [i32; 2], g: &ContactGeometry) -> ContactSpec {
    let w = (x.1 - x.0).round_ties_even() as i32 + g.pad;
    ContactSpec {
        left: (f64::from(foot[0]) + x.0).floor() as i32 - g.pad.div_euclid(2),
        top: foot[1] + g.offset_y,
        width: w.max(0) as u32,
        height: g.height,
    }
}

/// Ellipse of a flat object from its opaque bbox width: width `bw + pad`, left
/// `trunc(foot.x − bw / 2) − pad / 2`.
pub fn contact_from_bbox(bbox_w: i32, foot: [i32; 2], g: &ContactGeometry) -> ContactSpec {
    ContactSpec {
        left: (f64::from(foot[0]) - f64::from(bbox_w) / 2.0).trunc() as i32 - g.pad.div_euclid(2),
        top: foot[1] + g.offset_y,
        width: (bbox_w + g.pad).max(0) as u32,
        height: g.height,
    }
}

/// Contact occlusion mask over `rect` (row-major): the union of the filled ellipses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactMaskCpu {
    pub rect: IRect,
    pub mask: Vec<bool>,
}

impl ContactMaskCpu {
    /// Rasterises `specs` into `rect` (reference `contact_mask`).
    pub fn new(specs: &[ContactSpec], rect: IRect) -> Self {
        let mut mask = vec![false; rect.width() as usize * rect.height() as usize];
        for s in specs {
            let rows = crate::shadow::pillow_ellipse_rows(s.width, s.height);
            for (r, (a, b)) in rows.into_iter().enumerate() {
                let y = i64::from(s.top) + r as i64;
                for x in a..=b {
                    if let Some(i) = rect.index(i64::from(s.left) + i64::from(x), y) {
                        mask[i] = true;
                    }
                }
            }
        }
        Self { rect, mask }
    }

    /// Mask value at texel `(x, y)`; `None` outside the rect.
    pub fn get(&self, x: i64, y: i64) -> Option<bool> {
        self.rect.index(x, y).map(|i| self.mask[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Vec2, Vec3};

    #[test]
    fn contact_width_rounds_half_to_even() {
        let g = ContactGeometry::REFERENCE;
        let s = contact_from_footprint((-11.5, 11.0), [100, 50], &g);
        assert_eq!((s.left, s.top, s.width, s.height), (84, 44, 30, 10));
        let s = contact_from_footprint((-12.0, 10.5), [100, 50], &g);
        assert_eq!(s.width, 30);
        let s = contact_from_footprint((-12.0, 11.5), [100, 50], &g);
        assert_eq!(s.width, 32);
        let s = contact_from_bbox(41, [100, 50], &g);
        assert_eq!((s.left, s.width), (75, 49));
    }

    #[test]
    fn footprint_skips_receiver_only_and_floating_parts() {
        let parts = [
            ProxyPart::new(PartShape::Cylinder {
                center: Vec2::new(0.0, -4.0),
                radii: Vec2::new(5.0, 3.0),
                h: [0.0, 20.0],
            }),
            ProxyPart::new(PartShape::Ellipsoid {
                center: Vec3::new(0.0, -4.0, 40.0),
                radii: Vec3::new(30.0, 10.0, 15.0),
            }),
            ProxyPart::new(PartShape::Box {
                min: Vec3::new(-40.0, -5.0, 0.0),
                max: Vec3::new(40.0, 0.0, 1.0),
            })
            .receiver_only(),
        ];
        assert_eq!(footprint_x(&parts), Some((-5.0, 5.0)));
        assert_eq!(footprint_x(&parts[1..]), None);
    }

    #[test]
    fn contact_geometry_needs_whole_numbers() {
        let s = ShadowSettings::default();
        assert_eq!(
            ContactGeometry::from_shadow_settings(&s),
            Some(ContactGeometry::REFERENCE)
        );
        let s = ShadowSettings {
            contact_pad_x: 7.5,
            ..ShadowSettings::default()
        };
        assert_eq!(ContactGeometry::from_shadow_settings(&s), None);
        // A one-row ellipse could be 1x1, which Pillow does not draw.
        for (h, ok) in [(1.0, false), (2.0, true)] {
            let s = ShadowSettings {
                contact_pad_x: 0.0,
                contact_height: h,
                ..ShadowSettings::default()
            };
            assert_eq!(
                ContactGeometry::from_shadow_settings(&s).is_some(),
                ok,
                "height {h}"
            );
        }
    }

    #[test]
    fn contact_mask_clips_to_rect() {
        let spec = ContactSpec {
            left: -3,
            top: 0,
            width: 8,
            height: 4,
        };
        let m = ContactMaskCpu::new(&[spec], IRect::new(0, 0, 4, 4));
        let rows = crate::shadow::pillow_ellipse_rows(8, 4);
        for (y, &(a, b)) in rows.iter().enumerate() {
            for x in 0..4i64 {
                let inside = x + 3 >= i64::from(a) && x + 3 <= i64::from(b);
                assert_eq!(m.get(x, y as i64), Some(inside));
            }
        }
        assert_eq!(m.get(4, 0), None);
    }
}
