//! Optional engine stage adapter. Games supply sound and damage events before the fixed
//! decision stage, register actions when compiling each brain, and consume action intents
//! for their controllers. Explicit targets avoid treating every NPC as a threat.
use crate::{AgentSenses, AiFrame, BrainState, Damage, Target};
use engine_core::{
    App, Entity, Environment, Plugin, Resources, Stage, Time, Transform, World, WorldClock,
};
use engine_ecs::physics2d::CollisionWorld2d;
use engine_nav::Cell;

#[derive(Debug, Clone, Copy)]
pub struct Observer {
    pub id: u64,
    pub facing: [i8; 2],
}
#[derive(Debug, Clone, Copy)]
pub struct SightTarget(pub u64);
#[derive(Default)]
pub struct AiInputs {
    pub seed: u64,
    pub sounds: Vec<Target>,
    pub damage: Vec<Damage>,
}
#[derive(Debug, Default)]
pub struct BrainDiagnostic {
    pub decisions: u32,
    pub nodes: u32,
    pub errors: Vec<(u64, String)>,
}

pub struct AiPlugin;
impl Plugin for AiPlugin {
    fn build(&self, app: &mut App) {
        if app.resources.contains::<BrainDiagnostic>() {
            return;
        }
        app.resources.get_or_insert_default::<WorldClock>();
        app.resources.get_or_insert_default::<Environment>();
        app.resources.get_or_insert_default::<CollisionWorld2d>();
        app.resources.get_or_insert_default::<AiInputs>();
        app.insert_resource(BrainDiagnostic::default())
            .add_system(Stage::FixedUpdate, step_brains);
    }
}
/// Root entities use fixed simulation transforms, before interpolation. Filter malformed
/// root positions instead of manufacturing a point at (0,0).
fn pixel(t: &Transform) -> Option<Cell> {
    let p = t.position.truncate().round().as_dvec2();
    if !p.is_finite()
        || p.min_element() < f64::from(i32::MIN)
        || p.max_element() > f64::from(i32::MAX)
    {
        return None;
    }
    Some(Cell(p.as_ivec2().to_array()))
}
pub fn step_brains(world: &mut World, resources: &mut Resources) {
    let mut report = BrainDiagnostic::default();
    let Some(mut inputs) = resources.remove::<AiInputs>() else {
        return;
    };
    if let (Some(clock), Some(env), Some(collision), Some(time)) = (
        resources.get::<WorldClock>(),
        resources.get::<Environment>(),
        resources.get::<CollisionWorld2d>(),
        resources.get::<Time>(),
    ) {
        let mut targets = Vec::new();
        for (owner, id, tf) in world
            .query::<(Entity, &SightTarget, &Transform)>()
            .without::<&engine_ecs::Parent>()
            .iter()
        {
            if let Some(pixel) = pixel(tf) {
                targets.push(Target {
                    id: id.0,
                    pixel,
                    owner: Some(owner),
                });
            }
        }
        targets.sort_by_key(|t| t.id);
        let mut observers: Vec<_> = world
            .query::<(Entity, &Observer, &Transform, &BrainState)>()
            .without::<&engine_ecs::Parent>()
            .iter()
            .map(|(e, o, tf, _)| (o.id, e, o.facing, pixel(tf)))
            .collect();
        observers.sort_by_key(|(id, ..)| *id);
        let frame = AiFrame {
            tick: time.fixed_tick_count(),
            seed: inputs.seed,
            clock,
            weather: env.weather(),
            collision,
            targets: &targets,
            sounds: &inputs.sounds,
            damage: &inputs.damage,
        };
        if targets.windows(2).any(|w| w[0].id == w[1].id)
            || observers.windows(2).any(|w| w[0].0 == w[1].0)
        {
            report
                .errors
                .push((0, "duplicate stable NPC or target identity".into()));
        } else {
            for (id, entity, facing, pixel) in observers {
                let Some(pixel) = pixel else {
                    report
                        .errors
                        .push((id, "invalid NPC world position".into()));
                    continue;
                };
                let agent = AgentSenses {
                    body: Target {
                        id,
                        pixel,
                        owner: Some(entity),
                    },
                    facing,
                };
                let mut brain = world.get::<&mut BrainState>(entity).expect("queried NPC");
                match brain.tick(&frame, &agent) {
                    Ok(d) => {
                        report.decisions = report.decisions.saturating_add(1);
                        report.nodes = report.nodes.saturating_add(u32::from(d.visited));
                    }
                    Err(e) => report.errors.push((id, e)),
                }
            }
        }
    } else {
        report.errors.push((
            0,
            "missing fixed time, environment, world clock or collision world".into(),
        ));
    }
    inputs.sounds.clear();
    inputs.damage.clear();
    resources.insert(inputs);
    resources.insert(report);
}
