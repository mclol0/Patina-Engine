use crate::{Blackboard, Fact, Shift};
use engine_core::{Entity, PrecipitationKind, WeatherState, WorldClock};
use engine_ecs::physics2d::{CollisionKind, CollisionWorld2d};
use engine_nav::Cell;
use glam::IVec2;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Senses {
    /// Vision phase is derived from stable NPC identity and the game seed.
    pub period: u8,
    pub sight_pixels: u16,
    pub hearing_pixels: u16,
    /// Zero sees the forward half-plane; one hundred sees straight ahead only.
    pub cone_cos_percent: u8,
    pub memory_ticks: u16,
}
impl Default for Senses {
    fn default() -> Self {
        Self {
            period: 4,
            sight_pixels: 128,
            hearing_pixels: 64,
            cone_cos_percent: 50,
            memory_ticks: 90,
        }
    }
}
impl Senses {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.period == 0
            || self.cone_cos_percent > 100
            || self.sight_pixels > 8192
            || self.hearing_pixels > 8192
        {
            return Err(
                "sensing needs a positive period, ranges <=8192 px and cone cosine in 0..=100"
                    .into(),
            );
        }
        Ok(())
    }
}
/// World pixel centres. `owner` is used only for ignoring the observer collider and
/// recognizing a ray that hits the target's own solid collider.
#[derive(Debug, Clone, Copy)]
pub struct Target {
    pub id: u64,
    pub pixel: Cell,
    pub owner: Option<Entity>,
}
#[derive(Debug, Clone, Copy)]
pub struct AgentSenses {
    pub body: Target,
    pub facing: [i8; 2],
}
#[derive(Debug, Clone, Copy)]
pub struct Damage {
    pub victim: u64,
    pub source: Target,
}
pub struct AiFrame<'a> {
    pub tick: u64,
    pub seed: u64,
    pub clock: &'a WorldClock,
    pub weather: &'a WeatherState,
    pub collision: &'a CollisionWorld2d,
    pub targets: &'a [Target],
    pub sounds: &'a [Target],
    pub damage: &'a [Damage],
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct Observation {
    #[serde(with = "crate::decimal")]
    pub source: u64,
    pub pixel: Cell,
    #[serde(with = "crate::decimal")]
    pub tick: u64,
}
impl Observation {
    fn new(t: Target, tick: u64) -> Self {
        Self {
            source: t.id,
            pixel: t.pixel,
            tick,
        }
    }
}
#[derive(Debug, Clone, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Perception {
    pub visible: bool,
    pub last_seen: Option<Observation>,
    pub last_heard: Option<Observation>,
    pub last_hurt: Option<Observation>,
    pub vision_sampled: bool,
    pub rays: u16,
    #[serde(skip)]
    next_vision: Option<u64>,
}

