//! `check`: every rule the tool enforces on one sidecar object, with the image (and mask) bytes
//! supplied by the caller (the library does no file I/O).
//!
//! Input errors (CLI exit 2): the image digest, decoding, the schema, a building without rows or
//! a gable, an unknown light kind, a bad mask rule, a missing mask. Failed checks (exit 1, the
//! report is still made): the pivot, the part cap, `validate()`, a coloured or mismatched mask,
//! and screen-fit (i)-(iv) and attachment.

use std::fmt;

use engine_assets::{AssetServer, ImageAsset};
use serde::Serialize;

use crate::mask::{MaskRule, check_mask};
use crate::screenfit::{FitError, FitInput, ScreenFit, screen_fit};
use crate::sha256;
use crate::sidecar::{Class, Object, PresetTable, SidecarError};
use crate::sprite::Sprite;

/// One object's result.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ObjectReport {
    #[serde(flatten)]
    pub screenfit: ScreenFit,
    /// Failed checks, in order; empty iff the object passes.
    pub failures: Vec<String>,
    /// `sha256(u32le w ‖ u32le h ‖ RGBA)` of the decoded image, before any crop.
    pub decoded_rgba_sha256: String,
    /// The same after `crop_to_bbox`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cropped_rgba_sha256: Option<String>,
    /// Inside texels of a receiver mask that passed its checks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mask_inside: Option<usize>,
}

impl ObjectReport {
    pub fn pass(&self) -> bool {
        self.failures.is_empty()
    }
}

/// An input the check cannot run on (CLI exit 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputError(pub String);

impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for InputError {}

/// The object's sprite: digest checked fail-closed, decoded, cropped when the object crops.
/// Returns the sprite and its decoded and cropped digests.
pub fn load_sprite(
    obj: &Object,
    image: &[u8],
) -> Result<(Sprite, String, Option<String>), InputError> {
    let got = sha256::hex_digest(image);
    if got != obj.image_sha256 {
        return Err(InputError(format!(
            "{}: sha256 {got} != image_sha256 {}",
            obj.image, obj.image_sha256
        )));
    }
    let full = Sprite::from_png(image).map_err(|e| InputError(format!("{}: {e}", obj.image)))?;
    let decoded = full.decoded_sha256();
    if obj.crop_to_bbox {
        let c = full.crop_to_bbox();
        let h = c.decoded_sha256();
        Ok((c, decoded, Some(h)))
    } else {
        Ok((full, decoded, None))
    }
}

/// Checks one object. `mask` holds the receiver-mask PNG bytes when the object has a mask;
/// `presets`, when given, must hold every light kind.
pub fn check_object(
    obj: &Object,
    image: &[u8],
    mask: Option<&[u8]>,
    presets: Option<&PresetTable>,
) -> Result<ObjectReport, InputError> {
    let (sprite, decoded, cropped) = load_sprite(obj, image)?;
    obj.check_schema().map_err(|e| InputError(e.to_string()))?;
    let mut failures = Vec::new();

    // pivot: the 1x rule; HD art is registered, never derived (addendum 2.6)
    if obj.texel_scale == 1.0 {
        let computed = sprite
            .pivot_px()
            .ok_or_else(|| InputError(format!("{}: no opaque (alpha > 8) texel", obj.image)))?;
        if computed != obj.pivot_px {
            failures.push(format!(
                "pivot: computed {computed:?} != pivot_px {:?}",
                obj.pivot_px
            ));
        }
    }

    if obj.class == Class::Building && obj.art_rows.is_none() {
        return Err(InputError("a building needs art_rows (check iv)".into()));
    }
    if let Some(p) = presets {
        for (i, l) in obj.lights.iter().enumerate() {
            if !p.contains_key(&l.kind) {
                return Err(InputError(format!(
                    "light {i}: kind {:?} is not in the presets",
                    l.kind
                )));
            }
        }
    }

    // receiver mask: grammar, then the image against the rule
    let mut mask_image = None;
    let mut mask_inside = None;
    if let Some(m) = &obj.receiver_mask {
        let rule = MaskRule::parse(&m.rule).map_err(|e| InputError(e.to_string()))?;
        let bytes = mask.ok_or_else(|| InputError(format!("receiver mask {} missing", m.path)))?;
        let ms = Sprite::from_png(bytes).map_err(|e| InputError(format!("{}: {e}", m.path)))?;
        match check_mask(&rule, &sprite, &ms) {
            Ok(n) => mask_inside = Some(n),
            Err(e) => failures.push(e.to_string()),
        }
        mask_image = Some(ms.to_image());
    }

    // the engine proxy: the tool's part cap, then validate()
    let mut server = AssetServer::new("");
    match obj.to_light_proxy(|_| {
        server.insert(
            mask_image
                .take()
                .unwrap_or_else(|| ImageAsset::solid(1, 1, [0; 4])),
        )
    }) {
        Ok(_) => {}
        Err(e @ SidecarError::SilhouetteNotCarved { .. }) | Err(e @ SidecarError::Schema(_)) => {
            return Err(InputError(e.to_string()));
        }
        Err(e) => failures.push(e.to_string()),
    }

    let fit =
        screen_fit(&sprite, &FitInput::of(obj)).map_err(|e: FitError| InputError(e.to_string()))?;
    failures.extend(fit.failed_checks().iter().map(|s| s.to_string()));
    Ok(ObjectReport {
        screenfit: fit,
        failures,
        decoded_rgba_sha256: decoded,
        cropped_rgba_sha256: cropped,
        mask_inside,
    })
}
