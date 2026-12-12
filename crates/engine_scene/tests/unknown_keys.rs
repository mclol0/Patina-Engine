//! A scene keeps the keys this Patina does not know through load and save (`extra` on the
//! document, its tile layers and its entities), and known fields are always written from the
//! typed fields.
use engine_scene::{SceneDocument, SceneEntityId};
use serde_json::{Value, json};

fn map() -> Value {
    let mut doc = SceneDocument::new_template("Kept", 32);
    let id = doc.allocate_entity_id();
    doc.entities.insert(
        id,
        engine_scene::EntityRecord {
            extra: Default::default(),
            id,
            prefab: None,
            components: [("engine.name".to_owned(), json!({"value": "Post"}))].into(),
        },
    );
    let mut v = serde_json::to_value(&doc).unwrap();
    v["x_top"] = json!({"nested": [1, {"deep": true}]});
    v["tile_layers"][1]["x_layer"] = json!(-3);
    v["entities"][id.0.to_string()]["x_entity"] = json!("tag");
    v
}

#[test]
fn unknown_keys_survive_load_and_save_at_every_level() {
    let original = map();
    let doc = SceneDocument::from_json(&original.to_string()).unwrap();
    assert_eq!(doc.extra["x_top"], original["x_top"]);
    assert_eq!(doc.tile_layers[1].extra["x_layer"], -3);
    assert_eq!(doc.entities[&SceneEntityId(1)].extra["x_entity"], "tag");
    let saved = doc.to_json_pretty().unwrap();
    let back: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(back, original, "nothing dropped, nothing changed");
    // A second load and save writes the same bytes.
    let again = SceneDocument::from_json(&saved).unwrap();
    assert_eq!(again, doc);
    assert_eq!(again.to_json_pretty().unwrap(), saved);
}

#[test]
fn an_edit_to_a_known_field_is_saved_beside_the_kept_keys() {
    let mut doc = SceneDocument::from_json(&map().to_string()).unwrap();
    doc.name = "Edited".to_owned();
    doc.tile_layers[1].visible = false;
    let back: Value = serde_json::from_str(&doc.to_json_pretty().unwrap()).unwrap();
    assert_eq!(back["name"], "Edited");
    assert_eq!(back["tile_layers"][1]["visible"], false);
    assert_eq!(back["x_top"], map()["x_top"]);
    assert_eq!(back["tile_layers"][1]["x_layer"], -3);
}
