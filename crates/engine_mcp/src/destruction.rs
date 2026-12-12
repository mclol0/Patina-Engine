//! Read-only destruction checks over the same [`engine_scene::destruction::inspect`] Studio's
//! inspector calls. Making something destructible, and every setting, goes through the generic
//! reflected tools (`engine.destructible`), so there is no write tool here.
use crate::{
    schema::{Access, Tool},
    session::{ToolResult, arguments, decimal},
};
use engine_scene::{
    ComponentRegistry, PrefabRegistry, SceneDocument, SceneEntityId,
    destruction::{Severity, inspect},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    entity: Option<String>,
}

pub(crate) fn tools() -> Vec<Tool> {
    let input = json!({"type":"object","properties":{"entity":{"type":"string","pattern":"^(0|[1-9][0-9]{0,19})$"}},"additionalProperties":false});
    vec![
        Tool {
            name: "destruction_validate",
            description: "Check destructible entities (all, or one entity): component settings, cooked structure file, data, anchors, unsupported pieces, bonds overloaded at rest. Structured findings.",
            access: Access::Read,
            input: input.clone(),
        },
        Tool {
            name: "destruction_report",
            description: "Per destructible: findings plus supports at rest, islands, weak points, mass, cooked hash, analysis work and preset budgets.",
            access: Access::Read,
            input,
        },
    ]
}

pub(crate) fn call(
    name: &str,
    root: &Path,
    doc: &SceneDocument,
    registry: &ComponentRegistry,
    prefabs: &PrefabRegistry,
    args: Value,
) -> ToolResult {
    let q: Query = arguments(args)?;
    let entity = q
        .entity
        .as_deref()
        .map(|e| decimal(e, "entity").map(SceneEntityId))
        .transpose()?;
    let reports = inspect(Some(root), doc, registry, prefabs, entity)
        .map_err(|e| json!({"code":e.code,"message":e.message,"path":e.path,"hint":e.hint}))?;
    let errors = reports
        .iter()
        .flat_map(|r| &r.findings)
        .filter(|f| f.severity == Severity::Error)
        .count();
    let warnings = reports.iter().map(|r| r.findings.len()).sum::<usize>() - errors;
    if name == "destruction_validate" {
        let findings: Vec<_> = reports.iter().flat_map(|r| &r.findings).collect();
        Ok(
            json!({"ok":errors == 0,"destructibles":reports.len(),"errors":errors,"warnings":warnings,"findings":findings}),
        )
    } else {
        Ok(json!({"ok":errors == 0,"errors":errors,"warnings":warnings,"structures":reports}))
    }
}
