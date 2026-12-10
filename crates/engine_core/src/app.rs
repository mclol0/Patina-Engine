//! Deterministic plugin & stage application kernel (`engine-seams-v1` seam `(a)`).
//!
//! Enforces compile-time read-only access to `&World` and simulation `&Resources`
//! during `Stage::Extract` and `Stage::Render` so presentation never mutates game state.

use std::collections::BTreeMap;

use hecs::World;

use crate::events::Events;
use crate::jobs::{JobCancelToken, JobPool, MainThreadQueue};
use crate::logging::init_logging;
use crate::render_types::ViewportConfig;
use crate::resources::Resources;
use crate::scene::{Scene, SceneStack};
use crate::time::Time;
use crate::transform::{GlobalTransform, PreviousTransform, Transform};

/// Ordered execution stages for a single frame tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "profiling", derive(serde::Serialize))]
pub enum Stage {
    /// Executed once before the main loop starts.
    Startup,
    /// Platform/window input pump, main-thread worker handoff drain, async asset completion.
    PreUpdate,
    /// Deterministic pre-step hook inside each fixed tick (`CM21` networking & script intake).
    FixedPreUpdate,
    /// Deterministic fixed-rate simulation step (default `60 Hz`).
    FixedUpdate,
    /// Deterministic post-step hook inside each fixed tick (`CM21` replication & script commit).
    FixedPostUpdate,
    /// Variable-rate frame update (animations, UI focus/layout, game-side camera writes; the
    /// engine camera rig steps in `FixedPostUpdate`, ADR-0009).
    Update,
    /// Transform hierarchy propagation (`Transform -> GlobalTransform`).
    PostUpdate,
    /// Strictly read-only world snapshot phase (`&World`, `&Resources`, `&mut RenderWorld`).
    Extract,
    /// Submits GPU / audio work (`&RenderWorld`, `&Resources`, `&mut RenderResources`).
    Render,
    /// Rotates double-buffered `Events<T>` and applies deferred `SceneStack` commands.
    Last,
}

/// Boxed mutable simulation system signature.
pub type SimSystem = Box<dyn FnMut(&mut World, &mut Resources) + Send>;

/// Boxed read-only `Extract` system signature (`&World`, `&Resources`, `&mut RenderWorld`).
pub type ExtractSystem = Box<dyn FnMut(&World, &Resources, &mut Resources) + Send>;

/// Boxed `Render` system signature (`&RenderWorld`, `&Resources`, `&mut RenderResources`).
pub type RenderSystem = Box<dyn FnMut(&Resources, &Resources, &mut Resources) + Send>;

struct Scheduled<S> {
    run: S,
    #[cfg(feature = "profiling")]
    name: &'static str,
    #[cfg(feature = "profiling")]
    slot: usize,
}

impl<S> Scheduled<S> {
    fn push(systems: &mut Vec<Self>, run: S, _name: &'static str) {
        systems.push(Self {
            run,
            #[cfg(feature = "profiling")]
            name: _name,
            #[cfg(feature = "profiling")]
            slot: systems.len(),
        });
    }
}

// Expand around the invocation so Extract/Render keep immutable access to the sim world.
// With the feature off the wrapper is exactly the original call.
macro_rules! run_system {
    ($resources:expr, $stage:expr, $system:expr, ($($arg:expr),+)) => {{
        #[cfg(feature = "profiling")]
        let started = $resources.contains::<crate::profiling::FrameProfiler>().then(web_time::Instant::now);
        ($system.run)($($arg),+);
        #[cfg(feature = "profiling")]
        if let Some(start) = started
            && let Some(profile) = $resources.get_mut::<crate::profiling::FrameProfiler>()
        {
            profile.record($stage, $system.slot, $system.name, start.elapsed());
        }
    }};
}

type EventUpdater = Box<dyn FnMut(&mut Resources) + Send>;

/// Modular plugin registered onto `App`.
pub trait Plugin: Send + Sync + 'static {
    /// Identifier used for logging and duplicate-registration checks.
    fn name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }

    /// Registers resources, events, and stage systems onto `app`.
    fn build(&self, app: &mut App);
}

