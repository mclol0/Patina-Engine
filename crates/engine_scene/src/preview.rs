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
                                        severity: ProblemSeverity::Error,
                                        message: err.to_string(),
                                        entity: Some(id),
                                        asset_ref: None,
                                    });
                                }
                            }
                            None => out.push(ValidationProblem {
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
