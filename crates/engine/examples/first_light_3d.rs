#![forbid(unsafe_code)]
//! Phase 2 3D Milestone `M2` (`Route A2` First Light) showcase example (`ADR-0010`):
//!
//! Renders an architectural pixel-art 3D courtyard into `SceneTarget` (`320×180` internal
//! resolution, integer-upscaled crisp-nearest to the window via `CompositeUpscale` with
//! `shift = (0, 0)`), illuminated by `DirectionalLight` (sun + moon) and `SkyLight` driven from
//! `WorldClock` by an example-local sun-arc helper (`ADR-0008` §8).
//!
//! - **Left wing:** `ShadingModel3d::Pbr` (Cook-Torrance GGX + Schlick Fresnel + `SkyLight`).
//! - **Right wing:** `ShadingModel3d::StylizedBanded` (`ADR-0007` §2 wrapped ceiling bands + rim),
//!   including a negative-scale (`-1, 1, 1`) mirrored architectural fin (`FrontFace::Cw`).
//!
//! ### Controls
//! - `[` / `]`: Scrub time of day backward / forward across dawn -> noon -> dusk -> midnight.
//! - `Space`: Toggle automatic diurnal clock progression.
//! - `Tab`: Cycle surface shading mode (`Side-by-Side` -> `All PBR` -> `All StylizedBanded`).
//! - `C`: Cycle directional shadow mode (`Two Cascades (3x3 PCF)` -> `One Cascade (3x3 PCF)` -> `Shadows Off`).
//! - `Arrow Keys` / `WASD` + `Q` / `E`: Orbit and dolly `OrbitFlyCameraController`.
//!
//! Runs natively (`cargo run -p engine --features mesh3d --example first_light_3d`) and in the
//! browser on `wasm32-unknown-unknown` (WebGPU and WebGL2). Completely silent (no audio plugin).

use engine::glam::{Quat, UVec2, Vec2, Vec3};
use engine::input::{InputPlugin, InputState, KeyCode};
use engine::mesh::{
    Camera3d, GlbMeshEntry, GlbNodeEntry, Mesh3d, OrbitFlyCameraController, Projection3d,
    RenderResolution3d, ShadingModel3d, SkyMode3d, StandardMaterial3d, box_mesh, capsule, cylinder,
    encode_multi_node_glb, icosphere, load_glb_from_bytes, plane, torus, uv_sphere,
};
use engine::prelude::*;
use engine::render::mesh3d::{DirectionalShadowSettings3d, RenderStats3d, spawn_gltf_scene};
use engine::render::{DirectionalLight, RenderFrameStats, RenderPlugin, SkyLight};

const INTERNAL_3D: UVec2 = UVec2::new(320, 180);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ShadingShowcaseMode {
    SideBySide,
    AllPbr,
    AllStylizedBanded,
}

