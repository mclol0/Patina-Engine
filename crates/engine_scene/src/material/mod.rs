//! Reflected 2D post-material bindings on authored scene entities.
use crate::{ComponentDescriptor, FieldKind, FieldSpec, registry::JsonField};
use engine_material::Parameter;
use serde_json::{Value, json};
use std::collections::BTreeMap;
#[cfg(all(not(target_family = "wasm"), feature = "material-authoring"))]
pub mod project;

pub use engine_material::MaterialInstance2d;
pub const COMPONENT: &str = "engine.material2d";
pub fn material_path(s: &str) -> bool {
    engine_material::logical_path(s) && s.ends_with(".material.json")
}
fn parameter_schema() -> Value {
    let vector = |n| json!({"type":"array","items":{"type":"number"},"minItems":n,"maxItems":n});
    json!({"oneOf":[{"type":"number"},vector(2),vector(4)]})
}
pub fn definition_schema() -> Value {
    let name = json!({"type":"string","pattern":"^[A-Za-z][A-Za-z0-9_]{0,79}$"});
    json!({"type":"object","required":["id","shader","stage"],"additionalProperties":false,"properties":{
        "id":name,"shader":{"type":"string","description":"Project-relative .wgsl path."},
        "stage":{"enum":["post_lights","post_contact_shadows","post_bloom","post_depth_of_field","post_fog"]},
        "blend":{"enum":["replace","alpha","add"],"default":"replace"},"vertex_hook":{"type":"boolean","default":false},
        "uniforms":{"type":"array","maxItems":8,"items":{"type":"object","additionalProperties":false,"required":["name","default"],"properties":{"name":name,"default":parameter_schema()}}},
        "textures":{"type":"array","maxItems":2,"items":{"type":"object","additionalProperties":false,"required":["name","path"],"properties":{"name":name,"path":{"type":"string"}}}}
    }})
}
pub fn descriptor() -> ComponentDescriptor {
    ComponentDescriptor {
        stable_id: COMPONENT,
        display_name: "2D material",
        category: "Rendering",
        fields: &[
            FieldSpec {
                name: "material",
                label: "Material asset",
                category: "Rendering",
                tooltip: "Project-relative *.material.json defining this post effect.",
                default_value: || json!(""),
                step: None,
                hidden: false,
                kind: FieldKind::ValidatedJson(&JsonField {
                    id: "engine.material2d.path",
                    schema: || json!({"type":"string","description":"Project-relative .material.json, or empty to disable."}),
                    validate: |v| match v.as_str() {
                        Some(s) if s.is_empty() || material_path(s) => Ok(()),
                        _ => Err("expected a project-relative .material.json path".into()),
                    },
                }),
            },
            FieldSpec {
                name: "overrides",
                label: "Uniform overrides",
                category: "Rendering",
                tooltip: "Named scalar, vec2 and vec4 parameters. Omitted values use the material defaults.",
                default_value: || json!({}),
                step: None,
                hidden: false,
                kind: FieldKind::ValidatedJson(&JsonField {
                    id: "engine.material2d.overrides",
                    schema: || json!({"type":"object","additionalProperties":parameter_schema(),"maxProperties":8}),
                    validate: |v| {
                        let values: BTreeMap<String, Parameter> =
                            serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
                        if values.len() > 8 {
                            return Err(
                                "at most eight uniform overrides fit this material ABI".into()
                            );
                        }
                        Ok(())
                    },
                }),
            },
        ],
        default_json: || json!({"material":"","overrides":{}}),
        serialize_entity: |world, e| {
            serde_json::to_value(&*world.get::<&MaterialInstance2d>(e).ok()?).ok()
        },
        apply_to_entity: |world, e, value| {
            let data: MaterialInstance2d =
                serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
            if !data.material.is_empty() && !material_path(&data.material) {
                return Err("invalid material asset path".into());
            }
            world.insert_one(e, data).map_err(|e| e.to_string())
        },
    }
}
