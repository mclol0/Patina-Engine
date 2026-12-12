//! Play-In-Editor (`PreviewSession`) isolated world fork (`S4`) and scene `Validator` API (`S9`).

use engine_core::{App, AppConfig, JobCancelToken, World};
use web_time::Instant;

use crate::document::{InstantiatedScene, PrefabRegistry, SceneDocument, SceneEntityId};
use crate::registry::{ComponentRegistry, SceneSdkError};

/// Isolated Play-In-Editor (PIE) runtime forked from an authoring `SceneDocument` (`S4`).
///
/// Gameplay systems can freely move, spawn, or despawn entities inside `self.app.world`;
/// dropping or calling `stop()` discards all Play-mode changes so the authoring `SceneDocument`
/// remains 100% untouched.
pub struct PreviewSession {
    /// Isolated runtime `App` (`world`, `resources`, `scenes`, fixed/render stages).
    pub app: App,
    /// Mapping between authoring `SceneEntityId`s and initial runtime `hecs::Entity` handles.
    pub map: InstantiatedScene,
    /// Measured wall-clock duration in microseconds taken to fork and instantiate the preview.
    pub fork_duration_us: u64,
    /// Banner message displayed in the Editor UI while Play mode is active.
    pub banner: &'static str,
    /// Preview-scoped cancellation token cancelled automatically on `stop()` or `Drop` (`T-23`).
    pub cancel_token: JobCancelToken,
}

impl Drop for PreviewSession {
    fn drop(&mut self) {
        self.cancel_token.cancel();
    }
}

impl PreviewSession {
    /// Forks a fresh isolated `PreviewSession` from `authoring_doc` without mutating `authoring_doc`.
    pub fn start(
        authoring_doc: &SceneDocument,
        registry: &ComponentRegistry,
        prefabs: &PrefabRegistry,
    ) -> Result<Self, SceneSdkError> {
        let t0 = Instant::now();
        let mut app = App::new(AppConfig {
            title: format!("Preview — {}", authoring_doc.name),
            worker_threads: Some(1), // Lightweight 1-worker preview app so 56us fork stays instant!
            ..AppConfig::default()
        });
        let cancel_token = app.cancel_token().child_token();
        let map = authoring_doc.instantiate(&mut app.world, registry, prefabs)?;
        let fork_duration_us = t0.elapsed().as_micros() as u64;

        Ok(Self {
            app,
            map,
            fork_duration_us,
            banner: "Play Mode Active — runtime edits are temporary and discarded on Stop",
            cancel_token,
        })
    }

    /// Borrows the isolated preview `World` immutably.
    pub fn world(&self) -> &World {
        &self.app.world
    }

    /// Borrows the isolated preview `World` mutably.
    pub fn world_mut(&mut self) -> &mut World {
        &mut self.app.world
    }

    /// Stops Play-In-Editor and drops all temporary runtime state.
    pub fn stop(self) {}
}

// ---------------- Scene Validation (S9 — Problems Panel) ----------------

/// Severity level shown in the Editor's **Problems** badge and panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProblemSeverity {
    /// Non-blocking authoring warning (e.g. entity placed far from painted tiles).
    Warning,
    /// Blocking error (e.g. missing prefab, unregistered component, invalid property value).
    Error,
}

impl ProblemSeverity {
    /// Stable lowercase name, as MCP's `scene_validate` reports it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

/// Actionable diagnostic returned by a `SceneValidator` (`EDITOR_DESIGN.md` `S9`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationProblem {
    /// Warning or Error.
    pub severity: ProblemSeverity,
    /// Clear, beginner-friendly explanation of the problem.
    pub message: String,
    /// Optional `SceneEntityId` to focus in the Viewport/Inspector when clicked.
    pub entity: Option<SceneEntityId>,
    /// Optional asset/prefab path associated with the issue.
    pub asset_ref: Option<String>,
    /// Stable code for a problem an agent or tool may act on, such as [`SCRIPT_MISSING`];
    /// `None` for problems identified by their message only.
    pub code: Option<&'static str>,
}

/// Problem code: an entity's `patina.behavior` names a script the project does not have, so
/// Play and export refuse the scene. `asset_ref` is the script's path.
pub const SCRIPT_MISSING: &str = "scene.script_missing";