/// Top-level configuration for `App`.
#[derive(Debug, Clone)]
pub struct AppConfig {
    /// Application / window title.
    pub title: String,
    /// Fixed simulation tick rate in Hz (default `60.0`).
    pub fixed_hz: f64,
    /// Maximum fixed steps processed per rendered frame to prevent spiral-of-death.
    pub max_fixed_steps_per_frame: u32,
    /// Initial pixel-art viewport configuration.
    pub viewport: ViewportConfig,
    /// Optional explicit worker count (`None` uses default hardware parallelism; `Some(1)` uses reference mode).
    pub worker_threads: Option<usize>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            title: "Patina App".to_owned(),
            fixed_hz: 60.0,
            max_fixed_steps_per_frame: 8,
            viewport: ViewportConfig::default(),
            worker_threads: None,
        }
    }
}

/// Pluggable runner callback (installed by `engine_platform` for `winit` desktop/web loops,
/// or run headlessly in `@codex`'s simulation/bot harnesses).
pub type RunnerFn = Box<dyn FnOnce(App)>;

/// Core application container holding the ECS `World`, simulation `Resources`,
/// `RenderWorld` extract scratchpad, `RenderResources` (`wgpu` state), `SceneStack`, and systems.
pub struct App {
    /// Authoritative/client ECS entity-component world.
    pub world: World,
    /// Simulation and shared engine resources (`Time`, `AssetServer`, `Events<T>`, etc.).
    pub resources: Resources,
    /// Per-frame extracted render snapshot written in `Stage::Extract` and read in `Stage::Render`.
    pub render_world: Resources,
    /// Renderer-owned persistent resources (`wgpu::Device`, `Queue`, `Surface`, pipelines).
    pub render_resources: Resources,
    /// Push/pop scene state stack.
    pub scenes: SceneStack,
    sim_systems: BTreeMap<Stage, Vec<Scheduled<SimSystem>>>,
    extract_systems: Vec<Scheduled<ExtractSystem>>,
    render_systems: Vec<Scheduled<RenderSystem>>,
    event_updaters: Vec<EventUpdater>,
    registered_plugins: Vec<&'static str>,
    startup_ran: bool,
    max_fixed_steps_per_frame: u32,
    runner: Option<RunnerFn>,
    world_cancel_token: JobCancelToken,
}

impl Drop for App {
    fn drop(&mut self) {
        // Automatically cancel any in-flight jobs scoped to this App/World on teardown (`T-23`)!
        self.world_cancel_token.cancel();
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new(AppConfig::default())
    }
}

impl App {
    /// Creates a new `App` pre-populated with `Time`, `ViewportConfig`, `JobPool`,
    /// `MainThreadQueue`, `JobCancelToken`, and `AppConfig`.
    pub fn new(config: AppConfig) -> Self {
        init_logging();
        let mut resources = Resources::new();
        resources.insert(Time::new(config.fixed_hz));
        resources.insert(config.viewport.clone());
        let job_pool = match config.worker_threads {
            Some(1) => JobPool::single_worker_reference(),
            Some(n) => JobPool::with_workers(n, JobPool::DEFAULT_QUEUE_CAPACITY),
            None => JobPool::new_default(),
        };
        let main_queue = MainThreadQueue::new();
        let world_cancel_token = JobCancelToken::new();
        resources.insert(job_pool);
        resources.insert(main_queue);
        resources.insert(world_cancel_token.clone());
        let max_steps = config.max_fixed_steps_per_frame.max(1);
        resources.insert(config);

        Self {
            world: World::new(),
            resources,
            render_world: Resources::new(),
            render_resources: Resources::new(),
            scenes: SceneStack::new(),
            sim_systems: BTreeMap::new(),
            extract_systems: Vec::new(),
            render_systems: Vec::new(),
            event_updaters: Vec::new(),
            registered_plugins: Vec::new(),
            startup_ran: false,
            max_fixed_steps_per_frame: max_steps,
            runner: None,
            world_cancel_token,
        }
    }

    /// Root cancellation token automatically cancelled when this `App` is dropped.
    pub fn cancel_token(&self) -> &JobCancelToken {
        &self.world_cancel_token
    }

    /// Registers a `Plugin` onto this `App`.
    pub fn add_plugin<P: Plugin>(&mut self, plugin: P) -> &mut Self {
        let name = plugin.name();
        self.registered_plugins.push(name);
        plugin.build(self);
        self
    }

