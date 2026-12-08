//! Sidecar v1 schema, `import-r2` and `to_light_proxy` (L2a addendum §4, tests 8 and 9).

mod fixture;

use engine_assets::{AssetServer, ImageAsset};
use engine_render::lighting::{
    ExitGroup, GableAxis, LightProxy, PartShape, ProxyError, ProxyPart, ReceiverMask,
};
use fixture::{file, r2_inputs};
use glam::{Vec2, Vec3};
use patina_proxy_fit::import::{R2_DROPPED_FIELDS, json_eq};
use patina_proxy_fit::sidecar::{PartDesc, Sidecar, SidecarError};
use serde_json::{Value, json};

fn r2() -> Value {
    serde_json::from_str(file("r2_generic.json")).expect("r2")
}

#[test]
fn light_preset_assertion() {
    let inp = r2_inputs();
    let base = r2();
    let sc = inp.import(file("r2_generic.json")).expect("import");
    // the sidecar never serializes a preset field
    let text = sc.to_json();
    let v: Value = serde_json::from_str(&text).expect("json");
    let mut lights = 0;
    for o in v["objects"].as_object().expect("objects").values() {
        for l in o["lights"].as_array().expect("lights") {
            lights += 1;
            let keys: Vec<&String> = l.as_object().expect("light").keys().collect();
            for k in &keys {
                assert!(
                    ["kind", "pos", "glow", "note"].contains(&k.as_str()),
                    "light key {k}"
                );
            }
        }
    }
    assert_eq!(lights, 3);
    // every conflicting preset field is an assertion failure (exit 1)
    for (k, bad) in [
        ("color", json!([241, 180, 120])),
        ("intensity", json!(0.46)),
        ("radius", json!(25)),
        ("bands", json!(5)),
    ] {
        let mut r = base.clone();
        r["objects"]["gable_house"]["lights"][1][k] = bad.clone();
        let e = inp
            .import(&r.to_string())
            .expect_err("conflicting preset field");
        assert_eq!(e.code, 1, "{k}");
        assert!(
            e.message
                .contains(&format!("{k} {bad} conflicts with the preset")),
            "{k}: {}",
            e.message
        );
    }
    // an equal value in another JSON form (integer for a float) is not a conflict
    let mut r = base.clone();
    r["objects"]["gable_house"]["lights"][2]["radius"] = json!(40);
    inp.import(&r.to_string()).expect("radius 40 == 40.0");
    // an unknown kind or light field is bad input (exit 2)
    let mut r = base.clone();
    r["objects"]["gable_house"]["lights"][0]["kind"] = json!("torch");
    assert_eq!(inp.import(&r.to_string()).expect_err("kind").code, 2);
    let mut r = base.clone();
    r["objects"]["gable_house"]["lights"][0]["falloff"] = json!(2);
    assert_eq!(inp.import(&r.to_string()).expect_err("field").code, 2);
    // a v1 sidecar carrying a preset field does not parse
    for k in ["color", "radius", "intensity", "bands"] {
        let mut s: Value = serde_json::from_str(&text).expect("json");
        s["objects"]["gable_house"]["lights"][0][k] = json!(1);
        assert!(
            matches!(
                Sidecar::from_json(&s.to_string()),
                Err(SidecarError::Schema(_))
            ),
            "{k} must not parse"
        );
    }
}

