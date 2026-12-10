//! Seeded fixed-tick emitters and an instanced World2d particle pass. Simulation uses the
//! shared (X,Y,H) convention; the renderer projects to (X,Y-H), with one quad per particle.
mod pass;
pub(crate) use pass::ParticlePass;

use crate::SpriteRect;
use engine_assets::{Handle, ImageAsset};
use engine_core::{
    App, Color, Entity, Environment, GlobalTransform, InheritedVisibility, Plugin, Resources,
    Stage, Time, Transform, Visibility, World, world_space,
};
use engine_ecs::Parent;
use glam::{Vec2, Vec3};
use std::sync::Arc;

/// Straight-alpha compositing or alpha-weighted additive RGB (preserving destination alpha).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParticleBlend {
    Alpha,
    Additive,
}

/// Size in world pixels and raw sRGB tint at birth, half life, and death. The GPU interpolates
/// each segment linearly. Particles paint over World2d before the look stack and UI.
#[derive(Debug, Clone)]
pub struct ParticleStyle {
    pub image: Handle<ImageAsset>,
    pub frame: Option<SpriteRect>,
    pub blend: ParticleBlend,
    pub sizes: [Vec2; 3],
    pub colors: [Color; 3],
    /// Orders particle effects relative to each other; ties retain stable spawn order.
    pub layer: i16,
}
impl ParticleStyle {
    pub fn new(image: Handle<ImageAsset>, size: Vec2) -> Self {
        Self {
            image,
            frame: None,
            blend: ParticleBlend::Alpha,
            sizes: [size; 3],
            colors: [Color::WHITE; 3],
            layer: 0,
        }
    }
}

/// World-space motion in px, px/s and px/s². Spread is the half-width of an independent
/// uniform distribution along each axis. Wind response 1 advects at the current weather wind.
#[derive(Debug, Default, Clone, Copy)]
pub struct ParticleMotion {
    pub offset: Vec3,
    pub position_spread: Vec3,
    pub velocity: Vec3,
    pub velocity_spread: Vec3,
    pub acceleration: Vec3,
    pub wind_response: f32,
}

/// Emits on the fixed simulation clock. `interval_ticks == 0` disables periodic emission.
/// Calling [`Self::burst`] enqueues extra births for the next tick. Live particles retain
/// their birth parameters and survive emitter movement or despawn.
#[derive(Debug, Clone)]
pub struct ParticleEmitter2d {
    pub style: Arc<ParticleStyle>,
    pub motion: ParticleMotion,
    /// Inclusive range; zero is clamped to a one-tick lifetime.
    pub lifetime_ticks: [u16; 2],
    pub interval_ticks: u32,
    pub per_interval: u32,
    queued: u32,
    elapsed: u32,
    random: u64,
}
impl ParticleEmitter2d {
    pub fn new(style: Arc<ParticleStyle>, seed: u64) -> Self {
        Self {
            style,
            motion: ParticleMotion::default(),
            lifetime_ticks: [60; 2],
            interval_ticks: 0,
            per_interval: 1,
            queued: 0,
            elapsed: 0,
            random: seed,
        }
    }
    pub fn burst(&mut self, count: u32) {
        self.queued = self.queued.saturating_add(count);
    }
    fn sample(&mut self) -> u32 {
        self.random = self.random.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.random;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        ((z ^ (z >> 31)) >> 32) as u32
    }
    fn jitter(&mut self) -> Vec3 {
        let mut coordinate = || (self.sample() >> 8) as f32 * (2.0 / 16_777_216.0) - 1.0;
        Vec3::new(coordinate(), coordinate(), coordinate())
    }
    fn count(&mut self) -> u32 {
        let mut n = std::mem::take(&mut self.queued);
        if self.interval_ticks > 0 {
            if self.elapsed == 0 {
                n = n.saturating_add(self.per_interval);
            }
            self.elapsed = (self.elapsed.wrapping_add(1)) % self.interval_ticks;
        } else {
            self.elapsed = 0;
        }
        n
    }
}

/// WebGL2-safe upper bound. At the packed 84-byte instance stride the maximum vertex
/// buffer is 84 MiB, below the 256 MiB WebGPU baseline.
pub const MAX_LIVE_PARTICLES: u32 = 1_048_576;

/// Global live-instance cap, including simultaneous bursts, clamped to [`MAX_LIVE_PARTICLES`].
#[derive(Debug, Clone, Copy)]
pub struct ParticleBudget {
    pub max_live: u32,
}
impl Default for ParticleBudget {
    fn default() -> Self {
        Self { max_live: 8192 }
    }
}

