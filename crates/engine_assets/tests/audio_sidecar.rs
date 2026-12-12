//! The Studio loop-point editor replaces only the optional metadata file. The shared audio
//! handle must update on create, overwrite and deletion without rewriting the encoded track.
#![cfg(not(target_family = "wasm"))]
use engine_assets::{AssetEvent, AssetManifest, AssetServer, AudioAsset};
use engine_core::{EventReader, Resources};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    time::{Duration, SystemTime},
};

#[test]
fn loop_metadata_lifecycle_reloads_the_existing_mapped_audio_handle() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("loop-meta-test-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("loop.hash.json");
    let track = dir.join("track.hash.wav");
    fs::write(track, b"encoded audio fixture").unwrap();
    let mut server = AssetServer::new(dir.to_str().unwrap());
    server.set_manifest(AssetManifest {
        files: [
            ("track.wav".into(), "track.hash.wav".into()),
            ("track.wav.meta.json".into(), "loop.hash.json".into()),
        ]
        .into(),
        ..Default::default()
    });
    let h = server.load_audio("track.wav");
    let mut res = Resources::new();
    let mut events = EventReader::<AssetEvent<AudioAsset>>::default();
    server.pump(&mut res);
    assert!(server.get(&h).unwrap().loop_meta.is_none());
    let published = events
        .read(res.events::<AssetEvent<AudioAsset>>().unwrap())
        .next();
    assert!(matches!(published, Some(AssetEvent::Loaded(loaded)) if loaded == &h));
    for (i, value) in [Some(24u64), Some(48), None].into_iter().enumerate() {
        if let Some(start) = value {
            let mut file = fs::File::create(&path).unwrap();
            write!(
                file,
                r#"{{"loop_start_samples":{start},"loop_end_samples":100}}"#
            )
            .unwrap();
            let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1600000000 + i as u64);
            file.set_modified(time).unwrap();
        } else {
            fs::remove_file(&path).unwrap();
        }
        let before = server.revision(&h);
        server.pump(&mut res);
        let asset = server.get(&h).unwrap();
        assert_eq!(
            asset.loop_meta.as_ref().and_then(|m| m.loop_start_samples),
            value
        );
        assert_eq!(asset.bytes, b"encoded audio fixture");
        let published = events
            .read(res.events::<AssetEvent<AudioAsset>>().unwrap())
            .next();
        assert!(matches!(published, Some(AssetEvent::Modified(updated)) if updated == &h));
        assert_eq!(server.revision(&h), before.map(|n| n + 1));
        server.pump(&mut res);
        assert_eq!(
            events
                .read(res.events::<AssetEvent<AudioAsset>>().unwrap())
                .count(),
            0
        );
    }
    fs::remove_dir_all(dir).unwrap();
}
