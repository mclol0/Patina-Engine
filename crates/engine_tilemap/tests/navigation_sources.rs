#![cfg(feature = "nav")]
use engine_scene::{
    SceneDocument,
    navigation::{NavigationDefinition, SceneNav},
};
use engine_tilemap::LdtkProject;
use serde_json::json;

#[test]
fn raw_ldtk_and_studio_reimport_bake_identical_navigation() {
    let mut project: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/small.ldtk")).unwrap();
    let tufts = &mut project["levels"][0]["layerInstances"][1];
    assert_eq!(tufts["__identifier"], "Tufts");
    tufts["__gridSize"] = json!(16);
    let mut stacked = tufts["gridTiles"][0].clone();
    stacked["px"] = json!([1, 0]);
    stacked["t"] = json!(5);
    tufts["gridTiles"].as_array_mut().unwrap().push(stacked);
    let text = project.to_string();
    let ldtk = LdtkProject::from_json(&text, "").unwrap();
    let level = ldtk.levels().next().unwrap();
    let mut doc = SceneDocument::from_ldtk_json(&text, Some(&level.identifier)).unwrap();
    let metadata = json!({"min":[-20,-20],"max":[40,40],"layers":[{"name":"Collision","solid":[2]},{"name":"Ground","terrain":{"1":1,"2":2,"3":3}},{"name":"Collision_AutoTiles","terrain":{"5":9}},{"name":"Tufts","solid":[4],"terrain":{"6":8}}]});
    doc.properties.insert("navigation".into(), metadata.clone());
    doc.properties
        .insert("scene_id".into(), json!("first-town"));
    let imported = doc
        .reimport_ldtk_json(&text, Some(&level.identifier))
        .unwrap();
    assert_eq!(imported.properties["navigation"], metadata);
    assert_eq!(
        imported.persistent_key("renamed.scene.json").unwrap(),
        "first-town"
    );
    let studio = SceneNav::from_document(&imported).unwrap().build().unwrap();
    let stack = studio
        .tile(engine_scene::navigation::Cell::new(-2, -1))
        .unwrap();
    assert!(!stack.solid);
    assert_eq!(stack.terrain, 8);
    let definition: NavigationDefinition = serde_json::from_value(metadata).unwrap();
    let raw = SceneNav::from_source(level, doc.tile_size, definition)
        .unwrap()
        .build()
        .unwrap();
    let mut solid = false;
    let mut road = false;
    for y in -20..=40 {
        for x in -20..=40 {
            let p = engine_scene::navigation::Cell::new(x, y);
            let tile = studio.tile(p).unwrap();
            solid |= tile.solid;
            road |= tile.terrain != 0;
            assert_eq!(Some(tile), raw.tile(p), "{x},{y}");
        }
    }
    assert!(solid && road);
}
