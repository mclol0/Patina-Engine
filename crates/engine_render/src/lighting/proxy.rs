//! Light proxies (ADR-0007 §3): a few convex 3D parts standing on a sprite's foot, used to cast
//! shadows into the occlusion map and to reconstruct each receiver texel's height and normal.

use std::fmt;
use std::sync::Arc;

use engine_assets::{Handle, ImageAsset};
use glam::{Vec2, Vec3};

/// Most parts one [`LightProxy`] may hold (fixed-size part loops on the GPU).
pub const MAX_PROXY_PARTS: usize = 8;

/// The default alpha cutoff, `8.5 / 255`: halfway between two bytes, so no texel ties with an
/// "alpha > 8" threshold.
pub const DEFAULT_PROXY_ALPHA_CUTOFF: f32 = (8.5f64 / 255.0) as f32;

/// Exit group of a proxy part, numbered per proxy (ADR-0007 §5). A texel on part `i` exits the
/// light ray through every part of `i`'s group, so interpenetrating parts of one solid never
/// shadow each other; a part without a group is its own group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ExitGroup(pub u8);

/// Which way a [`PartShape::Gable`]'s ridge runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum GableAxis {
    /// The ridge runs along Y, so the gable end faces the viewer; the roof slopes in X.
    #[default]
    Y,
    /// The ridge runs along X; the roof slopes in Y.
    X,
}

/// One convex part, in world px relative to the sprite pivot (the foot), in lighting space
/// (X, Y, H) (ADR-0008 §1). Every shape is convex, so a line meets it in one interval.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PartShape {
    /// The axis-aligned box `min..=max`.
    Box { min: Vec3, max: Vec3 },
    /// Walls plus roof as one convex part: the box `min..max` (X, Y) × `0..ridge` intersected
    /// with `H <= ridge − k·|X − cx|` (axis `Y`; `Y`/`cy` for axis `X`), where
    /// `k = (ridge − eave) / half-width` and `cx` is the centre.
    Gable {
        min: Vec2,
        max: Vec2,
        eave: f32,
        ridge: f32,
        axis: GableAxis,
    },
    /// Elliptic cylinder with flat caps at `h[0]` and `h[1]`.
    Cylinder {
        center: Vec2,
        radii: Vec2,
        h: [f32; 2],
    },
    /// Unclipped ellipsoid; rays start at H = 0, which cuts it at the ground.
    Ellipsoid { center: Vec3, radii: Vec3 },
    /// The points within `radius` of the vertical segment from `h[0]` to `h[1] − radius`, with
    /// `H >= h[0]`: a flat sole at `h[0]` and a round top reaching `h[1]`.
    Capsule {
        center: Vec2,
        radius: f32,
        h: [f32; 2],
    },
    /// A thin slab for thin or un-migrated casters: X in `x`, Y in
    /// `plane_y − thickness ..= plane_y`, H in `h`. Always carved by the sprite's alpha with its
    /// own `alpha_cutoff`; its front face `plane_y` is the card plane.
    Silhouette {
        plane_y: f32,
        thickness: f32,
        x: [f32; 2],
        h: [f32; 2],
        alpha_cutoff: f32,
    },
}

/// One part of a [`LightProxy`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProxyPart {
    pub shape: PartShape,
    /// The sprite's alpha gates the part while casting (carved shadows).
    pub carve: bool,
    /// `false` makes a receiver-only part: it shapes reconstruction and exit sets but casts no
    /// shadow and adds no contact footprint.
    pub casts: bool,
    pub exit_group: Option<ExitGroup>,
}

impl ProxyPart {
    /// Uncarved, casting, no exit group.
    pub fn new(shape: PartShape) -> Self {
        Self {
            shape,
            carve: false,
            casts: true,
            exit_group: None,
        }
    }

    #[must_use]
    pub fn carved(mut self) -> Self {
        self.carve = true;
        self
    }

    #[must_use]
    pub fn receiver_only(mut self) -> Self {
        self.casts = false;
        self
    }

    #[must_use]
    pub fn in_exit_group(mut self, group: ExitGroup) -> Self {
        self.exit_group = Some(group);
        self
    }