impl ShadingShowcaseMode {
    fn next(self) -> Self {
        match self {
            Self::SideBySide => Self::AllPbr,
            Self::AllPbr => Self::AllStylizedBanded,
            Self::AllStylizedBanded => Self::SideBySide,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::SideBySide => "Side-by-Side (Left=PBR, Right=StylizedBanded)",
            Self::AllPbr => "All PBR (Cook-Torrance GGX)",
            Self::AllStylizedBanded => "All StylizedBanded (ADR-0007)",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ShadowShowcaseMode {
    TwoCascadesPcf,
    OneCascadePcf,
    ShadowsOff,
}

impl ShadowShowcaseMode {
    fn next(self) -> Self {
        match self {
            Self::TwoCascadesPcf => Self::OneCascadePcf,
            Self::OneCascadePcf => Self::ShadowsOff,
            Self::ShadowsOff => Self::TwoCascadesPcf,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::TwoCascadesPcf => "Two Cascades (3x3 PCF)",
            Self::OneCascadePcf => "One Cascade (3x3 PCF)",
            Self::ShadowsOff => "Shadows Off",
        }
    }

    fn to_settings(self) -> DirectionalShadowSettings3d {
        match self {
            Self::TwoCascadesPcf => DirectionalShadowSettings3d::two_cascades(),
            Self::OneCascadePcf => DirectionalShadowSettings3d::one_cascade(),
            Self::ShadowsOff => DirectionalShadowSettings3d::disabled(),
        }
    }
}

struct ShowcaseState {
    sun_entity: Entity,
    moon_entity: Entity,
    camera_entity: Entity,
    glb_arm_entity: Option<Entity>,
    glb_arm_angle: f32,
    smoke_clock_hour: Option<f32>,
    orbit: OrbitFlyCameraController,
    paused: bool,
    mode: ShadingShowcaseMode,
    shadow_mode: ShadowShowcaseMode,
    left_materials: Vec<(Handle<StandardMaterial3d>, ShadingModel3d)>,
    right_materials: Vec<(Handle<StandardMaterial3d>, ShadingModel3d)>,
}

struct SunArcSample {
    sun: DirectionalLight,
    moon: DirectionalLight,
    sky: SkyLight,
}

/// Showcase-owned sun & moon trajectory over `WorldClock` (`ADR-0008` §8: sun arcs live in
/// game/showcase code rather than engine core/render).
fn sample_showcase_sun_arc(seconds_of_day: f64) -> SunArcSample {
    let hour = (seconds_of_day / 3600.0) as f32;
    let is_day = (5.0..=20.0).contains(&hour);
    let day_u = ((hour - 5.0) / 15.0).clamp(0.0, 1.0);
    let sun_azimuth = 78.0 + day_u * 196.0;
    let sun_arc = (day_u * std::f32::consts::PI).sin();
    let sun_elev = if is_day { 4.0 + 58.0 * sun_arc } else { 5.0 };

    let warm = (1.0 - sun_arc).powi(2);
    let sun_color = Vec3::new(1.0, 0.62 + 0.35 * sun_arc, 0.36 + 0.56 * sun_arc)
        .lerp(Vec3::new(1.0, 0.48, 0.22), warm * 0.45);
    let sun_intensity = if is_day {
        (0.14 + 0.84 * sun_arc.powf(0.75)) * (1.0 - 0.25 * warm)
    } else {
        0.0
    };

    let night_weight = if !is_day {
        1.0
    } else if !(6.5..=18.5).contains(&hour) {
        0.35
    } else {
        0.0
    };
    let moon = DirectionalLight::from_angles(315.0, 42.0)
        .with_color(Vec3::new(0.45, 0.62, 0.98))
        .with_intensity(0.22 * night_weight)
        .with_shadows(false);

    let sky_zenith = if is_day {
        Vec3::new(0.42, 0.26, 0.34).lerp(Vec3::new(0.26, 0.44, 0.72), sun_arc)
    } else {
        Vec3::new(0.04, 0.07, 0.16)
    };
    let ground_bounce = if is_day {
        Vec3::new(0.22, 0.13, 0.10).lerp(Vec3::new(0.20, 0.19, 0.16), sun_arc)
    } else {
        Vec3::new(0.02, 0.03, 0.06)
    };
    let sky_intensity = if is_day { 0.34 + 0.38 * sun_arc } else { 0.45 };

    SunArcSample {
        sun: DirectionalLight::from_angles(sun_azimuth, sun_elev)
            .with_color(sun_color)
            .with_intensity(sun_intensity),
        moon,
        sky: SkyLight::new(sky_zenith, ground_bounce).with_intensity(sky_intensity),
    }
}

fn build_plaza_checker_image() -> ImageAsset {
    let (w, h) = (64u32, 64u32);
    let mut rgba8 = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let checker = ((x / 8) + (y / 8)) % 2 == 0;
            let border = x % 8 == 0 || y % 8 == 0;
            let c = if border {
                [108, 104, 98, 255]
            } else if checker {
                [188, 180, 166, 255]
            } else {
                [152, 146, 136, 255]
            };
            let i = ((y * w + x) * 4) as usize;
            rgba8[i..i + 4].copy_from_slice(&c);
        }
    }
    ImageAsset {
        width: w,
        height: h,
        rgba8,
    }
}

fn setup(world: &mut World, res: &mut Resources) {
    // Configure WorldClock to start at golden mid-morning (09:30) and complete a 24h cycle every 48s.
    if let Some(clock) = res.get_mut::<WorldClock>() {
        clock.set_day_length_secs(48.0);
        clock.set_time(WorldTime::new(0, 9.5 * 3600.0));
    }
    let initial_secs = res
        .get::<WorldClock>()
        .map_or(9.5 * 3600.0, WorldClock::seconds_of_day);
    let initial_rig = sample_showcase_sun_arc(initial_secs);

    let Some(assets) = res.get_mut::<AssetServer>() else {
        log::error!("first_light_3d: AssetServer missing");
        return;
    };

    let plaza_tex = assets.insert(build_plaza_checker_image());
    let floor_mesh = assets.insert(plane(Vec2::new(12.0, 9.0)));
    let plinth_mesh = assets.insert(box_mesh(Vec3::new(1.5, 0.45, 1.5)));
    let column_mesh = assets.insert(cylinder(0.24, 1.9, 20));
    let sphere_mesh = assets.insert(uv_sphere(0.62, 32, 20));
    let ico_mesh = assets.insert(icosphere(0.36, 2));
    let capsule_mesh = assets.insert(capsule(0.22, 0.55, 16, 8));
    let arch_mesh = assets.insert(torus(1.05, 0.22, 32, 16));
    let fin_mesh = assets.insert(box_mesh(Vec3::new(0.32, 1.15, 0.75)));

    let mut floor_mat_asset = StandardMaterial3d::pbr(Color::WHITE, 0.78);
    floor_mat_asset.base_color_texture = Some(plaza_tex);
    floor_mat_asset.uv_scale = Vec2::splat(3.5);
    let floor_mat = assets.insert(floor_mat_asset);

    let stone_color = Color::from_rgba8(212, 198, 178, 255);
    let copper_color = Color::from_rgba8(226, 152, 94, 255);
    let azure_color = Color::from_rgba8(122, 174, 214, 255);
    let jade_color = Color::from_rgba8(116, 188, 146, 255);

    let sty_stone_model = ShadingModel3d::StylizedBanded {
        bands: 3,
        wrap: 0.42,
        rim_strength: 0.22,
    };
    let sty_orb_model = ShadingModel3d::StylizedBanded {
        bands: 4,
        wrap: 0.35,
        rim_strength: 0.40,
    };
    let sty_accent_model = ShadingModel3d::StylizedBanded {
        bands: 3,
        wrap: 0.40,
        rim_strength: 0.30,
    };

    let pbr_stone = assets.insert(StandardMaterial3d::pbr(stone_color, 0.55));
    let pbr_orb = assets.insert(StandardMaterial3d::metal(copper_color, 0.35, 0.26));
    let pbr_arch = assets.insert(StandardMaterial3d::pbr(azure_color, 0.38));
    let pbr_jade = assets.insert(StandardMaterial3d::pbr(jade_color, 0.34));

    let sty_stone = assets.insert(StandardMaterial3d::stylized_banded(
        stone_color,
        3,
        0.42,
        0.22,
    ));
    let sty_orb = assets.insert(StandardMaterial3d::stylized_banded(
        copper_color,
        4,
        0.35,
        0.40,
    ));
    let sty_arch = assets.insert(StandardMaterial3d::stylized_banded(
        azure_color,
        3,
        0.40,
        0.30,
    ));
    let sty_jade = assets.insert(StandardMaterial3d::stylized_banded(
        jade_color, 3, 0.40, 0.30,
    ));

    let left_materials = vec![
        (pbr_stone.clone(), sty_stone_model),
        (pbr_orb.clone(), sty_orb_model),
        (pbr_arch.clone(), sty_accent_model),
        (pbr_jade.clone(), sty_accent_model),
    ];
    let right_materials = vec![
        (sty_stone.clone(), sty_stone_model),
        (sty_orb.clone(), sty_orb_model),
        (sty_arch.clone(), sty_accent_model),
        (sty_jade.clone(), sty_accent_model),
    ];

    let orbit = OrbitFlyCameraController {
        target: Vec3::new(0.0, 0.85, 0.0),
        distance: 6.4,
        yaw_rad: 0.0,
        pitch_rad: -0.34,
    };
    let camera_entity = world.spawn((
        Camera3d {
            projection: Projection3d::Perspective {
                fov_y_radians: 44.0f32.to_radians(),
                near: 0.1,
                far: 60.0,
            },
            resolution: RenderResolution3d::PixelArtSceneTarget,
            sky_mode: SkyMode3d::ProceduralAtmosphere,
            exposure: 1.05,
            active: true,
            order: 0,
        },
        orbit.to_transform(),
    ));

    let sun_entity = world.spawn((initial_rig.sun,));
    let moon_entity = world.spawn((initial_rig.moon,));

    world.spawn((
        Mesh3d::single(floor_mesh, floor_mat),
        Transform::from_xyz(0.0, 0.0, 0.0),
    ));
    world.spawn((
        Mesh3d::single(arch_mesh.clone(), pbr_arch),
        Transform {
            position: Vec3::new(-0.95, 1.35, -1.35),
            rotation: Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
            scale: Vec3::splat(0.72),
        },
    ));
    world.spawn((
        Mesh3d::single(arch_mesh, sty_arch),
        Transform {
            position: Vec3::new(0.95, 1.35, -1.35),
            rotation: Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
            scale: Vec3::splat(0.72),
        },
    ));

    for (side_x, stone, orb, jade, mirror) in [
        (-1.75f32, pbr_stone, pbr_orb, pbr_jade, false),
        (1.75f32, sty_stone, sty_orb, sty_jade, true),
    ] {
        world.spawn((
            Mesh3d::single(plinth_mesh.clone(), stone.clone()),
            Transform::from_xyz(side_x, 0.225, 0.15),
        ));
        world.spawn((
            Mesh3d::single(sphere_mesh.clone(), orb),
            Transform::from_xyz(side_x, 1.07, 0.15),
        ));
        world.spawn((
            Mesh3d::single(column_mesh.clone(), stone.clone()),
            Transform::from_xyz(side_x * 1.38, 0.95, -0.95),
        ));
        world.spawn((
            Mesh3d::single(ico_mesh.clone(), jade.clone()),
            Transform::from_xyz(side_x * 1.38, 2.26, -0.95),
        ));
        world.spawn((
            Mesh3d::single(capsule_mesh.clone(), jade),
            Transform::from_xyz(side_x * 0.48, 0.50, -0.55),
        ));
        world.spawn((
            Mesh3d::single(fin_mesh.clone(), stone),
            Transform {
                position: Vec3::new(side_x * 0.55, 0.575, 0.85),
                rotation: Quat::from_rotation_y(if mirror { -0.35 } else { 0.35 }),
                scale: if mirror {
                    Vec3::new(-1.0, 1.0, 1.0)
                } else {
                    Vec3::ONE
                },
            },
        ));
    }

    // M3 multi-node `.glb` central courtyard astrolabe with embedded 16x16 mipmapped PNG texture,
    // animated parent->child arm (`FixedUpdate` -> `PreviousTransform` root-first interpolation),
    // single-mirrored wing (`FrontFace::Cw`), and double-mirrored finial (`FrontFace::Ccw`).
    let mut astrolabe_tex_rgba = vec![0u8; 16 * 16 * 4];
    for y in 0..16u32 {
        for x in 0..16u32 {
            let brass = ((x / 2) + (y / 2)).is_multiple_of(2);
            let c = if brass {
                [232, 186, 96, 255]
            } else {
                [84, 146, 178, 255]
            };
            let off = ((y * 16 + x) * 4) as usize;
            astrolabe_tex_rgba[off..off + 4].copy_from_slice(&c);
        }
    }
    let astrolabe_png = encode_rgba8_png(16, 16, &astrolabe_tex_rgba);
    let hub_mesh = cylinder(0.32, 0.36, 16);
    let arm_mesh = box_mesh(Vec3::new(1.15, 0.10, 0.14));
    let vane_mesh = box_mesh(Vec3::new(0.24, 0.42, 0.12));
    let glb_meshes = [
        GlbMeshEntry::pbr(&hub_mesh, Color::WHITE, 0.38, Some(&astrolabe_png)),
        GlbMeshEntry::pbr(&arm_mesh, Color::from_rgba8(228, 178, 92, 255), 0.32, None),
        GlbMeshEntry::pbr(
            &vane_mesh,
            Color::from_rgba8(116, 192, 164, 255),
            0.36,
            None,
        ),
    ];
    let glb_nodes = [
        GlbNodeEntry::trs(
            "AstrolabePedestal",
            Some(0),
            Transform::from_xyz(0.0, 0.18, -0.15),
            vec![1],
        ),
        GlbNodeEntry::trs(
            "AstrolabeArm",
            Some(1),
            Transform::from_xyz(0.0, 0.32, 0.0),
            vec![2],
        ),
        GlbNodeEntry::trs(
            "SingleMirrorWing",
            Some(2),
            Transform {
                position: Vec3::new(0.54, 0.20, 0.0),
                rotation: Quat::from_rotation_z(0.18),
                scale: Vec3::new(-1.0, 1.0, 1.0),
            },
            vec![3],
        ),
        GlbNodeEntry::trs(
            "DoubleMirrorFinial",
            Some(2),
            Transform {
                position: Vec3::new(0.96, 0.04, 0.0),
                rotation: Quat::from_rotation_z(-0.18),
                scale: Vec3::new(-1.0, 0.85, 0.85),
            },
            vec![],
        ),
    ];
    let glb_bytes = encode_multi_node_glb(&glb_meshes, &glb_nodes, &[0]);
    let glb_arm_entity = match load_glb_from_bytes(&glb_bytes, assets) {
        Ok(glb_scene) => {
            let spawned = spawn_gltf_scene(world, &glb_scene, Transform::IDENTITY);
            spawned.node_entities.get(1).and_then(|e| *e)
        }
        Err(e) => {
            log::error!("first_light_3d: failed to decode in-memory astrolabe .glb: {e}");
            None
        }
    };

    res.insert(initial_rig.sky);
    res.insert(DirectionalShadowSettings3d::default());
    res.insert(ShowcaseState {
        sun_entity,
        moon_entity,
        camera_entity,
        glb_arm_entity,
        glb_arm_angle: 0.25,
        smoke_clock_hour: parse_smoke_clock_hour(),
        orbit,
        paused: false,
        mode: ShadingShowcaseMode::SideBySide,
        shadow_mode: ShadowShowcaseMode::TwoCascadesPcf,
        left_materials,
        right_materials,
    });
    log::info!(
        "first_light_3d: spawned Route A2 courtyard ({}x{} SceneTarget)",
        INTERNAL_3D.x,
        INTERNAL_3D.y
    );
}

fn apply_shading_mode(state: &ShowcaseState, assets: &mut AssetServer) {
    let (left_stylized, right_stylized) = match state.mode {
        ShadingShowcaseMode::SideBySide => (false, true),
        ShadingShowcaseMode::AllPbr => (false, false),
        ShadingShowcaseMode::AllStylizedBanded => (true, true),
    };
    for (handle, sty_model) in &state.left_materials {
        if let Some(mat) = assets.get_mut(handle) {
            mat.shading_model = if left_stylized {
                *sty_model
            } else {
                ShadingModel3d::Pbr
            };
        }
    }
    for (handle, sty_model) in &state.right_materials {
        if let Some(mat) = assets.get_mut(handle) {
            mat.shading_model = if right_stylized {
                *sty_model
            } else {
                ShadingModel3d::Pbr
            };
        }
    }
}

fn fixed_step_astrolabe(world: &mut World, res: &mut Resources) {
    let dt = res.get::<Time>().map_or(1.0 / 60.0, Time::fixed_delta_secs);
    let Some(state) = res.get_mut::<ShowcaseState>() else {
        return;
    };
    if state.paused {
        return;
    }
    state.glb_arm_angle += 0.85 * dt;
    let angle = state.glb_arm_angle;
    if let Some(arm) = state.glb_arm_entity
        && let Ok(mut tr) = world.get::<&mut Transform>(arm)
    {
        tr.rotation = Quat::from_rotation_y(angle);
    }
}

fn update_showcase(world: &mut World, res: &mut Resources) {
    let dt = res.get::<Time>().map_or(1.0 / 60.0, Time::delta_secs);

    let (
        scrub_back,
        scrub_fwd,
        toggle_pause,
        toggle_mode,
        toggle_shadows,
        orbit_left,
        orbit_right,
        orbit_up,
        orbit_down,
        dolly_in,
        dolly_out,
    ) = res
        .get::<InputState>()
        .map(|i| {
            (
                i.key_pressed(KeyCode::BracketLeft),
                i.key_pressed(KeyCode::BracketRight),
                i.key_just_pressed(KeyCode::Space),
                i.key_just_pressed(KeyCode::Tab),
                i.key_just_pressed(KeyCode::KeyC),
                i.key_pressed(KeyCode::ArrowLeft) || i.key_pressed(KeyCode::KeyA),
                i.key_pressed(KeyCode::ArrowRight) || i.key_pressed(KeyCode::KeyD),
                i.key_pressed(KeyCode::ArrowUp) || i.key_pressed(KeyCode::KeyW),
                i.key_pressed(KeyCode::ArrowDown) || i.key_pressed(KeyCode::KeyS),
                i.key_pressed(KeyCode::KeyE),
                i.key_pressed(KeyCode::KeyQ),
            )
        })
        .unwrap_or_default();

    let Some(mut state) = res.remove::<ShowcaseState>() else {
        return;
    };

    if toggle_pause {
        state.paused = !state.paused;
        let mut frozen_secs = 0.0f64;
        if let Some(clock) = res.get_mut::<WorldClock>() {
            if state.paused
                && let Some(hour) = state.smoke_clock_hour
            {
                clock.set_time(WorldTime::from_hour(0, f64::from(hour)));
            }
            clock.set_paused(state.paused);
            frozen_secs = clock.seconds_of_day();
        }
        if state.paused && state.smoke_clock_hour.is_some() {
            state.glb_arm_angle = 0.25;
            let snapped_rot = Quat::from_rotation_y(0.25);
            if let Some(arm) = state.glb_arm_entity {
                let mut snapped_tf = None;
                if let Ok(mut tr) = world.get::<&mut Transform>(arm) {
                    tr.rotation = snapped_rot;
                    snapped_tf = Some(*tr);
                }
                if let (Some(tf), Ok(mut prev)) =
                    (snapped_tf, world.get::<&mut PreviousTransform>(arm))
                {
                    prev.0 = tf;
                }
            }
        }
        let frozen_hour = frozen_secs / 3600.0;
        log::info!(
            "first_light_3d: clock paused = {}, frozen_hour = {:.4}, frozen_secs = {:.1}, arm_angle = {:.4}",
            state.paused,
            frozen_hour,
            frozen_secs,
            state.glb_arm_angle,
        );
    }

    if scrub_back || scrub_fwd {
        let dir = if scrub_fwd { 1.0 } else { -1.0 };
        if let Some(clock) = res.get_mut::<WorldClock>() {
            let next = clock.time().offset_by(dir * f64::from(dt) * 6.0 * 3600.0);
            clock.set_time(next);
        }
    }

    if toggle_mode {
        state.mode = state.mode.next();
        if let Some(assets) = res.get_mut::<AssetServer>() {
            apply_shading_mode(&state, assets);
        }
        log::info!("first_light_3d: shading mode -> {}", state.mode.label());
    }

    if toggle_shadows {
        state.shadow_mode = state.shadow_mode.next();
        res.insert(state.shadow_mode.to_settings());
    }

    let yaw_delta = (f32::from(u8::from(orbit_right)) - f32::from(u8::from(orbit_left))) * 1.4 * dt;
    let pitch_delta = (f32::from(u8::from(orbit_down)) - f32::from(u8::from(orbit_up))) * 1.1 * dt;
    let dolly_delta = (f32::from(u8::from(dolly_out)) - f32::from(u8::from(dolly_in))) * 3.0 * dt;
    if yaw_delta != 0.0 || pitch_delta != 0.0 || dolly_delta != 0.0 {
        state.orbit.orbit(yaw_delta, pitch_delta);
        state.orbit.dolly(dolly_delta);
        if let Ok(mut cam_tr) = world.get::<&mut Transform>(state.camera_entity) {
            *cam_tr = state.orbit.to_transform();
        }
    }

    let secs = res
        .get::<WorldClock>()
        .map_or(12.0 * 3600.0, WorldClock::seconds_of_day);
    let rig = sample_showcase_sun_arc(secs);
    if let Ok(mut sun) = world.get::<&mut DirectionalLight>(state.sun_entity) {
        *sun = rig.sun;
    }
    if let Ok(mut moon) = world.get::<&mut DirectionalLight>(state.moon_entity) {
        *moon = rig.moon;
    }
    res.insert(rig.sky);
    res.insert(state);
}

fn parse_valid_smoke_clock_hour(raw: &str) -> Option<f32> {
    raw.trim()
        .parse::<f32>()
        .ok()
        .filter(|h| h.is_finite() && (0.0..24.0).contains(h))
}

/// Shared `smoke_clock` precedence across `wasm32` query strings and native env/CLI:
/// - Starts from `env_fallback` if valid (`None` on `wasm32` or if unset/invalid).
/// - Iterates `overrides` in order; the **last valid** override wins, and an invalid override
///   never clears an earlier valid `env_fallback` or earlier valid override.
fn resolve_smoke_clock_from_raw_values<'a, I>(
    env_fallback: Option<&str>,
    overrides: I,
) -> Option<f32>
where
    I: IntoIterator<Item = &'a str>,
{
    let mut hour = env_fallback.and_then(parse_valid_smoke_clock_hour);
    for raw in overrides {
        if let Some(valid) = parse_valid_smoke_clock_hour(raw) {
            hour = Some(valid);
        }
    }
    hour
}

