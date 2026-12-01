//! Push/pop scene stack (`Overworld -> Battle -> PauseMenu`) with clean lifecycle hooks.

use hecs::World;

use crate::resources::Resources;

/// Lifecycle hooks for a stacked game scene or state.
pub trait Scene: Send + Sync + 'static {
    /// Human-readable scene name for logging and debug inspection.
    fn name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }

    /// Called once when the scene is pushed onto the stack.
    fn on_enter(&mut self, _world: &mut World, _resources: &mut Resources) {}

    /// Called when another scene is pushed above this scene.
    fn on_pause(&mut self, _world: &mut World, _resources: &mut Resources) {}

    /// Called when the scene above is popped and this scene becomes active again.
    fn on_resume(&mut self, _world: &mut World, _resources: &mut Resources) {}

    /// Called once before the scene is removed from the stack.
    fn on_exit(&mut self, _world: &mut World, _resources: &mut Resources) {}

    /// Fixed-rate simulation callback while this scene is at the top of the stack.
    fn fixed_update(&mut self, _world: &mut World, _resources: &mut Resources) {}

    /// Variable-rate per-frame callback while this scene is at the top of the stack.
    fn update(&mut self, _world: &mut World, _resources: &mut Resources) {}
}

/// Deferred scene transition command applied cleanly at the end of a frame (`Stage::Last`).
pub enum SceneCommand {
    /// Pauses the current top scene (if any) and pushes a new active scene.
    Push(Box<dyn Scene>),
    /// Pops and exits the top scene, resuming the underlying scene (if any).
    Pop,
    /// Replaces the current top scene with a new scene.
    Switch(Box<dyn Scene>),
}

/// Manages a stack of active/paused `Scene` instances and deferred transitions.
#[derive(Default)]
pub struct SceneStack {
    stack: Vec<Box<dyn Scene>>,
    pending: Vec<SceneCommand>,
}

impl SceneStack {
    /// Creates an empty `SceneStack`.
    pub const fn new() -> Self {
        Self {
            stack: Vec::new(),
            pending: Vec::new(),
        }
    }

    /// Queues a `Push` transition to execute at the end of the frame.
    pub fn push<S: Scene>(&mut self, scene: S) {
        self.pending.push(SceneCommand::Push(Box::new(scene)));
    }

    /// Queues a `Pop` transition to execute at the end of the frame.
    pub fn pop(&mut self) {
        self.pending.push(SceneCommand::Pop);
    }

    /// Queues a `Switch` transition replacing the top scene at the end of the frame.
    pub fn switch<S: Scene>(&mut self, scene: S) {
        self.pending.push(SceneCommand::Switch(Box::new(scene)));
    }

    /// Immediately pushes a scene onto the stack (useful during startup).
    pub fn push_immediate<S: Scene>(
        &mut self,
        mut scene: S,
        world: &mut World,
        resources: &mut Resources,
    ) {
        if let Some(top) = self.stack.last_mut() {
            top.on_pause(world, resources);
        }
        scene.on_enter(world, resources);
        self.stack.push(Box::new(scene));
    }

    /// Number of scenes currently on the stack.
    pub fn depth(&self) -> usize {
        self.stack.len()
    }

    /// Returns `true` if no scenes are on the stack.
    pub fn is_empty(&self) -> bool {
        self.stack.is_empty()
    }

    /// Name of the active top scene, if any.
    pub fn active_name(&self) -> Option<&'static str> {
        self.stack.last().map(|s| s.name())
    }

    /// Runs `fixed_update` on the top scene if present.
    pub fn run_fixed_update(&mut self, world: &mut World, resources: &mut Resources) {
        if let Some(top) = self.stack.last_mut() {
            top.fixed_update(world, resources);
        }
    }

    /// Runs `update` on the top scene if present.
    pub fn run_update(&mut self, world: &mut World, resources: &mut Resources) {
        if let Some(top) = self.stack.last_mut() {
            top.update(world, resources);
        }
    }

    /// Applies any queued `Push`, `Pop`, or `Switch` commands in FIFO order.
    pub fn apply_pending(&mut self, world: &mut World, resources: &mut Resources) {
        let commands: Vec<SceneCommand> = std::mem::take(&mut self.pending);
        for cmd in commands {
            match cmd {
                SceneCommand::Push(mut next) => {
                    if let Some(top) = self.stack.last_mut() {
                        top.on_pause(world, resources);
                    }
                    next.on_enter(world, resources);
                    self.stack.push(next);
                }
                SceneCommand::Pop => {
                    if let Some(mut popped) = self.stack.pop() {
                        popped.on_exit(world, resources);
                    }
                    if let Some(resumed) = self.stack.last_mut() {
                        resumed.on_resume(world, resources);
                    }
                }
                SceneCommand::Switch(mut next) => {
                    if let Some(mut old) = self.stack.pop() {
                        old.on_exit(world, resources);
                    }
                    next.on_enter(world, resources);
                    self.stack.push(next);
                }
            }
        }
    }
}
