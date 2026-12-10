//! Aseprite JSON sheet parsing (`File > Export Sprite Sheet`, "Hash" or "Array" frames).
//!
//! Covers `frames` (both layouts, document order preserved), `duration`, `trimmed`,
//! `spriteSourceSize` and `sourceSize`, `meta.frameTags` with
//! `direction` (`forward`, `reverse`, `pingpong`, `pingpong_reverse`), `repeat` and `data`,
//! `meta.slices` with per-frame keys, `bounds` and `pivot` (#7), and cel user data
//! (`meta.layers[].cels[].data`) as per-frame event strings.

use std::fmt;

use engine_render::SpriteRect;
use glam::{IVec2, UVec2};
use serde::Deserialize;
use serde::de::{self, MapAccess, SeqAccess, Visitor};

/// Why an Aseprite sheet could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AsepriteError {
    /// Malformed JSON or a missing required field.
    Json(String),
    /// The sheet has no frames.
    NoFrames,
    /// A frame is stored rotated in the atlas (Aseprite never does this; other packers can).
    RotatedFrame(usize),
    /// A frame tag points outside the frame list or has `from > to`.
    BadTag(String),
}

impl fmt::Display for AsepriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(e) => write!(f, "invalid Aseprite JSON: {e}"),
            Self::NoFrames => write!(f, "the Aseprite sheet has no frames"),
            Self::RotatedFrame(i) => write!(f, "frame {i} is rotated in the atlas (unsupported)"),
            Self::BadTag(name) => write!(f, "frame tag `{name}` is out of range"),
        }
    }
}

impl std::error::Error for AsepriteError {}

/// Which layout the `frames` field used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameListFormat {
    /// `"frames": [ {...}, ... ]`.
    Array,
    /// `"frames": { "name 0.aseprite": {...}, ... }`, in document order.
    Hash,
}

/// Playback direction of a frame tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlayDirection {
    /// `from` to `to`.
    #[default]
    Forward,
    /// `to` down to `from`.
    Reverse,
    /// `from` to `to` and back (the end frames are not repeated while looping).
    PingPong,
    /// `to` down to `from` and back up.
    PingPongReverse,
}

impl PlayDirection {
    /// Parses Aseprite's `direction` string; unknown values read as `Forward`.
    pub fn from_aseprite(s: &str) -> Self {
        match s {
            "reverse" => Self::Reverse,
            "pingpong" => Self::PingPong,
            "pingpong_reverse" => Self::PingPongReverse,
            _ => Self::Forward,
        }
    }
}

/// One frame of the sheet.
#[derive(Debug, Clone, PartialEq)]
pub struct AsepriteFrame {
    /// Hash key (`"hero 0.aseprite"`) or the array entry's `filename`.
    pub name: Option<String>,
    /// Pixels of the (possibly trimmed) frame inside the atlas image.
    pub rect: SpriteRect,
    /// Whether transparent borders were trimmed away.
    pub trimmed: bool,
    /// Top-left of `rect` inside the untrimmed frame (`spriteSourceSize.x/y`).
    pub trim_offset: IVec2,
    /// Untrimmed frame size (`sourceSize`); equals `rect`'s size when not trimmed.
    pub source_size: UVec2,
    /// Frame duration in milliseconds.
    pub duration_ms: u32,
    /// User data of the cels on this frame (one string per cel that has data), in layer order.
    pub events: Vec<String>,
}

/// A named frame range (`meta.frameTags`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AsepriteTag {
    /// Tag name, used as the clip name.
    pub name: String,
    /// First frame index (inclusive).
    pub from: usize,
    /// Last frame index (inclusive).
    pub to: usize,
    /// Playback direction.
    pub direction: PlayDirection,
    /// Aseprite 1.3 `repeat` count; `None` (or `0`) means loop forever.
    pub repeat: Option<u32>,
    /// Tag user data.
    pub data: Option<String>,
}

/// One key of a slice: from `frame` on (until the next key) the slice has these bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AsepriteSliceKey {
    /// First frame the key applies to.
    pub frame: usize,
    /// Top-left of the slice in untrimmed frame pixels.
    pub position: IVec2,
    /// Slice size in pixels.
    pub size: UVec2,
    /// Optional pivot, relative to `position`.
    pub pivot: Option<IVec2>,
}

