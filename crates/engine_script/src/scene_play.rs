//! Runs a scene's attached behaviours (`patina.behavior`) the way Studio's Play mode does, for
//! exported games: the same compiler registry, the same 20 Hz authority tick, the same
//! interaction radius, and `say` lines delivered to the one local player.
#![forbid(unsafe_code)]

use crate::{
    BehaviorRegistry, CompiledBehavior, DiagnosticSeverity, InteractionIntent, ScriptRuntime,
    ScriptValue, TickOutcome, compile_package, compile_pscript,
};
use engine_scene::{ComponentRegistry, PrefabRegistry, SceneDocument};
use serde_json::Value;
use std::collections::BTreeMap;

/// Scripts tick at 20 Hz in Play mode and in games.
pub const SCRIPT_HZ: u32 = 20;
/// A player interacts with the nearest scripted entity within this many tiles.
pub const INTERACT_RADIUS_TILES: f32 = 1.85;
/// The single local player's session name.
pub const LOCAL_SESSION: &str = "local";
/// Largest `.pscript` source a scene may carry, in bytes.
pub const MAX_SCRIPT_BYTES: u64 = 256 * 1024;

/// Compiler registry for scene scripts: Patina's built-in verbs, as Studio's Script Workspace
/// uses.
pub fn script_registry() -> BehaviorRegistry {
    let mut registry = BehaviorRegistry::with_patina_defaults();
    registry.freeze();
    registry
}

/// A `patina.behavior` parameter override from scene JSON. Booleans, integers and strings
/// are the authored parameter types; anything else is an error naming what was found.
pub fn json_to_script_value(value: &Value) -> Result<ScriptValue, String> {
    match value {
        Value::Bool(b) => Ok(ScriptValue::Bool(*b)),
        Value::Number(n) => n
            .as_i64()
            .map(ScriptValue::Int)
            .ok_or_else(|| format!("expected a whole number, got {n}")),
        Value::String(s) => Ok(ScriptValue::Text(s.clone())),
        other => Err(format!(
            "expected a bool, whole number or text, got {other}"
        )),
    }
}

/// One scripted entity: its scene ID, its `.pscript` asset and its parameter overrides.
#[derive(Debug, Clone, PartialEq)]
pub struct Attachment {
    /// Stable scene entity ID, used as the script instance ID.
    pub entity: u64,
    /// Project-relative `.pscript` path.
    pub asset: String,
    /// Parameter overrides by authored name.
    pub params: BTreeMap<String, ScriptValue>,
}

/// Every `patina.behavior` attached in `doc`, in scene order, with prefabs resolved.
pub fn attachments(
    doc: &SceneDocument,
    registry: &ComponentRegistry,
    prefabs: &PrefabRegistry,
) -> Result<Vec<Attachment>, String> {
    let mut out = Vec::new();
    for (id, record) in &doc.entities {
        let resolved = record
            .resolve_components(registry, prefabs)
            .map_err(|e| e.to_string())?;
        let Some(behavior) = resolved.get("patina.behavior") else {
            continue;
        };
        let asset = behavior
            .get("asset")
            .and_then(Value::as_str)
            .filter(|a| !a.is_empty())
            .ok_or_else(|| format!("Entity {} has a behavior with no script asset", id.0))?
            .to_owned();
        let mut params = BTreeMap::new();
        if let Some(obj) = behavior.get("params").and_then(Value::as_object) {
            for (name, value) in obj {
                let value = json_to_script_value(value)
                    .map_err(|e| format!("Entity {} behavior parameter {name}: {e}", id.0))?;
                params.insert(name.clone(), value);
            }
        }
        out.push(Attachment {
            entity: id.0,
            asset,
            params,
        });
    }
    Ok(out)
}

