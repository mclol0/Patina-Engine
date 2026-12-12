//! Hits a game's scripts ask for (`patina.destruction_damage`), checked and landed through
//! [`Destruction2d::hit`], the path Studio's Play and MCP's `debug_session` hit through. Script
//! values are whole numbers and text, so this checks their ranges and kind, then the runtime
//! checks the structure and lands the hit: the same damage, journal, breaking and blast push.
use super::Destruction2d;
use engine_destruction::{Issue, JournalEvent, StructureId, journal::DamageKind};

/// Most script hits one script tick lands. Later ones that tick are refused
/// (`destruction.too_many_hits`) and change nothing.
pub const MAX_SCRIPT_HITS_PER_TICK: u32 = 8;
/// Largest distance from the origin, in whole world pixels, a script hit may name on either
/// axis. Every whole number up to 2^24 is exact as the runtime's `f32`.
pub const MAX_SCRIPT_HIT_PX: i64 = 1 << 24;
/// Most damage one script hit may carry, in whole joules (2^24, exact as `f32`).
pub const MAX_SCRIPT_HIT_J: i64 = 1 << 24;

/// A hit a script asked for, as written: destructible `entity`, world pixel `at_px`, damage
/// `kind` and `amount_j` joules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptHit {
    pub entity: u64,
    pub at_px: [i64; 2],
    pub kind: String,
    pub amount_j: i64,
}

impl ScriptHit {
    /// The kind, and the position and amount as the runtime takes them, or why not.
    pub fn typed(&self) -> Result<(DamageKind, [f32; 2], f32), Issue> {
        let kind = match self.kind.as_str() {
            "melee" => DamageKind::Melee,
            "bullet" => DamageKind::Bullet,
            "explosive" => DamageKind::Explosive,
            "impact" => DamageKind::Impact,
            "debris" => DamageKind::Debris,
            other => {
                return Err(Issue {
                    code: "destruction.damage_kind_unknown",
                    path: "kind".into(),
                    expected: "melee, bullet, explosive, impact or debris".into(),
                    got: format!("{other:?}"),
                    hint: "Write one of the damage kinds the manual lists.".into(),
                });
            }
        };
        let range = |path: &str, value: i64, low: i64, high: i64| {
            if (low..=high).contains(&value) {
                Ok(exact(value))
            } else {
                Err(Issue {
                    code: "destruction.hit_out_of_range",
                    path: path.into(),
                    expected: format!("a whole number from {low} to {high}"),
                    got: value.to_string(),
                    hint: "Hit inside the world with damage the manual allows.".into(),
                })
            }
        };
        let x = range("x", self.at_px[0], -MAX_SCRIPT_HIT_PX, MAX_SCRIPT_HIT_PX)?;
        let y = range("y", self.at_px[1], -MAX_SCRIPT_HIT_PX, MAX_SCRIPT_HIT_PX)?;
        let amount = range("amount", self.amount_j, 0, MAX_SCRIPT_HIT_J)?;
        Ok((kind, [x, y], amount))
    }
}

/// `value` as `f32`, for values already checked to lie within ±2^24, which are exact.
#[allow(
    clippy::cast_precision_loss,
    reason = "callers pass values within ±2^24, which f32 holds exactly"
)]
fn exact(value: i64) -> f32 {
    value as f32
}

/// Land one script tick's hits on `destruction`, in order: the destruction tick each landed on
/// and its journal events, or why it was refused, changing nothing. With no destruction
/// standing, every hit is refused (`destruction.none_standing`).
pub fn land_script_hits(
    mut destruction: Option<&mut Destruction2d>,
    hits: &[ScriptHit],
) -> Vec<Result<(u64, Vec<JournalEvent>), Issue>> {
    let cap = usize::try_from(MAX_SCRIPT_HITS_PER_TICK).unwrap_or(usize::MAX);
    hits.iter()
        .enumerate()
        .map(|(i, hit)| {
            if i >= cap {
                return Err(Issue {
                    code: "destruction.too_many_hits",
                    path: format!("hits[{i}]"),
                    expected: format!(
                        "at most {MAX_SCRIPT_HITS_PER_TICK} script hits a script tick"
                    ),
                    got: hits.len().to_string(),
                    hint: "Spread the hits over more ticks, for example with after N ticks.".into(),
                });
            }
            let (kind, at_px, amount) = hit.typed()?;
            let Some(d) = destruction.as_deref_mut() else {
                return Err(Issue {
                    code: "destruction.none_standing",
                    path: format!("entity {}", hit.entity),
                    expected: "a destructible standing in this game".into(),
                    got: "none".into(),
                    hint:
                        "Add engine.destructible with a recipe or cooked structure to the entity."
                            .into(),
                });
            };
            let tick = d.tick();
            // Source 0, as Studio's Play and MCP's debug_session hits: the same hit, the same
            // journal.
            d.hit(StructureId(hit.entity), kind, amount, at_px, 0)
                .map(|events| (tick, events))
        })
        .collect()
}
