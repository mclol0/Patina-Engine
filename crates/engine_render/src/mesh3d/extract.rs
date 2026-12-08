//! 3D scene and unified light-rig extraction (`ADR-0010` §4.0, §4.1.2 & §5.1).

use std::sync::atomic::{AtomicBool, Ordering};

use engine_assets::Handle;
use engine_core::{
    Entity, GlobalTransform, InheritedVisibility, PreviousTransform, Resources, Time, Transform,
    Visibility, World, world_space,
};
use engine_ecs::Parent;
use engine_mesh::{
    Camera3d, Mesh3d, MeshAsset, MeshInstanceGpu, RenderResolution3d, SkyMode3d,
    StandardMaterial3d, is_mirrored_winding,
};
use glam::{Mat4, Vec3};

use crate::lighting::cpu::UP;
use crate::lighting::cpu::shade::{CpuDirectional, CpuReference, CpuSky, e_ref};
use crate::lighting::{DirectionalLight, LightReference, LightingSettings, SkyLight};
use crate::look::LookSettings;

/// Maximum directional lights packed into `LightRig3dUniform` (`mesh3d.wgsl`).
pub const MAX_DIR_LIGHTS_3D: usize = 4;

static WARNED_NATIVE_RESOLUTION_PRE_M7: AtomicBool = AtomicBool::new(false);

/// Extracted active 3D camera for the current frame.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedCamera3d {
    /// Deterministic camera entity bits.
    pub entity_bits: u64,
    /// Camera component snapshot.
    pub camera: Camera3d,
    /// Interpolated world-space camera transform in right-handed Y-up metres.
    pub transform: Transform,
}

/// Extracted directional light converted into right-handed Y-up coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExtractedDirLight3d {
    /// Deterministic entity bits.
    pub stable_id: u64,
    /// Unit vector **toward** the light in right-handed Y-up space (`xyh_to_yup(direction)`).
    pub direction_yup: Vec3,
    /// Linear RGB colour multiplied by `intensity`.
    pub color_times_intensity: Vec3,
    /// Raw intensity scalar (`> 0`).
    pub intensity: f32,
    /// Shadow-casting eligibility (`M4`).
    pub shadows: bool,
}

/// Extracted unified 3D light rig (`DirectionalLight`s + `SkyLight` + `ADR-0007` `E_ref(+Y)`).
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedLightRig3d {
    /// Visible directional lights sorted deterministically by entity id.
    pub directionals: Vec<ExtractedDirLight3d>,
    /// Hemispherical sky light resource.
    pub sky: SkyLight,
    /// Global lamp scale `g` (`LookSettings::lights.intensity`).
    pub lamp_scale: f32,
    /// Precomputed `ADR-0007` `E_ref(+Y)` linear RGB (`Vec3::ONE` when no `LightReference` exists).
    pub stylized_e_ref_up: Vec3,
    /// `LightingSettings::exposure` (`1.0` without `LightReference` / `LookSettings`).
    pub rig_exposure: f32,
    /// `LightingSettings::max_gain` (`4.0` default).
    pub max_gain: f32,
    /// Whether an explicit `LightReference` resource was present.
    pub has_reference: bool,
    /// Reference ground wrap (`LightingSettings::wrap`).
    pub ref_wrap: f32,
    /// Reference sun band count (`LightingSettings::sun_bands`).
    pub ref_sun_bands: u32,
}

impl Default for ExtractedLightRig3d {
    fn default() -> Self {
        let defaults = LightingSettings::default();
        Self {
            directionals: Vec::new(),
            sky: SkyLight::default(),
            lamp_scale: 1.0,
            stylized_e_ref_up: Vec3::ONE,
            rig_exposure: 1.0,
            max_gain: defaults.max_gain,
            has_reference: false,
            ref_wrap: defaults.wrap,
            ref_sun_bands: defaults.sun_bands,
        }
    }
}