    /// Whether the sprite's alpha gates this part (`Silhouette` parts always are).
    pub fn is_carved(&self) -> bool {
        self.carve || matches!(self.shape, PartShape::Silhouette { .. })
    }
}

/// Optional per-sprite mask choosing which parts a receiver texel reconstructs on first
/// (ADR-0007 §5). The image has the sprite image's dimensions and is sampled at the receiver's
/// own source texel; its **red** channel byte `> 127` means inside. Masks must be greyscale or R8
/// (R = G = B), so the red byte equals the luma the reference thresholds; a coloured mask is
/// undefined.
///
/// Inside texels cast against the parts in `group` first, then against all parts; outside texels
/// cast against the other parts only; texels that miss fall back to the card. `group` must hold
/// at least one part of the proxy and not every part ([`LightProxy::validate`]); otherwise one
/// side would have no parts, which the reference leaves undefined.
#[derive(Debug, Clone, PartialEq)]
pub struct ReceiverMask {
    pub image: Handle<ImageAsset>,
    pub group: ExitGroup,
}

impl ReceiverMask {
    pub fn new(image: Handle<ImageAsset>, group: ExitGroup) -> Self {
        Self { image, group }
    }

    /// Whether texel `(x, y)` of a loaded mask image is inside the mask; `None` out of bounds.
    pub fn texel_inside(mask: &ImageAsset, x: u32, y: u32) -> Option<bool> {
        if x >= mask.width || y >= mask.height {
            return None;
        }
        let i = (y as usize * mask.width as usize + x as usize) * 4;
        mask.rgba8.get(i).map(|&r| r > 127)
    }
}

/// The 3D stand-in of a sprite for lighting (component; ADR-0007 §3).
///
/// Parts are in world px relative to the pivot. The lighting passes (planned, ADR-0007 L3-L5)
/// mirror them with `flip_x` and scale them by the transform scale divided by `texel_scale`, so
/// one proxy serves 1x and HD art. Proxies failing [`LightProxy::validate`] are dropped at extract
/// (counted in `ExtractedLitSprites::invalid_proxies`); once the passes land, such a sprite is
/// lit as a card.
#[derive(Debug, Clone, PartialEq)]
pub struct LightProxy {
    /// At most [`MAX_PROXY_PARTS`].
    pub parts: Arc<[ProxyPart]>,
    /// Proxy-wide switch: `false` makes every part receiver-only.
    pub casts: bool,
    /// Wrap factor of the directional term on this proxy (`0.5`).
    pub wrap: f32,
    /// How far part normals replace the card normal, `0..=1` (`0.0`).
    pub normal_strength: f32,
    /// Carving alpha cutoff for parts other than `Silhouette` ([`DEFAULT_PROXY_ALPHA_CUTOFF`]).
    pub alpha_cutoff: f32,
    /// World px per texture texel used at spawn (`1.0`; `0.5` for 2x HD art drawn at half scale).
    pub texel_scale: f32,
    pub receiver_mask: Option<ReceiverMask>,
}

impl LightProxy {
    /// Casting, wrap 0.5, normal strength 0, the default cutoff, texel scale 1, no mask.
    pub fn new(parts: impl Into<Arc<[ProxyPart]>>) -> Self {
        Self {
            parts: parts.into(),
            casts: true,
            wrap: 0.5,
            normal_strength: 0.0,
            alpha_cutoff: DEFAULT_PROXY_ALPHA_CUTOFF,
            texel_scale: 1.0,
            receiver_mask: None,
        }
    }

    #[must_use]
    pub fn with_casts(mut self, casts: bool) -> Self {
        self.casts = casts;
        self
    }

    #[must_use]
    pub fn with_wrap(mut self, wrap: f32) -> Self {
        self.wrap = wrap;
        self
    }

    #[must_use]
    pub fn with_normal_strength(mut self, normal_strength: f32) -> Self {
        self.normal_strength = normal_strength;
        self
    }

    #[must_use]
    pub fn with_alpha_cutoff(mut self, alpha_cutoff: f32) -> Self {
        self.alpha_cutoff = alpha_cutoff;
        self
    }

    #[must_use]
    pub fn with_texel_scale(mut self, texel_scale: f32) -> Self {
        self.texel_scale = texel_scale;
        self
    }