/// One [`SCRIPT_MISSING`] error for each entity whose behavior script, resolved through its
/// prefab as Play resolves it, `has_script` does not know. An entity's host decides what a known
/// script is (Studio: its open scripts or a project file; MCP: a project file). A path outside
/// the project is left to the component's own validation, which already reports it. Reports
/// only; nothing is refused or changed.
pub fn missing_script_problems(
    doc: &SceneDocument,
    registry: &ComponentRegistry,
    prefabs: &PrefabRegistry,
    has_script: &dyn Fn(&str) -> bool,
    out: &mut Vec<ValidationProblem>,
) {
    const BEHAVIOR: &str = "patina.behavior";
    let default = registry.get(BEHAVIOR).and_then(|d| {
        (d.default_json)()
            .get("asset")
            .and_then(|a| a.as_str().map(str::to_owned))
    });
    for (&id, rec) in &doc.entities {
        let Ok(resolved) = rec.resolve_components(registry, prefabs) else {
            continue; // Reported by the built-in validator.
        };
        let Some(behavior) = resolved.get(BEHAVIOR) else {
            continue;
        };
        let asset = match behavior.get("asset") {
            Some(serde_json::Value::String(asset)) => asset.clone(),
            // What Play falls back to.
            None => match &default {
                Some(asset) => asset.clone(),
                None => continue,
            },
            Some(_) => continue, // Not a path: the component's validation reports it.
        };
        if !asset.is_empty() && crate::project_path::validate_rel(&asset).is_err() {
            continue; // Outside the project: the component's validation reports it.
        }
        if !asset.is_empty() && has_script(&asset) {
            continue;
        }
        let message = if asset.is_empty() {
            format!(
                "Entity #{} has a behavior with no script, so Play and export refuse this map. Choose a `.pscript` for it in the Inspector.",
                id.0
            )
        } else {
            format!(
                "Entity #{}'s script `{asset}` is missing, so Play and export refuse this map. Restore or create it, or choose another script in the Inspector.",
                id.0
            )
        };
        out.push(ValidationProblem {
            severity: ProblemSeverity::Error,
            message,
            entity: Some(id),
            asset_ref: Some(asset),
            code: Some(SCRIPT_MISSING),
        });
    }
}

/// Pluggable validator interface allowing games (like Keepkin) to add domain rules
/// alongside built-in engine scene checks (`S9`).
pub trait SceneValidator: Send + Sync {
    /// Inspects `doc` and appends any `ValidationProblem`s found.
    fn validate(
        &self,
        doc: &SceneDocument,
        registry: &ComponentRegistry,
        prefabs: &PrefabRegistry,
        out: &mut Vec<ValidationProblem>,
    );
}

/// Default engine scene validator checking prefab references, registered components, and field bounds.
#[derive(Debug, Default)]
pub struct BuiltInSceneValidator;

impl SceneValidator for BuiltInSceneValidator {
    fn validate(
        &self,
        doc: &SceneDocument,
        registry: &ComponentRegistry,
        prefabs: &PrefabRegistry,
        out: &mut Vec<ValidationProblem>,
    ) {
        for (&id, rec) in &doc.entities {
            if let Some(pid) = &rec.prefab
                && prefabs.get(pid).is_none()
            {
                out.push(ValidationProblem {
                    code: None,
                    severity: ProblemSeverity::Error,
                    message: format!("Entity {} references missing prefab `{pid}`", id.0),
                    entity: Some(id),
                    asset_ref: Some(pid.clone()),
                });
                continue;
            }

            match rec.resolve_components(registry, prefabs) {
                Ok(resolved) => {
                    for (comp_id, val) in &resolved {
                        match registry.get(comp_id) {
                            Some(desc) => {
                                if let Err(err) = desc.validate_object(val) {
                                    out.push(ValidationProblem {
                                        code: None,
                                        severity: ProblemSeverity::Error,
                                        message: err.to_string(),
                                        entity: Some(id),
                                        asset_ref: None,
                                    });
                                }
                            }
                            None => out.push(ValidationProblem {
                                code: None,
                                severity: ProblemSeverity::Error,
                                message: format!(
                                    "Entity {} uses unregistered component `{comp_id}`",
                                    id.0
                                ),
                                entity: Some(id),
                                asset_ref: None,
                            }),
                        }
                    }
                }
                Err(err) => out.push(ValidationProblem {
                    code: None,
                    severity: ProblemSeverity::Error,
                    message: err.to_string(),
                    entity: Some(id),
                    asset_ref: None,
                }),
            }
        }
    }
}

/// Runs `BuiltInSceneValidator` plus any custom `extra_validators` against `doc`.
pub fn validate_scene(
    doc: &SceneDocument,
    registry: &ComponentRegistry,
    prefabs: &PrefabRegistry,
    extra_validators: &[&dyn SceneValidator],
) -> Vec<ValidationProblem> {
    let mut problems = Vec::new();
    BuiltInSceneValidator.validate(doc, registry, prefabs, &mut problems);
    for v in extra_validators {
        v.validate(doc, registry, prefabs, &mut problems);
    }
    problems
}
