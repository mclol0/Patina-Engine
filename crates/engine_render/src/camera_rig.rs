//! ECS adapter for the deterministic camera rig (`engine_camera`, ADR-0009).
//!
//! [`CameraRigPlugin`] steps every [`CameraRigComponent`] (on a [`Camera2d`] entity) once per
//! fixed tick in `FixedPostUpdate` and writes the result into `Camera2d.position` and
//! [`CameraZoom`] in `PostUpdate`. Without the plugin, or with the plugin and no rig
//! component, nothing on the frame path changes: no extract or render system is added, and no
//! component is written (except that a camera whose rig was removed after the adapter zoomed
//! it gets `CameraZoom.steps` 0, once; see "Zoom").
//!
//! # Zoom
//!
//! [`CameraZoom`] is the renderer's only zoom input, whichever rig wrote it: `RenderPlugin`'s
//! `extract_view_zoom` copies it from the rendered camera (the one `extract_sprites` picks) and
//! the renderer draws that many integer composite-scale steps (camera ADR-0009 §10). The
//! adapter writes the steps of the rig's pose and the rig's `max_ratio` into the component when
//! the camera has one; a game that owns its rig writes the component itself. When a rig is
//! removed from a camera whose zoom the adapter set, the adapter sets its steps back to 0.
//!
//! A rig zooms only when its camera has a [`CameraZoom`] (spawn it with
//! `CameraZoom::default()`). For a rig camera without one nothing would draw the zoom, so the
//! adapter masks zoom for that rig (`CameraMotionPrefs::zoom`): its zoom requests are ignored
//! and its bounds keep the unzoomed extents the frame is drawn with.
//!
//! # Ordering
//!
//! `App` runs a stage's systems in insertion order and has no ordering API. [`camera_rig_step`]
//! must be the **last** `FixedPostUpdate` system, so add the plugin after every plugin or
//! system that moves [`CameraFollow`] targets in `FixedPostUpdate` (movers in `FixedPreUpdate`
//! and `FixedUpdate` always run earlier), and do not move targets in `Update`. A target that
//! moves after the step makes a Lock camera lag one tick; [`CameraRigDiagnostics`] counts it
//! and the adapter logs one warning. A teleport sent together with a `Cut` to the new place is
//! not counted. Games that need exact placement register [`camera_rig_step`] and
//! [`camera_rig_apply`] themselves, together with the [`CameraCommandQueue`] and
//! [`CameraRigDiagnostics`] resources.
//!
//! # Spawning a rig
//!
//! A new [`CameraRig`] sits at the world origin. When you spawn a rig, or insert one on an
//! existing camera, queue a [`CameraCommand::Cut`] at its target so the very first frame frames
//! the target. A rig that has never stepped and has received no `Cut` is started where its
//! camera is: the first [`camera_rig_step`] or [`camera_rig_apply`] that sees it sends it a
//! `Cut` to `Camera2d.position` minus the follow offset (so the view centre stays on
//! `Camera2d.position`), before any queued command, so a queued `Cut` still wins. Without that
//! the camera would show the origin until the first step, and a spring would pan across the
//! level from there. A camera at the rig's own position (the origin) is left as it is. The seed
//! is an ordinary immediate `Cut`, so commands already pending inside the rig (sent with
//! `CameraRig::command`) follow that method's ordering rules, and the first step sees the move
//! from the seeded focus to the first target as one tick of focus motion (none when the camera
//! starts where the rig would frame the target).
//!
//! # Commands
//!
//! [`CameraCommandQueue`] keeps commands until a rig takes them, so a command sent from
//! `Update` on a frame with no fixed step is neither lost nor expired (unlike `Events<T>`), and
//! a command sent before the rig is spawned reaches the rig once it exists. While no rig exists
//! the queue keeps only the newest [`MAX_PENDING_COMMANDS`] commands (the rig's own pending
//! limit); older ones are dropped and counted in
//! [`CameraRigDiagnostics::commands_without_rig`], and nothing else is written. `PostUpdate`
//! hands queued commands to the rig: `Cut`, `SetBounds { Cut }` and `SetView` act on that
//! frame's pose, the rest at the next fixed step or their `at_tick`. One rig per `App` receives
//! queued commands, the first in entity order (below); call `CameraRig::command` directly on
//! others.
//!
//! A queued `Configure` runs at the app's fixed rate: the adapter replaces its
//! `CameraRigConfig::step_secs` with `Time::fixed_delta_secs()` before the rig sees it, so a
//! reconfigure never runs a step with another `h`. A `Configure` sent with
//! `CameraRig::command` directly must carry that rate itself.
//!
//! # Entity order
//!
//! Rigs and [`CameraFollow`] targets are ordered by `Entity::id()`, the entity's slot index
//! (live entities have distinct ids; `Entity::to_bits()` breaks ties only to keep the order
//! total). The first target is the primary target (the focus of `FocusMode::Primary`, the
//! target that `keep_primary_inside`, the lead and `step_started` use) and the first rig takes
//! the queued commands. Generations do not count: an entity that is despawned and spawned
//! again in the same slot keeps its place in the order.