#[cfg(any(target_arch = "wasm32", test))]
fn parse_query_smoke_clock_hour(url: &str) -> Option<f32> {
    let no_frag = url.split('#').next().unwrap_or(url);
    let (_, query) = no_frag.split_once('?')?;
    let vals = query.split('&').filter_map(|pair| {
        let (key, val) = pair.split_once('=')?;
        (key == "smoke_clock").then_some(val)
    });
    resolve_smoke_clock_from_raw_values(None, vals)
}

#[cfg(target_arch = "wasm32")]
mod wasm_doc_url {
    use wasm_bindgen::prelude::wasm_bindgen;

    #[wasm_bindgen]
    extern "C" {
        type BrowserDocument;

        #[wasm_bindgen(js_name = document, thread_local_v2)]
        static DOCUMENT: Option<BrowserDocument>;

        #[wasm_bindgen(method, getter, js_name = URL, catch)]
        fn url(this: &BrowserDocument) -> Result<String, wasm_bindgen::JsValue>;
    }

    pub(super) fn current_url() -> Option<String> {
        DOCUMENT.with(|doc| doc.as_ref().and_then(|d| d.url().ok()))
    }
}

#[cfg(target_arch = "wasm32")]
fn parse_smoke_clock_hour() -> Option<f32> {
    let url = wasm_doc_url::current_url()?;
    parse_query_smoke_clock_hour(&url)
}

