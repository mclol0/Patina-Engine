//! Integer rectangles and insets in UI pixels.

use glam::{IVec2, UVec2};
use serde::{Deserialize, Serialize};

/// An axis-aligned rectangle in whole UI pixels (`min` inclusive, `min + size` exclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct IRect {
    /// Top-left corner.
    pub min: IVec2,
    /// Width and height.
    pub size: UVec2,
}

impl IRect {
    /// A rectangle from its top-left corner and size.
    pub const fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            min: IVec2::new(x, y),
            size: UVec2::new(width, height),
        }
    }

    /// A rectangle from a corner and a size.
    pub const fn from_pos_size(min: IVec2, size: UVec2) -> Self {
        Self { min, size }
    }

    /// Exclusive bottom-right corner.
    pub fn max(&self) -> IVec2 {
        self.min + self.size.as_ivec2()
    }

    /// Whether the rectangle has no area.
    pub fn is_empty(&self) -> bool {
        self.size.x == 0 || self.size.y == 0
    }

    /// Whether `point` lies inside.
    pub fn contains(&self, point: IVec2) -> bool {
        let max = self.max();
        point.x >= self.min.x && point.y >= self.min.y && point.x < max.x && point.y < max.y
    }

    /// The overlap of two rectangles, if any.
    pub fn intersect(&self, other: &Self) -> Option<Self> {
        let min = self.min.max(other.min);
        let max = self.max().min(other.max());
        (max.x > min.x && max.y > min.y).then(|| Self::from_pos_size(min, (max - min).as_uvec2()))
    }

    /// The rectangle with `insets` removed from each side (never negative).
    #[must_use]
    pub fn shrink(&self, insets: Insets) -> Self {
        let min = self.min + IVec2::new(insets.left, insets.top);
        let w = self.size.x as i32 - insets.left - insets.right;
        let h = self.size.y as i32 - insets.top - insets.bottom;
        Self::from_pos_size(min, IVec2::new(w.max(0), h.max(0)).as_uvec2())
    }

    /// The rectangle grown by `insets` on each side.
    #[must_use]
    pub fn grow(&self, insets: Insets) -> Self {
        self.shrink(Insets {
            left: -insets.left,
            top: -insets.top,
            right: -insets.right,
            bottom: -insets.bottom,
        })
    }

    /// The rectangle moved by `delta`.
    #[must_use]
    pub fn translate(&self, delta: IVec2) -> Self {
        Self::from_pos_size(self.min + delta, self.size)
    }

    /// Twice the centre (exact in integers).
    pub fn center2(&self) -> IVec2 {
        self.min * 2 + self.size.as_ivec2()
    }

    /// The rectangle grown around its centre to at least `min_size` (the extra pixel of an
    /// odd growth goes right / down).
    #[must_use]
    pub fn grow_to_at_least(&self, min_size: UVec2) -> Self {
        let size = self.size.max(min_size);
        let extra = (size - self.size).as_ivec2();
        Self::from_pos_size(self.min - extra / 2, size)
    }
}

/// Space around the four sides of a rectangle, in UI pixels.
///
/// In JSON it can be a single number, `[horizontal, vertical]`, `[left, top, right, bottom]`
/// or an object with those fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(from = "InsetsRepr")]
pub struct Insets {
    /// Left side.
    pub left: i32,
    /// Top side.
    pub top: i32,
    /// Right side.
    pub right: i32,
    /// Bottom side.
    pub bottom: i32,
}

impl Insets {
    /// No insets.
    pub const ZERO: Self = Self::all(0);

    /// The same value on every side.
    pub const fn all(v: i32) -> Self {
        Self {
            left: v,
            top: v,
            right: v,
            bottom: v,
        }
    }

    /// Horizontal and vertical values.
    pub const fn hv(horizontal: i32, vertical: i32) -> Self {
        Self {
            left: horizontal,
            top: vertical,
            right: horizontal,
            bottom: vertical,
        }
    }

    /// Every side explicitly.
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    /// `left + right`.
    pub const fn horizontal(&self) -> i32 {
        self.left + self.right
    }

    /// `top + bottom`.
    pub const fn vertical(&self) -> i32 {
        self.top + self.bottom
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum InsetsRepr {
    Uniform(i32),
    Pair([i32; 2]),
    Four([i32; 4]),
    Fields {
        #[serde(default)]
        left: i32,
        #[serde(default)]
        top: i32,
        #[serde(default)]
        right: i32,
        #[serde(default)]
        bottom: i32,
    },
}

impl From<InsetsRepr> for Insets {
    fn from(r: InsetsRepr) -> Self {
        match r {
            InsetsRepr::Uniform(v) => Self::all(v),
            InsetsRepr::Pair([h, v]) => Self::hv(h, v),
            InsetsRepr::Four([l, t, r, b]) => Self::new(l, t, r, b),
            InsetsRepr::Fields {
                left,
                top,
                right,
                bottom,
            } => Self::new(left, top, right, bottom),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_ops() {
        let r = IRect::new(10, 20, 30, 40);
        assert_eq!(r.max(), IVec2::new(40, 60));
        assert!(r.contains(IVec2::new(10, 20)) && !r.contains(IVec2::new(40, 20)));
        assert_eq!(
            r.shrink(Insets::new(1, 2, 3, 4)),
            IRect::new(11, 22, 26, 34)
        );
        assert_eq!(r.shrink(Insets::all(100)).size, UVec2::ZERO);
        assert_eq!(r.grow(Insets::all(2)), IRect::new(8, 18, 34, 44));
        assert_eq!(
            r.intersect(&IRect::new(35, 0, 10, 25)),
            Some(IRect::new(35, 20, 5, 5))
        );
        assert_eq!(r.intersect(&IRect::new(40, 0, 10, 100)), None);
        assert_eq!(
            IRect::new(0, 0, 10, 4).grow_to_at_least(UVec2::new(13, 4)),
            IRect::new(-1, 0, 13, 4)
        );
    }

    #[test]
    fn insets_from_json_forms() {
        let parse = |s: &str| serde_json::from_str::<Insets>(s).unwrap();
        assert_eq!(parse("3"), Insets::all(3));
        assert_eq!(parse("[1, 2]"), Insets::hv(1, 2));
        assert_eq!(parse("[1, 2, 3, 4]"), Insets::new(1, 2, 3, 4));
        assert_eq!(
            parse(r#"{"left": 5, "bottom": 1}"#),
            Insets::new(5, 0, 0, 1)
        );
        let round = serde_json::to_string(&Insets::new(1, 2, 3, 4)).unwrap();
        assert_eq!(parse(&round), Insets::new(1, 2, 3, 4));
    }
}