/// One extracted visible `Mesh3d` entity ready for frustum culling and GPU batching.
#[derive(Debug, Clone)]
pub struct ExtractedMeshItem3d {
    /// Deterministic entity bits.
    pub entity_bits: u64,
    /// Geometry handle.
    pub mesh: Handle<MeshAsset>,
    /// Per-submesh material handles.
    pub materials: Vec<Handle<StandardMaterial3d>>,
    /// World model matrix in right-handed Y-up metres.
    pub world_matrix: Mat4,
    /// Packed 128-byte WebGL2 per-instance attribute record.
    pub instance: MeshInstanceGpu,
    /// `true` when `det(M_3x3) < 0` (`FrontFace::Cw` pipeline variant).
    pub mirrored: bool,
}

/// Render-world 3D frame payload written by [`extract_mesh3d`].
///
/// Absent (`None` in `RenderWorld`) whenever no active visible [`Camera3d`] exists, guaranteeing
/// the zero-allocation, byte-identical 2D off-pin (`ADR-0010` §4.0 & §6).
#[derive(Debug, Clone)]
pub struct ExtractedScene3d {
    /// Active 3D camera owning the 3D route.
    pub camera: ExtractedCamera3d,
    /// Unified 3D light rig.
    pub lights: ExtractedLightRig3d,
    /// Visible `Mesh3d` entities sorted deterministically by `entity_bits`.
    pub meshes: Vec<ExtractedMeshItem3d>,
}

impl ExtractedScene3d {
    /// Computes the sRGB clear colour for `Opaque3d` on `SceneTarget`, honouring [`SkyMode3d`].
    pub fn resolve_clear_color(&self, viewport_clear: engine_core::Color) -> engine_core::Color {
        match self.camera.camera.sky_mode {
            SkyMode3d::SolidColor(c) => c,
            SkyMode3d::Transparent => engine_core::Color::rgba(0.0, 0.0, 0.0, 0.0),
            SkyMode3d::ProceduralAtmosphere => {
                // Until M6's procedural Rayleigh/Mie sky-dome pass lands, derive a smooth
                // horizon-zenith backdrop from `SkyLight` (falling back to `viewport_clear` when
                // no `SkyLight` is active).
                let sky_lin = self.lights.sky.sky * self.lights.sky.intensity;
                let bounce_lin = self.lights.sky.ground_bounce * self.lights.sky.intensity;
                if sky_lin.length_squared() <= 1e-8 && bounce_lin.length_squared() <= 1e-8 {
                    viewport_clear
                } else {
                    let horizon = bounce_lin.lerp(sky_lin, 0.72);
                    let exp = self.camera.camera.exposure.max(1e-4);
                    engine_core::Color::rgba(
                        engine_mesh::linear_channel_to_srgb(horizon.x * exp),
                        engine_mesh::linear_channel_to_srgb(horizon.y * exp),
                        engine_mesh::linear_channel_to_srgb(horizon.z * exp),
                        1.0,
                    )
                }
            }
        }
    }
}

#[inline]
fn hidden(vis: Option<&Visibility>, inherited: Option<&InheritedVisibility>) -> bool {
    vis.is_some_and(|v| !v.visible) || inherited.is_some_and(|v| !v.0)
}

fn interpolate_transform_3d(
    transform: Option<&Transform>,
    previous: Option<&PreviousTransform>,
    global: Option<&GlobalTransform>,
    parent: Option<&Parent>,
    alpha: f32,
) -> Transform {
    let local = match (transform, previous) {
        (Some(t), Some(p)) => Some(Transform::interpolate(&p.0, t, alpha)),
        (Some(t), None) => Some(*t),
        _ => None,
    };
    match (parent, global, local) {
        (None, _, Some(l)) => l,
        (Some(_), Some(g), local_opt) => {
            // M3 adds full root-first multi-node hierarchy interpolation; in M2, compose root/child
            // global matrix cleanly and preserve rigid TRS decomposition.
            let mut m = g.0;
            if let (Some(l), Some(t)) = (local_opt, transform) {
                let delta = l.position - t.position;
                m.w_axis += delta.extend(0.0);
            }
            let (scale, rotation, position) = m.to_scale_rotation_translation();
            Transform {
                position,
                rotation: rotation.normalize(),
                scale,
            }
        }
        (_, Some(g), None) => {
            let (scale, rotation, position) = g.0.to_scale_rotation_translation();
            Transform {
                position,
                rotation: rotation.normalize(),
                scale,
            }
        }
        (_, None, Some(l)) => l,
        (_, None, None) => Transform::IDENTITY,
    }
}

