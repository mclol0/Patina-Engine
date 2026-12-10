use engine_aseprite::{CelData, Direction, LayerKind, PixelFormat, Rect, decode};
macro_rules! asset {
    ($name:literal) => {
        include_bytes!(concat!("../../../testdata/aseprite/", $name, ".aseprite")).as_slice()
    };
}
#[test]
fn reads_authored_documents_in_their_original_color_modes() {
    for (bytes, format) in [
        (asset!("basic-16x16"), PixelFormat::Rgba),
        (asset!("grayscale"), PixelFormat::Gray),
        (asset!("indexed"), PixelFormat::Indexed),
    ] {
        let doc = decode(bytes).unwrap();
        assert_eq!(doc.format, format);
        assert!(doc.frames[0].duration_ms > 0);
        assert!(doc.frames.iter().flat_map(|f| f.cels.values()).any(|c|matches!(&c.data,CelData::Pixels{width,height,bytes} if bytes.len()==usize::from(*width)*usize::from(*height)*format.bytes_per_pixel())));
    }
}
#[test]
fn real_authored_metadata_survives_import() {
    let groups = decode(asset!("layers_and_tags")).unwrap();
    assert_eq!(groups.layers[3].kind, LayerKind::Group);
    assert_eq!(groups.layers[4].depth, 1);
    assert_eq!(groups.layers[2].flags & 1, 0);
    assert_eq!(
        groups
            .tags
            .iter()
            .map(|t| (&*t.name, t.from, t.to))
            .collect::<Vec<_>>(),
        [("T1", 0, 1), ("T3", 1, 3), ("T2", 3, 3)]
    );
    let d = decode(asset!("user_data")).unwrap();
    assert_eq!(d.user.text.as_deref(), Some("test_user_data_sprite"));
    assert_eq!(d.layers[0].user.color, Some([255, 0, 0, 255]));
    assert_eq!(d.tags[2].user.text.as_deref(), Some("test_user_data_tag_2"));
    assert_eq!(
        d.slices[0].user.text.as_deref(),
        Some("test_user_data_slice")
    );
    assert!(
        d.frames
            .iter()
            .flat_map(|f| f.cels.values())
            .any(|c| c.user.text.is_some())
    );
    for (b, dur) in [
        (asset!("sprite_user_data_after_palette"), 200),
        (asset!("sprite_user_data_after_old_palette04"), 20),
    ] {
        let d = decode(b).unwrap();
        assert_eq!(d.user.text.as_deref(), Some("my custom sprite user data"));
        assert_eq!(d.frames[0].duration_ms, dur);
    }
    let d = decode(asset!("slice_advanced")).unwrap();
    assert_eq!(d.slices[0].keys.len(), 4);
    assert_eq!(d.slices[0].keys[3].pivot, Some([4, 10]));
    assert_eq!(
        d.slices[1].keys[0].center,
        Some(Rect {
            x: 3,
            y: 3,
            width: 2,
            height: 2
        })
    );
    let d = decode(asset!("tilemap")).unwrap();
    assert_eq!(d.tilesets[0].count, 5);
    assert_eq!(d.tilesets[0].name, "test_tileset");
    let d = decode(asset!("icc_profile")).unwrap();
    assert_eq!(d.color_profile.unwrap().icc.len(), 132);
}

