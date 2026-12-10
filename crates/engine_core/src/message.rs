//! Portable message keys and arguments for scenes, scripts and UI. Rendering and locale data live in engine_text.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Stable catalog key stored in authored text and dialogue.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct StringKey(pub String);

impl From<&str> for StringKey {
    fn from(key: &str) -> Self {
        Self(key.to_owned())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Argument {
    Text(String),
    Number(f64),
}

/// A message can be stored in a scene, passed in a dialogue cue, or bound to a menu label.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Message {
    pub key: StringKey,
    #[serde(default)]
    pub args: BTreeMap<String, Argument>,
}

impl Message {
    pub fn new(key: impl Into<StringKey>) -> Self {
        Self {
            key: key.into(),
            args: BTreeMap::new(),
        }
    }
}

impl From<String> for StringKey {
    fn from(key: String) -> Self {
        Self(key)
    }
}