fn interpolate_matrix_3d(
    transform: Option<&Transform>,
    previous: Option<&PreviousTransform>,
    global: Option<&GlobalTransform>,
    parent: Option<&Parent>,
    alpha: f32,
) -> Mat4 {
    let local = match (transform, previous) {
        (Some(t), Some(p)) => Some(Transform::interpolate(&p.0, t, alpha)),
        (Some(t), None) => Some(*t),
        _ => None,
    };
    match (parent, global, local) {
        (None, _, Some(l)) => l.compute_matrix(),
        (Some(_), Some(g), local_opt) => {
            let mut m = g.0;
            if let (Some(l), Some(t)) = (local_opt, transform) {
                let delta = l.position - t.position;
                m.w_axis += delta.extend(0.0);
            }
            m
        }
        (_, Some(g), None) => g.0,
        (_, None, Some(l)) => l.compute_matrix(),
        (_, None, None) => Mat4::IDENTITY,
    }
}

/// Extract system registered by [`crate::RenderPlugin`] when the `mesh3d` feature is enabled.
///
/// Early-returns with **zero heap allocations** when no active visible [`Camera3d`] exists in
/// `world`, removing any stale [`ExtractedScene3d`] so pure 2D frames remain byte-identical.
pub fn extract_mesh3d(world: &World, res: &Resources, render_world: &mut Resources) {
    // Zero-allocation stack scan for the winning active `Camera3d` (`ADR-0010` §4.0:
    // lowest `(order, Entity::to_bits())`).
    let alpha = res.get::<Time>().map_or(1.0, Time::fixed_alpha);
    let winning_camera = {
        let mut q = world.query::<(
            Entity,
            &Camera3d,
            Option<&Transform>,
            Option<&PreviousTransform>,
            Option<&GlobalTransform>,
            Option<&Parent>,
            Option<&Visibility>,
            Option<&InheritedVisibility>,
        )>();
        let mut best: Option<(i32, u64, Camera3d, Transform)> = None;
        for (entity, cam, tr, prev, glob, parent, vis, inh) in q.iter() {
            if !cam.active || hidden(vis, inh) {
                continue;
            }
            let bits = entity.to_bits().get();
            let key = (cam.order, bits);
            if best.as_ref().is_none_or(|(bo, bb, _, _)| key < (*bo, *bb)) {
                let world_tr = interpolate_transform_3d(tr, prev, glob, parent, alpha);
                best = Some((cam.order, bits, cam.clone(), world_tr));
            }
        }
        best
    };

    let Some((_, cam_bits, mut camera, cam_transform)) = winning_camera else {
        render_world.remove::<ExtractedScene3d>();
        return;
    };

    if matches!(camera.resolution, RenderResolution3d::Native { .. }) {
        if !WARNED_NATIVE_RESOLUTION_PRE_M7.swap(true, Ordering::Relaxed) {
            log::warn!(
                "engine_render::mesh3d: RenderResolution3d::Native lands in M7; falling back to \
                 Route A2 (PixelArtSceneTarget) in M2"
            );
        }
        camera.resolution = RenderResolution3d::PixelArtSceneTarget;
    }

    // Reuse previous frame's vectors when already active to avoid per-frame reallocations.
    let mut scene = render_world
        .remove::<ExtractedScene3d>()
        .unwrap_or_else(|| ExtractedScene3d {
            camera: ExtractedCamera3d {
                entity_bits: cam_bits,
                camera: camera.clone(),
                transform: cam_transform,
            },
            lights: ExtractedLightRig3d::default(),
            meshes: Vec::new(),
        });
    scene.camera = ExtractedCamera3d {
        entity_bits: cam_bits,
        camera,
        transform: cam_transform,
    };
    scene.lights.directionals.clear();
    scene.meshes.clear();

    // Extract 3D light rig independently of 2D `LookSettings::lighting.enabled` (`ADR-0010` §5.1).
    {
        let mut q = world.query::<(
            Entity,
            &DirectionalLight,
            Option<&Visibility>,
            Option<&InheritedVisibility>,
        )>();
        for (entity, light, vis, inh) in q.iter() {
            if hidden(vis, inh)
                || light.intensity <= 0.0
                || !light.intensity.is_finite()
                || !light.direction.is_finite()
                || !light.color.is_finite()
            {
                continue;
            }
            let dir_yup = world_space::xyh_to_yup(light.direction)
                .try_normalize()
                .unwrap_or(Vec3::Y);
            scene.lights.directionals.push(ExtractedDirLight3d {
                stable_id: entity.to_bits().get(),
                direction_yup: dir_yup,
                color_times_intensity: light.color * light.intensity,
                intensity: light.intensity,
                shadows: light.shadows,
            });
        }
    }
    scene
        .lights
        .directionals
        .sort_unstable_by_key(|d| d.stable_id);

    let look = res.get::<LookSettings>();
    let lighting_settings = look.map_or_else(LightingSettings::default, |l| l.lighting);
    scene.lights.lamp_scale = look.map_or(1.0, |l| l.lights.intensity.max(0.0));
    scene.lights.sky = res.get::<SkyLight>().copied().unwrap_or_default();
    scene.lights.max_gain = lighting_settings.max_gain.max(1.0);
    scene.lights.ref_wrap = lighting_settings.wrap.clamp(0.0, 1.0);
    scene.lights.ref_sun_bands = lighting_settings.sun_bands.max(1);

    if let Some(reference) = res.get::<LightReference>().copied() {
        let ref_dir_xyh = reference.sun_direction.try_normalize().unwrap_or(Vec3::Z);
        let cpu_ref = CpuReference {
            lights: vec![CpuDirectional {
                l: ref_dir_xyh.to_array(),
                d: [0.0, 0.0],
                ci: (reference.sun_color * reference.sun_intensity).to_array(),
            }],
            sky: CpuSky {
                sky: (reference.sky.sky * reference.sky.intensity).to_array(),
                bounce: (reference.sky.ground_bounce * reference.sky.intensity).to_array(),
            },
        };
        let e_up = Vec3::from_array(e_ref(
            &cpu_ref,
            UP,
            scene.lights.ref_wrap,
            scene.lights.ref_sun_bands,
        ));
        scene.lights.stylized_e_ref_up = e_up.max(Vec3::splat(1e-4));
        scene.lights.rig_exposure = lighting_settings.exposure.max(1e-4);
        scene.lights.has_reference = true;
    } else {
        scene.lights.stylized_e_ref_up = Vec3::ONE;
        scene.lights.rig_exposure = 1.0;
        scene.lights.has_reference = false;
    }

    // Extract visible `Mesh3d` entities.
    {
        let mut q = world.query::<(
            Entity,
            &Mesh3d,
            Option<&Transform>,
            Option<&PreviousTransform>,
            Option<&GlobalTransform>,
            Option<&Parent>,
            Option<&Visibility>,
            Option<&InheritedVisibility>,
        )>();
        for (entity, mesh3d, tr, prev, glob, parent, vis, inh) in q.iter() {
            if hidden(vis, inh) {
                continue;
            }
            let world_matrix = interpolate_matrix_3d(tr, prev, glob, parent, alpha);
            if !world_matrix.is_finite() {
                continue;
            }
            let instance = MeshInstanceGpu::from_world_matrix(world_matrix, mesh3d.tint);
            let mirrored = is_mirrored_winding(world_matrix);
            scene.meshes.push(ExtractedMeshItem3d {
                entity_bits: entity.to_bits().get(),
                mesh: mesh3d.mesh.clone(),
                materials: mesh3d.materials.clone(),
                world_matrix,
                instance,
                mirrored,
            });
        }
    }
    scene.meshes.sort_unstable_by_key(|m| m.entity_bits);

    render_world.insert(scene);
}
