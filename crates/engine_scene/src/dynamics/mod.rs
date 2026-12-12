//! Typed optional physics components. The authoring registry depends only on their data.
use crate::{ComponentDescriptor, FieldKind, FieldSpec, registry::JsonField};
use engine_physics_rapier2d::{Joint2d, RigidBody2d};
use serde_json::json;

const BODY_FIELD: FieldSpec = FieldSpec {
    name: "settings",
    label: "Rigid body",
    category: "Physics",
    tooltip: "Stable body ID, movement authority, collider (box, circle or convex polygon), contact layers and surface material.",
    default_value: || json!(RigidBody2d::default()),
    step: None,
    hidden: false,
    kind: FieldKind::ValidatedJson(&JsonField {
        id: "engine.rigid_body_2d.settings",
        schema: || serde_json::from_str(include_str!("body.schema.json")).expect("body schema"),
        validate: |v| {
            serde_json::from_value::<RigidBody2d>(v.clone())
                .map_err(|e| e.to_string())?
                .validate()
        },
    }),
};
const JOINT_FIELD: FieldSpec = FieldSpec {
    name: "settings",
    label: "Hinge joint",
    category: "Physics",
    tooltip: "Two stable body IDs and local anchors in pixels.",
    default_value: || json!({"id":"hinge","first":"anchor","second":"plank","anchor_first":[0,0],"anchor_second":[0,0]}),
    step: None,
    hidden: false,
    kind: FieldKind::ValidatedJson(&JsonField {
        id: "engine.joint_2d.settings",
        schema: || serde_json::from_str(include_str!("joint.schema.json")).expect("joint schema"),
        validate: |v| {
            serde_json::from_value::<Joint2d>(v.clone())
                .map_err(|e| e.to_string())?
                .validate()
        },
    }),
};
pub fn body() -> ComponentDescriptor {
    ComponentDescriptor {
        stable_id: "engine.rigid_body_2d",
        display_name: "2D rigid body",
        category: "Physics",
        fields: &[BODY_FIELD],
        default_json: || json!({"settings":(BODY_FIELD.default_value)()}),
        serialize_entity: |w, e| Some(json!({"settings":&*w.get::<&RigidBody2d>(e).ok()?})),
        apply_to_entity: |w, e, v| {
            let body: RigidBody2d =
                serde_json::from_value(v["settings"].clone()).map_err(|e| e.to_string())?;
            body.validate()?;
            w.insert_one(e, body).map_err(|e| e.to_string())
        },
    }
}
pub fn joint() -> ComponentDescriptor {
    ComponentDescriptor {
        stable_id: "engine.joint_2d",
        display_name: "2D hinge joint",
        category: "Physics",
        fields: &[JOINT_FIELD],
        default_json: || json!({"settings":(JOINT_FIELD.default_value)()}),
        serialize_entity: |w, e| Some(json!({"settings":&*w.get::<&Joint2d>(e).ok()?})),
        apply_to_entity: |w, e, v| {
            let joint: Joint2d =
                serde_json::from_value(v["settings"].clone()).map_err(|e| e.to_string())?;
            joint.validate()?;
            w.insert_one(e, joint).map_err(|e| e.to_string())
        },
    }
}
