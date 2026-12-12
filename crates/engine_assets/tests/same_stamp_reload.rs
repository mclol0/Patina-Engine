//! Hot reload compares a file's modification time and length. Two saves within one timestamp
//! tick (coarse on Windows, FAT and some network shares) with the same length looked
//! unchanged, so the second save was never loaded (HANDOFF item 19).
#![cfg(not(target_family = "wasm"))]
use engine_assets::{Asset, AssetServer};
use engine_core::Resources;
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

struct Text(String);
impl Asset for Text {}

#[test]
fn a_same_length_save_within_one_timestamp_is_reloaded() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("same-stamp-reload-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("note.txt");
    // Both saves get one recent timestamp, as two saves inside one timestamp tick would.
    let stamp = SystemTime::now() - Duration::from_millis(1500);
    let save = |text: &str| {
        fs::write(&path, text).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(stamp)
            .unwrap();
    };
    save("first");
    let mut server = AssetServer::new(dir.to_str().unwrap());
    let handle = server.load_with_decoder("note.txt", None, |bytes, _, _| {
        Ok(Text(String::from_utf8(bytes).map_err(|e| e.to_string())?))
    });
    let mut res = Resources::new();
    server.pump(&mut res);
    assert_eq!(server.get(&handle).unwrap().0, "first");

    save("again");
    let deadline = Instant::now() + Duration::from_secs(5);
    while server.get(&handle).unwrap().0 != "again" {
        assert!(
            Instant::now() < deadline,
            "the second save was never loaded"
        );
        server.pump(&mut res);
        std::thread::sleep(Duration::from_millis(20));
    }
    let revision = server.revision(&handle);
    // Settled and unchanged: no further reload.
    for _ in 0..20 {
        server.pump(&mut res);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(server.revision(&handle), revision);
    fs::remove_dir_all(&dir).unwrap();
}
