#![cfg(feature = "aseprite-native")]
use engine_aseprite::import::{Layers, layer_identities};
use engine_assets::{AssetServer, ImageAsset};
#[cfg(not(target_family = "wasm"))]
use engine_core::Resources;
use engine_sprite::{
    AnimationPlayer,
    native::{
        ImportSettings, NativeSource, NativeSpriteLibrary, Pivot, PivotSpace, cook,
        cook_with_palette, decode,
    },
};
#[cfg(not(target_family = "wasm"))]
use glam::UVec2;
const GROUPS: &[u8] = include_bytes!("../../../testdata/aseprite/layers_and_tags.aseprite");
const INDEXED: &[u8] = include_bytes!("../../../testdata/aseprite/indexed.aseprite");
#[test]
fn cooked_pages_reconstruct_each_real_export_and_preserve_tags_and_timings() {
    let file = decode(GROUPS).unwrap();
    let s = ImportSettings {
        padding: 0,
        ..Default::default()
    };
    let mut cooked = cook(&file, &s, 16).unwrap();
    let cut = cooked.remove(0);
    assert_eq!(cut.key, "merged");
    assert!(cut.pages.len() > 1);
    let references: [&[u8]; 4] = [
        include_bytes!("../../../testdata/aseprite/layers_and_tags_01.png"),
        include_bytes!("../../../testdata/aseprite/layers_and_tags_02.png"),
        include_bytes!("../../../testdata/aseprite/layers_and_tags_03.png"),
        include_bytes!("../../../testdata/aseprite/layers_and_tags_04.png"),
    ];
    for ((i, frame), png) in cut.sheet.frames.iter().enumerate().zip(references) {
        let im = &cut.pages[cut.frame_pages[i]];
        let mut actual = ImageAsset::solid(16, 16, [0; 4]);
        for y in 0..frame.rect.height {
            let src = ((frame.rect.y + y) * im.width + frame.rect.x) as usize * 4;
            let dst =
                ((frame.trim_offset.y as u32 + y) * 16 + frame.trim_offset.x as u32) as usize * 4;
            let n = frame.rect.width as usize * 4;
            actual.rgba8[dst..dst + n].copy_from_slice(&im.rgba8[src..src + n]);
        }
        let expected = ImageAsset::from_png_bytes(png).unwrap();
        assert_eq!(actual.rgba8, expected.rgba8, "exported frame {i}");
        assert_eq!(frame.duration_ms, u32::from(file.frames[i].duration_ms));
    }
    assert_eq!(
        cut.sheet
            .tags
            .iter()
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>(),
        ["T1", "T3", "T2"]
    );
}
#[test]
fn hidden_layers_selection_stable_keys_local_pivots_ninepatch_and_indexed_palette_swap() {
    let file = decode(GROUPS).unwrap();
    let hidden = layer_identities(&file)
        .unwrap()
        .into_iter()
        .find(|l| !l.visible && !l.reference)
        .unwrap();
    let mut settings = ImportSettings {
        layers: Layers::Selected(vec![hidden.key.clone()]),
        pivot_space: PivotSpace::Local,
        pivot: Pivot::BottomRight,
        pivot_slice: None,
        pixels_per_unit: 32.,
        ..Default::default()
    };
    assert!(cook(&file, &settings, 128).is_err());
    settings.include_hidden = true;
    let mut sheets = cook(&file, &settings, 128).unwrap();
    let solo = sheets.remove(0);
    assert_eq!(solo.key, hidden.key);
    assert_eq!(solo.pixels_per_unit, 32.);
    for (i, f) in solo.sheet.frames.iter().enumerate() {
        assert_eq!(
            solo.pivots[i],
            f.trim_offset.as_vec2() + f.rect.size().as_vec2()
        );
    }
    let d = NativeSource::from_bytes(
        include_bytes!("../../../testdata/aseprite/slice_advanced.aseprite"),
        Default::default(),
    )
    .unwrap();
    let slice = &d.file.slices[1];
    assert_eq!(
        d.slice(&slice.name, 0)
            .unwrap()
            .center
            .as_ref()
            .unwrap()
            .width,
        2
    );
    let idx = decode(INDEXED).unwrap();
    let base = cook(&idx, &Default::default(), 128).unwrap();
    let mut colors = idx.frames[0].palette.as_ref().clone();
    for c in &mut colors {
        c.rgba = [219, 31, 193, c.rgba[3]];
    }
    let recolor = cook_with_palette(&idx, &Default::default(), 128, Some(&colors)).unwrap();
    assert_ne!(base[0].pages[0].rgba8, recolor[0].pages[0].rgba8);
    assert_eq!(idx.frames[0].palette.as_ref().len(), colors.len());
}
#[test]
fn untagged_default_and_declared_page_budget_reject_before_install() {
    let mut server = AssetServer::new("");
    let mut lib = NativeSpriteLibrary::new(128, 10).unwrap();
    let h =
        lib.track(server.insert(NativeSource::from_bytes(INDEXED, Default::default()).unwrap()));
    lib.sync(&mut server);
    assert!(lib.error(&h).unwrap().contains("game budget"));
    assert_eq!(lib.page_bytes(), 0);
    let mut ok = NativeSpriteLibrary::default();
    ok.track(h.clone());
    ok.sync(&mut server);
    let anim = ok.animation(&h, "merged").unwrap();
    let set = server.get(anim).unwrap();
    assert_eq!(set.clips()[0].name.as_ref(), "default");
    let mut player = AnimationPlayer::new(anim.clone()).with_clip("default");
    assert!(player.tick(set, 60.));
    assert_eq!(player.current_frame(), Some(0));
    assert!(
        cook(
            &server.get(&h).unwrap().file,
            &ImportSettings::default(),
            16
        )
        .is_err()
    );
}
#[cfg(not(target_family = "wasm"))]
#[test]
fn desktop_watch_reloads_source_and_sidecar_under_live_handles_and_invalid_edits_keep_last_good() {
    use std::{
        fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/aseprite-proof")
        .join(format!(
            "watch-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("book.aseprite"), GROUPS).unwrap();
    let mut server = AssetServer::new(path.to_string_lossy());
    let mut lib = NativeSpriteLibrary::default();
    let mut resources = Resources::new();
    let h = lib.load(&mut server, "book.aseprite");
    let pump = |server: &mut AssetServer, lib: &mut NativeSpriteLibrary, res: &mut Resources| {
        server.pump(res);
        lib.sync(server);
    };
    pump(&mut server, &mut lib, &mut resources);
    let set = lib.animation(&h, "merged").unwrap().clone();
    let image = server.get(&set).unwrap().image.clone();
    let first = server.revision(&set).unwrap();
    let settings = path.join("book.aseprite.import.json");
    fs::write(
        &settings,
        br#"{"schema_version":1,"trim":false,"padding":3,"pixels_per_unit":20}"#,
    )
    .unwrap();
    pump(&mut server, &mut lib, &mut resources);
    assert_eq!(lib.animation(&h, "merged"), Some(&set));
    assert!(server.revision(&set).unwrap() > first);
    let book = server.get(&set).unwrap();
    assert_eq!(book.image, image);
    assert_eq!(book.frame(0).unwrap().rect.x, 3);
    assert_eq!(book.pixels_per_unit(), 20.);
    let good = server.revision(&set).unwrap();
    fs::write(&settings, "{").unwrap();
    pump(&mut server, &mut lib, &mut resources);
    assert!(lib.error(&h).unwrap().contains("import.json"));
    assert_eq!(server.revision(&set), Some(good));
    fs::write(&settings, vec![b' '; 65537]).unwrap();
    pump(&mut server, &mut lib, &mut resources);
    assert!(lib.error(&h).unwrap().contains("byte asset limit"));
    fs::remove_file(&settings).unwrap();
    fs::write(path.join("book.aseprite"), INDEXED).unwrap();
    pump(&mut server, &mut lib, &mut resources);
    assert!(lib.error(&h).is_none());
    assert_eq!(lib.animation(&h, "merged"), Some(&set));
    assert!(server.get(&set).unwrap().has_clip("default"));
    assert_eq!(
        server.get(&set).unwrap().frame(0).unwrap().source_size,
        UVec2::splat(64)
    );
    assert_eq!(server.get(&set).unwrap().image, image);
    lib.release(&mut server, &h);
    assert_eq!(lib.page_bytes(), 0);
    drop(set);
    drop(image);
    drop(h);
    fs::remove_dir_all(path).unwrap();
}
