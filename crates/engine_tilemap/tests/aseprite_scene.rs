#![cfg(all(
    feature = "scene",
    feature = "aseprite-native",
    not(target_family = "wasm")
))]
use engine_assets::{AssetPlugin, AssetServer};
use engine_core::{App, AppConfig, Entity};
use engine_scene::sprite_source::TileSource;
use engine_tilemap::{TileImportState, Tilemap, TilemapPlugin};
use std::{fs, path::Path, time::Duration};

fn tick(app: &mut App) {
    for _ in 0..4 {
        app.tick_frame_with_dt(Duration::from_millis(17));
    }
}
fn atlas(app: &App, entity: Entity) -> engine_assets::Handle<engine_assets::ImageAsset> {
    let map = app.world.get::<&Tilemap>(entity).unwrap();
    map.tileset_image(map.layers()[0].tileset_uid)
        .unwrap()
        .clone()
}

#[test]
fn shared_scene_maps_hot_reload_stable_atlases_retain_last_good_and_drop_the_last_binding() {
    let mut app = App::new(AppConfig::default());
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/aseprite-proof");
    fs::create_dir_all(&dir).unwrap();
    let temp = tempfile::tempdir_in(dir).unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/aseprite");
    let file = temp.path().join("world.aseprite");
    fs::copy(fixture.join("tilemap.aseprite"), &file).unwrap();
    app.add_plugin(AssetPlugin {
        base_dir: temp.path().to_string_lossy().into_owned(),
    })
    .add_extract_system(engine_render::extract_sprites)
    .add_plugin(TilemapPlugin);
    let reference = TileSource {
        source: "world.aseprite".into(),
        frame: 0,
        include_hidden: false,
    };
    let a = app.world.spawn((reference.clone(),));
    let b = app.world.spawn((reference,));
    tick(&mut app);
    let original = atlas(&app, a);
    assert_eq!(atlas(&app, b), original);
    let image = app
        .resources
        .get::<AssetServer>()
        .unwrap()
        .get(&original)
        .unwrap()
        .clone();
    fs::copy(fixture.join("tilemap_grayscale.aseprite"), &file).unwrap();
    tick(&mut app);
    let next = atlas(&app, a);
    assert_eq!(next, original);
    assert_eq!(atlas(&app, b), next);
    let gray = app
        .resources
        .get::<AssetServer>()
        .unwrap()
        .get(&next)
        .unwrap();
    assert_ne!(image.rgba8, gray.rgba8);
    assert!(
        gray.rgba8
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[3] == 0 || p[0] == p[1] && p[1] == p[2])
    );
    fs::write(&file, b"unfinished edit").unwrap();
    tick(&mut app);
    assert!(
        app.world
            .get::<&TileImportState>(a)
            .unwrap()
            .error
            .is_some()
    );
    assert_eq!(atlas(&app, a), original);
    fs::copy(fixture.join("tilemap_indexed.aseprite"), &file).unwrap();
    tick(&mut app);
    assert!(
        app.world
            .get::<&TileImportState>(a)
            .unwrap()
            .error
            .is_none()
    );
    app.world.get::<&mut TileSource>(a).unwrap().frame = 10;
    tick(&mut app);
    assert!(
        app.world
            .get::<&TileImportState>(a)
            .unwrap()
            .error
            .as_deref()
            .unwrap()
            .contains("frame")
    );
    assert_eq!(atlas(&app, a), original);
    app.world.remove_one::<TileSource>(a).unwrap();
    tick(&mut app);
    assert!(app.world.get::<&Tilemap>(a).is_err());
    assert_eq!(atlas(&app, b), original);
    app.world.despawn(b).unwrap();
    let id = original.id();
    drop(original);
    drop(next);
    tick(&mut app);
    assert!(!app.resources.get_mut::<AssetServer>().unwrap().unload(id));
}

