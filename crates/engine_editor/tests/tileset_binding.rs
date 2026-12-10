use engine_editor::StudioState;
#[test]
fn paint_with_a_relative_tileset_and_undo_the_binding() {
    let mut studio = StudioState::new_with_sample();
    studio.new_blank_scene("Garden", 16);
    studio.active_layer = "Ground".into();
    studio.set_layer_tileset("../tiles/ground.png").unwrap();
    assert_eq!(
        studio
            .doc
            .layer("Ground")
            .unwrap()
            .tileset_rel_path
            .as_deref(),
        Some("../tiles/ground.png")
    );
    studio.undo().unwrap();
    assert!(
        studio
            .doc
            .layer("Ground")
            .unwrap()
            .tileset_rel_path
            .is_none()
    );
    studio.redo().unwrap();
    let encoded = studio.doc.to_json_pretty().unwrap();
    let restored = engine_scene::SceneDocument::from_json(&encoded).unwrap();
    assert_eq!(
        restored
            .layer("Ground")
            .unwrap()
            .tileset_rel_path
            .as_deref(),
        Some("../tiles/ground.png")
    );
    assert!(studio.set_layer_tileset("/tmp/absolute.png").is_err());
    studio.active_layer = "Collision".into();
    assert!(studio.set_layer_tileset("ground.png").is_err());
}