    #[must_use]
    pub fn with_receiver_mask(mut self, mask: ReceiverMask) -> Self {
        self.receiver_mask = Some(mask);
        self
    }

    /// Checks the part count, finiteness and interval order of every part and of the proxy
    /// settings, and that a receiver mask's group splits the parts into two non-empty sides.
    pub fn validate(&self) -> Result<(), ProxyError> {
        if self.parts.len() > MAX_PROXY_PARTS {
            return Err(ProxyError::TooManyParts(self.parts.len()));
        }
        let settings = [self.wrap, self.normal_strength, self.alpha_cutoff];
        if !settings.iter().all(|v| v.is_finite()) {
            return Err(ProxyError::NonFiniteSetting);
        }
        if !(self.texel_scale.is_finite() && self.texel_scale > 0.0) {
            return Err(ProxyError::BadTexelScale);
        }
        for (i, part) in self.parts.iter().enumerate() {
            validate_shape(&part.shape, i as u8)?;
        }
        if let Some(mask) = &self.receiver_mask {
            let inside = self
                .parts
                .iter()
                .filter(|p| p.exit_group == Some(mask.group))
                .count();
            if inside == 0 || inside == self.parts.len() {
                return Err(ProxyError::BadReceiverMask);
            }
        }
        Ok(())
    }
}

fn validate_shape(shape: &PartShape, part: u8) -> Result<(), ProxyError> {
    let finite = |v: &[f32]| v.iter().all(|x| x.is_finite());
    let (ok_finite, ok_interval) = match *shape {
        PartShape::Box { min, max } => (
            finite(&min.to_array()) && finite(&max.to_array()),
            min.cmple(max).all(),
        ),
        PartShape::Gable {
            min,
            max,
            eave,
            ridge,
            axis,
        } => {
            let span = match axis {
                GableAxis::Y => max.x > min.x,
                GableAxis::X => max.y > min.y,
            };
            (
                finite(&[min.x, min.y, max.x, max.y, eave, ridge]),
                min.cmple(max).all() && span && eave <= ridge,
            )
        }
        PartShape::Cylinder { center, radii, h } => (
            finite(&[center.x, center.y, radii.x, radii.y, h[0], h[1]]),
            radii.x > 0.0 && radii.y > 0.0 && h[0] <= h[1],
        ),
        PartShape::Ellipsoid { center, radii } => (
            finite(&center.to_array()) && finite(&radii.to_array()),
            radii.cmpgt(Vec3::ZERO).all(),
        ),
        PartShape::Capsule { center, radius, h } => (
            finite(&[center.x, center.y, radius, h[0], h[1]]),
            radius > 0.0 && h[0] <= h[1],
        ),
        PartShape::Silhouette {
            plane_y,
            thickness,
            x,
            h,
            alpha_cutoff,
        } => (
            finite(&[plane_y, thickness, x[0], x[1], h[0], h[1], alpha_cutoff]),
            thickness >= 0.0 && x[0] <= x[1] && h[0] <= h[1],
        ),
    };
    if !ok_finite {
        Err(ProxyError::NonFinite { part })
    } else if !ok_interval {
        Err(ProxyError::BadInterval { part })
    } else {
        Ok(())
    }
}

/// Why [`LightProxy::validate`] rejected a proxy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProxyError {
    /// More than [`MAX_PROXY_PARTS`] parts.
    TooManyParts(usize),
    /// A part has a non-finite parameter.
    NonFinite { part: u8 },
    /// A part has an empty or reversed interval, a non-positive radius, a reversed gable roof
    /// (`eave > ridge`) or a zero-width gable.
    BadInterval { part: u8 },
    /// `texel_scale` is not finite and positive.
    BadTexelScale,
    /// `wrap`, `normal_strength` or `alpha_cutoff` is not finite.
    NonFiniteSetting,
    /// The receiver mask's group holds no part, or every part, of the proxy.
    BadReceiverMask,
}

impl fmt::Display for ProxyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyParts(n) => {
                write!(f, "light proxy has {n} parts (max {MAX_PROXY_PARTS})")
            }
            Self::NonFinite { part } => write!(f, "light proxy part {part} is not finite"),
            Self::BadInterval { part } => {
                write!(f, "light proxy part {part} has an empty or reversed extent")
            }
            Self::BadTexelScale => write!(f, "light proxy texel_scale must be finite and > 0"),
            Self::NonFiniteSetting => write!(f, "light proxy settings must be finite"),
            Self::BadReceiverMask => write!(
                f,
                "light proxy receiver mask group must hold some but not all parts"
            ),
        }
    }
}