    /// Inserts a simulation resource into `self.resources`.
    pub fn insert_resource<R: Send + Sync + 'static>(&mut self, resource: R) -> &mut Self {
        self.resources.insert(resource);
        self
    }

    /// Inserts a render-domain resource into `self.render_resources`.
    pub fn insert_render_resource<R: Send + Sync + 'static>(&mut self, resource: R) -> &mut Self {
        self.render_resources.insert(resource);
        self
    }

    /// Registers a typed `Events<E>` channel so its double buffers automatically rotate every `Stage::Last`.
    pub fn add_event<E: Send + Sync + 'static>(&mut self) -> &mut Self {
        self.resources.get_or_insert_default::<Events<E>>();
        self.event_updaters.push(Box::new(|res: &mut Resources| {
            if let Some(bus) = res.get_mut::<Events<E>>() {
                bus.update_buffers();
            }
        }));
        self
    }

    /// Registers a mutable simulation system in `Startup`, `PreUpdate`, `FixedUpdate`, `Update`, `PostUpdate`, or `Last`.
    ///
    /// Panics if called with `Stage::Extract` or `Stage::Render` (use `add_extract_system` / `add_render_system`).
    pub fn add_system<F>(&mut self, stage: Stage, system: F) -> &mut Self
    where
        F: FnMut(&mut World, &mut Resources) + Send + 'static,
    {
        self.add_named_system(stage, std::any::type_name::<F>(), system)
    }

    /// Register a simulation system with a stable, human-readable profiling label.
    pub fn add_named_system<F>(&mut self, stage: Stage, name: &'static str, system: F) -> &mut Self
    where
        F: FnMut(&mut World, &mut Resources) + Send + 'static,
    {
        assert!(
            !matches!(stage, Stage::Extract | Stage::Render),
            "Use add_extract_system or add_render_system for Extract/Render stages"
        );
        Scheduled::push(
            self.sim_systems.entry(stage).or_default(),
            Box::new(system),
            name,
        );
        self
    }

    /// Registers a read-only `Stage::Extract` system (`&World`, `&Resources`, `&mut RenderWorld`).
    pub fn add_extract_system<F>(&mut self, system: F) -> &mut Self
    where
        F: FnMut(&World, &Resources, &mut Resources) + Send + 'static,
    {
        Scheduled::push(
            &mut self.extract_systems,
            Box::new(system),
            std::any::type_name::<F>(),
        );
        self
    }

    /// Registers a `Stage::Render` system (`&RenderWorld`, `&Resources`, `&mut RenderResources`).
    pub fn add_render_system<F>(&mut self, system: F) -> &mut Self
    where
        F: FnMut(&Resources, &Resources, &mut Resources) + Send + 'static,
    {
        Scheduled::push(
            &mut self.render_systems,
            Box::new(system),
            std::any::type_name::<F>(),
        );
        self
    }

    /// Pushes an initial `Scene` onto the `SceneStack`.
    pub fn push_scene<S: Scene>(&mut self, scene: S) -> &mut Self {
        self.scenes
            .push_immediate(scene, &mut self.world, &mut self.resources);
        self
    }

    /// Sets the platform event-loop runner (e.g., `engine_platform::WindowPlugin` runner).
    pub fn set_runner<F>(&mut self, runner: F) -> &mut Self
    where
        F: FnOnce(App) + 'static,
    {
        self.runner = Some(Box::new(runner));
        self
    }

    /// Runs `Stage::Startup` once if it has not yet executed.
    pub fn run_startup_if_needed(&mut self) {
        if self.startup_ran {
            return;
        }
        self.startup_ran = true;
        self.run_sim_stage(Stage::Startup);
    }

    /// Steps one complete frame using wall-clock `Time::advance()`.
    pub fn tick_frame(&mut self) {
        #[cfg(feature = "profiling")]
        crate::profiling::begin_frame(&mut self.resources);
        self.run_startup_if_needed();
        if let Some(time) = self.resources.get_mut::<Time>() {
            time.advance();
        }
        self.execute_frame_pipeline();
    }

    /// Steps one complete frame with an explicit `dt` (ideal for deterministic tests & headless bots).
    pub fn tick_frame_with_dt(&mut self, dt: web_time::Duration) {
        #[cfg(feature = "profiling")]
        crate::profiling::begin_frame(&mut self.resources);
        self.run_startup_if_needed();
        if let Some(time) = self.resources.get_mut::<Time>() {
            time.advance_by(dt);
        }
        self.execute_frame_pipeline();
    }

    fn execute_frame_pipeline(&mut self) {
        // 1. Drain worker -> main-thread handoff callbacks first, then run PreUpdate!
        if let Some(mq) = self.resources.get::<MainThreadQueue>().cloned() {
            mq.drain_on_main_thread(&mut self.world, &mut self.resources, usize::MAX);
        }
        self.run_sim_stage(Stage::PreUpdate);

        // 2. FixedUpdate loop (clamped to max_fixed_steps_per_frame)
        let mut steps = 0;
        while steps < self.max_fixed_steps_per_frame {
            let should_step = self
                .resources
                .get_mut::<Time>()
                .map(Time::consume_fixed_step)
                .unwrap_or(false);
            if !should_step {
                break;
            }
            snapshot_previous_transforms(&mut self.world);
            self.run_sim_stage(Stage::FixedPreUpdate);
            self.run_sim_stage(Stage::FixedUpdate);
            self.scenes
                .run_fixed_update(&mut self.world, &mut self.resources);
            self.run_sim_stage(Stage::FixedPostUpdate);
            steps += 1;
        }

        // 3. Variable Update
        self.run_sim_stage(Stage::Update);
        self.scenes.run_update(&mut self.world, &mut self.resources);

        // 4. Sync root local -> GlobalTransform FIRST, then run PostUpdate (HierarchyPlugin child propagation, `#155`)!
        sync_standalone_global_transforms(&mut self.world);
        self.run_sim_stage(Stage::PostUpdate);

        // 5. Extract (compile-time immutable &World and &Resources!)
        for sys in &mut self.extract_systems {
            run_system!(
                self.resources,
                Stage::Extract,
                sys,
                (&self.world, &self.resources, &mut self.render_world)
            );
        }

        // 6. Render (compile-time immutable &RenderWorld and &Resources!)
        for sys in &mut self.render_systems {
            run_system!(
                self.resources,
                Stage::Render,
                sys,
                (
                    &self.render_world,
                    &self.resources,
                    &mut self.render_resources
                )
            );
        }

        // 7. Last (user cleanup, scene transitions, rotate double-buffered Events<T>)
        self.run_sim_stage(Stage::Last);
        self.scenes
            .apply_pending(&mut self.world, &mut self.resources);
        for updater in &mut self.event_updaters {
            updater(&mut self.resources);
        }
        #[cfg(feature = "profiling")]
        if let Some(profile) = self.resources.get_mut::<crate::profiling::FrameProfiler>() {
            profile.finish_frame(steps);
        }
    }

    fn run_sim_stage(&mut self, stage: Stage) {
        if let Some(systems) = self.sim_systems.get_mut(&stage) {
            for sys in systems {
                run_system!(
                    self.resources,
                    stage,
                    sys,
                    (&mut self.world, &mut self.resources)
                );
            }
        }
    }

    /// Launches the configured runner (or executes a single startup+frame tick if headless).
    pub fn run(mut self) {
        if let Some(runner) = self.runner.take() {
            runner(self);
        } else {
            self.tick_frame();
        }
    }
}

