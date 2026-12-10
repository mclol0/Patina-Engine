use engine_material::{MaterialDef, Parameter};
use std::collections::BTreeMap;
const DEMOS: [(&str, &str); 4] = [
    (
        include_str!("../../../testdata/materials/water.material.json"),
        include_str!("../../../testdata/materials/water.wgsl"),
    ),
    (
        include_str!("../../../testdata/materials/heat.material.json"),
        include_str!("../../../testdata/materials/heat.wgsl"),
    ),
    (
        include_str!("../../../testdata/materials/damage.material.json"),
        include_str!("../../../testdata/materials/damage.wgsl"),
    ),
    (
        include_str!("../../../testdata/materials/ink.material.json"),
        include_str!("../../../testdata/materials/ink.wgsl"),
    ),
];
#[test]
fn named_overrides_pack_with_a_stable_shape_and_finite_values() {
    let def: MaterialDef = serde_json::from_str(DEMOS[2].0).unwrap();
    let mut values = BTreeMap::from([("strength".into(), Parameter::Float(0.5))]);
    assert_eq!(
        def.parameters(&values).unwrap(),
        [[0.5, 0., 0., 0.], [1., 0.25, 0.05, 1.]]
    );
    values.insert("strength".into(), Parameter::Vec2([1., 0.]));
    assert!(def.parameters(&values).is_err());
    values.insert("strength".into(), Parameter::Float(f32::NAN));
    assert!(def.parameters(&values).is_err());
    values.clear();
    values.insert("other".into(), Parameter::Float(1.));
    assert!(def.parameters(&values).is_err());
}
#[test]
fn rejects_invalid_paths_and_duplicate_variable_names() {
    let mut def: MaterialDef = serde_json::from_str(DEMOS[0].0).unwrap();
    def.shader = "../water.wgsl".into();
    assert!(def.validate().is_err());
    def.shader = "water.wgsl".into();
    def.uniforms[1].name = def.uniforms[0].name.clone();
    assert!(def.validate().is_err());
    def.uniforms.clear();
    def.textures.push(engine_material::TextureDef {
        name: "mask".into(),
        path: "C:/scene.png".into(),
    });
    assert!(def.validate().is_err());
}
#[test]
#[cfg(feature = "compiler")]
fn compiler_names_authored_lines_and_translates_all_shipped_hooks() {
    for (doc, src) in DEMOS {
        let d: MaterialDef = serde_json::from_str(doc).unwrap();
        d.validate_hook(src).unwrap();
        d.validate_webgl2_hook(src).unwrap();
        let error = d
            .validate_hook("\nfn illegal() { let x = unknown_material_symbol; }")
            .unwrap_err();
        assert!(error.contains(&format!("{}:2", d.shader)), "{error}");
    }
    let d: MaterialDef = serde_json::from_str(DEMOS[1].0).unwrap();
    let extra = String::from(DEMOS[1].1) + "\n@group(6) @binding(0) var bad: texture_2d<f32>;";
    assert!(
        d.validate_hook(&extra).unwrap_err().contains("binding")
            || d.validate_hook(&extra)
                .unwrap_err()
                .contains("declare textures")
    );
}
