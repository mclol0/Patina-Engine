//! Clip fallback table (ENGINE_REQUESTS #9): a missing clip plays another clip, optionally
//! mirrored, so symmetric characters need half the directional art.

use std::collections::HashMap;

use serde::Deserialize;

/// Where a missing clip falls back to.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ClipFallback {
    /// Clip to play instead.
    pub clip: String,
    /// Mirror horizontally.
    #[serde(default)]
    pub flip_x: bool,
    /// Mirror vertically.
    #[serde(default)]
    pub flip_y: bool,
}

impl ClipFallback {
    /// Falls back to `clip` with the given flips.
    pub fn new(clip: impl Into<String>, flip_x: bool, flip_y: bool) -> Self {
        Self {
            clip: clip.into(),
            flip_x,
            flip_y,
        }
    }
}

/// A clip name after fallback resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedClipName {
    /// Name of the clip that exists in the set.
    pub clip: String,
    /// Accumulated horizontal mirror.
    pub flip_x: bool,
    /// Accumulated vertical mirror.
    pub flip_y: bool,
}

/// Data table from missing clip names to fallbacks.
///
/// JSON form (for example a sidecar file next to the sheet):
///
/// ```json
/// {
///   "walk_left": { "clip": "walk_right", "flip_x": true },
///   "idle_left": { "clip": "idle_right", "flip_x": true },
///   "run_left":  { "clip": "walk_left" }
/// }
/// ```
///
/// Fallbacks chain (`run_left` -> `walk_left` -> `walk_right` mirrored), flips combine with
/// XOR, and a chain longer than [`ClipFallbackTable::MAX_CHAIN`] or a cycle resolves to
/// nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct ClipFallbackTable {
    entries: HashMap<String, ClipFallback>,
}

impl ClipFallbackTable {
    /// Longest fallback chain followed.
    pub const MAX_CHAIN: usize = 8;

    /// Empty table.
    pub fn new() -> Self {
        Self::default()
    }

    /// Parses the JSON object form.
    pub fn from_json(json: &str) -> Result<Self, String> {
        serde_json::from_str(json).map_err(|e| e.to_string())
    }

    /// Adds or replaces the fallback for `missing`.
    pub fn insert(&mut self, missing: impl Into<String>, fallback: ClipFallback) {
        self.entries.insert(missing.into(), fallback);
    }

    /// Builder form of [`insert`](Self::insert).
    #[must_use]
    pub fn with(mut self, missing: impl Into<String>, fallback: ClipFallback) -> Self {
        self.insert(missing, fallback);
        self
    }

    /// The fallback registered for `missing`.
    pub fn get(&self, missing: &str) -> Option<&ClipFallback> {
        self.entries.get(missing)
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the table is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Resolves `name` to a clip for which `exists` returns `true`: the clip itself (no flips)
    /// when it exists, else the end of its fallback chain with the combined flips.
    pub fn resolve(&self, name: &str, exists: impl Fn(&str) -> bool) -> Option<ResolvedClipName> {
        let mut current = name;
        let (mut flip_x, mut flip_y) = (false, false);
        for _ in 0..=Self::MAX_CHAIN {
            if exists(current) {
                return Some(ResolvedClipName {
                    clip: current.to_owned(),
                    flip_x,
                    flip_y,
                });
            }
            let next = self.entries.get(current)?;
            flip_x ^= next.flip_x;
            flip_y ^= next.flip_y;
            current = &next.clip;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_clips_win_and_missing_ones_chain_with_xor_flips() {
        let table = ClipFallbackTable::from_json(
            r#"{
                "walk_left": { "clip": "walk_right", "flip_x": true },
                "run_left":  { "clip": "walk_left" },
                "upside":    { "clip": "run_left", "flip_x": true, "flip_y": true },
                "a": { "clip": "b" }, "b": { "clip": "a" }
            }"#,
        )
        .unwrap();
        assert_eq!(table.len(), 5);
        let exists = |n: &str| matches!(n, "walk_right" | "idle");

        let direct = table.resolve("walk_right", exists).unwrap();
        assert_eq!((direct.clip.as_str(), direct.flip_x), ("walk_right", false));

        let left = table.resolve("walk_left", exists).unwrap();
        assert_eq!(
            left,
            ResolvedClipName {
                clip: "walk_right".into(),
                flip_x: true,
                flip_y: false
            }
        );
        // Two hops keep the mirror; a third mirror cancels it.
        assert!(table.resolve("run_left", exists).unwrap().flip_x);
        let upside = table.resolve("upside", exists).unwrap();
        assert_eq!((upside.flip_x, upside.flip_y), (false, true));

        assert_eq!(table.resolve("missing", exists), None);
        assert_eq!(
            table.resolve("a", exists),
            None,
            "cycles resolve to nothing"
        );
        // A table built in code behaves the same.
        let built = ClipFallbackTable::new().with("l", ClipFallback::new("idle", true, false));
        assert!(built.resolve("l", exists).unwrap().flip_x);
    }
}