impl std::error::Error for ProxyError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn trunk() -> PartShape {
        PartShape::Cylinder {
            center: Vec2::new(0.0, -7.0),
            radii: Vec2::new(12.0, 7.0),
            h: [0.0, 82.0],
        }
    }

    fn canopy() -> PartShape {
        PartShape::Ellipsoid {
            center: Vec3::new(0.0, -4.0, 115.0),
            radii: Vec3::new(78.0, 50.0, 50.0),
        }
    }

    #[test]
    fn proxy_part_builders_and_silhouette_always_carved() {
        let p = ProxyPart::new(trunk());
        assert!(!p.carve && p.casts && p.exit_group.is_none());
        assert!(!p.is_carved());
        let q = ProxyPart::new(canopy())
            .carved()
            .receiver_only()
            .in_exit_group(ExitGroup(2));
        assert!(q.carve && !q.casts);
        assert_eq!(q.exit_group, Some(ExitGroup(2)));
        assert!(q.is_carved());
        let slab = ProxyPart::new(PartShape::Silhouette {
            plane_y: 0.0,
            thickness: 3.0,
            x: [-4.0, 4.0],
            h: [0.0, 20.0],
            alpha_cutoff: DEFAULT_PROXY_ALPHA_CUTOFF,
        });
        assert!(!slab.carve);
        assert!(slab.is_carved());

        let proxy = LightProxy::new(vec![p, q]);
        assert_eq!(proxy.parts.len(), 2);
        assert!(proxy.casts);
        assert_eq!(proxy.wrap, 0.5);
        assert_eq!(proxy.normal_strength, 0.0);
        assert_eq!(
            proxy.alpha_cutoff.to_bits(),
            ((8.5f64 / 255.0) as f32).to_bits()
        );
        assert_eq!(proxy.texel_scale, 1.0);
        assert!(proxy.receiver_mask.is_none());
        assert_eq!(proxy.validate(), Ok(()));

        let built = proxy
            .clone()
            .with_casts(false)
            .with_wrap(0.25)
            .with_normal_strength(0.5)
            .with_alpha_cutoff(0.9)
            .with_texel_scale(0.5);
        assert!(!built.casts);
        assert_eq!(
            (
                built.wrap,
                built.normal_strength,
                built.alpha_cutoff,
                built.texel_scale
            ),
            (0.25, 0.5, 0.9, 0.5)
        );
        // Cloning shares the part list.
        assert!(Arc::ptr_eq(&built.parts, &proxy.parts));
    }

    #[test]
    fn light_proxy_validate_rejects_more_than_eight_parts_and_non_finite() {
        let eight = LightProxy::new(vec![ProxyPart::new(trunk()); MAX_PROXY_PARTS]);
        assert_eq!(eight.validate(), Ok(()));
        let nine = LightProxy::new(vec![ProxyPart::new(trunk()); MAX_PROXY_PARTS + 1]);
        assert_eq!(nine.validate(), Err(ProxyError::TooManyParts(9)));
        assert_eq!(LightProxy::new(Vec::new()).validate(), Ok(()));

        let nan = LightProxy::new(vec![
            ProxyPart::new(trunk()),
            ProxyPart::new(PartShape::Ellipsoid {
                center: Vec3::new(0.0, f32::NAN, 1.0),
                radii: Vec3::ONE,
            }),
        ]);
        assert_eq!(nan.validate(), Err(ProxyError::NonFinite { part: 1 }));

        let reversed = [
            PartShape::Box {
                min: Vec3::new(0.0, 0.0, 5.0),
                max: Vec3::new(1.0, 1.0, 4.0),
            },
            PartShape::Gable {
                min: Vec2::new(-10.0, -20.0),
                max: Vec2::new(10.0, 0.0),
                eave: 30.0,
                ridge: 20.0,
                axis: GableAxis::Y,
            },
            PartShape::Gable {
                min: Vec2::new(-10.0, -20.0),
                max: Vec2::new(10.0, -20.0),
                eave: 10.0,
                ridge: 20.0,
                axis: GableAxis::X,
            },
            PartShape::Cylinder {
                center: Vec2::ZERO,
                radii: Vec2::new(0.0, 1.0),
                h: [0.0, 1.0],
            },
            PartShape::Ellipsoid {
                center: Vec3::ZERO,
                radii: Vec3::new(1.0, -1.0, 1.0),
            },
            PartShape::Capsule {
                center: Vec2::ZERO,
                radius: 4.0,
                h: [10.0, 2.0],
            },
            PartShape::Silhouette {
                plane_y: 0.0,
                thickness: -1.0,
                x: [0.0, 1.0],
                h: [0.0, 1.0],
                alpha_cutoff: 0.5,
            },
        ];
        for shape in reversed {
            let p = LightProxy::new(vec![ProxyPart::new(shape)]);
            assert_eq!(
                p.validate(),
                Err(ProxyError::BadInterval { part: 0 }),
                "{shape:?}"
            );
        }

        let gable_x = LightProxy::new(vec![ProxyPart::new(PartShape::Gable {
            min: Vec2::new(-10.0, -20.0),
            max: Vec2::new(-10.0, 0.0),
            eave: 10.0,
            ridge: 20.0,
            axis: GableAxis::X,
        })]);
        assert_eq!(gable_x.validate(), Ok(()), "axis X needs only a Y span");

        let scale = LightProxy::new(vec![ProxyPart::new(trunk())]).with_texel_scale(0.0);
        assert_eq!(scale.validate(), Err(ProxyError::BadTexelScale));
        let wrap = LightProxy::new(vec![ProxyPart::new(trunk())]).with_wrap(f32::INFINITY);
        assert_eq!(wrap.validate(), Err(ProxyError::NonFiniteSetting));
        assert!(ProxyError::TooManyParts(9).to_string().contains("max 8"));
    }

    #[test]
    fn receiver_mask_group_must_split_the_parts() {
        let mut server = engine_assets::AssetServer::new("");
        let mask = ReceiverMask::new(
            server.insert(ImageAsset::solid(1, 1, [255; 4])),
            ExitGroup(1),
        );
        let wood = ProxyPart::new(trunk()).in_exit_group(ExitGroup(1));
        let leaves = ProxyPart::new(canopy()).in_exit_group(ExitGroup(0));
        let split = LightProxy::new(vec![wood, leaves]).with_receiver_mask(mask.clone());
        assert_eq!(split.validate(), Ok(()));
        // Ungrouped parts count as outside the mask group.
        let ungrouped =
            LightProxy::new(vec![wood, ProxyPart::new(canopy())]).with_receiver_mask(mask.clone());
        assert_eq!(ungrouped.validate(), Ok(()));
        let none_inside =
            LightProxy::new(vec![leaves, ProxyPart::new(trunk())]).with_receiver_mask(mask.clone());
        assert_eq!(none_inside.validate(), Err(ProxyError::BadReceiverMask));
        let all_inside = LightProxy::new(vec![wood, wood]).with_receiver_mask(mask.clone());
        assert_eq!(all_inside.validate(), Err(ProxyError::BadReceiverMask));
        let empty = LightProxy::new(Vec::new()).with_receiver_mask(mask);
        assert_eq!(empty.validate(), Err(ProxyError::BadReceiverMask));
    }

    #[test]
    fn receiver_mask_reads_the_red_channel() {
        let mut img = ImageAsset::solid(2, 2, [0, 255, 255, 255]);
        img.rgba8[4..8].copy_from_slice(&[128, 0, 0, 0]);
        img.rgba8[8..12].copy_from_slice(&[127, 255, 255, 255]);
        assert_eq!(ReceiverMask::texel_inside(&img, 0, 0), Some(false));
        assert_eq!(ReceiverMask::texel_inside(&img, 1, 0), Some(true));
        assert_eq!(ReceiverMask::texel_inside(&img, 0, 1), Some(false));
        assert_eq!(ReceiverMask::texel_inside(&img, 2, 0), None);
        assert_eq!(ReceiverMask::texel_inside(&img, 0, 2), None);
    }
}