use std::mem;

use engine_camera::{
    CameraCommand, CameraMotionPrefs, CameraRig, CameraRigConfig, CameraTarget,
    MAX_PENDING_COMMANDS, RigInput, StampedCommand, ViewCrop, ViewInfo, ZoomResolution,
};
use engine_core::{
    App, Entity, GlobalTransform, Plugin, Resources, ScalingMode, Stage, Time, Transform,
    ViewportConfig, World, world_space,
};
use engine_ecs::Parent;
use engine_platform::WindowResource;
use glam::{UVec2, Vec2};

use crate::DEFAULT_INTERNAL_SIZE;
use crate::components::Camera2d;
use crate::math::ViewportLayout;

/// The fixed step used when the `App` has no `Time` resource (the engine default, 60 Hz).
const DEFAULT_STEP_SECS: f32 = 1.0 / 60.0;

/// Registers the camera rig systems and resources (see the module docs for ordering).
///
/// Adds [`CameraCommandQueue`] and [`CameraRigDiagnostics`], [`camera_rig_step`] in
/// `FixedPostUpdate` and [`camera_rig_apply`] in `PostUpdate`. Add it **after** every plugin
/// or system that moves camera targets in `FixedPostUpdate`.
#[derive(Debug, Clone, Copy, Default)]
pub struct CameraRigPlugin;

impl Plugin for CameraRigPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(CameraCommandQueue::default());
        app.insert_resource(CameraRigDiagnostics::default());
        app.insert_resource(CameraRigScratch::default());
        app.add_system(Stage::FixedPostUpdate, camera_rig_step);
        app.add_system(Stage::PostUpdate, camera_rig_apply);
    }
}

/// A camera rig on a [`Camera2d`] entity.
///
/// Give the camera a [`CameraZoom`] too if the rig should zoom: without one the adapter masks
/// the rig's zoom (see the module docs, "Zoom").
#[derive(Debug, Clone)]
pub struct CameraRigComponent(pub CameraRig);

impl CameraRigComponent {
    /// A rig with `config`, at the world origin until it is cut or stepped.
    ///
    /// Queue a [`CameraCommand::Cut`] at the target when you spawn or insert the rig, so the
    /// first frame already frames it. Without one, the adapter starts the rig where its camera
    /// is (see the module docs, "Spawning a rig").
    pub fn new(config: CameraRigConfig) -> Self {
        Self(CameraRig::new(config))
    }
}

/// Marks a camera target. The plane point is the entity's `Transform` (x, y) for root
/// entities and its `GlobalTransform` translation for children (one frame stale).
///
/// Targets are ordered by `Entity::id()`; the first one is the primary target (see the module
/// docs, "Entity order").
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraFollow {
    /// Blend weight (`FocusMode::Blend`).
    pub weight: f32,
    /// Lighting-space height `H` of the target (world px, ADR-0008).
    pub height: f32,
    /// Velocity in world px per tick, if the game knows it (e.g. a grid step).
    pub velocity_hint: Option<Vec2>,
    /// One-shot: a discrete step starts this tick (cleared by [`camera_rig_step`]).
    pub step_started: bool,
}

impl Default for CameraFollow {
    fn default() -> Self {
        Self {
            weight: 1.0,
            height: 0.0,
            velocity_hint: None,
            step_started: false,
        }
    }
}