#[test]
fn sidecar_roundtrip_and_to_light_proxy() {
    let inp = r2_inputs();
    let base = r2();
    let sc = inp.import(file("r2_generic.json")).expect("import");
    assert_eq!(sc.version, 1);
    assert_eq!(sc.units, "world_px");
    let src = sc.source.as_ref().expect("source");
    assert_eq!(src.file, "r2_generic.json");
    assert_eq!(
        src.sha256,
        patina_proxy_fit::sha256::hex_digest(file("r2_generic.json").as_bytes())
    );

    // serde round trip, byte-stable
    let text = sc.to_json();
    let back = Sidecar::from_json(&text).expect("reads back");
    assert_eq!(back, sc);
    assert_eq!(back.to_json(), text);

    // lossless per the addendum: kept fields equal, dropped fields gone, slab renamed
    let v: Value = serde_json::from_str(&text).expect("json");
    for (name, o) in base["objects"].as_object().expect("objects") {
        let w = &v["objects"][name];
        for k in R2_DROPPED_FIELDS {
            assert!(w.get(k).is_none(), "{name}: dropped {k}");
        }
        for k in [
            "pivot_px",
            "class",
            "fit",
            "reviewed",
            "casts",
            "receiver",
            "wrap",
            "normal_strength",
            "alpha_cutoff",
            "texel_scale",
            "emissive_rects",
            "emissive_strength",
            "notes",
        ] {
            assert!(json_eq(&o[k], &w[k]), "{name}: {k}: {} vs {}", o[k], w[k]);
        }
        for k in ["emissive_tint", "receiver_mask", "proposed_lights"] {
            assert!(json_eq(&o[k], &w[k]), "{name}: {k}");
        }
        assert_eq!(w["image"], json!(format!("art/{name}.png")));
        assert_eq!(w["image_sha256"].as_str().map(str::len), Some(64));
    }
    let post = &v["objects"]["post_slab"]["proxy"][0];
    assert_eq!(post["type"], "silhouette");
    assert_eq!(post["carve"], true);
    assert_eq!(base["objects"]["post_slab"]["proxy"][0]["type"], "slab");
    let crop = &sc.objects["figure_crop"];
    assert!(crop.crop_to_bbox && crop.kit_name.is_none());
    assert_eq!(crop.pivot_px, [19, 58]);
    assert!(sc.objects["gable_house"].art_rows.is_some());
    assert_eq!(sc.objects["tree_round"].art_rows, None);

    // a derived field that disagrees, or an unknown field, fails the import
    let mut r = base.clone();
    r["objects"]["tree_round"]["contact"]["width"] = json!(69);
    assert_eq!(inp.import(&r.to_string()).expect_err("contact").code, 1);
    let mut r = base.clone();
    r["objects"]["tree_round"]["pivot_px"] = json!([87, 199]);
    assert_eq!(inp.import(&r.to_string()).expect_err("pivot").code, 1);
    let mut r = base.clone();
    r["objects"]["tree_round"]["screenfit_pass"] = json!(false);
    assert_eq!(
        inp.import(&r.to_string()).expect_err("screenfit_pass").code,
        1
    );
    let mut r = base.clone();
    r["objects"]["tree_round"]["shadow"] = json!(1);
    assert_eq!(
        inp.import(&r.to_string()).expect_err("object field").code,
        2
    );
    let mut r = base.clone();
    r["objects"]["tree_round"]["proxy"][0]["tilt"] = json!(1);
    assert_eq!(inp.import(&r.to_string()).expect_err("part field").code, 2);
    let mut r = base.clone();
    r["objects"]["post_slab"]["proxy"][0]["carve"] = json!(false);
    assert_eq!(
        inp.import(&r.to_string()).expect_err("uncarved slab").code,
        2
    );
    let mut r = base.clone();
    r["objects"]["gable_house"]["kit_name"] = json!("no_such_kit");
    assert_eq!(inp.import(&r.to_string()).expect_err("kit").code, 2);

    // to_light_proxy equals a hand-built proxy (exit groups in first-appearance order)
    let house = &sc.objects["gable_house"];
    let got = house
        .to_light_proxy(|_| unreachable!("no mask"))
        .expect("proxy");
    let b = |min: [f32; 3], max: [f32; 3], g: u8| {
        ProxyPart::new(PartShape::Box {
            min: Vec3::from_array(min),
            max: Vec3::from_array(max),
        })
        .in_exit_group(ExitGroup(g))
    };
    let want = LightProxy::new(vec![
        ProxyPart::new(PartShape::Gable {
            min: Vec2::new(-106.0, -85.0),
            max: Vec2::new(106.0, -12.0),
            eave: 70.0,
            ridge: 133.0,
            axis: GableAxis::Y,
        })
        .in_exit_group(ExitGroup(0)),
        b([-36.0, -12.0, 0.0], [36.0, 0.0, 10.0], 1),
        b([-114.0, -85.0, 64.0], [-106.0, -18.0, 70.0], 0),
        b([106.0, -85.0, 64.0], [114.0, -18.0, 70.0], 0),
    ])
    .with_wrap(0.5)
    .with_normal_strength(0.25)
    .with_alpha_cutoff(0.033333f64 as f32)
    .with_texel_scale(1.0);
    assert_eq!(got, want);

    // the receiver mask's group is the named exit group
    let tree = &sc.objects["tree_drape"];
    let mut server = AssetServer::new("");
    let h = server.insert(ImageAsset::solid(1, 1, [255; 4]));
    let hc = h.clone();
    let p = tree.to_light_proxy(move |m| {
        assert_eq!(m.group, "wood");
        hc
    });
    let p = p.expect("tree proxy");
    assert_eq!(p.receiver_mask, Some(ReceiverMask::new(h, ExitGroup(1))));
    assert!(p.parts[4].exit_group == Some(ExitGroup(1)) && !p.parts[4].casts);

    // nine parts: the tool's own cap, before validate()
    let mut nine = house.clone();
    while nine.proxy.len() < 9 {
        nine.proxy.push(house.proxy[1].clone());
    }
    assert_eq!(
        nine.to_light_proxy(|_| unreachable!()),
        Err(SidecarError::TooManyParts(9))
    );
    assert_eq!(nine.proxy_parts(), Err(SidecarError::TooManyParts(9)));
    let mut eight = house.clone();
    eight.proxy.truncate(1);
    while eight.proxy.len() < 8 {
        eight.proxy.push(house.proxy[1].clone());
    }
    assert!(eight.to_light_proxy(|_| unreachable!()).is_ok());
    // validate() errors pass through
    let mut bad = house.clone();
    if let PartDesc::Box { max, .. } = &mut bad.proxy[1] {
        max[2] = -1.0;
    }
    assert_eq!(
        bad.to_light_proxy(|_| unreachable!()),
        Err(SidecarError::Proxy(ProxyError::BadInterval { part: 1 }))
    );

    // schema: unknown fields anywhere, a wrong version or units, an uncarved silhouette
    for (path, k) in [
        ("", "extra"),
        ("/objects/gable_house", "shadow"),
        ("/objects/gable_house/proxy/0", "tilt"),
        ("/objects/gable_house/lights/0", "color"),
        ("/objects/tree_drape/receiver_mask", "invert"),
        ("/objects/gable_house/art_rows/eave", "col"),
    ] {
        let mut s = v.clone();
        s.pointer_mut(path)
            .and_then(Value::as_object_mut)
            .expect(path)
            .insert(k.into(), json!(1));
        assert!(
            matches!(
                Sidecar::from_json(&s.to_string()),
                Err(SidecarError::Schema(_))
            ),
            "{path}/{k}"
        );
    }
    let mut s = v.clone();
    s["version"] = json!(2);
    assert_eq!(
        Sidecar::from_json(&s.to_string()),
        Err(SidecarError::Version(2))
    );
    let mut s = v.clone();
    s["units"] = json!("texels");
    assert!(matches!(
        Sidecar::from_json(&s.to_string()),
        Err(SidecarError::Units(_))
    ));
    let mut s = v.clone();
    s["objects"]["post_slab"]["proxy"][0]["carve"] = json!(false);
    assert_eq!(
        Sidecar::from_json(&s.to_string()),
        Err(SidecarError::SilhouetteNotCarved { part: 0 })
    );
}
