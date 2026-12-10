use crate::session::{ToolResult, arguments, decimal, failure};
use engine_scene::{ComponentRegistry, PrefabRegistry, SceneDocument, SceneEntityId};
use serde::Deserialize;
use serde_json::{Value, json};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sample {
    entity: String,
    tick: u32,
}
pub(crate) fn sample(
    doc: &SceneDocument,
    registry: &ComponentRegistry,
    prefabs: &PrefabRegistry,
    args: Value,
) -> ToolResult {
    let q: Sample = arguments(args)?;
    let id = SceneEntityId(decimal(&q.entity, "entity")?);
    let error = |msg: String| {
        failure(
            "timeline_error",
            msg,
            "engine.timeline.definition",
            "Inspect the timeline component and choose a tick inside its duration.",
        )
    };
    let actor = doc
        .entity(id)
        .ok_or_else(|| error(format!("missing scene entity {}", q.entity)))?;
    let properties = actor
        .resolve_components(registry, prefabs)
        .map_err(|e| error(e.to_string()))?;
    let def = properties
        .get("engine.timeline")
        .and_then(|c| c.get("definition"))
        .ok_or_else(|| error("entity has no timeline".into()))?;
    let frame = engine_scene::timeline::preview(def, q.tick).map_err(error)?;
    Ok(json!({"entity":q.entity,"frame":frame}))
}
