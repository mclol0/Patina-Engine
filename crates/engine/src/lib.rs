#![forbid(unsafe_code)]
//! Thin modular facade crate re-exporting engine subsystems behind granular Cargo features.
//!
//! Games can depend on `engine` with default features or pick minimal subsets such as
//! `default-features = false, features = ["sprites", "audio"]`.

#[cfg(feature = "ai")]
pub use engine_ai as ai;
#[cfg(feature = "timeline")]
pub use engine_timeline as timeline;
#[cfg(feature = "adaptive-audio")]
pub mod acoustics;
#[cfg(feature = "timeline")]
pub mod cinematics;
#[cfg(all(feature = "local-players", feature = "script"))]
pub mod player_cues;
pub use engine_core as core;
pub use engine_ecs as ecs;
pub use engine_ecs::physics2d;
#[cfg(feature = "nav")]
pub use engine_nav as nav;
#[cfg(feature = "terrain")]
pub use engine_terrain as terrain;
pub use glam;
pub use log;

#[cfg(feature = "platform")]
pub use engine_platform as platform;
#[cfg(feature = "platform")]
pub use engine_platform as window;

#[cfg(feature = "assets")]
pub use engine_assets as assets;

#[cfg(feature = "input")]
pub use engine_input as input;

#[cfg(feature = "render")]
pub use engine_render as render;

#[cfg(feature = "mesh3d")]
pub use engine_mesh as mesh;

/// Deterministic camera rig (ADR-0009): `engine::camera::CameraRig` and its types. The ECS
/// adapter (`CameraRigPlugin`, `CameraFollow`, `CameraZoom`, ...) is in `engine::render`.
#[cfg(feature = "camera")]
pub use engine_camera as camera;

#[cfg(feature = "sprites")]
pub use engine_sprite as sprite;

#[cfg(feature = "tilemap")]
pub use engine_tilemap as tilemap;

#[cfg(all(feature = "scene", feature = "tilemap"))]
pub mod streaming;

#[cfg(feature = "text")]
pub use engine_text as text;

#[cfg(feature = "ui")]
pub use engine_ui as ui;

#[cfg(feature = "audio")]
pub use engine_audio as audio;

#[cfg(feature = "net")]
pub use engine_net as net;

#[cfg(feature = "scene")]
pub use engine_scene as scene_sdk;

#[cfg(feature = "save")]
pub use engine_save as save;

#[cfg(feature = "script")]
pub use engine_script as script;

#[cfg(feature = "debug")]
pub use engine_debug as debug;

/// Optional structural destruction core (`destruction` feature, off by default).
#[cfg(feature = "destruction")]
pub use engine_destruction as destruction;
#[cfg(feature = "dynamic-physics")]
pub use engine_physics_rapier2d as dynamics;
/// Side-view destruction in a game (`destruction-2d` feature, off by default).
#[cfg(feature = "destruction-2d")]
pub mod destruction2d;
#[cfg(all(feature = "steam", not(target_family = "wasm")))]
pub use engine_steam as steam;

/// Commonly used types re-exported for ergonomic app setup.
///
/// [`crate::core::ComputedViewport`] is intentionally omitted from `prelude`: it is a plain value
/// returned by [`crate::core::ViewportConfig::compute_viewport`], never an ECS resource stored in
/// [`crate::core::Resources`], and callers matching renderer placement or picking should use
/// `engine::render::ViewportLayout::compute` (or import `engine::core::ComputedViewport`
/// explicitly when inspecting the raw value).
///
/// ```compile_fail
/// use engine::prelude::ComputedViewport;
/// ```
pub mod prelude {
    pub use crate::core::{
        App, AppConfig, AudioBusKind, AudioEmitterConfig2d, AudioListener2d, ClockTick, Color,
        DebugPause, Entity, Environment, EnvironmentPlugin, EventReader, EventSeq,
        EventSeqGenerator, Events, GlobalTransform, InheritedVisibility, JobCancelToken, JobError,
        JobHandle, JobPool, LocalStorage, MAX_MASK_CHANNEL, MainThreadQueue, MaskInteraction,
        ParticleBlendMode, ParticleEmitterConfig2d, Plugin, PreviousTransform, RenderLayer,
        Resources, Rig2dConfig, ScalingMode, Scene, SceneStack, SeqDeduper, SequencedEvent,
        SimTick, SortingGroup, SplinePoint2d, SplineTangentMode, SplineTerrain2dConfig, SpriteMask,
        SpriteMaskInteraction, Stage, Time, Transform, ViewportConfig, Visibility,
        WasmThreadingCapability, WorkerBackendKind, World, WorldClock, WorldTime, YSort,
    };
    pub use crate::ecs::{HierarchyPlugin, Name, NetEntityId, NetEntityMap, Parent};

    #[cfg(feature = "platform")]
    pub use crate::platform::{
        FirstUserGestureEvent, PlatformPlugin, ScreenOrientationState, UserGestureUnlock,
        WindowConfig, WindowLifecycleEvent, WindowMode, WindowResource, prefers_reduced_motion,
        register_gesture_unlock_callback,
    };

    #[cfg(feature = "assets")]
    pub use crate::assets::{
        AnimationSetAsset, AnimationSetHandle, Asset, AssetEvent, AssetLoadState, AssetManifest,
        AssetPlugin, AssetServer, AtlasAsset, AtlasHandle, AudioAsset, AudioFormat, AudioHandle,
        AudioLoopMeta, FontAsset, FontHandle, Handle, ImageAsset, ImageHandle, IndexedImageAsset,
        IndexedImageHandle, PaletteAsset, PaletteHandle, TilemapAsset, TilemapHandle,
    };

    #[cfg(feature = "input")]
    pub use crate::input::{
        ActionMap, ActionPrompt, ActiveInputDevice, ControllerFamily, GamepadButtonKind,
        InputBinding, InputPlugin, InputState, KeyCode, MouseButton, VirtualTouchControls,
    };

    #[cfg(feature = "net")]
    pub use crate::net::{
        LoopbackTransport, NetEvent, NetPlugin, Transport, WsClient, WsConfig, WsError,
    };

    #[cfg(feature = "debug")]
    pub use crate::debug::{DebugGizmo, DebugGizmos, DebugPlugin, FrameDiagnostics, RenderStats};
}
