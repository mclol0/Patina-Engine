use super::*;

#[test]
fn bounded_playtest_and_profile_use_separate_grant_and_preserve_the_saved_scene() {
    let project = tempfile::tempdir().unwrap();
    let path = project.path().join("map.scene.json");
    initial().save_to_path(&path).unwrap();
    let before = std::fs::read(&path).unwrap();
    let args = json!({"scenario":"trigger-corridor","profile":true});
    {
        let mut reader = Client::new(project.path(), false);
        let tools = reader.rpc("tools/list", json!({}));
        assert!(
            !tools["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["name"] == "playtest_bot_run")
        );
        assert_eq!(
            reader.call("playtest_bot_run", args.clone(), false)["code"],
            "permission_denied"
        );
    }
    let mut c = Client::with_permissions(project.path(), false, true);
    let listed = c.rpc("tools/list", json!({}));
    let tool = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "playtest_bot_run")
        .unwrap();
    assert_eq!(
        tool["inputSchema"]["properties"]["scenario"]["enum"][0],
        "trigger-corridor"
    );
    assert!(
        c.call("docs_search", json!({"query":"CPU timing"}), true)["matches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["tool"] == "profile_get")
    );
    assert_eq!(
        c.call("playtest_bot_run", json!({"scenario":"external"}), false)["code"],
        "unknown_scenario"
    );
    let receipt = c.call("playtest_bot_run", args.clone(), true);
    assert_eq!(receipt["report"]["ticks"], 22);
    assert_eq!(receipt["report"]["assertions"], 5);
    let page = c.call(
        "profile_get",
        json!({"run_id":"1","first_frame":10,"limit":2}),
        true,
    );
    let frames = page["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0]["frame"], 10);
    assert!(
        frames[0]["systems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "corridor.walk" && s["calls"] == 1)
    );
    assert_eq!(
        c.call("profile_get", json!({"run_id":"1","limit":17}), false)["code"],
        "invalid_page"
    );
    let next = c.call("playtest_bot_run", args, true);
    assert_eq!(next["report"]["digest"], receipt["report"]["digest"]);
    assert_eq!(
        c.call("profile_get", json!({"run_id":"1"}), false)["code"],
        "no_capture"
    );
    let history = c.call("history_list", json!({}), true);
    assert_eq!(history["revision"], "0");
    assert!(
        history["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["actor"] == "stdio:test-studio" && a["tool"] == "playtest_bot_run")
    );
    assert_eq!(std::fs::read(path).unwrap(), before);
}

#[test]
fn town_gate_is_discoverable_and_reports_the_failed_door_without_replacing_a_good_capture() {
    let project = tempfile::tempdir().unwrap();
    initial()
        .save_to_path(&project.path().join("map.scene.json"))
        .unwrap();
    let mut host = Client::with_permissions(project.path(), false, true);
    let listed = host.rpc("tools/list", json!({}));
    let tool = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "playtest_bot_run")
        .unwrap();
    let scenarios = tool["inputSchema"]["properties"]["scenario"]["enum"]
        .as_array()
        .unwrap();
    assert!(
        scenarios.contains(&json!("town-gate")) && scenarios.contains(&json!("town-gate-closed"))
    );
    let good = host.call(
        "playtest_bot_run",
        json!({"scenario":"town-gate","profile":true}),
        true,
    );
    assert_eq!(good["report"]["ticks"], 360);
    assert_eq!(good["report"]["state"]["cell"], json!([21, 3]));
    let fault = host.call(
        "playtest_bot_run",
        json!({"scenario":"town-gate-closed"}),
        false,
    );
    assert_eq!(fault["tick"], 278);
    assert!(
        fault["message"]
            .as_str()
            .unwrap()
            .contains("\"gate_solid\":true")
    );
    let capture = host.call(
        "profile_get",
        json!({"run_id":good["run_id"],"first_frame":360}),
        true,
    );
    assert_eq!(capture["frames"][0]["frame"], 360);
}
