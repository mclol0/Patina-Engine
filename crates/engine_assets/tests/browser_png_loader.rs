//! Browser test driver used by tools/assets_verify/png.mjs. Exercises the normal
//! manifest, typed-handle and completion pump path rather than a direct decode helper.
#![cfg(target_arch = "wasm32")]
use engine_assets::{AssetLoadState, AssetManifest, AssetServer, ImageHandle};
use engine_core::Resources;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct ImageRequest {
    server: AssetServer,
    resources: Resources,
    handle: ImageHandle,
}

#[wasm_bindgen]
impl ImageRequest {
    #[wasm_bindgen(constructor)]
    pub fn new(filename: &str) -> Self {
        let mut server = AssetServer::new("/art");
        server.set_manifest(AssetManifest {
            files: [("sprite".to_owned(), filename.to_owned())].into(),
            ..Default::default()
        });
        let handle = server.load_image("sprite");
        assert_eq!(server.load_image("sprite"), handle);
        Self {
            server,
            resources: Resources::new(),
            handle,
        }
    }

    pub fn poll(&mut self) -> Result<Option<Vec<u8>>, JsValue> {
        self.server.pump(&mut self.resources);
        match self.server.state(&self.handle) {
            AssetLoadState::Loading => Ok(None),
            AssetLoadState::Loaded => Ok(self
                .server
                .get(&self.handle)
                .map(|image| image.rgba8.clone())),
            state => Err(JsValue::from_str(&format!("{state:?}"))),
        }
    }
}