/// A named slice (`meta.slices`) with its per-frame keys, sorted by frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AsepriteSlice {
    /// Slice name.
    pub name: String,
    /// Slice user data.
    pub data: Option<String>,
    /// Keys sorted by `frame`.
    pub keys: Vec<AsepriteSliceKey>,
}

impl AsepriteSlice {
    /// The key in effect on `frame` (the last key at or before it), if any.
    pub fn key_at(&self, frame: usize) -> Option<&AsepriteSliceKey> {
        let end = self.keys.partition_point(|key| key.frame <= frame);
        self.keys[..end].last()
    }
}

/// A parsed Aseprite sheet.
#[derive(Debug, Clone, PartialEq)]
pub struct AsepriteSheet {
    /// Layout of the `frames` field.
    pub format: FrameListFormat,
    /// Frames in playback order.
    pub frames: Vec<AsepriteFrame>,
    /// Frame tags (clips).
    pub tags: Vec<AsepriteTag>,
    /// Slices.
    pub slices: Vec<AsepriteSlice>,
    /// `meta.image`, relative to the JSON file.
    pub image: Option<String>,
    /// `meta.size` (atlas size), when present.
    pub image_size: Option<UVec2>,
}

impl AsepriteSheet {
    /// Parses Aseprite JSON in either frame layout.
    pub fn parse(json: &str) -> Result<Self, AsepriteError> {
        let raw: RawSheet =
            serde_json::from_str(json).map_err(|e| AsepriteError::Json(e.to_string()))?;
        let (format, entries) = match raw.frames {
            RawFrames::Array(frames) => (
                FrameListFormat::Array,
                frames.into_iter().map(|f| (None, f)).collect::<Vec<_>>(),
            ),
            RawFrames::Hash(frames) => (
                FrameListFormat::Hash,
                frames.into_iter().map(|(k, f)| (Some(k), f)).collect(),
            ),
        };
        if entries.is_empty() {
            return Err(AsepriteError::NoFrames);
        }
        let mut frames = Vec::with_capacity(entries.len());
        for (i, (key, f)) in entries.into_iter().enumerate() {
            if f.rotated {
                return Err(AsepriteError::RotatedFrame(i));
            }
            let rect = SpriteRect::new(
                f.frame.x.max(0) as u32,
                f.frame.y.max(0) as u32,
                f.frame.w,
                f.frame.h,
            );
            let trim_offset = f
                .sprite_source_size
                .map_or(IVec2::ZERO, |s| IVec2::new(s.x, s.y));
            let source_size = f
                .source_size
                .map_or(UVec2::new(f.frame.w, f.frame.h), |s| UVec2::new(s.w, s.h));
            frames.push(AsepriteFrame {
                name: key.or(f.filename),
                rect,
                trimmed: f.trimmed,
                trim_offset,
                source_size,
                duration_ms: f.duration,
                events: Vec::new(),
            });
        }
        for layer in &raw.meta.layers {
            for cel in &layer.cels {
                if let (Some(frame), Some(data)) = (frames.get_mut(cel.frame), &cel.data)
                    && !data.is_empty()
                {
                    frame.events.push(data.clone());
                }
            }
        }

        let mut tags = Vec::with_capacity(raw.meta.frame_tags.len());
        for t in raw.meta.frame_tags {
            if t.from > t.to || t.to >= frames.len() {
                return Err(AsepriteError::BadTag(t.name));
            }
            tags.push(AsepriteTag {
                direction: PlayDirection::from_aseprite(&t.direction),
                repeat: t.repeat.as_ref().and_then(parse_repeat),
                data: t.data.filter(|d| !d.is_empty()),
                name: t.name,
                from: t.from,
                to: t.to,
            });
        }

        let slices = raw
            .meta
            .slices
            .into_iter()
            .map(|s| {
                let mut keys: Vec<AsepriteSliceKey> = s
                    .keys
                    .into_iter()
                    .map(|k| AsepriteSliceKey {
                        frame: k.frame,
                        position: IVec2::new(k.bounds.x, k.bounds.y),
                        size: UVec2::new(k.bounds.w, k.bounds.h),
                        pivot: k.pivot.map(|p| IVec2::new(p.x, p.y)),
                    })
                    .collect();
                keys.sort_by_key(|k| k.frame);
                AsepriteSlice {
                    name: s.name,
                    data: s.data.filter(|d| !d.is_empty()),
                    keys,
                }
            })
            .collect();

        Ok(Self {
            format,
            frames,
            tags,
            slices,
            image: raw.meta.image,
            image_size: raw.meta.size.map(|s| UVec2::new(s.w, s.h)),
        })
    }
}

