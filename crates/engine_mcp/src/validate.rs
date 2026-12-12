//! `scene_validate`: the scene's problems, from the same code as Studio's Problems list.
use engine_scene::preview::ValidationProblem;
use engine_scene::starter::StarterSceneValidator;
use engine_scene::{ComponentRegistry, PrefabRegistry, SceneDocument};
use engine_sprite::project_checks::{ImportChecks, scene_problems as shared_scene_problems};
use serde_json::{Value, json};
use std::path::Path;

/// Problems reported in one response; the rest are counted in `total`.
pub(crate) const MAX_REPORTED_PROBLEMS: usize = 256;

/// The problems Studio shows for `doc` with its default validators.
pub(crate) fn scene_problems(
    root: &Path,
    doc: &SceneDocument,
    registry: &ComponentRegistry,
    prefabs: &PrefabRegistry,
    checks: &mut ImportChecks,
) -> Vec<ValidationProblem> {
    shared_scene_problems(
        Some(root),
        doc,
        registry,
        prefabs,
        &[&StarterSceneValidator],
        // MCP holds no script drafts: a script is known when its file is in the project.
        &|_| false,
        checks,
    )
}

/// One problem as JSON: entity IDs are decimal strings, as in every other tool.
/// A problem with a stable code (`engine_scene::preview::SCRIPT_MISSING`) carries it as `code`.
pub(crate) fn problem_json(p: &ValidationProblem) -> Value {
    let mut out = json!({
        "severity": p.severity.as_str(),
        "message": p.message,
        "entity": p.entity.map(|id| id.0.to_string()),
        "asset_ref": p.asset_ref,
    });
    if let Some(code) = p.code {
        out["code"] = json!(code);
    }
    out
}

pub(crate) fn report(problems: &[ValidationProblem], revision: u64) -> Value {
    let count = |s| problems.iter().filter(|p| p.severity == s).count();
    json!({
        "problems": problems.iter().take(MAX_REPORTED_PROBLEMS).map(problem_json).collect::<Vec<_>>(),
        "total": problems.len(),
        "errors": count(engine_scene::preview::ProblemSeverity::Error),
        "warnings": count(engine_scene::preview::ProblemSeverity::Warning),
        "truncated": problems.len() > MAX_REPORTED_PROBLEMS,
        "revision": revision.to_string(),
    })
}