struct Particle {
    style: Arc<ParticleStyle>,
    origin: Vec3,
    velocity: Vec3,
    acceleration: Vec3,
    wind_response: f32,
    drift: Vec3,
    prior_drift: Vec3,
    age: u16,
    life: u16,
    step: f32,
}

/// Fixed-step pool and current capacity pressure.
#[derive(Default)]
pub struct ParticleSystem {
    particles: Vec<Particle>,
    emitters: Vec<Entity>,
    dropped: u64,
}
impl ParticleSystem {
    pub fn live_count(&self) -> usize {
        self.particles.len()
    }
    /// Births discarded due to the budget since the system was installed.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }
}

/// Opt-in emitter simulation and render extraction.
#[derive(Default)]
pub struct ParticlePlugin;
impl Plugin for ParticlePlugin {
    fn build(&self, app: &mut App) {
        if app.resources.get::<ParticleSystem>().is_some() {
            return;
        }
        app.insert_resource(ParticleSystem::default());
        app.resources.get_or_insert_default::<ParticleBudget>();
        app.add_system(Stage::FixedUpdate, step_particles);
        app.add_extract_system(extract_particles);
    }
}

/// Advances lifetimes and integrates changing wind on fixed ticks. Ballistic motion and
/// appearance are evaluated analytically in the vertex shader.
pub fn step_particles(world: &mut World, res: &mut Resources) {
    let dt = res.get::<Time>().map_or(1.0 / 60.0, Time::fixed_delta_secs);
    let wind = res
        .get::<Environment>()
        .map_or(Vec3::ZERO, |env| env.weather().wind);
    let cap = res
        .get::<ParticleBudget>()
        .copied()
        .unwrap_or_default()
        .max_live
        .min(MAX_LIVE_PARTICLES) as usize;
    let system = res.get_or_insert_default::<ParticleSystem>();
    system.particles.retain_mut(|p| {
        p.age = p.age.saturating_add(1);
        p.prior_drift = p.drift;
        p.drift += wind * (p.wind_response * dt);
        p.age < p.life
    });
    system.particles.truncate(cap);
    system.emitters.clear();
    system
        .emitters
        .extend(world.query::<Entity>().with::<&ParticleEmitter2d>().iter());
    system.emitters.sort_unstable_by_key(|e| e.to_bits().get());
    for &entity in &system.emitters {
        let Ok((emitter, t, g, parent, visible, inherited)) = world.query_one_mut::<(
            &mut ParticleEmitter2d,
            Option<&Transform>,
            Option<&GlobalTransform>,
            Option<&Parent>,
            Option<&Visibility>,
            Option<&InheritedVisibility>,
        )>(entity) else {
            continue;
        };
        let requested = emitter.count();
        if requested == 0 || visible.is_some_and(|v| !v.visible) || inherited.is_some_and(|v| !v.0)
        {
            continue;
        }
        let pivot = if parent.is_some() {
            g.map_or_else(
                || t.map_or(Vec2::ZERO, Transform::xy),
                |global| global.translation().truncate(),
            )
        } else {
            t.map_or(Vec2::ZERO, Transform::xy)
        };
        let m = emitter.motion;
        if !pivot.is_finite()
            || !m.offset.is_finite()
            || !m.position_spread.is_finite()
            || !m.velocity.is_finite()
            || !m.velocity_spread.is_finite()
            || !m.acceleration.is_finite()
            || !m.wind_response.is_finite()
        {
            continue;
        }
        let count = (requested as usize).min(cap - system.particles.len());
        system.dropped = system
            .dropped
            .saturating_add(requested as u64 - count as u64);
        let lo = emitter.lifetime_ticks[0]
            .min(emitter.lifetime_ticks[1])
            .max(1);
        let hi = emitter.lifetime_ticks[0]
            .max(emitter.lifetime_ticks[1])
            .max(1);
        for _ in 0..count {
            let origin = pivot.extend(0.0) + m.offset + emitter.jitter() * m.position_spread;
            let velocity = m.velocity + emitter.jitter() * m.velocity_spread;
            let life = u32::from(lo) + emitter.sample() % (1 + u32::from(hi) - u32::from(lo));
            system.particles.push(Particle {
                style: Arc::clone(&emitter.style),
                origin,
                velocity,
                acceleration: m.acceleration,
                wind_response: m.wind_response,
                drift: Vec3::ZERO,
                prior_drift: Vec3::ZERO,
                age: 0,
                life: life as u16,
                step: dt,
            });
        }
    }
}

