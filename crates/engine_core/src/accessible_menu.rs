//! Portable retained-menu authoring and player accessibility preferences.
pub mod palette;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MenuDef {
    pub title: String,
    pub start: String,
    pub foreground: [u8; 3],
    pub background: [u8; 3],
    pub pages: BTreeMap<String, Page>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub heading: String,
    pub items: Vec<Item>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "snake_case", deny_unknown_fields)]
pub enum Item {
    Button {
        id: String,
        label: String,
        to: String,
    },
    TextInput {
        id: String,
        label: String,
        #[serde(default)]
        value: String,
    },
    Caption {
        id: String,
        speaker: String,
        text: String,
        #[serde(default)]
        cue: Option<String>,
    },
}
impl Item {
    pub fn id(&self) -> &str {
        match self {
            Self::Button { id, .. } | Self::TextInput { id, .. } | Self::Caption { id, .. } => id,
        }
    }
}
impl MenuDef {
    pub fn validate(&self) -> Result<(), String> {
        let text = |s: &str| !s.trim().is_empty() && s.len() <= 2048;
        let key = |s: &str| {
            !s.is_empty()
                && s.len() <= 80
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        };
        if !text(&self.title) || !self.pages.contains_key(&self.start) || self.pages.len() > 64 {
            return Err("expected a menu title and 1–64 pages including its starting page".into());
        }
        for (name, page) in &self.pages {
            if !key(name) || !text(&page.heading) || page.items.len() > 128 {
                return Err(format!("invalid page {name}"));
            }
            let mut ids = BTreeSet::new();
            for item in &page.items {
                if !key(item.id()) || !ids.insert(item.id()) {
                    return Err(format!("{name}: invalid or duplicate item {}", item.id()));
                }
                let valid = match item {
                    Item::Button { label, to, .. } => text(label) && self.pages.contains_key(to),
                    Item::TextInput { label, value, .. } => {
                        text(label) && value.len() <= 4096 && !value.chars().any(char::is_control)
                    }
                    Item::Caption {
                        speaker,
                        text: line,
                        cue,
                        ..
                    } => text(speaker) && text(line) && cue.as_ref().is_none_or(|s| key(s)),
                };
                if !valid {
                    return Err(format!(
                        "{name}/{}: check the label, destination or caption text",
                        item.id()
                    ));
                }
            }
        }
        Ok(())
    }
    /// WCAG 2.2 relative luminance of the authored opaque sRGB ink and background.
    pub fn contrast_ratio(&self) -> f64 {
        palette::contrast(self.foreground, self.background)
    }
    pub fn colors(&self, high_contrast: bool) -> ([u8; 3], [u8; 3]) {
        if high_contrast {
            ([255; 3], [0; 3])
        } else {
            (self.foreground, self.background)
        }
    }
}
