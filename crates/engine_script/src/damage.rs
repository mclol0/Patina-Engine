//! `patina.destruction_damage`: the hits a committed script tick asked for, in commit order,
//! for the host to land through the destruction runtime. This crate knows nothing of
//! destruction; the host checks and lands each hit (`engine_destruction_2d::runtime`).
use crate::{DESTRUCTION_DAMAGE_ACTION, ScriptValue, TickOutcome};

/// One hit a script asked for on a committed tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptDamage {
    /// Stable delivery ID of the command.
    pub delivery_id: u64,
    /// Script tick the hit was committed on.
    pub tick: u64,
    /// Behaviour instance (its scene entity ID) that asked.
    pub source: u64,
    /// Destructible to hit.
    pub entity: u64,
    /// World position in whole pixels.
    pub at_px: [i64; 2],
    /// Damage kind as written (`"explosive"`); the host checks it.
    pub kind: String,
    /// Damage in whole joules; the host checks its range.
    pub amount_j: i64,
}

/// A `patina.destruction_damage` command whose arguments are not the action's types. The
/// compiler rules this out; it is reported, not dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MalformedDamage {
    /// Stable delivery ID of the command.
    pub delivery_id: u64,
    /// The first argument that is missing or of the wrong type.
    pub argument: &'static str,
}

/// Every `patina.destruction_damage` in `tick`, in commit order.
#[must_use]
pub fn destruction_damage(tick: &TickOutcome) -> Vec<Result<ScriptDamage, MalformedDamage>> {
    tick.commands
        .iter()
        .filter(|c| c.action_id == DESTRUCTION_DAMAGE_ACTION)
        .map(|c| {
            let bad = |argument| MalformedDamage {
                delivery_id: c.delivery_id,
                argument,
            };
            let int = |name| match c.args.get(name) {
                Some(ScriptValue::Int(v)) => Ok(*v),
                _ => Err(bad(name)),
            };
            let Some(ScriptValue::Entity(entity)) = c.args.get("entity") else {
                return Err(bad("entity"));
            };
            let Some(ScriptValue::Text(kind)) = c.args.get("kind") else {
                return Err(bad("kind"));
            };
            Ok(ScriptDamage {
                delivery_id: c.delivery_id,
                tick: c.tick,
                source: c.source_instance,
                entity: *entity,
                at_px: [int("x")?, int("y")?],
                kind: kind.clone(),
                amount_j: int("amount")?,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ScriptRuntime, compile_pscript, scene_play::script_registry};

    fn run(source: &str) -> TickOutcome {
        let registry = script_registry();
        let compiled = compile_pscript("wall.pscript", source, &registry);
        assert!(
            compiled.diagnostics.is_empty(),
            "{:?}",
            compiled.diagnostics
        );
        let mut runtime = ScriptRuntime::new();
        runtime.register_session("local", 7);
        runtime.register_behavior(compiled.artifact.unwrap());
        runtime
            .spawn_instance(3, "wall.pscript", Default::default())
            .unwrap();
        runtime.step_tick(
            0,
            &[crate::InteractionIntent {
                session: "local".into(),
                sequence: 1,
                target: 3,
            }],
            None,
        )
    }

    #[test]
    fn a_script_hit_reaches_the_host_with_its_arguments_in_order() {
        let out = run(
            "object Wall\n  on interact(player)\n    do patina.destruction_damage(entity: self, x: 160, y: -88, kind: \"explosive\", amount: 60000)\n    do patina.destruction_damage(entity: self, x: 1, y: 2, kind: \"pebble\", amount: -5)\n  end\nend\n",
        );
        let hits: Vec<_> = destruction_damage(&out)
            .into_iter()
            .map(Result::unwrap)
            .collect();
        assert_eq!(hits.len(), 2);
        assert_eq!(
            (
                hits[0].source,
                hits[0].entity,
                hits[0].at_px,
                hits[0].kind.as_str(),
                hits[0].amount_j
            ),
            (3, 3, [160, -88], "explosive", 60000)
        );
        // Values the host refuses still reach it, so it can say why.
        assert_eq!((hits[1].kind.as_str(), hits[1].amount_j), ("pebble", -5));
        assert!(hits[0].delivery_id < hits[1].delivery_id);
    }

    #[test]
    fn a_hit_with_the_wrong_argument_types_does_not_compile() {
        let registry = script_registry();
        for bad in [
            "x: \"160\", y: 88, kind: \"explosive\", amount: 1",
            "x: 160, y: 88, kind: 3, amount: 1",
            "x: 160, y: 88, kind: \"explosive\"",
        ] {
            let source = format!(
                "object Wall\n  on interact(player)\n    do patina.destruction_damage(entity: self, {bad})\n  end\nend\n"
            );
            let compiled = compile_pscript("wall.pscript", &source, &registry);
            assert!(
                compiled.artifact.is_none() || !compiled.diagnostics.is_empty(),
                "{bad} compiled"
            );
        }
    }
}