/// Integer composite-scale zoom steps of a [`Camera2d`] entity (camera ADR-0009 §10, C2 A).
///
/// The renderer's only zoom input: `RenderPlugin` extracts it from the rendered camera
/// (`extract_view_zoom`) and draws `min(steps, allowed)` steps of the output's layout, where
/// `allowed` is the number of whole-texel steps within `max_ratio_milli` (no extra clamp when
/// `None`). [`camera_rig_apply`] writes both fields from the rig; a game that owns its rig
/// writes them itself. A [`CameraRigComponent`] camera zooms only with this component: without
/// it the adapter masks the rig's zoom, as nothing would draw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CameraZoom {
    /// Steps above the layout's scale (0 = unzoomed).
    pub steps: u32,
    /// The rig's largest `S' / S` in thousandths (see [`CameraZoom::ratio_milli`]), so an
    /// output of another size than the one the rig framed (a capture, an editor viewport) is
    /// clamped to the same ratio. `None` applies no extra clamp (the renderer's limit is 8).
    pub max_ratio_milli: Option<u32>,
}

impl CameraZoom {
    /// The largest ratio the renderer allows when `max_ratio_milli` is `None`
    /// (`engine_camera::allowed_zoom_scales` clamps every ratio to `[1, 8]`).
    pub const UNCLAMPED_RATIO: f32 = 8.0;

    /// `max_ratio` in whole thousandths, rounded so that the ratio read back
    /// ([`max_ratio`](Self::max_ratio)) is never below `max_ratio`: the renderer then allows
    /// at least every step the rig allowed for the same layout. Non-finite or below 1 gives
    /// 1000; above 8 gives 8000 (the rig's own range).
    pub fn ratio_milli(max_ratio: f32) -> u32 {
        let r = if max_ratio.is_finite() {
            max_ratio.clamp(1.0, Self::UNCLAMPED_RATIO)
        } else {
            1.0
        };
        let mut milli = (r * 1000.0).round() as u32;
        if (milli as f32 / 1000.0) < r {
            milli += 1;
        }
        milli
    }

    /// The ratio the renderer clamps to: `max_ratio_milli / 1000`, or
    /// [`UNCLAMPED_RATIO`](Self::UNCLAMPED_RATIO) when `None`.
    pub fn max_ratio(&self) -> f32 {
        self.max_ratio_milli
            .map_or(Self::UNCLAMPED_RATIO, |m| m as f32 / 1000.0)
    }
}

/// Commands for the rig, kept until a rig takes them (see the module docs, "Commands").
///
/// While no rig exists, [`camera_rig_step`] and [`camera_rig_apply`] keep only the newest
/// [`MAX_PENDING_COMMANDS`] commands; the older ones are dropped and counted in
/// [`CameraRigDiagnostics::commands_without_rig`].
#[derive(Debug, Clone, Default)]
pub struct CameraCommandQueue(pub Vec<StampedCommand>);

impl CameraCommandQueue {
    /// Queues an unstamped command (immediate commands act on this frame's pose).
    pub fn push(&mut self, command: CameraCommand) {
        self.0.push(StampedCommand::now(command));
    }

    /// Queues a command for the first fixed step whose tick is `>= tick`.
    pub fn push_at(&mut self, tick: u64, command: CameraCommand) {
        self.0.push(StampedCommand::at(tick, command));
    }

    /// Queues a stamped command.
    pub fn push_stamped(&mut self, command: StampedCommand) {
        self.0.push(command);
    }
}

/// Optional view override (headless tools, editors, external targets, or layouts clamped by
/// the maximum texture size). Without it the view comes from the window and `ViewportConfig`.
///
/// Build it with [`camera_view_info_for_mode`] and the layout's `ScalingMode`, so that under
/// `ScalingMode::IntegerCrop` the rig frames only the part of the scene the surface shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraRigView(pub ViewInfo);

/// Counters of the adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CameraRigDiagnostics {
    /// Fixed steps that stepped a rig.
    pub steps: u64,
    /// Frames where the primary root target moved after the rig step (one-tick Lock lag). A
    /// frame whose `PostUpdate` hands a due `Cut` to the commanded rig is not checked: the cut
    /// already places the camera.
    pub late_target_moves: u64,
    /// Queued commands dropped while no rig exists: the oldest ones beyond
    /// [`MAX_PENDING_COMMANDS`] (the newest ones wait for a rig).
    pub commands_without_rig: u64,
}