/// Aseprite writes `"repeat": "3"` (a string); accept numbers too.
fn parse_repeat(value: &serde_json::Value) -> Option<u32> {
    match value {
        serde_json::Value::String(s) => s.trim().parse().ok(),
        serde_json::Value::Number(n) => n.as_u64().and_then(|n| u32::try_from(n).ok()),
        _ => None,
    }
    .filter(|&n| n > 0)
}

#[derive(Deserialize)]
struct RawRect {
    #[serde(default)]
    x: i32,
    #[serde(default)]
    y: i32,
    w: u32,
    h: u32,
}

#[derive(Deserialize)]
struct RawSize {
    w: u32,
    h: u32,
}

#[derive(Deserialize)]
struct RawPoint {
    x: i32,
    y: i32,
}

fn default_duration() -> u32 {
    100
}

#[derive(Deserialize)]
struct RawFrame {
    #[serde(default)]
    filename: Option<String>,
    frame: RawRect,
    #[serde(default)]
    rotated: bool,
    #[serde(default)]
    trimmed: bool,
    #[serde(default, rename = "spriteSourceSize")]
    sprite_source_size: Option<RawRect>,
    #[serde(default, rename = "sourceSize")]
    source_size: Option<RawSize>,
    #[serde(default = "default_duration")]
    duration: u32,
}

/// `frames` as an array or as an object whose entries keep their document order (a plain
/// `serde_json::Map` would sort the keys, turning "f 10" before "f 2").
enum RawFrames {
    Array(Vec<RawFrame>),
    Hash(Vec<(String, RawFrame)>),
}

impl<'de> Deserialize<'de> for RawFrames {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FramesVisitor;

        impl<'de> Visitor<'de> for FramesVisitor {
            type Value = RawFrames;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array or an object of Aseprite frames")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<RawFrames, A::Error> {
                let mut out = Vec::new();
                while let Some(frame) = seq.next_element::<RawFrame>()? {
                    out.push(frame);
                }
                Ok(RawFrames::Array(out))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<RawFrames, A::Error> {
                let mut out = Vec::new();
                while let Some((key, frame)) = map.next_entry::<String, RawFrame>()? {
                    out.push((key, frame));
                }
                Ok(RawFrames::Hash(out))
            }
        }

        deserializer.deserialize_any(FramesVisitor)
    }
}

#[derive(Deserialize)]
struct RawTag {
    name: String,
    from: usize,
    to: usize,
    #[serde(default)]
    direction: String,
    #[serde(default)]
    repeat: Option<serde_json::Value>,
    #[serde(default)]
    data: Option<String>,
}

#[derive(Deserialize)]
struct RawSliceKey {
    frame: usize,
    bounds: RawRect,
    #[serde(default)]
    pivot: Option<RawPoint>,
}

#[derive(Deserialize)]
struct RawSlice {
    name: String,
    #[serde(default)]
    data: Option<String>,
    #[serde(default)]
    keys: Vec<RawSliceKey>,
}

#[derive(Deserialize)]
struct RawCel {
    frame: usize,
    #[serde(default)]
    data: Option<String>,
}

#[derive(Deserialize)]
struct RawLayer {
    #[serde(default)]
    cels: Vec<RawCel>,
}

#[derive(Deserialize, Default)]
struct RawMeta {
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    size: Option<RawSize>,
    #[serde(default, rename = "frameTags")]
    frame_tags: Vec<RawTag>,
    #[serde(default)]
    slices: Vec<RawSlice>,
    #[serde(default)]
    layers: Vec<RawLayer>,
}

