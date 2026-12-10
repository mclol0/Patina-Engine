//! RGBA references exported by Aseprite, with real files retained for WASI tests.
use engine_aseprite::{CelData, LayerKind, decode};
use std::io::Cursor;

fn png_rgba(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buf
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => buf.into_iter().flat_map(|v| [v, v, v, 255]).collect(),
        _ => unreachable!(),
    };
    (info.width, info.height, rgba)
}
fn check(name: &str, bytes: &[u8], frame: usize, reference: &[u8]) {
    let doc = decode(bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
    let rgba = doc
        .render_frame(frame)
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    let (w, h, expected) = png_rgba(reference);
    assert_eq!(
        (u32::from(doc.width), u32::from(doc.height)),
        (w, h),
        "{name}"
    );
    let mut worst = 0;
    let mut changed = 0;
    let mut first = None;
    for (i, (p, q)) in rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(expected.as_chunks::<4>().0)
        .enumerate()
    {
        // Exported PNGs can store arbitrary colour behind zero alpha.
        if p[3] == 0 && q[3] == 0 {
            continue;
        }
        let delta = p.iter().zip(q).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        if delta > 0 {
            changed += 1;
            worst = worst.max(delta);
            first.get_or_insert((i, *p, *q));
        }
    }
    assert_eq!(
        changed, 0,
        "{name} frame {frame}: largest difference {worst}, first {first:?}"
    );
}
macro_rules! file {
    ($stem:literal,$ext:literal) => {
        include_bytes!(concat!("../../../testdata/aseprite/", $stem, $ext))
    };
}
macro_rules! reference_tests{($($name:ident=$stem:literal),+$(,)?)=>{$(
    #[test] fn $name(){check($stem,file!($stem,".aseprite"),0,file!($stem,".png"));}
)+}}
reference_tests!(
    basic = "basic-16x16",
    background = "background",
    old_palette = "256_color_old_palette_chunk",
    gray = "grayscale",
    tilemap = "tilemap",
    tilemap_gray = "tilemap_grayscale",
    tilemap_indexed = "tilemap_indexed",
    multiple_tilemaps = "tilemap_multi",
    normal = "blend_normal",
    multiply = "blend_multiply",
    screen = "blend_screen",
    overlay = "blend_overlay",
    darken = "blend_darken",
    lighten = "blend_lighten",
    dodge = "blend_colordodge",
    burn = "blend_colorburn",
    hard_light = "blend_hardlight",
    soft_light = "blend_softlight",
    difference = "blend_difference",
    exclusion = "blend_exclusion",
    color = "blend_color",
    luminosity = "blend_luminosity",
    addition = "blend_addition",
    subtract = "blend_subtract",
    divide = "blend_divide"
);
#[test]
fn numbered_frames_match_editor_exports() {
    macro_rules! numbered{($stem:literal; $($i:expr=>$suffix:literal),+)=>{$(
        check($stem,file!($stem,".aseprite"),$i,file!($stem,$suffix));
    )+}}
    numbered!("layers_and_tags";0=>"_01.png",1=>"_02.png",2=>"_03.png",3=>"_04.png");
    numbered!("transparency";0=>"_01.png",1=>"_02.png");
    numbered!("linked_cels";0=>"_01.png",1=>"_02.png",2=>"_03.png");
    numbered!("indexed";0=>"_01.png");
}

#[test]
fn malformed_links_lengths_hierarchy_and_tile_values_return_errors() {
    let mut doc = decode(file!("basic-16x16", ".aseprite")).unwrap();
    let cel = doc.frames[0].cels.values_mut().next().unwrap();
    cel.data = CelData::Link(0);
    assert!(
        doc.render_frame(0)
            .unwrap_err()
            .to_string()
            .contains("cyclic")
    );
    doc.frames[0].cels.values_mut().next().unwrap().data = CelData::Pixels {
        width: 20,
        height: 20,
        bytes: vec![255; 12],
    };
    assert!(
        doc.render_frame(0)
            .unwrap_err()
            .to_string()
            .contains("payload")
    );
    doc.layers[0].depth = 64;
    assert!(
        doc.render_frame(0)
            .unwrap_err()
            .to_string()
            .contains("hierarchy")
    );
    assert!(doc.render_frame(usize::MAX).is_err());
    let mut doc = decode(file!("tilemap", ".aseprite")).unwrap();
    let id = doc
        .layers
        .iter()
        .position(|l| matches!(l.kind, LayerKind::Tilemap(_)))
        .unwrap() as u16;
    let cel = doc.frames[0].cels.get_mut(&id).unwrap();
    cel.x = 0;
    cel.y = 0;
    if let CelData::Tiles { bytes, .. } = &mut cel.data {
        bytes[..4].copy_from_slice(&0x1fff_ffffu32.to_le_bytes());
    } else {
        panic!("expected tilemap");
    }
    assert!(
        doc.render_frame(0)
            .unwrap_err()
            .to_string()
            .contains("tile ID")
    );
}

#[test]
fn hue_and_saturation_match_current_aseprite() {
    // These three historical corpus PNGs predate the equal-channel saturation fix.
    // The reference directory contains clean CLI exports from the same original files.
    macro_rules! current {
        ($name:literal) => {
            check(
                $name,
                file!($name, ".aseprite"),
                0,
                include_bytes!(concat!("fixtures/current/", $name, ".png")),
            );
        };
    }
    current!("blend_hue");
    current!("blend_saturation");
    current!("blend_saturation_bug");
}

fn layer(kind: LayerKind, depth: u16, opacity: u8) -> engine_aseprite::Layer {
    engine_aseprite::Layer {
        name: String::new(),
        kind,
        depth,
        blend: 0,
        flags: 1,
        opacity,
        uuid: None,
        user: Default::default(),
    }
}
fn cel(color: [u8; 4]) -> engine_aseprite::Cel {
    engine_aseprite::Cel {
        x: 0,
        y: 0,
        z: 0,
        opacity: 255,
        data: CelData::Pixels {
            width: 1,
            height: 1,
            bytes: color.into(),
        },
        user: Default::default(),
        precise_bounds: None,
    }
}

#[test]
fn legacy_groups_are_flattened_and_isolated_groups_apply_alpha_once() {
    let mut doc = decode(file!("basic-16x16", ".aseprite")).unwrap();
    doc.format = engine_aseprite::PixelFormat::Rgba;
    doc.width = 1;
    doc.height = 1;
    doc.layers = vec![
        layer(LayerKind::Image, 0, 255),
        layer(LayerKind::Group, 0, 128),
        layer(LayerKind::Image, 1, 255),
        layer(LayerKind::Image, 1, 255),
    ];
    doc.frames[0].cels = [
        (0, cel([200, 0, 0, 255])),
        (2, cel([0, 160, 0, 255])),
        (3, cel([0, 0, 240, 255])),
    ]
    .into();
    doc.flags = 3;
    assert_eq!(doc.render_frame(0).unwrap(), [100, 0, 120, 255]);
    doc.layers[1].flags = 0;
    assert_eq!(doc.render_frame(0).unwrap(), [200, 0, 0, 255]);
    doc.layers[1].flags = 1;
    doc.flags = 1;
    assert_eq!(doc.render_frame(0).unwrap(), [0, 0, 240, 255]);
    // Positive Z draws after a layer tied at the same final order.
    doc.frames[0].cels.get_mut(&0).unwrap().z = 3;
    assert_eq!(doc.render_frame(0).unwrap(), [200, 0, 0, 255]);
    doc.layers[0].opacity = 0;
    assert_eq!(doc.render_frame(0).unwrap(), [0, 0, 240, 255]);
    doc.flags = 0;
    assert_eq!(doc.render_frame(0).unwrap(), [200, 0, 0, 255]);
    // An off-canvas cel contributes no pixels.
    doc.frames[0].cels.get_mut(&0).unwrap().x = -1;
    assert_eq!(doc.render_frame(0).unwrap(), [0, 0, 240, 255]);
}

#[test]
fn tile_flip_combinations_and_legacy_empty_id() {
    let mut doc = decode(file!("tilemap", ".aseprite")).unwrap();
    doc.format = engine_aseprite::PixelFormat::Rgba;
    doc.width = 2;
    doc.height = 2;
    doc.layers = vec![layer(LayerKind::Tilemap(91), 0, 255)];
    doc.frames[0].cels.clear();
    let tile = &mut doc.tilesets[0];
    tile.width = 2;
    tile.height = 2;
    tile.id = 91;
    tile.flags = 6;
    tile.base = -5;
    tile.count = 2;
    let pattern = [1u8, 2, 3, 4];
    tile.pixels = Some(
        [0; 4]
            .into_iter()
            .chain(pattern)
            .flat_map(|x| [x, 0, 0, 255])
            .collect(),
    );
    let masks = [0x1fff_ffff, 0x8000_0000, 0x4000_0000, 0x2000_0000];
    for (flags, expected) in [
        (0, [1, 2, 3, 4]),
        (4, [2, 1, 4, 3]),
        (2, [3, 4, 1, 2]),
        (1, [1, 3, 2, 4]),
        (3, [2, 4, 1, 3]),
        (5, [3, 1, 4, 2]),
        (6, [4, 3, 2, 1]),
        (7, [4, 2, 3, 1]),
    ] {
        let word = 1u32 | (flags << 29);
        let mut cell = cel([0; 4]);
        cell.data = CelData::Tiles {
            width: 1,
            height: 1,
            bits: 32,
            masks,
            bytes: word.to_le_bytes().into(),
        };
        doc.frames[0].cels.insert(0, cell);
        let actual: Vec<_> = doc
            .render_frame(0)
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[0])
            .collect();
        assert_eq!(actual, expected, "tile flags {flags}");
    }
    let CelData::Tiles { bytes, .. } = &mut doc.frames[0].cels.get_mut(&0).unwrap().data else {
        unreachable!()
    };
    *bytes = vec![0; 4];
    assert_eq!(doc.render_frame(0).unwrap(), vec![0; 16]);
    doc.tilesets[0].flags = 2;
    assert_eq!(doc.render_frame(0).unwrap(), [0, 0, 0, 255].repeat(4));
    if let CelData::Tiles { bytes, .. } = &mut doc.frames[0].cels.get_mut(&0).unwrap().data {
        *bytes = vec![255; 4];
    }
    assert_eq!(doc.render_frame(0).unwrap(), vec![0; 16]);
    doc.tilesets[0].pixels = None;
    assert!(
        doc.render_frame(0)
            .unwrap_err()
            .to_string()
            .contains("external pixels")
    );
}

