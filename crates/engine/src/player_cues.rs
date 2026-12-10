//! Deliver committed Patina Script cues to their recipient's currently assigned local slot.
use engine_input::{haptics::HapticPattern, players::LocalPlayers};
use engine_script::{HAPTIC_ACTION, ScriptValue, TickOutcome};
use std::{collections::BTreeMap, sync::Arc};

/// The game owns the mapping from stable script entity IDs to local slots and names its patterns.
/// Keyboard players, absent recipients and disabled controllers produce no motor output.
pub fn haptics(
    outcome: &TickOutcome,
    players: &mut LocalPlayers,
    patterns: &BTreeMap<String, Arc<HapticPattern>>,
    mut slot_for: impl FnMut(u64) -> Option<usize>,
) -> usize {
    let mut accepted = 0;
    for command in outcome
        .commands
        .iter()
        .filter(|cmd| cmd.action_id == HAPTIC_ACTION)
    {
        let (Some(ScriptValue::Entity(recipient)), Some(ScriptValue::Text(name))) =
            (command.args.get("to"), command.args.get("pattern"))
        else {
            continue;
        };
        let Some(slot) = slot_for(*recipient) else {
            continue;
        };
        let Some(player) = players.slots.get(slot) else {
            continue;
        };
        if player.controller().is_none() || player.settings.rumble <= 0. {
            continue;
        }
        if let Some(pattern) = patterns.get(name)
            && players
                .haptics
                .play(slot, command.tick, pattern.clone())
                .is_ok()
        {
            accepted += 1;
        }
    }
    accepted
}
