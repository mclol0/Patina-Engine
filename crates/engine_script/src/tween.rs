//! The game or Studio calls this adapter once for each committed fixed script tick.
use crate::{PLAY_TWEEN_ACTION, ScriptValue, TickOutcome};
use engine_core::{World, tween::TweenId};
use engine_scene::{ComponentRegistry, InstantiatedScene, SceneEntityId, tween::SceneTweens};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct TweenOutcome {
    pub completed: Vec<(TweenId, String)>,
    pub errors: Vec<String>,
}

pub fn step(
    tick: &TickOutcome,
    tweens: &mut SceneTweens,
    registry: &ComponentRegistry,
    scene: &InstantiatedScene,
    world: &mut World,
) -> TweenOutcome {
    let mut result = TweenOutcome::default();
    for cmd in tick
        .commands
        .iter()
        .filter(|cmd| cmd.action_id == PLAY_TWEEN_ACTION)
    {
        let Some(ScriptValue::Text(name)) = cmd.args.get("clip") else {
            result.errors.push(format!(
                "entity {}: tween cue requires a clip name",
                cmd.source_instance
            ));
            continue;
        };
        if let Err(error) = tweens.play(
            SceneEntityId(cmd.source_instance),
            name,
            registry,
            scene,
            world,
        ) {
            result.errors.push(format!(
                "entity {} clip {name}: {error}",
                cmd.source_instance
            ));
        }
    }
    tweens.step(
        registry,
        scene,
        world,
        |id, cue| result.completed.push((id, cue.to_owned())),
        |_, error| result.errors.push(error),
    );
    result
}
