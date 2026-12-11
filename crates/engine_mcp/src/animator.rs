//! Sample the selected authored sprite asset through the fixed-step game player.
use crate::session::{ToolResult, arguments, decimal, failure};
use engine_scene::{
    ComponentRegistry, PrefabRegistry, SceneDocument, SceneEntityId, sprite_source::SpriteSource,
};
use engine_sprite::project::animator::{Cue, sample};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    entity: String,
    ticks: u32,
    #[serde(default = "default_hz")]
    hz: u16,
    #[serde(default)]
    inputs: Vec<Cue>,
    #[serde(default)]
    image: bool,
    region: Option<[u32; 4]>,
    definition: Option<Value>,
}
fn default_hz() -> u16 {
    60
}
pub(crate) fn read(
    root: &Path,
    doc: &SceneDocument,
    registry: &ComponentRegistry,
    prefabs: &PrefabRegistry,
    args: Value,
) -> ToolResult {
    let a: Args = arguments(args)?;
    let id = SceneEntityId(decimal(&a.entity, "entity")?);
    let issue = |msg: String| {
        failure(
            "animator_preview_error",
            msg,
            &format!("entities.{}.engine.animator", a.entity),
            "Inspect the animator and sprite asset, use valid parameter types, and order inputs by fixed tick.",
        )
    };
    let props = doc
        .entity(id)
        .ok_or_else(|| issue("missing scene entity".into()))?
        .resolve_components(registry, prefabs)
        .map_err(|e| issue(e.to_string()))?;
    let def = serde_json::from_value(
        a.definition
            .or_else(|| {
                props
                    .get("engine.animator")
                    .and_then(|c| c.get("definition"))
                    .cloned()
            })
            .ok_or_else(|| issue("entity has no sprite animator".into()))?,
    )
    .map_err(|e| issue(e.to_string()))?;
    let source: SpriteSource = serde_json::from_value(
        props
            .get("engine.sprite_source")
            .cloned()
            .ok_or_else(|| issue("entity needs an imported sprite source".into()))?,
    )
    .map_err(|e| issue(e.to_string()))?;
    let output = sample(root, &source, def, a.ticks, a.hz, &a.inputs).map_err(issue)?;
    let mut result = json!({"entity":a.entity,"sample":output.sample});
    if a.image || a.region.is_some() {
        use base64::Engine;
        let im = output.image;
        let [x, y, w, h] = a.region.unwrap_or([0, 0, im.width, im.height]);
        if w == 0
            || h == 0
            || u64::from(w) * u64::from(h) > 256 * 256
            || x.checked_add(w).is_none_or(|v| v > im.width)
            || y.checked_add(h).is_none_or(|v| v > im.height)
        {
            return Err(issue(
                "choose an in-frame image region containing 1..65536 pixels".into(),
            ));
        }
        // Checked in u64 before narrowing: the region is at most 256x256, but the image's
        // stride is not bounded here.
        let bytes = |px: u64| px.checked_mul(4).and_then(|b| usize::try_from(b).ok());
        let span = bytes(u64::from(w)).ok_or_else(|| issue("region too wide".into()))?;
        let mut rgba = Vec::with_capacity(
            bytes(u64::from(w) * u64::from(h)).ok_or_else(|| issue("region too large".into()))?,
        );
        for row in y..y + h {
            let pixels = u64::from(row)
                .checked_mul(u64::from(im.width))
                .and_then(|p| p.checked_add(u64::from(x)));
            let Some(row_bytes) = pixels
                .and_then(bytes)
                .and_then(|i| im.rgba8.get(i..i.checked_add(span)?))
            else {
                return Err(issue("image region lies outside the decoded image".into()));
            };
            rgba.extend_from_slice(row_bytes);
        }
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, w, h);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .map_err(|e| issue(e.to_string()))?
                .write_image_data(&rgba)
                .map_err(|e| issue(e.to_string()))?;
        }
        result["region"] = json!([x, y, w, h]);
        result["image"] = json!({"type":"image","mimeType":"image/png","data":base64::engine::general_purpose::STANDARD.encode(png)});
    }
    Ok(result)
}
