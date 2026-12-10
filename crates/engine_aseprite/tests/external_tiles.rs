#![cfg(feature = "import")]
use engine_aseprite::{ExternalFile, decode, import::resolve_external_tilesets};
use std::collections::BTreeMap;
const SOURCE: &[u8] = include_bytes!("../../../testdata/aseprite/tilemap.aseprite");
#[test]
fn external_resolution_is_explicit_atomic_and_matches_the_embedded_export() {
    let mut doc = decode(SOURCE).unwrap();
    let expected = doc.render_frame(0).unwrap();
    let path = String::from("tiles/world.aseprite");
    doc.externals.insert(
        29,
        ExternalFile {
            kind: 1,
            path: path.clone(),
        },
    );
    for set in &mut doc.tilesets {
        set.pixels = None;
        set.external = Some([29, set.id]);
    }
    assert!(doc.render_frame(0).is_err());
    assert!(resolve_external_tilesets(&mut doc, &BTreeMap::new()).is_err());
    let allowed = BTreeMap::from([(path, SOURCE)]);
    let id = doc.tilesets[1].id;
    doc.tilesets[1].external = Some([29, 901]);
    assert!(resolve_external_tilesets(&mut doc, &allowed).is_err());
    assert!(doc.tilesets.iter().all(|set| set.pixels.is_none()));
    doc.tilesets[1].external = Some([29, id]);
    resolve_external_tilesets(&mut doc, &allowed).unwrap();
    assert_eq!(doc.render_frame(0).unwrap(), expected);
}
#[test]
fn project_inputs_must_be_relative_and_have_matching_authored_dimensions() {
    let mut doc = decode(SOURCE).unwrap();
    doc.tilesets[0].external = Some([1, doc.tilesets[0].id]);
    doc.tilesets[0].pixels = None;
    doc.tilesets[0].width += 1;
    for path in [
        "../other.aseprite",
        "/other.aseprite",
        "https://example.invalid/art",
        "a%2fb",
        "x?z",
    ] {
        doc.externals.insert(
            1,
            ExternalFile {
                kind: 1,
                path: path.into(),
            },
        );
        assert!(
            resolve_external_tilesets(&mut doc, &BTreeMap::from([(path.into(), SOURCE)]))
                .unwrap_err()
                .to_string()
                .contains("project-relative")
        );
    }
    doc.externals.get_mut(&1).unwrap().path = String::from("library.aseprite");
    assert!(
        resolve_external_tilesets(
            &mut doc,
            &BTreeMap::from([("library.aseprite".into(), SOURCE)])
        )
        .unwrap_err()
        .to_string()
        .contains("dimensions")
    );
}