#[cfg(not(target_arch = "wasm32"))]
fn parse_smoke_clock_hour() -> Option<f32> {
    let env_raw = std::env::var("FIRST_LIGHT_3D_SMOKE_CLOCK").ok();
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let mut cli_vals: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < raw_args.len() {
        let arg = raw_args[i].as_str();
        if arg == "--smoke-clock" {
            if let Some(val) = raw_args.get(i + 1) {
                cli_vals.push(val.as_str());
                i += 2;
                continue;
            }
        } else if let Some(val) = arg.strip_prefix("--smoke-clock=") {
            cli_vals.push(val);
        }
        i += 1;
    }
    resolve_smoke_clock_from_raw_values(env_raw.as_deref(), cli_vals)
}

#[cfg(not(target_arch = "wasm32"))]
fn parse_capture_path() -> Option<String> {
    let mut capture = std::env::var("FIRST_LIGHT_3D_CAPTURE")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--capture"
            && let Some(p) = args.next()
        {
            capture = Some(p);
        }
    }
    capture
}

fn encode_rgba8_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let crc32 = |bytes: &[u8]| -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    };
    let adler32 = |bytes: &[u8]| -> u32 {
        let (mut a, mut b) = (1u32, 0u32);
        for &byte in bytes {
            a = (a + u32::from(byte)) % 65_521;
            b = (b + a) % 65_521;
        }
        (b << 16) | a
    };
    let row_bytes = (width * 4) as usize;
    let mut raw = Vec::with_capacity((row_bytes + 1) * height as usize);
    for y in 0..height as usize {
        raw.push(0);
        raw.extend_from_slice(&rgba[y * row_bytes..(y + 1) * row_bytes]);
    }
    let mut zlib = Vec::with_capacity(raw.len() + (raw.len() / 65_535 + 2) * 5 + 6);
    zlib.extend_from_slice(&[0x78, 0x01]);
    let chunks: Vec<&[u8]> = if raw.is_empty() {
        vec![&[]]
    } else {
        raw.chunks(65_535).collect()
    };
    for (idx, chunk) in chunks.iter().enumerate() {
        zlib.push(u8::from(idx + 1 == chunks.len()));
        let len = chunk.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(chunk);
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let write_chunk = |out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]| {
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(tag);
        out.extend_from_slice(payload);
        let c = crc32(&out[start..]);
        out.extend_from_slice(&c.to_be_bytes());
    };
    let mut png = Vec::with_capacity(zlib.len() + 64);
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8;
    ihdr[9] = 6;
    write_chunk(&mut png, b"IHDR", &ihdr);
    write_chunk(&mut png, b"IDAT", &zlib);
    write_chunk(&mut png, b"IEND", &[]);
    png
}