#[test]
fn enrolled_source_relative_tile_images_reload_and_recover_under_the_same_scene_reference() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/aseprite");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    let temp = tempfile::tempdir_in(dir).unwrap();
    let folder = temp.path().join("art");
    fs::create_dir(&folder).unwrap();
    fs::copy(
        fixture.join("tilemap_external.aseprite"),
        folder.join("level.aseprite"),
    )
    .unwrap();
    let dependent = folder.join("tilemap.aseprite");
    fs::copy(fixture.join("tilemap.aseprite"), &dependent).unwrap();
    let mut app = App::new(AppConfig::default());
    app.add_plugin(AssetPlugin {
        base_dir: temp.path().to_string_lossy().into_owned(),
    })
    .add_extract_system(engine_render::extract_sprites)
    .add_plugin(TilemapPlugin);
    let id = app.world.spawn((TileSource {
        source: "art/level.aseprite".into(),
        ..Default::default()
    },));
    tick(&mut app);
    assert!(app.world.get::<&Tilemap>(id).is_err());
    assert!(
        app.world
            .get::<&TileImportState>(id)
            .unwrap()
            .error
            .as_deref()
            .unwrap()
            .contains("not enrolled")
    );
    let mut manifest = engine_assets::AssetManifest::default();
    manifest
        .files
        .insert("art/tilemap.aseprite".into(), "art/tilemap.aseprite".into());
    app.resources
        .get_mut::<AssetServer>()
        .unwrap()
        .set_manifest(manifest);
    tick(&mut app);
    let handle = atlas(&app, id);
    let rev = app
        .resources
        .get::<AssetServer>()
        .unwrap()
        .revision(&handle)
        .unwrap();
    fs::copy(fixture.join("tilemap_grayscale.aseprite"), &dependent).unwrap();
    tick(&mut app);
    assert!(
        app.world
            .get::<&TileImportState>(id)
            .unwrap()
            .error
            .as_deref()
            .unwrap()
            .contains("format")
    );
    assert_eq!(atlas(&app, id), handle);
    fs::copy(fixture.join("tilemap.aseprite"), &dependent).unwrap();
    tick(&mut app);
    assert!(
        app.world
            .get::<&TileImportState>(id)
            .unwrap()
            .error
            .is_none()
    );
    assert!(
        app.resources
            .get::<AssetServer>()
            .unwrap()
            .revision(&handle)
            .unwrap()
            > rev
    );
}
#[cfg(unix)]
#[test]
fn enrolled_files_are_confined_on_every_disk_reload() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    let temp = tempfile::tempdir_in(dir).unwrap();
    let base = temp.path().join("project");
    fs::create_dir(&base).unwrap();
    let path = base.join("image.aseprite");
    fs::write(&path, [1, 2]).unwrap();
    let mut app = App::new(AppConfig::default());
    app.add_plugin(AssetPlugin {
        base_dir: base.to_string_lossy().into_owned(),
    });
    let mut manifest = engine_assets::AssetManifest::default();
    manifest
        .files
        .insert("sheet.aseprite".into(), "image.aseprite".into());
    let server = app.resources.get_mut::<AssetServer>().unwrap();
    server.set_manifest(manifest);
    let h = server.load_enrolled_bytes("sheet.aseprite", 32).unwrap();
    tick(&mut app);
    assert_eq!(
        app.resources
            .get::<AssetServer>()
            .unwrap()
            .get(&h)
            .unwrap()
            .0,
        [1, 2]
    );
    let outside = temp.path().join("elsewhere.aseprite");
    fs::write(&outside, [4, 5, 6]).unwrap();
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(outside, &path).unwrap();
    tick(&mut app);
    let server = app.resources.get::<AssetServer>().unwrap();
    assert!(
        matches!(server.state(&h),engine_assets::AssetLoadState::Failed(s) if s.contains("outside"))
    );
    assert_eq!(server.get(&h).unwrap().0, [1, 2]);
}