/// Sort key of an entity: `(Entity::id(), Entity::to_bits())` (see the module docs).
type EntityKey = (u32, u64);

fn entity_key(e: Entity) -> EntityKey {
    (e.id(), e.to_bits().get())
}

#[derive(Debug, Clone, Copy)]
struct TargetEntry {
    key: EntityKey,
    entity: Entity,
    root: bool,
    plane: Vec2,
    target: CameraTarget,
}

/// Reused buffers and per-frame bookkeeping (no allocation per tick).
#[derive(Debug, Default)]
pub(crate) struct CameraRigScratch {
    entries: Vec<TargetEntry>,
    targets: Vec<CameraTarget>,
    rigs: Vec<(EntityKey, Entity)>,
    /// Primary root target and its plane point at the last step this frame.
    primary: Option<(Entity, Vec2)>,
    stepped: bool,
    warned_late: bool,
    last_zoom: Option<ZoomResolution>,
    /// Cameras whose `CameraZoom` the adapter last wrote with steps above 0 (reset to 0 when
    /// their rig is removed).
    zoomed: Vec<Entity>,
    zoomed_next: Vec<Entity>,
}

/// The rig's view of `layout` at whole-number `camera_zoom` (the same layout `engine_ui` and
/// the renderer compute), with the layout's full logical size.
///
/// That is the view under `ScalingMode::Letterbox` and `ScalingMode::Expand`. Under
/// `ScalingMode::IntegerCrop` the composite crops the scene to the surface, so this view would
/// make the bounds clamp keep the cropped-away margin inside the level (map edges, and a
/// target standing there, can then stay off screen): use [`camera_view_info_for_mode`] there,
/// as the adapter does.
pub fn camera_view_info(layout: &ViewportLayout, camera_zoom: u32) -> ViewInfo {
    ViewInfo {
        logical_size: layout.logical_size,
        scale: layout.scale,
        scene_density: layout.scene_density,
        camera_zoom: camera_zoom.max(1),
        texel_upscale: layout.texel_upscale(),
        fractional: layout.is_fractional_upscale(),
        crop: None,
    }
}

/// The rig's view of `layout`, computed with `scaling_mode`, at whole-number `camera_zoom`:
/// the view the adapter frames when there is no [`CameraRigView`].
///
/// Under `ScalingMode::IntegerCrop` (always on the integer path) the logical size is the part
/// of the scene that lands on the surface, per axis `min(logical, ceil(surface / S) + 1)` with
/// `S` the composite scale in physical px per logical px, so the result does not depend on the
/// render density. The extra logical px absorbs the integer rounding of the centred crop and
/// of the scene's centre texel: the view's `BoundsExtents::Exact` extents contain the visible
/// part of the scene at the texel-aligned camera phase (`ceil(surface / S)` alone could show
/// up to one logical px outside the level) and within half a physical px at every phase (the
/// sub-pixel shift), so the bounds clamp keeps the outside of the level off the surface; at
/// most 1.5 logical px of the level's edge stay cropped at the aligned phase (7/4 world px at
/// density 1 with the shift).
///
/// `ViewInfo::crop` carries the surface size and the layout's full logical size, so a zoom
/// step (`ViewInfo::zoomed`) frames the part of the zoomed scene the surface shows with the
/// same containment: per axis `min(L2, ceil(surface / S') + 1)` of the zoomed scene
/// `L2 = ceil(L·S / S')`, plus one logical px where that would leave the view's texels a
/// different parity from the zoomed scene's (odd densities only), so their centre texels
/// coincide. The zoomed view's extents contain what the surface shows within half a physical
/// px at every camera phase, never frame past the zoomed scene, and keep at most 11/6 world px
/// of the level's edge cropped (5/4 at density 2, 9/8 at density 4; camera ADR-0009 §10).
/// Every other field is that of [`camera_view_info`].
///
/// For every other mode it equals [`camera_view_info`] bit for bit, including the small-window
/// cases where `Letterbox` and `Expand` also crop (their zoomed views are
/// `ViewInfo::zoomed` of it, which equals [`camera_view_info`] of `layout.zoomed(k)`).
pub fn camera_view_info_for_mode(
    layout: &ViewportLayout,
    scaling_mode: ScalingMode,
    camera_zoom: u32,
) -> ViewInfo {
    let mut view = camera_view_info(layout, camera_zoom);
    if matches!(scaling_mode, ScalingMode::IntegerCrop) && !layout.is_fractional_upscale() {
        view.logical_size = crop_visible_logical_size(layout);
        view.crop = Some(ViewCrop {
            surface_size: layout.surface_size.max(UVec2::ONE),
            full_logical_size: layout.logical_size.max(UVec2::ONE),
        });
    }
    view
}

