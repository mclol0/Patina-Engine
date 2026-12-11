//! Live GPU proofs for `engine_gpu_3d` (gated on `ENGINE_GPU_TESTS=1`).
//!
//! Proves across BOTH Mesa Vulkan (`Tier3NativeModern`, GPU `@compute` clusters + `Rgba16Float`)
//! and Mesa GL (`Tier0WebGl2Compat`, CPU/uniform cluster fallback):
//! 1. GPU `@compute` froxel light masks match CPU `assign_clusters_cpu` bit-for-bit across all 256 clusters.
//! 2. Tier1+ compute Forward+ matches forced Tier0 CPU-cluster Forward+ within ±1 channel.
//! 3. Removing `DirectionalShadow3dFeature` measurably brightens the shadowed floor footprint.
//! 4. Camera-relative `f64` world shift (`+100_000.0` m) renders 100% bit-identically to origin.
//! 5. Clean PBR and Cel-Banded materials render distinctly in the same pass, shadows, and clusters.

use engine_gpu::{GpuDevice, NegotiationPolicy, TextureFormat};
use engine_gpu_3d::{
    CLUSTER_COUNT, Camera3d, ClusterMasks3d, DirectionalLight3d, DrawItem3d, Material3d,
    MeshHandle3d, PointLight3d, PointLightGpu3d, Renderer3d, Renderer3dConfig, Scene3d,
    TonemapMode, assign_clusters_cpu, generate_box, generate_ground_plane, generate_uv_sphere,
};