struct DrawParticle {
    style: Arc<ParticleStyle>,
    origin: Vec2,
    velocity: Vec2,
    acceleration: Vec2,
    seconds: f32,
    fraction: f32,
}
#[derive(Default)]
pub(crate) struct ExtractedParticles(Vec<DrawParticle>);
impl ExtractedParticles {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

pub fn extract_particles(_world: &World, res: &Resources, render_world: &mut Resources) {
    let Some(pool) = res.get::<ParticleSystem>() else {
        render_world.remove::<ExtractedParticles>();
        return;
    };
    let alpha = res.get::<Time>().map_or(1.0, Time::fixed_alpha);
    let output = render_world.get_or_insert_default::<ExtractedParticles>();
    output.0.clear();
    for p in &pool.particles {
        let age = if p.age == 0 {
            0.0
        } else {
            f32::from(p.age - 1) + alpha
        };
        let origin = world_space::to_plane(p.origin + p.prior_drift.lerp(p.drift, alpha));
        output.0.push(DrawParticle {
            style: Arc::clone(&p.style),
            origin,
            velocity: world_space::to_plane(p.velocity),
            acceleration: world_space::to_plane(p.acceleration),
            seconds: age * p.step,
            fraction: age / f32::from(p.life),
        });
    }
    output.0.sort_by_key(|p| p.style.layer);
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_assets::AssetServer;
    use engine_core::WeatherState;

    #[test]
    fn fixed_seed_bursts_are_bounded_and_advection_tracks_changing_weather() {
        fn run() -> Vec<[u32; 3]> {
            let mut assets = AssetServer::new("");
            let image = assets.insert(ImageAsset::solid(1, 1, [255; 4]));
            let style = Arc::new(ParticleStyle::new(image, Vec2::ONE));
            let mut emitter = ParticleEmitter2d::new(style, 42);
            emitter.lifetime_ticks = [3; 2];
            emitter.motion.position_spread = Vec3::ONE;
            emitter.motion.wind_response = 0.5;
            emitter.burst(u32::MAX);
            let mut world = World::new();
            let e = world.spawn((emitter, Transform::from_xy(10.0, 15.0)));
            let mut res = Resources::new();
            res.insert(ParticleBudget { max_live: 4 });
            let mut environment = Environment::default();
            let mut weather = WeatherState::default();
            weather.wind = Vec3::new(120.0, -60.0, 0.0);
            environment.set_weather(weather);
            res.insert(environment);
            step_particles(&mut world, &mut res);
            let pool = res.get::<ParticleSystem>().unwrap();
            assert_eq!(pool.live_count(), 4);
            assert_eq!(pool.dropped(), u64::from(u32::MAX) - 4);
            let positions = pool
                .particles
                .iter()
                .map(|p| p.origin.to_array().map(f32::to_bits))
                .collect();
            world.despawn(e).unwrap();
            step_particles(&mut world, &mut res);
            let p = &res.get::<ParticleSystem>().unwrap().particles[0];
            assert_eq!(p.drift, Vec3::new(1.0, -0.5, 0.0));
            res.get_mut::<Environment>()
                .unwrap()
                .set_weather(WeatherState::default());
            step_particles(&mut world, &mut res);
            assert_eq!(
                res.get::<ParticleSystem>().unwrap().particles[0].drift,
                Vec3::new(1.0, -0.5, 0.0)
            );
            step_particles(&mut world, &mut res);
            assert_eq!(res.get::<ParticleSystem>().unwrap().live_count(), 0);
            positions
        }
        assert_eq!(run(), run());
    }

    #[test]
    fn interval_and_manual_bursts_share_the_tick() {
        let mut assets = AssetServer::new("");
        let style = Arc::new(ParticleStyle::new(
            assets.insert(ImageAsset::solid(1, 1, [255; 4])),
            Vec2::ONE,
        ));
        let mut emitter = ParticleEmitter2d::new(style, 1);
        emitter.interval_ticks = 3;
        emitter.per_interval = 2;
        emitter.burst(1);
        assert_eq!(emitter.count(), 3);
        assert_eq!(emitter.count(), 0);
        emitter.burst(4);
        assert_eq!(emitter.count(), 4);
        assert_eq!(emitter.count(), 2);
    }
}
