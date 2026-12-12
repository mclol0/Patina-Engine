#![cfg(not(target_family = "wasm"))]
use engine_assets::{Asset, AssetLoadState, AssetServer};
use engine_core::Resources;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[derive(Debug)]
struct Payload(Vec<u8>);
impl Asset for Payload {}

#[test]
fn evict_reenter_and_ignore_late_completion() {
    let mut server = AssetServer::new(env!("CARGO_MANIFEST_DIR"));
    let calls = Arc::new(AtomicUsize::new(0));
    let load = |server: &mut AssetServer| {
        let calls = calls.clone();
        server.load_with_decoder("Cargo.toml", None, move |bytes, _, _| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(Payload(bytes))
        })
    };
    let mut res = Resources::default();
    let abandoned = load(&mut server);
    assert!(server.unload(abandoned.id()));
    let region = load(&mut server);
    assert_ne!(region.id(), abandoned.id());
    server.pump(&mut res);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(server.get(&abandoned).is_none());
    assert!(!server.get(&region).unwrap().0.is_empty());
    let shared = load(&mut server);
    assert_eq!(shared, region);
    server.release_when_unused(&region);
    let previous = region.id();
    drop(region);
    // Clear delivered lifecycle events so only the game's extra handle retains the asset.
    res = Resources::default();
    server.pump(&mut res);
    assert_eq!(server.state(&shared), AssetLoadState::Loaded);
    drop(shared);
    server.pump(&mut res);
    let next = load(&mut server);
    assert_ne!(next.id(), previous);
    server.pump(&mut res);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}