#[test]
fn pathological_canvas_and_group_scratch_fail_before_allocation() {
    let mut doc = decode(file!("basic-16x16", ".aseprite")).unwrap();
    doc.width = u16::MAX;
    doc.height = u16::MAX;
    assert!(
        doc.render_frame(0)
            .unwrap_err()
            .to_string()
            .contains("canvas")
    );
    // Thirty-two 1-MiB snapshots are within budget; sixty-five are not.
    doc.width = 512;
    doc.height = 512;
    doc.flags = 3;
    doc.layers = (0..65)
        .map(|depth| layer(LayerKind::Group, depth, 255))
        .collect();
    doc.frames[0].cels.clear();
    assert!(
        doc.render_frame(0)
            .unwrap_err()
            .to_string()
            .contains("budget")
    );
}

#[test]
fn indexed_opacity_and_blend_use_rgba_destination() {
    // The indexed source palette contains neither the partially blended output colour nor
    // its destination pixel. This PNG was exported with Aseprite --color-mode rgb.
    check(
        "indexed blend opacity",
        include_bytes!("fixtures/current/indexed-opacity.ase"),
        0,
        include_bytes!("fixtures/current/indexed-opacity-rgba.png"),
    );
}

#[test]
fn solo_leaf_preserves_group_alpha_visibility_and_game_palette() {
    let mut doc = decode(include_bytes!("fixtures/current/indexed-opacity.ase")).unwrap();
    let mut original_top = std::mem::replace(&mut doc.layers[1], layer(LayerKind::Group, 0, 128));
    doc.flags = 3;
    doc.layers[1].flags = 0;
    original_top.depth = 1;
    original_top.opacity = 255;
    doc.layers.push(original_top);
    let c = doc.frames[0].cels.remove(&1).unwrap();
    doc.frames[0].cels.insert(2, c);
    assert_eq!(doc.render_frame_with(0, false, Some(2)).unwrap(), [0; 4]);
    assert_eq!(
        doc.render_frame_with(0, true, Some(2)).unwrap(),
        [211, 156, 83, 128]
    );
    let mut palette = (*doc.frames[0].palette).clone();
    palette[2].rgba = [80, 70, 60, 255];
    assert_eq!(
        doc.render_frame_with_palette(0, true, Some(2), &palette)
            .unwrap(),
        [80, 70, 60, 128]
    );
    assert_eq!(doc.frames[0].palette[2].rgba, [211, 156, 83, 255]);
    assert!(doc.render_frame_with(0, true, Some(1)).is_err());
}

#[test]
fn sparse_tileset_file_id_matches_across_layer_and_chunk() {
    let mut bytes = file!("tilemap", ".aseprite").to_vec();
    // The first tileset chunk stores its own ID; the tilemap layer stores that ID after
    // its length-prefixed name. Preserve chunk order, payload lengths and every pixel.
    let mut at = 144;
    while at < bytes.len() {
        let len = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let kind = u16::from_le_bytes(bytes[at + 4..at + 6].try_into().unwrap());
        let p = at + 6;
        let id_offset = match kind {
            0x2023 => Some(p),
            0x2004 if bytes[p + 2..p + 4] == 2u16.to_le_bytes() => {
                let n = u16::from_le_bytes(bytes[p + 16..p + 18].try_into().unwrap()) as usize;
                Some(p + 18 + n)
            }
            _ => None,
        };
        if let Some(offset) = id_offset {
            let old = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
            bytes[offset..offset + 4].copy_from_slice(&(900 + old).to_le_bytes());
        }
        at += len;
    }
    check("sparse tileset", &bytes, 0, file!("tilemap", ".png"));
}