fn chunk(kind: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = ((6 + payload.len()) as u32).to_le_bytes().to_vec();
    out.extend(kind.to_le_bytes());
    out.extend(payload);
    out
}
fn file(frames: &[Vec<u8>], counts: &[u32]) -> Vec<u8> {
    let mut b = vec![0; 128];
    b[4..6].copy_from_slice(&0xa5e0u16.to_le_bytes());
    b[6..8].copy_from_slice(&(frames.len() as u16).to_le_bytes());
    b[8] = 3;
    b[10] = 2;
    b[12] = 32;
    b[18] = 99;
    for (f, &count) in frames.iter().zip(counts) {
        let mut h = [0u8; 16];
        h[..4].copy_from_slice(&((16 + f.len()) as u32).to_le_bytes());
        h[4..6].copy_from_slice(&0xf1fau16.to_le_bytes());
        h[12..].copy_from_slice(&count.to_le_bytes());
        b.extend(h);
        b.extend(f)
    }
    let n = b.len() as u32;
    b[..4].copy_from_slice(&n.to_le_bytes());
    b
}
#[test]
fn atomically_rejects_short_records_cycles_oversize_planes_and_broken_compression() {
    let mut layer = [0; 18];
    layer[0] = 1;
    let layer = chunk(0x2004, &layer);
    let mut cel = [0; 18];
    cel[7] = 1;
    let link = chunk(0x2005, &cel);
    assert!(
        decode(&file(&[[&layer[..], &link].concat()], &[2]))
            .unwrap_err()
            .to_string()
            .contains("cyclic")
    );
    cel[7] = 2;
    let mut body = cel[..16].to_vec();
    body.extend([255; 4]);
    body.push(0);
    assert!(
        decode(&file(&[[&layer[..], &chunk(0x2005, &body)].concat()], &[2]))
            .unwrap_err()
            .to_string()
            .contains("limit")
    );
    body[16..20].copy_from_slice(&[1, 0, 1, 0]);
    assert!(decode(&file(&[[&layer[..], &chunk(0x2005, &body)].concat()], &[2])).is_err());
    let sample = asset!("linked_cels");
    for n in [0, 1, 63, 127, 128, 129, 143, sample.len() - 1] {
        assert!(decode(&sample[..n]).is_err())
    }
    assert!(decode(&file(&[vec![255, 255, 255, 255]], &[1])).is_err());
}
#[test]
fn metadata_directions_names_extended_user_properties_and_external_path_confinement() {
    let mut tags = vec![4, 0];
    tags.extend([0; 8]);
    for i in 0..4u8 {
        tags.extend([0; 4]);
        tags.extend([i, 3, 0]);
        tags.extend([0; 10]);
        tags.extend([1, 0, b'A' + i]);
    }
    let doc = decode(&file(&[chunk(0x2018, &tags)], &[1])).unwrap();
    assert_eq!(doc.frames[0].duration_ms, 99);
    assert_eq!(
        (
            doc.tags[1].direction,
            doc.tags[2].direction,
            doc.tags[3].direction,
            doc.tags[3].repeat
        ),
        (
            Direction::Reverse,
            Direction::PingPong,
            Direction::PingPongReverse,
            3
        )
    );
    let mut ext = vec![1, 0, 0, 0];
    ext.extend([0; 8]);
    ext.extend(7u32.to_le_bytes());
    ext.push(1);
    ext.extend([0; 7]);
    for (path, ok) in [
        ("tiles/walls.ase", true),
        ("../escape", false),
        ("C:/file", false),
        ("/tmp/x", false),
        ("https://host", false),
    ] {
        let mut e = ext.clone();
        e.extend((path.len() as u16).to_le_bytes());
        e.extend(path.as_bytes());
        assert_eq!(
            decode(&file(&[chunk(0x2008, &e)], &[1])).is_ok(),
            ok,
            "{path}"
        );
    }
    // One typed vector in the user namespace attached to the first tag.
    let mut maps = Vec::new();
    maps.extend(1u32.to_le_bytes());
    maps.extend(0u32.to_le_bytes());
    maps.extend(1u32.to_le_bytes());
    maps.extend([1, 0, b'v', 17, 0]);
    maps.extend(2u32.to_le_bytes());
    maps.extend([3, 0, 8, 9]);
    let mut user = vec![4, 0, 0, 0];
    user.extend(((maps.len() + 4) as u32).to_le_bytes());
    user.extend(maps);
    let doc = decode(&file(
        &[[chunk(0x2018, &tags), chunk(0x2020, &user)].concat()],
        &[2],
    ))
    .unwrap();
    use engine_aseprite::Property;
    assert_eq!(
        doc.tags[0].user.properties[&0]["v"],
        Property::Vector {
            element_type: 3,
            items: vec![Property::U8(8), Property::U8(9)]
        }
    );
}