#[cfg(not(target_arch = "wasm32"))]
fn capture_system(
    path: String,
    at_frame: u64,
) -> impl FnMut(&Resources, &Resources, &mut Resources) {
    use engine::render::{ExternalTarget, Renderer, read_texture_rgba8, wgpu};
    let mut frame = 0u64;
    move |render_world, res, render_res| {
        frame += 1;
        if frame != at_frame {
            return;
        }
        let Some(renderer) = render_res.get_mut::<Renderer>() else {
            return;
        };
        let size = res
            .get::<WindowResource>()
            .map_or(UVec2::new(1280, 720), |w| w.physical_size);
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let texture = renderer
            .gpu()
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("first_light_3d_capture"),
                size: wgpu::Extent3d {
                    width: size.x,
                    height: size.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
        let target = ExternalTarget {
            view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
            size,
            format,
        };
        renderer.render_to_external(render_world, res, &target);
        match read_texture_rgba8(renderer.gpu(), &texture) {
            Ok(rgba) => match std::fs::write(&path, encode_rgba8_png(size.x, size.y, &rgba)) {
                Ok(()) => log::info!("first_light_3d: saved capture {path}"),
                Err(e) => log::error!("first_light_3d: cannot write {path}: {e}"),
            },
            Err(e) => log::error!("first_light_3d: readback failed: {e}"),
        }
        std::process::exit(0);
    }
}

fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    let capture_path = parse_capture_path();

    let mut app = App::new(AppConfig {
        title: "Patina Phase 2 3D M2 — First Light (Route A2)".to_owned(),
        viewport: ViewportConfig {
            internal_size: INTERNAL_3D,
            scaling_mode: ScalingMode::Letterbox,
            clear_color: Color::from_rgba8(14, 18, 28, 255),
            ..ViewportConfig::default()
        },
        ..AppConfig::default()
    });

    app.add_plugin(HierarchyPlugin)
        .add_plugin(EnvironmentPlugin::new(
            WorldClock::new(WorldTime::from_hour(0, 9.5)).with_day_length_secs(48.0),
        ))
        .add_plugin(PlatformPlugin::default())
        .add_plugin(AssetPlugin::default())
        .add_plugin(InputPlugin)
        .add_plugin(RenderPlugin::default());

    app.add_system(Stage::Startup, setup);
    app.add_system(Stage::FixedUpdate, fixed_step_astrolabe);
    app.add_system(Stage::Update, update_showcase);

    let mut rendered_frames: u64 = 0;
    let mut last_logged_shadow_key: Option<(bool, usize)> = Some((true, 2));
    app.add_render_system(move |_render_world, res, render_res| {
        let Some(stats) = render_res.get::<RenderFrameStats>() else {
            return;
        };
        if !stats.rendered {
            return;
        }
        rendered_frames += 1;
        let s3d = render_res
            .get::<RenderStats3d>()
            .copied()
            .unwrap_or_default();

        if let Some(cur_shadow) = res.get::<DirectionalShadowSettings3d>().copied() {
            let cur_key = (cur_shadow.enabled, cur_shadow.config.cascades.count());
            if last_logged_shadow_key != Some(cur_key) {
                last_logged_shadow_key = Some(cur_key);
                let mode_label = res
                    .get::<ShowcaseState>()
                    .map(|s| s.shadow_mode.label())
                    .unwrap_or_else(|| {
                        if !cur_shadow.enabled {
                            "Shadows Off"
                        } else if cur_shadow.config.cascades.count() == 1 {
                            "One Cascade (3x3 PCF)"
                        } else {
                            "Two Cascades (3x3 PCF)"
                        }
                    });
                log::info!(
                    "[first_light_3d] shadow_mode={} shadow_passes={} shadow_draws={} atlas_bytes={}",
                    mode_label,
                    s3d.shadow_passes,
                    s3d.shadow_caster_draws,
                    s3d.shadow_atlas_bytes,
                );
            }
        }

        if rendered_frames == 3 || rendered_frames.is_multiple_of(120) {
            log::info!(
                "[first_light_3d_ready] frame={} backend={:?} scene={}x{}x{} submeshes={} draws_3d={} shadow_passes={} shadow_draws={} atlas_bytes={} total_draws={}",
                rendered_frames,
                stats.backend,
                stats.logical_size.x,
                stats.logical_size.y,
                stats.scale,
                s3d.drawn_submeshes,
                s3d.draw_calls,
                s3d.shadow_passes,
                s3d.shadow_caster_draws,
                s3d.shadow_atlas_bytes,
                stats.draw_calls,
            );
        }
    });

    #[cfg(not(target_arch = "wasm32"))]
    if let Some(path) = capture_path {
        app.add_render_system(capture_system(path, 8));
    }

    app.run();
}

#[cfg(test)]
mod tests {
    use super::{parse_query_smoke_clock_hour, resolve_smoke_clock_from_raw_values};

    #[test]
    fn smoke_clock_precedence_last_valid_wins_and_invalid_never_clears_valid_fallback() {
        assert_eq!(resolve_smoke_clock_from_raw_values(None, []), None);
        assert_eq!(
            resolve_smoke_clock_from_raw_values(Some("9.75"), []),
            Some(9.75)
        );
        assert_eq!(
            resolve_smoke_clock_from_raw_values(Some("9.75"), ["bogus", "25.0", "-1.0"]),
            Some(9.75)
        );
        assert_eq!(
            resolve_smoke_clock_from_raw_values(Some("6.5"), ["8.25", "bogus", "14.5"]),
            Some(14.5)
        );
        assert_eq!(
            parse_query_smoke_clock_hour(
                "http://127.0.0.1:8080/?smoke_clock=bad&smoke_clock=6.0&smoke_clock=9.75&smoke_clock=99#hash"
            ),
            Some(9.75)
        );
    }
}
