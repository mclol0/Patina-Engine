use engine_assets::{AssetServer, ImageAsset};
use engine_core::Transform;
use engine_render::Sprite;
#[cfg(not(target_family = "wasm"))]
use engine_render::lighting::LightProxy;
use engine_sprite::ProxySidecarAsset;
use serde_json::{Value, json};

fn object(height: f32) -> Value {
    json!({"image":"prop.png","image_sha256":"test","pivot_px":[2,3],"class":"small_prop",
        "fit":"reviewed","reviewed":true,"proxy":[{"type":"box","min":[-1,-2,0],"max":[1,0,height]}]})
}

fn document(obj: Value) -> String {
    json!({"version":1,"units":"world_px","objects":{"prop":obj}}).to_string()
}

#[test]
fn whole_sidecar_validation_and_density_registration() {
    let mut one = object(3.0);
    let mut hd = one.clone();
    hd["texel_scale"] = json!(0.5);
    hd["pivot_px"] = json!([4, 6]);
    let mut server = AssetServer::new("");
    let image = server.insert(ImageAsset::solid(4, 6, [255; 4]));
    for obj in [one.clone(), hd] {
        let doc = ProxySidecarAsset::decode("prop.proxy.json", &document(obj)).unwrap();
        let mut transform = Transform::from_xy(7.0, 8.0).with_scale_2d(1.5);
        let mut sprite = Sprite::new(image.clone());
        assert!(doc.register_sprite("prop", &mut sprite, &mut transform));
        assert_eq!(
            sprite.pivot * transform.scale.truncate(),
            glam::vec2(3.0, 4.5)
        );
        let scale = doc.object("prop").unwrap().texel_scale as f32;
        assert_eq!(transform.scale.x / scale, 1.5);
    }
    one["proxy"][0]["min"] = json!([4, 0, 1]);
    let bad = json!({"version":1,"units":"world_px","objects":{"ok":object(2.0),"bad":one}});
    assert!(
        ProxySidecarAsset::decode("prop.proxy.json", &bad.to_string())
            .unwrap_err()
            .contains("bad")
    );
}

#[cfg(not(target_family = "wasm"))]
mod desktop {
    use super::*;
    use engine_assets::{AssetLoadState, AssetManifest, AssetPlugin};
    use engine_core::{App, AppConfig, Entity};
    use engine_render::lighting::{LitSurface, PartShape, SpriteEmissive};
    use engine_sprite::{SpriteAnimationPlugin, SpriteProxyBinding};
    use std::{
        fs,
        path::{Path, PathBuf},
        time::{Duration, SystemTime},
    };