/// Compile `sources` (path → `.pscript` text) as one package. Fails with the first error as
/// `path line N: CODE title`.
pub fn compile_scripts(
    sources: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, CompiledBehavior>, String> {
    let registry = script_registry();
    let first_error = |diagnostics: &[crate::ScriptDiagnostic]| {
        diagnostics
            .iter()
            .find(|d| d.severity == DiagnosticSeverity::Error)
            .map(|e| format!("line {}: {} {}", e.span.line, e.code, e.title))
    };
    // Each self-contained file alone first, so an error names its file; then the package
    // links `extends` hierarchies.
    for (path, source) in sources {
        let single = compile_pscript(path, source, &registry);
        let extends = single
            .ast
            .as_ref()
            .is_some_and(|ast| ast.object.extends.is_some());
        if !extends && let Some(error) = first_error(&single.diagnostics) {
            return Err(format!("{path} {error}"));
        }
    }
    let package = compile_package(sources, &registry);
    if let Some(error) = first_error(&package.diagnostics) {
        return Err(format!("script package {error}"));
    }
    for path in sources.keys() {
        if !package.artifacts.contains_key(path) {
            return Err(format!("{path} did not compile"));
        }
    }
    Ok(package.artifacts)
}

/// A scene's running scripts.
pub struct ScenePlay {
    runtime: ScriptRuntime,
    tick: u64,
    next_sequence: u64,
    pending: Vec<u64>,
}

impl ScenePlay {
    /// Compile `sources`, register them, and start one instance per attachment. The player is
    /// `player` (its scene entity ID), the recipient of `say ... to player`.
    pub fn start(
        sources: &BTreeMap<String, String>,
        attachments: &[Attachment],
        player: u64,
    ) -> Result<Self, String> {
        let artifacts = compile_scripts(sources)?;
        let mut runtime = ScriptRuntime::new();
        runtime.register_session(LOCAL_SESSION, player);
        for artifact in artifacts.into_values() {
            runtime.register_behavior(artifact);
        }
        for a in attachments {
            runtime
                .spawn_instance(a.entity, &a.asset, a.params.clone())
                .map_err(|e| format!("Entity {}: {e}", a.entity))?;
        }
        Ok(Self {
            runtime,
            tick: 0,
            next_sequence: 0,
            pending: Vec::new(),
        })
    }

    /// Whether `entity` runs a script.
    pub fn is_scripted(&self, entity: u64) -> bool {
        self.runtime.instances().contains_key(&entity)
    }

    /// Queue an interaction with `target` for the next tick.
    pub fn interact(&mut self, target: u64) {
        self.pending.push(target);
    }

    /// Run one 20 Hz authority tick with the queued interactions.
    pub fn step(&mut self) -> TickOutcome {
        let intents: Vec<_> = self
            .pending
            .drain(..)
            .map(|target| {
                // The runtime treats sequence 0 as already accepted; sessions count from 1.
                self.next_sequence += 1;
                let sequence = self.next_sequence;
                InteractionIntent {
                    session: LOCAL_SESSION.to_owned(),
                    sequence,
                    target,
                }
            })
            .collect();
        let tick = self.tick;
        self.tick += 1;
        self.runtime.step_tick(tick, &intents, None)
    }

    /// Ticks run so far.
    pub fn ticks(&self) -> u64 {
        self.tick
    }
}

/// The scripted entity nearest `player` within [`INTERACT_RADIUS_TILES`], by position (both
/// positions are tile top-left corners, as in Play mode). Ties go to the lower ID.
pub fn nearest_interactable(
    player: glam::Vec2,
    scripted: impl IntoIterator<Item = (u64, glam::Vec2)>,
    tile_size: f32,
) -> Option<u64> {
    let radius = tile_size * INTERACT_RADIUS_TILES;
    scripted
        .into_iter()
        .map(|(id, pos)| (pos.distance(player), id))
        .filter(|(d, _)| *d <= radius)
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
        .map(|(_, id)| id)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GUIDE: &str =
        include_str!("../../../tools/distribution/templates/Meadowbrook/behaviors/guide.pscript");

    #[test]
    fn the_guide_greets_once_then_gives_a_hint_on_the_next_interaction() {
        let sources = BTreeMap::from([("behaviors/guide.pscript".to_owned(), GUIDE.to_owned())]);
        let guide = Attachment {
            entity: 2,
            asset: "behaviors/guide.pscript".into(),
            params: BTreeMap::new(),
        };
        let mut play = ScenePlay::start(&sources, &[guide], 3).unwrap();
        assert!(play.is_scripted(2) && !play.is_scripted(3));
        assert!(play.step().dialogue.is_empty(), "nobody spoke unprompted");
        let mut said = Vec::new();
        for _ in 0..2 {
            play.interact(2);
            let out = play.step();
            let cue = &out.dialogue[0];
            assert_eq!((cue.from, cue.to), (2, 3), "the guide speaks to the player");
            said.push(cue.text.clone());
        }
        assert_eq!(
            said,
            [
                "Welcome to Meadowbrook! The old bridge is east of here.",
                "Take care near the tall grass north of the path!"
            ]
        );
        assert_eq!(play.ticks(), 3);
    }

    #[test]
    fn a_broken_script_names_its_file_and_line() {
        let sources = BTreeMap::from([(
            "behaviors/bad.pscript".to_owned(),
            "object Bad\n  on interact(player)\n    sayy \"hi\" to player\n  end\nend\n".to_owned(),
        )]);
        let err = compile_scripts(&sources).unwrap_err();
        assert!(err.starts_with("behaviors/bad.pscript line 3:"), "{err}");
    }

    #[test]
    fn interaction_picks_the_nearest_scripted_entity_in_reach() {
        use glam::Vec2;
        let near = [(5, Vec2::new(40.0, 0.0)), (4, Vec2::new(0.0, 50.0))];
        assert_eq!(nearest_interactable(Vec2::ZERO, near, 32.0), Some(5));
        // 1.85 tiles of 32 px is 59.2 px.
        assert_eq!(
            nearest_interactable(Vec2::ZERO, [(1, Vec2::new(60.0, 0.0))], 32.0),
            None
        );
        let tie = [(9, Vec2::new(10.0, 0.0)), (7, Vec2::new(-10.0, 0.0))];
        assert_eq!(nearest_interactable(Vec2::ZERO, tie, 32.0), Some(7));
    }

    #[test]
    fn parameter_overrides_must_be_authored_types() {
        assert_eq!(
            json_to_script_value(&serde_json::json!(3)).unwrap(),
            ScriptValue::Int(3)
        );
        assert!(json_to_script_value(&serde_json::json!(1.5)).is_err());
        assert!(json_to_script_value(&serde_json::json!([1])).is_err());
    }
}