/// Per axis `min(logical, ceil(surface / S) + 1)` (see [`camera_view_info_for_mode`]).
fn crop_visible_logical_size(layout: &ViewportLayout) -> UVec2 {
    let s = layout.scale.max(1);
    let visible = |surface: u32, logical: u32| {
        surface
            .max(1)
            .div_ceil(s)
            .saturating_add(1)
            .min(logical.max(1))
    };
    UVec2::new(
        visible(layout.surface_size.x, layout.logical_size.x),
        visible(layout.surface_size.y, layout.logical_size.y),
    )
}

impl From<&ViewportLayout> for ViewInfo {
    /// [`camera_view_info`] at camera zoom 1: the full logical view (see there for
    /// `ScalingMode::IntegerCrop`).
    fn from(layout: &ViewportLayout) -> Self {
        camera_view_info(layout, 1)
    }
}

fn viewport_of(res: &Resources) -> ViewportConfig {
    res.get::<ViewportConfig>()
        .cloned()
        .unwrap_or_else(|| ViewportConfig {
            internal_size: DEFAULT_INTERNAL_SIZE,
            ..ViewportConfig::default()
        })
}

/// The view a rig frames: [`CameraRigView`] if present, else the window's layout, else the
/// internal size (headless).
fn current_view(res: &Resources, viewport: &ViewportConfig, camera_zoom: u32) -> ViewInfo {
    if let Some(v) = res.get::<CameraRigView>() {
        return v.0;
    }
    let size = res
        .get::<WindowResource>()
        .map_or(viewport.internal_size, |w| w.physical_size);
    layout_view(viewport, size, camera_zoom)
}

/// The view of the layout `viewport` computes for a `surface` of that size.
fn layout_view(viewport: &ViewportConfig, surface: UVec2, camera_zoom: u32) -> ViewInfo {
    camera_view_info_for_mode(
        &ViewportLayout::compute(viewport, surface),
        viewport.scaling_mode,
        camera_zoom,
    )
}

/// The app's fixed step `h` in seconds (`Time::fixed_delta_secs()`).
fn fixed_step_secs(res: &Resources) -> f32 {
    res.get::<Time>()
        .map_or(DEFAULT_STEP_SECS, Time::fixed_delta_secs)
}

/// Rig entities (`CameraRigComponent` + `Camera2d`) in entity order (see the module docs).
fn collect_rigs(world: &World, out: &mut Vec<(EntityKey, Entity)>) {
    out.clear();
    for (e, _, _) in world
        .query::<(Entity, &CameraRigComponent, &Camera2d)>()
        .iter()
    {
        out.push((entity_key(e), e));
    }
    out.sort_unstable_by_key(|(key, _)| *key);
}

/// Keeps the newest [`MAX_PENDING_COMMANDS`] queued commands while no rig exists and counts
/// the dropped older ones. Touches no component.
fn hold_without_rig(res: &mut Resources, queue: &mut Vec<StampedCommand>) {
    let excess = queue.len().saturating_sub(MAX_PENDING_COMMANDS);
    if excess > 0 {
        queue.drain(..excess);
        if let Some(d) = res.get_mut::<CameraRigDiagnostics>() {
            d.commands_without_rig += excess as u64;
        }
    }
}

/// Starts a rig that has never stepped and has received no `Cut` where its camera is (see the
/// module docs, "Spawning a rig"): a `Cut` whose framed point is `position`. A camera at the
/// rig's current position, or not at a finite position, is left alone.
fn seed_from_camera(rig: &mut CameraRig, position: Vec2) {
    if rig.last_tick().is_some()
        || rig.has_focus()
        || !position.is_finite()
        || position == rig.pose().position()
    {
        return;
    }
    let focus = position - rig.config().follow.offset;
    rig.command(StampedCommand::now(CameraCommand::Cut {
        focus: world_space::from_plane(focus, 0.0),
    }));
}

