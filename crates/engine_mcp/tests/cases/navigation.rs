use super::*;
#[test]
fn author_collision_costs_and_a_directed_link_then_query_it_over_stdio() {
    let temp = tempfile::tempdir().unwrap();
    SceneDocument::new_template("Gate", 8)
        .save_to_path(&temp.path().join("map.scene.json"))
        .unwrap();
    let mut client = Client::new(temp.path(), true);
    let schema = client.call("scene_properties", json!({}), true);
    assert!(
        schema["fields"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["key"] == "navigation"
                && f["schema"]["properties"]["links"]["type"] == "array")
    );
    let cfg = json!({"min":[-1,0],"max":[1,0],"layers":[{"name":"Collision","solid":[1]}],
        "links":[{"id":"ladder","from":[-1,0],"to":[1,0],"cost":7}]});
    let edits = json!([{"op":"scene.property.set","field":"navigation","value":cfg},
                     {"op":"tile.paint","cell":[0,0],"layer":"Collision","tile":1}]);
    let mut batch =
        json!({"expected_revision":"0","label":"Gate navigation","edits":edits,"dry_run":true});
    let mut bad = batch.clone();
    bad["edits"][0]["value"]["links"][0]["cost"] = json!(0);
    client.call("transaction_apply", bad, false);
    let mut missing = batch.clone();
    missing["edits"][0]["value"]["layers"][0]["name"] = json!("Wrong name");
    let error = client.call("transaction_apply", missing, false);
    assert!(
        error
            .to_string()
            .contains("missing navigation layer Wrong name")
    );
    client.call("transaction_apply", batch.clone(), true);
    let forward = json!({"from":[-1,0],"to":[1,0]});
    assert_eq!(
        client.call("nav_path", forward.clone(), false)["code"],
        "invalid_navigation"
    );
    batch["dry_run"] = json!(false);
    client.call("transaction_apply", batch, true);
    let route = client.call("nav_path", forward.clone(), true);
    assert_eq!(route["status"], "found");
    assert_eq!(route["cost"], "7");
    assert_eq!(
        route["steps"].as_array().unwrap().last().unwrap()["link"],
        "ladder"
    );
    assert_eq!(
        client.call("nav_path", json!({"from":[1,0],"to":[-1,0]}), true)["status"],
        "no_path"
    );
    client.call("undo", revision(1), true);
    assert_eq!(
        client.call("nav_path", forward.clone(), false)["code"],
        "invalid_navigation"
    );
    client.call("redo", revision(2), true);
    client.call("scene_save", revision(3), true);
    drop(client);
    assert_eq!(
        Client::new(temp.path(), false).call("nav_path", forward, true),
        route
    );
}
