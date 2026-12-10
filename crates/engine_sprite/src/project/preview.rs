//! Convert the two shared runtime cooks to native Studio textures and paginated tool metadata.

use engine_aseprite::import::{ImportSettings, layer_identities};
use engine_assets::ImageAsset;
use engine_core::digest::sha256_hex;
use engine_scene::sprite_source::native;
use engine_sprite_import::Recipe;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub struct Preview {
    pub inputs: BTreeMap<String, ImageAsset>,
    pub native: Option<Value>,
    pub pages: Vec<ImageAsset>,
    pub frames: Vec<Value>,
    pub catalog: Vec<Value>,
    pub clips: Vec<Value>,
    pub layers: Vec<Value>,
    pub sources: BTreeMap<String, String>,
}
impl Preview {
    fn new() -> Self {
        Self {
            inputs: BTreeMap::new(),
            native: None,
            pages: vec![],
            frames: vec![],
            catalog: vec![],
            clips: vec![],
            layers: vec![],
            sources: BTreeMap::new(),
        }
    }
    pub fn source_digest(&self) -> String {
        sha256_hex(&serde_json::to_vec(&self.sources).expect("source digest map"))
    }
    pub fn report(&self, offset: usize, limit: usize) -> Value {
        let window = |v: &[Value]| {
            v.iter()
                .skip(offset)
                .take(limit.min(256))
                .cloned()
                .collect::<Vec<_>>()
        };
        json!({"native":self.native,"sources":self.sources,"source_digest":self.source_digest(),"pages":self.pages.iter().map(|p|json!({"size":[p.width,p.height],"rgba_sha256":sha256_hex(&p.rgba8)})).collect::<Vec<_>>(),
            "frames":window(&self.frames),"frame_count":self.frames.len(),"catalog":window(&self.catalog),"catalog_count":self.catalog.len(),
            "clips":window(&self.clips),"clip_count":self.clips.len(),"layers":window(&self.layers),"layer_count":self.layers.len()})
    }
}
pub(super) fn cook(
    source: &str,
    settings: &Value,
    bytes_at: impl Fn(&str, usize) -> Result<Vec<u8>, String>,
) -> Result<Preview, String> {
    let mut preview = Preview::new();
    if native(source) {
        let config: ImportSettings =
            serde_json::from_value(settings.clone()).map_err(|e| e.to_string())?;
        let bytes = bytes_at(source, 64 * 1024 * 1024)?;
        preview.sources.insert(source.into(), sha256_hex(&bytes));
        let file = engine_aseprite::decode(&bytes).map_err(|e| e.to_string())?;
        let rect = |r: &engine_aseprite::Rect| json!([r.x, r.y, r.width, r.height]);
        preview.native = Some(
            json!({"canvas":[file.width,file.height],"format":format!("{:?}",file.format),"grid_origin":file.grid_origin,"grid_size":file.grid_size,"tag_count":file.tags.len(),"frame_count":file.frames.len(),"palette_entries":file.frames.first().map_or(0,|f|f.palette.len()),
            "slices":file.slices.iter().take(256).map(|s|json!({"name":s.name,"key_count":s.keys.len(),"keys":s.keys.iter().take(128).map(|k|json!({"frame":k.frame,"bounds":rect(&k.bounds),"nine_patch":k.center.as_ref().map(rect),"pivot":k.pivot})).collect::<Vec<_>>()})).collect::<Vec<_>>(),
            "slice_count":file.slices.len(),"tilesets":file.tilesets.iter().take(256).map(|t|json!({"id":t.id,"name":t.name,"count":t.count,"tile_size":[t.width,t.height]})).collect::<Vec<_>>() }),
        );
        for layer in layer_identities(&file).map_err(|e| e.to_string())? {
            preview.layers.push(json!({"key":layer.key,"name":file.layers[layer.index].name,"depth":file.layers[layer.index].depth,"kind":format!("{:?}",file.layers[layer.index].kind),"opacity":file.layers[layer.index].opacity,"blend":file.layers[layer.index].blend,"visible":layer.visible,"reference":layer.reference}));
        }
        for sheet in crate::native::cook(&file, &config, 2048)? {
            let base = preview.pages.len();
            let first = preview.frames.len();
            for (i, frame) in sheet.sheet.frames.iter().enumerate() {
                let r = frame.rect;
                preview.frames.push(json!({"id":i.to_string(),"sheet":sheet.key,"page":base+sheet.frame_pages[i],"rect":[r.x,r.y,r.width,r.height],"duration_ms":frame.duration_ms,"pivot":sheet.pivots[i].to_array(),"events":frame.events,"source_size":frame.source_size.to_array(),"trim_offset":frame.trim_offset.to_array()}));
            }
            for tag in &sheet.sheet.tags {
                preview.clips.push(json!({"id":tag.name,"name":tag.name,"sheet":sheet.key,"from":first+tag.from,"to":first+tag.to,"direction":format!("{:?}",tag.direction),"repeat":tag.repeat}));
            }
            preview.pages.extend(sheet.pages);
        }
    } else {
        let recipe: Recipe = serde_json::from_value(settings.clone()).map_err(|e| e.to_string())?;
        // Read each source once, so frame catalog, cooked pixels and receipts describe the same revision.
        recipe.validate()?;
        let mut encoded = 0usize;
        let mut pixels = 0u64;
        for src in &recipe.sources {
            if preview.inputs.contains_key(&src.path) {
                continue;
            }
            let bytes = bytes_at(
                &src.path,
                engine_sprite_import::MAX_SOURCE_BYTES.min(64 * 1024 * 1024 - encoded),
            )?;
            encoded += bytes.len();
            let image = engine_sprite_import::decode_png(&bytes)?;
            pixels += u64::from(image.width) * u64::from(image.height);
            if pixels > 16 * 1024 * 1024 {
                return Err("combined PNG sources exceed 16 Mi pixels".into());
            }
            preview.sources.insert(src.path.clone(), sha256_hex(&bytes));
            preview.inputs.insert(src.path.clone(), image);
        }
        let images = |path: &str| preview.inputs.get(path);
        preview.catalog = engine_sprite_import::catalog_with_images(&recipe, images)?
            .into_iter()
            .map(|f| json!(f))
            .collect();
        let atlas = engine_sprite_import::cook_with_images(&recipe, images)?;
        preview.clips = atlas
            .clips
            .iter()
            .map(|c| {
                let mut v = json!(c);
                v["sheet"] = json!("merged");
                v
            })
            .collect();
        preview.frames = atlas
            .frames
            .iter()
            .map(|f| {
                let mut v = json!(f);
                v["page"] = json!(0);
                v["sheet"] = json!("merged");
                v
            })
            .collect();
        preview.pages.push(ImageAsset {
            width: atlas.width,
            height: atlas.height,
            rgba8: atlas.rgba,
        });
    }
    Ok(preview)
}