fn gpu_tests_enabled() -> bool {
    std::env::var("ENGINE_GPU_TESTS")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

fn build_showcase_scene(
    floor_mesh: MeshHandle3d,
    pedestal_mesh: MeshHandle3d,
    hero_sphere: MeshHandle3d,
    accent_sphere: MeshHandle3d,
    world_offset: [f64; 3],
) -> Scene3d {
    let shift = |p: [f64; 3]| {
        [
            p[0] + world_offset[0],
            p[1] + world_offset[1],
            p[2] + world_offset[2],
        ]
    };

    let camera = Camera3d {
        position_world: shift([0.0, 2.05, 6.2]),
        target_world: shift([0.0, 0.92, 0.0]),
        up: [0.0, 1.0, 0.0],
        fov_y_radians: 42.0_f32.to_radians(),
        near: 0.2,
        far: 80.0,
    };

    let sun = DirectionalLight3d {
        direction_to_light: [0.55, 0.92, 0.36],
        color: [1.0, 0.96, 0.88],
        intensity: 2.5,
        shadow_extent: 6.0,
        shadow_distance: 12.0,
        shadow_focus_world: shift([0.0, 0.6, 0.0]),
    };

    let mut floor_mat = Material3d::pbr([0.36, 0.39, 0.44], 0.05, 0.72);
    floor_mat.checker_scale = 12.0;

    let pbr_pedestal = Material3d::pbr([0.28, 0.30, 0.36], 0.65, 0.32);
    let cel_pedestal = Material3d::cel([0.32, 0.36, 0.48], [0.65, 0.85, 1.0], 0.25);

    let pbr_hero = Material3d::pbr([0.84, 0.28, 0.22], 0.18, 0.22);
    let cel_hero = Material3d::cel([0.22, 0.64, 0.92], [0.85, 0.95, 1.0], 0.55);

    let pbr_gold = Material3d::pbr([0.96, 0.76, 0.26], 0.92, 0.18);
    let cel_emerald = Material3d::cel([0.24, 0.84, 0.48], [0.95, 1.0, 0.75], 0.50);

    Scene3d {
        camera,
        sun,
        sky_horizon: [0.46, 0.68, 0.95],
        sky_zenith: [0.08, 0.22, 0.60],
        ground_ambient: [0.12, 0.13, 0.17],
        exposure: 1.05,
        tonemap_mode: TonemapMode::AcesFitted,
        point_lights: vec![
            PointLight3d {
                position_world: shift([-2.7, 1.35, 1.4]),
                color: [1.0, 0.56, 0.22],
                intensity: 5.5,
                radius: 3.4,
            },
            PointLight3d {
                position_world: shift([2.7, 1.35, 1.4]),
                color: [0.24, 0.82, 1.0],
                intensity: 5.5,
                radius: 3.4,
            },
            PointLight3d {
                position_world: shift([-0.8, 0.65, 2.0]),
                color: [0.98, 0.25, 0.68],
                intensity: 3.6,
                radius: 2.6,
            },
            PointLight3d {
                position_world: shift([0.9, 0.65, 2.0]),
                color: [0.30, 0.98, 0.52],
                intensity: 3.6,
                radius: 2.6,
            },
        ],
        items: vec![
            DrawItem3d {
                mesh: floor_mesh,
                position_world: shift([0.0, 0.0, 0.0]),
                rotation_y_radians: 0.0,
                scale: [1.0, 1.0, 1.0],
                material: floor_mat,
                casts_shadow: false,
            },
            DrawItem3d {
                mesh: pedestal_mesh,
                position_world: shift([-1.85, 0.15, 0.0]),
                rotation_y_radians: 0.15,
                scale: [1.0, 1.0, 1.0],
                material: pbr_pedestal,
                casts_shadow: true,
            },
            DrawItem3d {
                mesh: pedestal_mesh,
                position_world: shift([1.85, 0.15, 0.0]),
                rotation_y_radians: -0.15,
                scale: [1.0, 1.0, 1.0],
                material: cel_pedestal,
                casts_shadow: true,
            },
            DrawItem3d {
                mesh: hero_sphere,
                position_world: shift([-1.85, 1.18, 0.0]),
                rotation_y_radians: 0.0,
                scale: [1.0, 1.0, 1.0],
                material: pbr_hero,
                casts_shadow: true,
            },
            DrawItem3d {
                mesh: hero_sphere,
                position_world: shift([1.85, 1.18, 0.0]),
                rotation_y_radians: 0.0,
                scale: [1.0, 1.0, 1.0],
                material: cel_hero,
                casts_shadow: true,
            },
            DrawItem3d {
                mesh: accent_sphere,
                position_world: shift([-0.68, 0.42, 1.15]),
                rotation_y_radians: 0.0,
                scale: [1.0, 1.0, 1.0],
                material: pbr_gold,
                casts_shadow: true,
            },
            DrawItem3d {
                mesh: accent_sphere,
                position_world: shift([0.68, 0.42, 1.15]),
                rotation_y_radians: 0.0,
                scale: [1.0, 1.0, 1.0],
                material: cel_emerald,
                casts_shadow: true,
            },
        ],
    }
}

fn upload_meshes(
    renderer: &mut Renderer3d,
    gpu: &mut GpuDevice,
) -> (MeshHandle3d, MeshHandle3d, MeshHandle3d, MeshHandle3d) {
    let floor = renderer
        .upload_mesh(gpu, "floor", &generate_ground_plane(8.5, 8.5))
        .unwrap();
    let pedestal = renderer
        .upload_mesh(gpu, "pedestal", &generate_box([1.05, 0.15, 1.05]))
        .unwrap();
    let hero = renderer
        .upload_mesh(gpu, "hero_sphere", &generate_uv_sphere(0.88, 32, 20))
        .unwrap();
    let accent = renderer
        .upload_mesh(gpu, "accent_sphere", &generate_uv_sphere(0.42, 24, 16))
        .unwrap();
    (floor, pedestal, hero, accent)
}

fn rgb_at(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 3] {
    let idx = usize::try_from((y * width + x) * 4).unwrap();
    [rgba[idx], rgba[idx + 1], rgba[idx + 2]]
}

#[test]
fn forward_plus_3d_clusters_shadows_camera_relative_and_pbr_vs_cel_live() {
    if !gpu_tests_enabled() {
        eprintln!("skipping forward_plus_3d live test (set ENGINE_GPU_TESTS=1 to run)");
        return;
    }

    let mut gpu = GpuDevice::new_headless_blocking(&NegotiationPolicy::default())
        .expect("headless GpuDevice creation failed");
    let caps = gpu.capabilities().clone();
    eprintln!(
        "[gpu_3d_proof] backend={:?} tier={:?} compute={} hdr={} adapter={:?}",
        caps.backend, caps.tier, caps.has_compute, caps.has_hdr_render_targets, caps.adapter_name
    );

    let width = 320u32;
    let height = 180u32;
    let mut renderer = Renderer3d::new(
        &mut gpu,
        Renderer3dConfig {
            width,
            height,
            shadow_map_size: 512,
            enable_shadows: true,
            force_cpu_clusters: false,
            present_format: None,
        },
    )
    .expect("Renderer3d::new failed");

    let (floor, pedestal, hero, accent) = upload_meshes(&mut renderer, &mut gpu);
    let scene_origin = build_showcase_scene(floor, pedestal, hero, accent, [0.0, 0.0, 0.0]);

    // 1. Render origin frame
    let (stats, timings) = renderer
        .render_frame(&mut gpu, &scene_origin, None)
        .expect("render_frame origin failed");
    assert_eq!(stats.cluster_count, CLUSTER_COUNT);
    assert_eq!(stats.active_point_lights, 4);
    assert!(stats.shadows_enabled);
    assert_eq!(stats.shadow_draws, 6);
    assert_eq!(stats.forward_draws, 7);
    assert_eq!(
        stats.used_compute_clusters,
        caps.has_compute && caps.has_storage_buffers
    );
    assert!(timings.is_some());

    let origin_rgba = gpu
        .readback_rgba8(renderer.ldr_output_texture())
        .expect("origin readback failed");

    // Verify visual landmarks matching verify_browser.py: sky, left PBR sphere, right Cel sphere.
    let sky = rgb_at(&origin_rgba, width, 160, 8);
    let pbr = rgb_at(&origin_rgba, width, 80, 96);
    let cel = rgb_at(&origin_rgba, width, 240, 96);
    eprintln!("[gpu_3d_proof] sky={sky:?} pbr={pbr:?} cel={cel:?}");
    assert!(
        sky[2] > sky[0] + 20,
        "expected blue procedural sky at top center, got {sky:?}"
    );
    assert!(
        pbr[0] > pbr[2] + 30 && pbr[0] > 70,
        "expected red-toned lit PBR hero sphere at (80,96), got {pbr:?}"
    );
    assert!(
        cel[2] > cel[0] + 30 && cel[2] > 90,
        "expected blue-toned lit Cel hero sphere at (240,96), got {cel:?}"
    );

    // 2. If Tier1+ compute ran, read back the GPU cluster mask buffer and assert BIT-FOR-BIT
    //    equality with pure-Rust CPU cluster assignment!
    if stats.used_compute_clusters {
        let gpu_cluster_bytes = gpu
            .readback_buffer(renderer.cluster_masks_buffer())
            .expect("cluster mask readback failed");
        let gpu_masks: ClusterMasks3d = *bytemuck::from_bytes(&gpu_cluster_bytes);

        let aspect = 320.0_f32 / 180.0_f32;
        let view = scene_origin.camera.view_matrix_camera_relative();
        let (near, far) = scene_origin.camera.safe_clip_planes();
        let (tan_x, tan_y) = scene_origin.camera.frustum_tangents(aspect);
        let gpu_lights: Vec<PointLightGpu3d> = scene_origin
            .point_lights
            .iter()
            .map(|pl| {
                let rel = scene_origin.camera.relative_position(pl.position_world);
                PointLightGpu3d {
                    rel_pos_radius: [rel.x, rel.y, rel.z, pl.radius],
                    color_intensity: [pl.color[0], pl.color[1], pl.color[2], pl.intensity],
                }
            })
            .collect();
        let cpu_masks = assign_clusters_cpu(view, near, far, tan_x, tan_y, &gpu_lights);
        assert!(
            gpu_masks.non_empty_clusters() > 20,
            "expected active clustered froxels, got {}",
            gpu_masks.non_empty_clusters()
        );
        assert_eq!(
            gpu_masks, cpu_masks,
            "GPU @compute froxel masks must match CPU assign_clusters_cpu bit-for-bit"
        );
    }

    // 3. Camera-relative f64 world shift (+100_000 m): MUST produce 100% bit-identical pixels!
    let scene_shifted = build_showcase_scene(
        floor,
        pedestal,
        hero,
        accent,
        [100_000.0, -5_000.0, 100_000.0],
    );
    let _ = renderer
        .render_frame(&mut gpu, &scene_shifted, None)
        .expect("render_frame shifted failed");
    let shifted_rgba = gpu
        .readback_rgba8(renderer.ldr_output_texture())
        .expect("shifted readback failed");
    assert_eq!(
        origin_rgba, shifted_rgba,
        "camera-relative f64 +100km world shift must be bit-identical to origin"
    );

    renderer.destroy(&mut gpu).expect("renderer destroy failed");

    // 4. Forced Tier0 CPU-cluster parity check on Tier1+ adapters.
    if caps.has_compute && caps.has_storage_buffers {
        let mut cpu_renderer = Renderer3d::new(
            &mut gpu,
            Renderer3dConfig {
                width,
                height,
                shadow_map_size: 512,
                enable_shadows: true,
                force_cpu_clusters: true,
                present_format: None,
            },
        )
        .expect("CPU-cluster Renderer3d::new failed");
        let (f2, p2, h2, a2) = upload_meshes(&mut cpu_renderer, &mut gpu);
        let scene2 = build_showcase_scene(f2, p2, h2, a2, [0.0, 0.0, 0.0]);
        let (cpu_stats, _) = cpu_renderer
            .render_frame(&mut gpu, &scene2, None)
            .expect("CPU-cluster render_frame failed");
        assert!(!cpu_stats.used_compute_clusters);
        let cpu_rgba = gpu
            .readback_rgba8(cpu_renderer.ldr_output_texture())
            .expect("CPU-cluster readback failed");
        let max_diff = origin_rgba
            .iter()
            .zip(cpu_rgba.iter())
            .map(|(&a, &b)| a.abs_diff(b))
            .max()
            .unwrap_or(0);
        assert!(
            max_diff <= 1,
            "compute vs CPU-clustered Forward+ diverged by {max_diff} channels"
        );
        cpu_renderer.destroy(&mut gpu).unwrap();
    }

    // 5. Removable DirectionalShadow3dFeature test: disabling shadows removes the cast shadow
    //    and measurably brightens the floor in the cast-shadow region!
    let mut noshadow_renderer = Renderer3d::new(
        &mut gpu,
        Renderer3dConfig {
            width,
            height,
            shadow_map_size: 512,
            enable_shadows: false,
            force_cpu_clusters: false,
            present_format: None,
        },
    )
    .expect("no-shadow Renderer3d::new failed");
    assert!(
        !noshadow_renderer
            .compiled_feature_plan()
            .feature_statuses
            .contains_key("directional_shadow_3d"),
        "DirectionalShadow3dFeature must be absent when disabled"
    );
    let (f3, p3, h3, a3) = upload_meshes(&mut noshadow_renderer, &mut gpu);
    let scene3 = build_showcase_scene(f3, p3, h3, a3, [0.0, 0.0, 0.0]);
    let (noshadow_stats, _) = noshadow_renderer
        .render_frame(&mut gpu, &scene3, None)
        .expect("no-shadow render_frame failed");
    assert!(!noshadow_stats.shadows_enabled);
    assert_eq!(noshadow_stats.shadow_draws, 0);
    let noshadow_rgba = gpu
        .readback_rgba8(noshadow_renderer.ldr_output_texture())
        .expect("no-shadow readback failed");

    // Count pixels that became significantly brighter (> 20 luminance) when shadows were removed.
    let mut shadow_affected_pixels = 0u32;
    for (s_px, ns_px) in origin_rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(noshadow_rgba.as_chunks::<4>().0.iter())
    {
        let s_lum = u32::from(s_px[0]) + u32::from(s_px[1]) + u32::from(s_px[2]);
        let ns_lum = u32::from(ns_px[0]) + u32::from(ns_px[1]) + u32::from(ns_px[2]);
        if ns_lum > s_lum + 45 {
            shadow_affected_pixels += 1;
        }
    }
    eprintln!("[gpu_3d_proof] shadow_affected_pixels={shadow_affected_pixels}");
    assert!(
        shadow_affected_pixels > 400,
        "expected directional shadow pass to darken > 400 floor/object pixels, got {shadow_affected_pixels}"
    );
    noshadow_renderer.destroy(&mut gpu).unwrap();

    // 6. Clean teardown check: zero leaked GPU handles!
    let leaked = gpu.resource_stats();
    assert_eq!(leaked.buffers, 0, "leaked buffers: {leaked:?}");
    assert_eq!(leaked.textures, 0, "leaked textures: {leaked:?}");
    assert_eq!(leaked.render_pipelines, 0, "leaked rpipes: {leaked:?}");
    assert_eq!(leaked.compute_pipelines, 0, "leaked cpipes: {leaked:?}");
    assert_eq!(leaked.bind_groups, 0, "leaked bind groups: {leaked:?}");

    // Ensure TextureFormat import stays used cleanly across feature configs.
    let _ = TextureFormat::Rgba8Unorm;
}