pub(crate) fn defaults() -> Blackboard {
    [
        ("seen", Fact::Flag(false)),
        ("remembered", Fact::Flag(false)),
        ("heard", Fact::Flag(false)),
        ("hurt", Fact::Flag(false)),
        ("last_seen", Fact::Point(Cell::new(0, 0))),
        ("last_heard", Fact::Point(Cell::new(0, 0))),
        ("last_hurt", Fact::Point(Cell::new(0, 0))),
        ("rain", Fact::Flag(false)),
        ("schedule", Fact::Text(String::new())),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect()
}

fn offset(a: Cell, b: Cell) -> ([i64; 2], i128) {
    let d = std::array::from_fn(|i| i64::from(b.0[i]) - i64::from(a.0[i]));
    let distance = i128::from(d[0]).pow(2) + i128::from(d[1]).pow(2);
    (d, distance)
}

impl Perception {
    pub(crate) fn update(
        &mut self,
        frame: &AiFrame,
        agent: &AgentSenses,
        senses: Senses,
        schedule: &[Shift],
        board: &mut Blackboard,
    ) {
        let pos = agent.body.pixel;
        let phase = agent.body.id.wrapping_add(frame.seed) % u64::from(senses.period);
        let period = u64::from(senses.period);
        let until_phase = (phase + period - frame.tick % period) % period;
        self.vision_sampled = frame.tick
            >= *self
                .next_vision
                .get_or_insert_with(|| frame.tick.saturating_add(until_phase));
        self.rays = 0;
        if self.vision_sampled {
            self.next_vision = Some(frame.tick.saturating_add(if until_phase == 0 {
                period
            } else {
                until_phase
            }));
            self.visible = false;
            let f = agent.facing.map(i128::from);
            let norm = f[0] * f[0] + f[1] * f[1];
            let mut candidates = Vec::new();
            for t in frame.targets.iter().filter(|t| t.id != agent.body.id) {
                let (d, dsq) = offset(pos, t.pixel);
                let dot = i128::from(d[0]) * f[0] + i128::from(d[1]) * f[1];
                if dsq <= i128::from(senses.sight_pixels).pow(2)
                    && (dsq == 0
                        || (norm > 0
                            && dot >= 0
                            && dot * dot * 10000
                                >= i128::from(senses.cone_cos_percent).pow(2) * dsq * norm))
                {
                    candidates.push((dsq, t));
                }
            }
            candidates.sort_unstable_by_key(|(distance, t)| (*distance, t.id, t.pixel));
            for (_, target) in candidates {
                self.rays += 1;
                let vec = |p: Cell| IVec2::from_array(p.0).as_vec2();
                let hit = frame.collision.raycast(
                    vec(pos),
                    vec(target.pixel),
                    Some(CollisionKind::Solid),
                    agent.body.owner,
                );
                if hit.is_none_or(|h| {
                    h.collider
                        .owner()
                        .is_some_and(|owner| Some(owner) == target.owner)
                }) {
                    self.visible = true;
                    self.last_seen = Some(Observation::new(*target, frame.tick));
                    break;
                }
            }
        }
        if let Some(t) = frame
            .sounds
            .iter()
            .filter(|t| t.id != agent.body.id)
            .map(|t| (offset(pos, t.pixel).1, t))
            .filter(|(r, _)| *r <= i128::from(senses.hearing_pixels).pow(2))
            .min_by_key(|(r, t)| (*r, t.id, t.pixel))
            .map(|(_, t)| t)
        {
            self.last_heard = Some(Observation::new(*t, frame.tick));
        }
        if let Some(event) = frame
            .damage
            .iter()
            .filter(|d| d.victim == agent.body.id)
            .min_by_key(|d| (d.source.id, d.source.pixel))
        {
            self.last_hurt = Some(Observation::new(event.source, frame.tick));
        }
        let mut set = |key: &str, value| *board.get_mut(key).expect("built-in fact") = value;
        for (memory, flag, point, fresh_sight) in [
            (&mut self.last_seen, "remembered", "last_seen", self.visible),
            (&mut self.last_heard, "heard", "last_heard", false),
            (&mut self.last_hurt, "hurt", "last_hurt", false),
        ] {
            if memory.as_ref().is_some_and(|m| {
                frame.tick.saturating_sub(m.tick) > u64::from(senses.memory_ticks) && !fresh_sight
            }) {
                *memory = None;
            }
            set(flag, Fact::Flag(memory.is_some()));
            set(
                point,
                Fact::Point(memory.as_ref().map_or(Cell::new(0, 0), |m| m.pixel)),
            );
        }
        set("seen", Fact::Flag(self.visible));
        let rain = frame.weather.precipitation == PrecipitationKind::Rain
            && frame.weather.precipitation_rate > 0.;
        set("rain", Fact::Flag(rain));
        let minute = (frame.clock.seconds_of_day() / 60.) as u16;
        let shift = schedule
            .iter()
            .rev()
            .find(|s| s.at_minute <= minute)
            .or_else(|| schedule.last());
        set(
            "schedule",
            Fact::Text(shift.map_or("", |s| &s.activity).into()),
        );
    }
}