#[derive(Deserialize)]
struct RawSheet {
    frames: RawFrames,
    #[serde(default)]
    meta: RawMeta,
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Array layout: 4 frames, the second trimmed, a pingpong tag with a repeat count, a pivot
    /// slice with two keys, a hand anchor and cel user data on frame 2.
    pub(crate) const ARRAY_JSON: &str = r##"{
      "frames": [
        { "filename": "hero 0.aseprite", "frame": { "x": 0, "y": 0, "w": 16, "h": 24 },
          "rotated": false, "trimmed": false,
          "spriteSourceSize": { "x": 0, "y": 0, "w": 16, "h": 24 },
          "sourceSize": { "w": 16, "h": 24 }, "duration": 100 },
        { "filename": "hero 1.aseprite", "frame": { "x": 16, "y": 0, "w": 10, "h": 20 },
          "rotated": false, "trimmed": true,
          "spriteSourceSize": { "x": 3, "y": 4, "w": 10, "h": 20 },
          "sourceSize": { "w": 16, "h": 24 }, "duration": 125 },
        { "filename": "hero 2.aseprite", "frame": { "x": 26, "y": 0, "w": 16, "h": 24 },
          "rotated": false, "trimmed": false,
          "spriteSourceSize": { "x": 0, "y": 0, "w": 16, "h": 24 },
          "sourceSize": { "w": 16, "h": 24 }, "duration": 100 },
        { "filename": "hero 3.aseprite", "frame": { "x": 42, "y": 0, "w": 16, "h": 24 },
          "rotated": false, "trimmed": false,
          "spriteSourceSize": { "x": 0, "y": 0, "w": 16, "h": 24 },
          "sourceSize": { "w": 16, "h": 24 }, "duration": 50 }
      ],
      "meta": {
        "app": "https://www.aseprite.org/", "version": "1.3.7", "image": "hero.png",
        "format": "RGBA8888", "size": { "w": 58, "h": 24 }, "scale": "1",
        "frameTags": [
          { "name": "walk_right", "from": 0, "to": 3, "direction": "forward", "color": "#000000ff" },
          { "name": "bob", "from": 1, "to": 3, "direction": "pingpong", "repeat": "2",
            "color": "#000000ff", "data": "loop-sfx" },
          { "name": "back", "from": 0, "to": 2, "direction": "pingpong_reverse", "color": "#000000ff" },
          { "name": "rev", "from": 0, "to": 3, "direction": "reverse", "color": "#000000ff" }
        ],
        "layers": [
          { "name": "body", "opacity": 255, "blendMode": "normal" },
          { "name": "events", "opacity": 255, "blendMode": "normal",
            "cels": [ { "frame": 2, "data": "footstep" } ] }
        ],
        "slices": [
          { "name": "pivot", "color": "#0000ffff", "keys": [
            { "frame": 0, "bounds": { "x": 4, "y": 20, "w": 8, "h": 4 }, "pivot": { "x": 4, "y": 4 } },
            { "frame": 2, "bounds": { "x": 5, "y": 20, "w": 8, "h": 4 }, "pivot": { "x": 4, "y": 4 } }
          ] },
          { "name": "hand", "color": "#ff0000ff", "data": "held item", "keys": [
            { "frame": 0, "bounds": { "x": 12, "y": 10, "w": 1, "h": 1 } }
          ] }
        ]
      }
    }"##;

    /// Hash layout with 12 frames so that sorted keys ("f 10" < "f 2") would scramble them.
    pub(crate) fn hash_json() -> String {
        let frames: Vec<String> = (0..12)
            .map(|i| {
                format!(
                    r#""f {i}.ase": {{ "frame": {{ "x": {x}, "y": 0, "w": 8, "h": 8 }},
                      "rotated": false, "trimmed": false,
                      "spriteSourceSize": {{ "x": 0, "y": 0, "w": 8, "h": 8 }},
                      "sourceSize": {{ "w": 8, "h": 8 }}, "duration": {d} }}"#,
                    x = i * 8,
                    d = 100 + i,
                )
            })
            .collect();
        format!(
            r#"{{ "frames": {{ {} }}, "meta": {{ "image": "f.png", "size": {{ "w": 96, "h": 8 }},
                "frameTags": [ {{ "name": "all", "from": 0, "to": 11, "direction": "forward" }} ] }} }}"#,
            frames.join(",")
        )
    }

    #[test]
    fn parses_array_layout_with_trim_tags_slices_and_cel_data() {
        let sheet = AsepriteSheet::parse(ARRAY_JSON).unwrap();
        assert_eq!(sheet.format, FrameListFormat::Array);
        assert_eq!(sheet.frames.len(), 4);
        assert_eq!(sheet.image.as_deref(), Some("hero.png"));
        assert_eq!(sheet.image_size, Some(UVec2::new(58, 24)));

        let f1 = &sheet.frames[1];
        assert_eq!(f1.name.as_deref(), Some("hero 1.aseprite"));
        assert!(f1.trimmed);
        assert_eq!(f1.rect, SpriteRect::new(16, 0, 10, 20));
        assert_eq!(f1.trim_offset, IVec2::new(3, 4));
        assert_eq!(f1.source_size, UVec2::new(16, 24));
        assert_eq!(f1.duration_ms, 125);
        assert_eq!(sheet.frames[2].events, vec!["footstep".to_owned()]);
        assert!(sheet.frames[0].events.is_empty());

        let bob = sheet.tags.iter().find(|t| t.name == "bob").unwrap();
        assert_eq!((bob.from, bob.to), (1, 3));
        assert_eq!(bob.direction, PlayDirection::PingPong);
        assert_eq!(bob.repeat, Some(2));
        assert_eq!(bob.data.as_deref(), Some("loop-sfx"));
        let directions: Vec<_> = sheet.tags.iter().map(|t| t.direction).collect();
        assert_eq!(
            directions,
            vec![
                PlayDirection::Forward,
                PlayDirection::PingPong,
                PlayDirection::PingPongReverse,
                PlayDirection::Reverse
            ]
        );

        let pivot = &sheet.slices[0];
        assert_eq!(pivot.name, "pivot");
        assert_eq!(pivot.key_at(1).unwrap().position, IVec2::new(4, 20));
        assert_eq!(pivot.key_at(3).unwrap().position, IVec2::new(5, 20));
        assert_eq!(pivot.key_at(0).unwrap().pivot, Some(IVec2::new(4, 4)));
        let hand = &sheet.slices[1];
        assert_eq!(hand.data.as_deref(), Some("held item"));
        assert_eq!(hand.key_at(3).unwrap().size, UVec2::ONE);
    }

    #[test]
    fn parses_hash_layout_in_document_order() {
        let sheet = AsepriteSheet::parse(&hash_json()).unwrap();
        assert_eq!(sheet.format, FrameListFormat::Hash);
        assert_eq!(sheet.frames.len(), 12);
        for (i, f) in sheet.frames.iter().enumerate() {
            assert_eq!(f.name.as_deref(), Some(format!("f {i}.ase").as_str()));
            assert_eq!(f.rect.x, i as u32 * 8);
            assert_eq!(f.duration_ms, 100 + i as u32);
            assert!(!f.trimmed);
        }
    }

    #[test]
    fn rejects_bad_input() {
        assert!(matches!(
            AsepriteSheet::parse("{"),
            Err(AsepriteError::Json(_))
        ));
        assert_eq!(
            AsepriteSheet::parse(r#"{"frames": []}"#),
            Err(AsepriteError::NoFrames)
        );
        let rotated = r#"{"frames": [{"frame": {"x":0,"y":0,"w":1,"h":1}, "rotated": true}]}"#;
        assert_eq!(
            AsepriteSheet::parse(rotated),
            Err(AsepriteError::RotatedFrame(0))
        );
        let bad_tag = r#"{"frames": [{"frame": {"x":0,"y":0,"w":1,"h":1}}],
            "meta": {"frameTags": [{"name": "x", "from": 0, "to": 1}]}}"#;
        assert_eq!(
            AsepriteSheet::parse(bad_tag),
            Err(AsepriteError::BadTag("x".into()))
        );
        // Minimal frames default to 100 ms, untrimmed, source size = frame size.
        let minimal = AsepriteSheet::parse(r#"{"frames": [{"frame": {"w":3,"h":2}}]}"#).unwrap();
        assert_eq!(minimal.frames[0].duration_ms, 100);
        assert_eq!(minimal.frames[0].source_size, UVec2::new(3, 2));
    }
}
