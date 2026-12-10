//! Bind a validated named state machine to the existing sprite clip player on fixed ticks.
use crate::{AnimationPlayer, AnimationSet, PlaybackMode};
use engine_assets::{AssetServer, Handle};
pub use engine_core::animator::{
    Comparison, Condition, Controller, Definition, Instance, Mode, Parameter, Snapshot, State,
    Transition, Value,
};
use engine_core::{Entity, Resources, World};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnimatorIssue(pub String);
struct Binding {
    set: Handle<AnimationSet>,
    revision: Option<u64>,
    error: Option<String>,
}

/// Begin accepting inputs before a source finishes loading. The machine advances only on
/// fixed ticks with a valid animation set. Replacing a controller starts its new definition.
pub fn initialize(world: &mut World, _: &mut Resources) {
    let missing: Vec<_> = world
        .query::<(Entity, &Controller, Option<&Instance>)>()
        .iter()
        .filter(|(_, c, i)| i.is_none_or(|s| !s.controller().same(c)))
        .map(|(e, c, _)| (e, c.clone()))
        .collect();
    for (e, c) in missing {
        let _ = world.insert_one(e, Instance::new(c));
        let _ = world.remove_one::<Binding>(e);
    }
    let removed: Vec<_> = world
        .query::<(Entity, &Instance, Option<&Controller>)>()
        .iter()
        .filter(|(_, _, c)| c.is_none())
        .map(|(e, _, _)| e)
        .collect();
    for e in removed {
        let _ = world.remove_one::<Instance>(e);
        let _ = world.remove_one::<Binding>(e);
        let _ = world.remove_one::<AnimatorIssue>(e);
    }
}
/// Apply the winning state prior to the normal AnimationPlayer tick that publishes frame events.
pub fn select(world: &mut World, res: &mut Resources) {
    let Some(assets) = res.get::<AssetServer>() else {
        return;
    };
    let mut bindings = Vec::new();
    let mut issues = Vec::new();
    for (e, instance, player, bound) in world.query_mut::<(
        Entity,
        &mut Instance,
        &mut AnimationPlayer,
        Option<&Binding>,
    )>() {
        let Some(set) = assets.get(&player.set) else {
            continue;
        };
        let revision = assets.revision(&player.set);
        let needs_binding = bound.is_none_or(|b| b.set != player.set || b.revision != revision);
        if needs_binding {
            // The source resolver may have tentatively resolved its default clip while loading.
            // Discard its unplayed frame event before the controller enters the actual state.
            drop(player.drain_events());
            let error = instance
                .controller()
                .definition()
                .states
                .iter()
                .find_map(|(id, s)| {
                    set.state_clip(&s.clip)
                        .is_none()
                        .then(|| format!("states.{id} references missing clip {}", s.clip))
                });
            bindings.push((
                e,
                Binding {
                    set: player.set.clone(),
                    revision,
                    error: error.clone(),
                },
            ));
            issues.push((e, error.clone()));
            if error.is_some() {
                continue;
            }
        } else if bound.is_some_and(|b| b.error.is_some()) {
            continue;
        }
        let entered = instance.step(!needs_binding && player.is_finished());
        if entered || needs_binding {
            enter(player, set, instance.state());
        }
    }
    for (e, b) in bindings {
        let _ = world.insert_one(e, b);
    }
    for (e, err) in issues {
        match err {
            Some(s) => {
                let _ = world.insert_one(e, AnimatorIssue(s));
            }
            None => {
                let _ = world.remove_one::<AnimatorIssue>(e);
            }
        }
    }
}
pub fn enter(player: &mut AnimationPlayer, set: &AnimationSet, state: &State) {
    player.mode = match state.mode {
        Mode::Authored => PlaybackMode::FromClip,
        Mode::Loop => PlaybackMode::Loop,
        Mode::Once => PlaybackMode::Once,
        Mode::PingPong => PlaybackMode::PingPong,
    };
    if let Some(name) = set.state_clip(&state.clip) {
        player.replay(name);
    }
}
