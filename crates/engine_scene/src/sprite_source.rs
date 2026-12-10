//! Stable authored reference to a natively imported Aseprite sheet or a PNG animation recipe.
use crate::{ComponentDescriptor, FieldKind, FieldSpec, registry::JsonField};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const COMPONENT: &str = "engine.sprite_source";

pub fn relative(path: &str) -> bool {
    !path.contains(['\\', ':', '\0'])
        && path.len() <= 1024
        && path
            .split('/')
            .all(|c| !matches!(c, "" | "." | "..") && !c.chars().any(char::is_control))
}
pub fn native(path: &str) -> bool {
    let suffix = path.rsplit('.').next().unwrap_or("");
    suffix.eq_ignore_ascii_case("ase") || suffix.eq_ignore_ascii_case("aseprite")
}
pub fn asset_path(path: &str) -> bool {
    relative(path) && (native(path) || path.ends_with(".sprite.json"))
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SpriteSource {
    pub source: String,
    pub sheet: String,
    pub clip: String,
}
impl Default for SpriteSource {
    fn default() -> Self {
        Self {
            source: String::new(),
            sheet: "merged".into(),
            clip: "default".into(),
        }
    }
}
fn key(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 4096 && !s.chars().any(char::is_control)
}
impl SpriteSource {
    pub fn validate(&self) -> Result<(), String> {
        if !self.source.is_empty() && !asset_path(&self.source) {
            return Err("expected project-relative .sprite.json, .ase or .aseprite".into());
        }
        if !key(&self.sheet) || !key(&self.clip) {
            return Err("expected nonempty sheet and clip keys".into());
        }
        Ok(())
    }
}
static KEY: JsonField = JsonField {
    id: "engine.sprite_source.key",
    schema: || json!({"type":"string","minLength":1,"maxLength":4096}),
    validate: |v| {
        v.as_str()
            .filter(|s| key(s))
            .map(|_| ())
            .ok_or_else(|| "expected a nonempty sprite key".into())
    },
};
const FIELDS: &[FieldSpec] = &[
    FieldSpec {
        name: "source",
        label: "Sprite asset",
        category: "Rendering",
        tooltip: "Project-relative .ase, .aseprite or .sprite.json.",
        step: None,
        hidden: false,
        default_value: || json!(""),
        kind: FieldKind::ValidatedJson(&JsonField {
            id: "engine.sprite_source.path",
            schema: || json!({"type":"string"}),
            validate: |v: &Value| {
                v.as_str()
                    .filter(|s| s.is_empty() || asset_path(s))
                    .map(|_| ())
                    .ok_or_else(|| "expected a project-relative sprite asset".into())
            },
        }),
    },
    FieldSpec {
        name: "sheet",
        label: "Sheet key",
        category: "Rendering",
        tooltip: "Merged sheet or the authored layer's stable key.",
        step: None,
        hidden: false,
        default_value: || json!("merged"),
        kind: FieldKind::ValidatedJson(&KEY),
    },
    FieldSpec {
        name: "clip",
        label: "Clip key",
        category: "Rendering",
        tooltip: "Stable PNG clip ID or the native animation tag name.",
        step: None,
        hidden: false,
        default_value: || json!("default"),
        kind: FieldKind::ValidatedJson(&KEY),
    },
];
pub fn descriptor() -> ComponentDescriptor {
    ComponentDescriptor {
        stable_id: COMPONENT,
        display_name: "Imported sprite animation",
        category: "Rendering",
        fields: FIELDS,
        default_json: || json!(SpriteSource::default()),
        serialize_entity: |world, e| {
            serde_json::to_value(&*world.get::<&SpriteSource>(e).ok()?).ok()
        },
        apply_to_entity: |world, e, value| {
            let r: SpriteSource =
                serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
            r.validate()?;
            world.insert_one(e, r).map_err(|e| e.to_string())
        },
    }
}
