//! Authored, axis-aligned collision rectangles in the untrimmed source frame's pixel coordinates.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_TARGETS: usize = 4096;
pub const MAX_RECTS_PER_TARGET: usize = 16;
pub const MAX_COORD: u32 = 65_536;

/// One solid or sensor rectangle in untrimmed source-frame pixel coordinates `[x, y, width, height]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hitbox {
    pub id: u16,
    pub rect: [i32; 4],
    #[serde(default)]
    pub sensor: bool,
}

/// Per-frame and per-clip hitbox overrides. A frame entry takes precedence over its clip entry;
/// an explicit empty frame list suppresses the clip fallback on that frame.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Hitboxes {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub frames: BTreeMap<String, Vec<Hitbox>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub clips: BTreeMap<String, Vec<Hitbox>>,
}

impl Hitboxes {
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty() && self.clips.is_empty()
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.frames.len().saturating_add(self.clips.len()) > MAX_TARGETS {
            return Err(format!(
                "sprite hitboxes exceed {MAX_TARGETS} frame/clip overrides"
            ));
        }
        for (key, rects) in self.frames.iter().chain(&self.clips) {
            if key.is_empty()
                || key.len() > 256
                || key.chars().any(char::is_control)
                || rects.len() > MAX_RECTS_PER_TARGET
            {
                return Err(format!(
                    "invalid hitbox target or more than {MAX_RECTS_PER_TARGET} rectangles"
                ));
            }
            let mut ids = BTreeSet::new();
            for r in rects {
                let [x, y, w, h] = r.rect;
                if !ids.insert(r.id)
                    || w <= 0
                    || h <= 0
                    || [x, y, w, h].iter().any(|i| i.unsigned_abs() > MAX_COORD)
                {
                    return Err(format!("invalid or duplicate rectangle {} on {key}", r.id));
                }
            }
        }
        Ok(())
    }

    pub fn validate_targets<'a>(
        &self,
        frames: impl Iterator<Item = &'a str>,
        clips: impl Iterator<Item = &'a str>,
    ) -> Result<(), String> {
        self.validate()?;
        if self.is_empty() {
            return Ok(());
        }
        for (rules, keys) in [
            (&self.frames, frames.collect::<BTreeSet<_>>()),
            (&self.clips, clips.collect::<BTreeSet<_>>()),
        ] {
            if let Some(missing) = rules.keys().find(|k| !keys.contains(k.as_str())) {
                return Err(format!("unknown sprite hitbox target {missing}"));
            }
        }
        Ok(())
    }

    pub fn for_frame(&self, frame: &str, clip: &str) -> &[Hitbox] {
        self.frames
            .get(frame)
            .or_else(|| self.clips.get(clip))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_rect(id: u16, rect: [i32; 4], sensor: bool) -> Hitbox {
        Hitbox { id, rect, sensor }
    }

    #[test]
    fn frame_override_beats_clip_fallback_and_empty_frame_suppresses_clip() {
        let mut h = Hitboxes::default();
        h.clips
            .insert("walk".into(), vec![box_rect(1, [2, 2, 12, 14], false)]);
        h.frames
            .insert("0".into(), vec![box_rect(2, [4, 0, 8, 16], true)]);
        h.frames.insert("1".into(), vec![]);
        h.validate_targets(["0", "1", "2"].into_iter(), ["walk"].into_iter())
            .unwrap();
        assert_eq!(h.for_frame("0", "walk")[0].id, 2);
        assert!(h.for_frame("1", "walk").is_empty());
        assert_eq!(h.for_frame("2", "walk")[0].id, 1);
    }

    #[test]
    fn rejects_invalid_dimensions_duplicate_ids_and_unknown_targets() {
        let mut dup = Hitboxes::default();
        dup.clips.insert(
            "idle".into(),
            vec![
                box_rect(0, [0, 0, 4, 4], false),
                box_rect(0, [4, 0, 4, 4], true),
            ],
        );
        assert!(dup.validate().is_err());

        let mut zero = Hitboxes::default();
        zero.frames
            .insert("0".into(), vec![box_rect(1, [0, 0, 0, 4], false)]);
        assert!(zero.validate().is_err());

        let mut huge = Hitboxes::default();
        huge.frames
            .insert("0".into(), vec![box_rect(1, [70_000, 0, 4, 4], false)]);
        assert!(huge.validate().is_err());

        let mut missing = Hitboxes::default();
        missing
            .frames
            .insert("missing".into(), vec![box_rect(1, [0, 0, 4, 4], false)]);
        assert!(
            missing
                .validate_targets(["0"].into_iter(), ["idle"].into_iter())
                .unwrap_err()
                .contains("missing")
        );
    }
}