fn snapshot_previous_transforms(world: &mut World) {
    for (transform, prev) in world.query_mut::<(&Transform, &mut PreviousTransform)>() {
        prev.0 = *transform;
    }
}

fn sync_standalone_global_transforms(world: &mut World) {
    for (transform, global) in world.query_mut::<(&Transform, &mut GlobalTransform)>() {
        global.0 = transform.compute_matrix();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use web_time::Duration;

    #[derive(Debug, Default)]
    struct ExtractedCount(usize);

    #[test]
    fn schedule_runs_fixed_then_extract_immutably_then_render() {
        let mut app = App::new(AppConfig::default());
        app.add_event::<u32>();
        app.world.spawn((
            Transform::from_xyz(10.0, 20.0, 1.0),
            GlobalTransform::IDENTITY,
        ));

        app.add_system(Stage::FixedUpdate, |world, res| {
            for t in world.query_mut::<&mut Transform>() {
                t.position.x += 5.0;
            }
            res.send_event(42u32);
        });

        app.add_extract_system(|world, _res, render_world| {
            let count = world.query::<&Transform>().iter().count();
            render_world.insert(ExtractedCount(count));
        });

        app.add_render_system(|render_world, _res, render_res| {
            let extracted = render_world.get::<ExtractedCount>().unwrap().0;
            render_res.insert(ExtractedCount(extracted));
        });

        app.tick_frame_with_dt(Duration::from_millis(20));

        assert_eq!(app.render_resources.get::<ExtractedCount>().unwrap().0, 1);
        let mut q = app.world.query::<&Transform>();
        let t = q.iter().next().unwrap();
        assert_eq!(t.position.x, 15.0);
    }
}
