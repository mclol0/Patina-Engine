//! Bind named cutscene actors and cues to normal engine components and game-owned assets.
use engine_core::{Entity, Transform, World};
use engine_timeline::Frame;
use std::collections::BTreeMap;

/// Apply owned XY channels, preserving elevation, rotation and scale. Validate every
/// active channel first so a stale streamed actor leaves all transforms untouched.
pub fn apply_transforms(
    world: &mut World,
    frame: &Frame,
    actors: &BTreeMap<String, Entity>,
) -> Result<(), String> {
    let mut edits = Vec::new();
    for (name, p) in &frame.transforms {
        let e = *actors
            .get(name)
            .ok_or_else(|| format!("missing timeline actor {name}"))?;
        if world.get::<&Transform>(e).is_err() {
            return Err(format!("timeline actor {name} needs a live transform"));
        }
        edits.push((e, *p));
    }
    for (e, p) in edits {
        let mut t = world.get::<&mut Transform>(e).expect("validated actor");
        t.position.x = p.x;
        t.position.y = p.y;
    }
    Ok(())
}

/// Gameplay authority supplies the current global fixed tick and stable script entity IDs.
#[cfg(feature = "script")]
pub fn dispatch_script(
    cues: &[engine_timeline::Cue],
    runtime: &mut engine_script::ScriptRuntime,
    global_tick: u64,
    actor_ids: &BTreeMap<String, u64>,
) -> Result<(), String> {
    let mut signals = Vec::new();
    for cue in cues {
        if let engine_timeline::Cue::Script { actor, trigger, .. } = cue {
            signals.push((
                *actor_ids
                    .get(actor)
                    .ok_or_else(|| format!("unbound script actor {actor}"))?,
                trigger,
            ));
        }
    }
    for (target, signal) in signals {
        runtime.schedule_trigger(global_tick, target, signal, Default::default())?;
    }
    Ok(())
}

/// Map authored sound keys to handles in the game's sound bank; report missing sounds
/// before emitting any one-shot. Seeking emits no audio cues.
#[cfg(all(feature = "audio", feature = "assets"))]
pub fn dispatch_audio(
    cues: &[engine_timeline::Cue],
    audio: &mut engine_audio::Audio,
    sounds: &BTreeMap<String, engine_assets::Handle<engine_assets::AudioAsset>>,
) -> Result<Vec<engine_audio::VoiceId>, String> {
    let mut selected = Vec::new();
    for cue in cues {
        if let engine_timeline::Cue::Audio { sound, .. } = cue {
            selected.push(
                sounds
                    .get(sound)
                    .ok_or_else(|| format!("unbound timeline sound {sound}"))?,
            );
        }
    }
    Ok(selected
        .into_iter()
        .map(|h| audio.play_sfx(h, Default::default()))
        .collect())
}
/// Resolve an absolute sprite clip position for scrub/restore. Advance the regular
/// player once per fixed step during uninterrupted playback.
#[cfg(feature = "sprites")]
pub fn seek_sprite(
    state: &engine_timeline::SpriteState,
    player: &mut engine_sprite::AnimationPlayer,
    set: &engine_sprite::AnimationSet,
    hz: f32,
) -> Result<(), String> {
    if !hz.is_finite() || hz <= 0. || state.elapsed > engine_timeline::MAX_TICKS {
        return Err("invalid animation tick or fixed rate".into());
    }
    if set.resolve_clip(&state.tag).is_none() {
        return Err(format!("unbound animation tag {}", state.tag));
    }
    player.replay(&state.tag);
    player.resolve(set);
    for _ in 0..state.elapsed {
        player.tick(set, hz);
    }
    Ok(())
}