/// Hands the queued commands to the rig that takes them, in order. A `Configure` payload's
/// `step_secs` is replaced by the app's fixed step `h`. Returns whether a due `Cut` was among
/// them (it re-places the camera at once).
fn hand_over(rig: &mut CameraRig, queue: &mut Vec<StampedCommand>, h: f32) -> bool {
    let mut cut = false;
    for mut c in queue.drain(..) {
        if let CameraCommand::Configure(config) = &mut c.command {
            config.step_secs = h;
        }
        // Due now: unstamped, or stamped at or before the last step's tick (as the rig rules).
        let due = c
            .at_tick
            .is_none_or(|t| rig.last_tick().is_some_and(|l| t <= l));
        cut |= due && matches!(c.command, CameraCommand::Cut { .. });
        rig.command(c);
    }
    cut
}

/// `FixedPostUpdate`: steps every rig once with the [`CameraFollow`] targets (in entity order:
/// the first is the primary target), the current view and the motion preferences
/// (`CameraMotionPrefs` resource, else `from_reduced_motion(ViewportConfig::reduced_motion)`),
/// with zoom masked for a rig whose camera has no [`CameraZoom`].
/// A rig that has never stepped and has no `Cut` is first started where its camera is.
/// Queued commands go to the first rig in entity order. With no rig, only the queue is
/// trimmed (see [`CameraCommandQueue`]). Must be the last `FixedPostUpdate` system.
pub fn camera_rig_step(world: &mut World, res: &mut Resources) {
    let mut scratch = take_scratch(res);
    let mut queue = res
        .get_mut::<CameraCommandQueue>()
        .map(|q| mem::take(&mut q.0))
        .unwrap_or_default();
    collect_rigs(world, &mut scratch.rigs);
    if scratch.rigs.is_empty() {
        hold_without_rig(res, &mut queue);
        put_back(res, queue, scratch);
        return;
    }
    let tick = res.get::<Time>().map_or(0, Time::fixed_tick_count);
    let h = fixed_step_secs(res);
    let viewport = viewport_of(res);
    let mut prefs =
        res.get::<CameraMotionPrefs>()
            .copied()
            .unwrap_or(CameraMotionPrefs::from_reduced_motion(
                viewport.reduced_motion,
            ));
    if let Some(effects) = res.get::<engine_core::EffectPreferences>() {
        if !effects.shake {
            prefs.shake = engine_camera::ShakeLevel::Off;
        }
        prefs.zoom &= effects.zoom;
    }
    // Targets, in entity order.
    let mut entries = mem::take(&mut scratch.entries);
    entries.clear();
    for (entity, follow, transform, global, parent) in world
        .query::<(
            Entity,
            &CameraFollow,
            &Transform,
            Option<&GlobalTransform>,
            Option<&Parent>,
        )>()
        .iter()
    {
        let root = parent.is_none();
        let plane = match (root, global) {
            (false, Some(g)) => g.translation().truncate(),
            _ => transform.position.truncate(),
        };
        entries.push(TargetEntry {
            key: entity_key(entity),
            entity,
            root,
            plane,
            target: CameraTarget {
                position: world_space::from_plane(plane, follow.height),
                screen: Some(plane),
                weight: follow.weight,
                velocity_hint: follow.velocity_hint,
                step_started: follow.step_started,
            },
        });
    }
    entries.sort_unstable_by_key(|e| e.key);
    let mut targets = mem::take(&mut scratch.targets);
    targets.clear();
    targets.extend(entries.iter().map(|e| e.target));

    let primary_rig = scratch.rigs[0].1;
    let rigs = mem::take(&mut scratch.rigs);
    for &(_, entity) in &rigs {
        // The renderer draws only `CameraZoom`: a rig whose camera has none does not zoom, so
        // its bounds keep the extents of the frame actually drawn.
        let prefs = CameraMotionPrefs {
            zoom: prefs.zoom && world.get::<&CameraZoom>(entity).is_ok(),
            ..prefs
        };
        let Ok((rig, camera)) = world.query_one_mut::<(&mut CameraRigComponent, &Camera2d)>(entity)
        else {
            continue;
        };
        let view = current_view(res, &viewport, camera.zoom);
        let rig = &mut rig.0;
        if rig.config().step_secs.to_bits() != h.to_bits() {
            let mut config = rig.config().clone();
            config.step_secs = h;
            rig.set_config(config);
        }
        seed_from_camera(rig, camera.position);
        if entity == primary_rig {
            hand_over(rig, &mut queue, h);
        }
        rig.step(&RigInput {
            tick,
            targets: &targets,
            view,
            prefs,
        });
        if entity == primary_rig {
            let last = rig.stats().last_zoom;
            if last != scratch.last_zoom {
                if let Some(z) = last {
                    if z.skipped {
                        log::info!("camera rig: zoom {:?} skipped by this layout", z.stop);
                    } else {
                        log::info!(
                            "camera rig: zoom {:?} realised as scale {} ({} step(s))",
                            z.stop,
                            z.scale,
                            z.steps
                        );
                    }
                }
                scratch.last_zoom = last;
            }
        }
    }
    scratch.rigs = rigs;

    for follow in world.query_mut::<&mut CameraFollow>() {
        follow.step_started = false;
    }
    scratch.primary = entries
        .first()
        .filter(|e| e.root)
        .map(|e| (e.entity, e.plane));
    scratch.stepped = true;
    scratch.entries = entries;
    scratch.targets = targets;
    if let Some(d) = res.get_mut::<CameraRigDiagnostics>() {
        d.steps += 1;
    }
    put_back(res, queue, scratch);
}

