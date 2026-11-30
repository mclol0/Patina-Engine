#![forbid(unsafe_code)]
//! Core application building blocks: plugins, resources, double-buffered events,
//! fixed/variable timestep `Time`, `SceneStack`, 3D-ready `Transform`, render-facing
//! viewport/layer primitives, logging, and cross-platform local key-value storage.

pub mod app;
pub mod color;
pub mod events;
pub mod jobs;
pub mod logging;
pub mod render_types;
pub mod resources;
pub mod scene;
pub mod storage;
pub mod time;
pub mod transform;

pub use app::{App, AppConfig, ExtractSystem, Plugin, RenderSystem, RunnerFn, SimSystem, Stage};
pub use color::Color;
pub use events::{
    EventReader, EventSeq, EventSeqGenerator, Events, SeqDeduper, SequencedEvent, SimTick,
};
pub use hecs::{Entity, World};
pub use jobs::{
    AccessFootprint, DeterministicBatchReport, JobCancelToken, JobError, JobHandle, JobPool,
    MainThreadQueue, StagedBatch, VersionedState, WasmThreadingCapability, WorkerBackendKind,
    execute_deterministic_handlers,
};
pub use logging::init_logging;
pub use render_types::{
    ComputedViewport, InheritedVisibility, RenderLayer, ScalingMode, ViewportConfig, Visibility,
    YSort,
};
pub use resources::Resources;
pub use scene::{Scene, SceneCommand, SceneStack};
pub use storage::{LocalStorage, StorageError};
pub use time::Time;
pub use transform::{GlobalTransform, PreviousTransform, Transform};
pub use web_time;