    struct TestDir(PathBuf);
    impl TestDir {
        fn new(test: &str) -> Self {
            let root = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target")
                .join(format!("proxy-test-{test}-{}", std::process::id()));
            fs::create_dir_all(&root).unwrap();
            Self(root)
        }
        fn app(&self) -> App {
            let mut app = App::new(AppConfig::default());
            app.add_plugin(AssetPlugin {
                base_dir: self.0.to_str().unwrap().into(),
            });
            app.add_plugin(SpriteAnimationPlugin);
            app
        }
        fn write(&self, path: &str, data: &[u8], n: u64) {
            let path = self.0.join(path);
            fs::write(&path, data).unwrap();
            fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + n))
                .unwrap();
        }
    }
    impl Drop for TestDir {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    fn frame(app: &mut App) {
        app.tick_frame_with_dt(Duration::from_millis(17));
    }
    fn height(app: &App, e: Entity) -> Option<f32> {
        let proxy = app.world.get::<&LightProxy>(e).ok()?;
        let PartShape::Box { max, .. } = proxy.parts[0].shape else {
            panic!("expected box");
        };
        Some(max.z)
    }

    #[test]
    fn watcher_recovers_and_updates_existing_entities_atomically() {
        let dir = TestDir::new("reload");
        let mut app = dir.app();
        let server = app.resources.get_mut::<AssetServer>().unwrap();
        let handle = ProxySidecarAsset::load(server, "props.lighting.json");
        let binding = SpriteProxyBinding::new(handle.clone(), "prop");
        let a = app.world.spawn((binding.clone(),));
        let b = app.world.spawn((binding,));
        frame(&mut app);
        assert!(matches!(
            app.resources.get::<AssetServer>().unwrap().state(&handle),
            AssetLoadState::Failed(_)
        ));
        let mut first = object(3.0);
        first["emissive_rects"] = json!([[-1, -2, 0, 0]]);
        dir.write("props.lighting.json", document(first).as_bytes(), 1);
        frame(&mut app);
        assert_eq!(height(&app, a), Some(3.0));
        assert!(app.world.get::<&SpriteEmissive>(a).is_ok());
        assert!(std::sync::Arc::ptr_eq(
            &app.world.get::<&LightProxy>(a).unwrap().parts,
            &app.world.get::<&LightProxy>(b).unwrap().parts
        ));
        dir.write("props.lighting.json", b"{}", 2);
        frame(&mut app);
        assert!(matches!(
            app.resources.get::<AssetServer>().unwrap().state(&handle),
            AssetLoadState::Failed(_)
        ));
        assert_eq!(height(&app, b), Some(3.0));
        dir.write("props.lighting.json", document(object(7.0)).as_bytes(), 3);
        frame(&mut app);
        assert_eq!(height(&app, a), Some(7.0));
        assert!(app.world.get::<&SpriteEmissive>(a).is_err());
        app.world.remove_one::<SpriteProxyBinding>(a).unwrap();
        frame(&mut app);
        assert_eq!(height(&app, a), None);
        assert_eq!(height(&app, b), Some(7.0));
        dir.write(
            "props.lighting.json",
            br#"{"version":1,"units":"world_px","objects":{}}"#,
            4,
        );
        frame(&mut app);
        assert_eq!(height(&app, b), None);
        assert!(app.world.get::<&LitSurface>(b).is_err());
    }

    #[test]
    fn relative_mask_uses_manifest_and_revalidates_pixels_and_size() {
        let dir = TestDir::new("mask");
        let mut obj = object(3.0);
        obj["proxy"][0]["exit_group"] = json!("trunk");
        obj["proxy"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"ellipsoid","center":[0,-1,2],"radii":[1,1,1]}));
        obj["receiver_mask"] =
            json!({"path":"../masks/prop.png","group":"trunk","rule":"alpha > 8"});
        dir.write("hashed-kit.json", document(obj).as_bytes(), 1);
        let mut app = dir.app();
        let server = app.resources.get_mut::<AssetServer>().unwrap();
        let mut manifest = AssetManifest::default();
        manifest
            .files
            .insert("props/kit.proxy.json".into(), "hashed-kit.json".into());
        manifest
            .files
            .insert("masks/prop.png".into(), "hashed-mask.png".into());
        server.set_manifest(manifest);
        let image = server.insert(ImageAsset::solid(1, 1, [255; 4]));
        let mask = server.load_image("masks/prop.png");
        let handle = ProxySidecarAsset::load(server, "props/kit.proxy.json");
        let e = app
            .world
            .spawn((SpriteProxyBinding::new(handle, "prop"), Sprite::new(image)));
        frame(&mut app);
        assert_eq!(height(&app, e), None);
        // Store a real greyscale PNG at the manifest-resolved path after the initial failure.
        let png = png_1x1([128, 128, 128, 255]);
        dir.write("hashed-mask.png", &png, 2);
        frame(&mut app);
        assert_eq!(
            app.world
                .get::<&LightProxy>(e)
                .unwrap()
                .receiver_mask
                .as_ref()
                .unwrap()
                .image,
            mask
        );
        dir.write("hashed-mask.png", &png_1x1([255, 0, 0, 255]), 3);
        frame(&mut app);
        assert_eq!(height(&app, e), None);
        dir.write("hashed-mask.png", &png, 4);
        frame(&mut app);
        assert_eq!(height(&app, e), Some(3.0));
        app.world.get::<&mut Sprite>(e).unwrap().source_rect =
            Some(engine_render::SpriteRect::new(0, 0, 2, 1));
        frame(&mut app);
        assert_eq!(height(&app, e), None);
    }

    fn png_1x1(color: [u8; 4]) -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&color)
                .unwrap();
        }
        bytes
    }

    #[cfg(feature = "scene")]
    #[test]
    fn serialized_prefab_binds_without_game_glue() {
        use engine_scene::{
            ComponentRegistry, EntityRecord, PrefabDocument, PrefabRegistry, SceneDocument,
            SceneProxySource,
        };
        let dir = TestDir::new("prefab");
        dir.write("props.proxy.json", document(object(5.0)).as_bytes(), 1);
        let mut app = dir.app();
        let registry = ComponentRegistry::with_engine_defaults();
        let mut prefabs = PrefabRegistry::default();
        prefabs.register(
            PrefabDocument::new("prop", "Prop", "Scenery").with_component(
                "engine.proxy_sidecar",
                json!({"sidecar":"props.proxy.json","object":"prop"}),
            ),
        );
        let mut scene = SceneDocument::new_template("yard", 16);
        let id = scene.allocate_entity_id();
        scene.entities.insert(
            id,
            EntityRecord {
                extra: Default::default(),
                id,
                prefab: Some("prop".into()),
                components: Default::default(),
            },
        );
        let placed = scene
            .instantiate(&mut app.world, &registry, &prefabs)
            .unwrap()
            .scene_to_ecs[&id];
        frame(&mut app);
        frame(&mut app);
        assert_eq!(height(&app, placed), Some(5.0));
        app.world.remove_one::<SceneProxySource>(placed).unwrap();
        frame(&mut app);
        assert_eq!(height(&app, placed), None);
    }
}