/// Sets `CameraZoom.steps` to 0 on every camera the adapter zoomed last frame that has no rig
/// now (its rig was removed), then remembers this frame's zoomed rig cameras
/// (`zoomed_next`, filled by [`camera_rig_apply`]). Touches no other camera.
fn reset_zoom_of_removed_rigs(world: &mut World, scratch: &mut CameraRigScratch) {
    for &entity in &scratch.zoomed {
        if scratch.zoomed_next.contains(&entity) || world.get::<&CameraRigComponent>(entity).is_ok()
        {
            continue;
        }
        if let Ok(mut z) = world.get::<&mut CameraZoom>(entity) {
            z.steps = 0;
        }
    }
    mem::swap(&mut scratch.zoomed, &mut scratch.zoomed_next);
    scratch.zoomed_next.clear();
}

/// The scratch, moved out of its resource slot without reboxing (no allocation per tick).
fn take_scratch(res: &mut Resources) -> CameraRigScratch {
    res.get_mut::<CameraRigScratch>()
        .map(mem::take)
        .unwrap_or_default()
}

fn put_back(res: &mut Resources, queue: Vec<StampedCommand>, scratch: CameraRigScratch) {
    if let Some(q) = res.get_mut::<CameraCommandQueue>() {
        // Commands pushed by the code above (none today) would sit in `q.0`; keep both.
        let mut queue = queue;
        queue.append(&mut q.0);
        q.0 = queue;
    }
    match res.get_mut::<CameraRigScratch>() {
        Some(slot) => *slot = scratch,
        None => {
            res.insert(scratch);
        }
    }
}

/// `PostUpdate`: starts a rig that has never stepped and has no `Cut` where its camera is,
/// hands queued commands to the first rig in entity order (immediate ones act on this frame's
/// pose; a `Configure` gets the app's fixed step), re-clamps on a view change (`SetView`, no
/// cut), and writes each rig's pose into its `Camera2d.position` (interpolated with
/// `Time::fixed_alpha()` when the rig's config asks for it) and, when the camera has one, its
/// [`CameraZoom`] (`steps` from the pose, `max_ratio_milli` from the rig's `max_ratio`). A
/// camera whose zoom it set above 0 and that has lost its rig gets `steps` 0. With no rig,
/// only the queue is trimmed (see [`CameraCommandQueue`]). Registered after the root
/// transform sync, before `Extract`.
pub fn camera_rig_apply(world: &mut World, res: &mut Resources) {
    let mut scratch = take_scratch(res);
    let mut queue = res
        .get_mut::<CameraCommandQueue>()
        .map(|q| mem::take(&mut q.0))
        .unwrap_or_default();
    collect_rigs(world, &mut scratch.rigs);
    if scratch.rigs.is_empty() {
        hold_without_rig(res, &mut queue);
        reset_zoom_of_removed_rigs(world, &mut scratch);
        scratch.stepped = false;
        put_back(res, queue, scratch);
        return;
    }
    let alpha = res.get::<Time>().map_or(1.0, Time::fixed_alpha);
    let h = fixed_step_secs(res);
    let viewport = viewport_of(res);
    let primary_rig = scratch.rigs[0].1;
    let mut primary_cut = false;
    let rigs = mem::take(&mut scratch.rigs);
    for &(_, entity) in &rigs {
        let Ok((rig, camera, zoom)) = world.query_one_mut::<(
            &mut CameraRigComponent,
            &mut Camera2d,
            Option<&mut CameraZoom>,
        )>(entity) else {
            continue;
        };
        let rig = &mut rig.0;
        let view = current_view(res, &viewport, camera.zoom);
        seed_from_camera(rig, camera.position);
        if entity == primary_rig {
            primary_cut = hand_over(rig, &mut queue, h);
        }
        if rig.view() != view {
            rig.command(StampedCommand::now(CameraCommand::SetView(view)));
        }
        let pose = if rig.config().interpolate {
            rig.sample(alpha)
        } else {
            rig.pose()
        };
        camera.position = pose.position();
        if let Some(z) = zoom {
            z.steps = pose.zoom_steps;
            z.max_ratio_milli = Some(CameraZoom::ratio_milli(rig.config().zoom.max_ratio));
            if z.steps > 0 {
                scratch.zoomed_next.push(entity);
            }
        }
    }
    scratch.rigs = rigs;
    reset_zoom_of_removed_rigs(world, &mut scratch);

    // Late-move check (root targets only: children are propagated in PostUpdate). A due `Cut`
    // handed to the commanded rig this frame already re-placed the camera (a teleport sent
    // with its cut), so that frame is not checked.
    if scratch.stepped
        && !primary_cut
        && let Some((entity, plane)) = scratch.primary
        && let Ok(t) = world.get::<&Transform>(entity)
        && t.position.truncate() != plane
    {
        if let Some(d) = res.get_mut::<CameraRigDiagnostics>() {
            d.late_target_moves += 1;
        }
        if !scratch.warned_late {
            scratch.warned_late = true;
            log::warn!(
                "a CameraFollow target moved after the camera rig step; add CameraRigPlugin \
                 after every system that moves targets in FixedPostUpdate, and do not move \
                 targets in Update"
            );
        }
    }
    scratch.stepped = false;
    put_back(res, queue, scratch);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The adapter's own view (no `CameraRigView`) follows the viewport's scaling mode: under
    /// `IntegerCrop` it frames the visible part, under `Letterbox` and `Expand` the full layout.
    #[test]
    fn layout_view_uses_the_scaling_mode() {
        let surface = UVec2::new(1366, 768);
        let crop = ViewportConfig {
            internal_size: UVec2::new(640, 360),
            scaling_mode: ScalingMode::IntegerCrop,
            ..ViewportConfig::default()
        };
        let l = ViewportLayout::compute(&crop, surface);
        assert_eq!((l.scale, l.dst_origin), (3, glam::IVec2::new(-277, -156)));
        let v = layout_view(&crop, surface, 1);
        // ceil(1366 / 3) + 1 and ceil(768 / 3) + 1.
        assert_eq!(v.logical_size, UVec2::new(457, 257));
        assert_eq!(
            v.crop,
            Some(ViewCrop {
                surface_size: surface,
                full_logical_size: UVec2::new(640, 360),
            })
        );
        assert_eq!(
            ViewInfo {
                logical_size: l.logical_size,
                crop: None,
                ..v
            },
            camera_view_info(&l, 1)
        );
        for mode in [ScalingMode::Letterbox, ScalingMode::Expand] {
            let cfg = ViewportConfig {
                scaling_mode: mode,
                ..crop.clone()
            };
            let l = ViewportLayout::compute(&cfg, surface);
            assert_eq!(layout_view(&cfg, surface, 2), camera_view_info(&l, 2));
        }
    }
}
