//! Live GPU proofs for `engine_gpu_3d` (gated on `ENGINE_GPU_TESTS=1`).
//!
//! Proves across BOTH Mesa Vulkan (`Tier3NativeModern`, GPU `@compute` clusters + `Rgba16Float`)
//! and Mesa GL (`Tier0WebGl2Compat`, CPU/uniform cluster fallback):
//! 1. GPU `@compute` froxel light masks match CPU `assign_clusters_cpu` bit-for-bit across all 256 clusters.
//! 2. Tier1+ compute Forward+ matches forced Tier0 CPU-cluster Forward+ within ±1 channel.
//! 3. Removing `DirectionalShadow3dFeature` measurably brightens the shadowed floor footprint.
//! 4. Removing `CelOutline3dFeature` removes dark ink silhouette pixels around Cel spheres while
//!    leaving the PBR sphere completely unchanged.
//! 5. Removing `HdrBloom3dFeature` removes HDR emissive glow spread around bright highlights.
//! 6. Live `DebugView3d::ClusterHeatmap` and `WorldNormal` render distinct diagnostic buffers.
//! 7. Camera-relative `f64` world shift (`+100_000.0` m) renders 100% bit-identically to origin.

use engine_gpu::{GpuDevice, NegotiationPolicy, TextureFormat};
use engine_gpu_3d::{
    CLUSTER_COUNT, Camera3d, ClusterMasks3d, DebugView3d, DirectionalLight3d, DrawItem3d,
    Material3d, MeshHandle3d, PointLight3d, PointLightGpu3d, Renderer3d, Renderer3dConfig, Scene3d,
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
    let mut cel_pedestal = Material3d::cel([0.32, 0.36, 0.48], [0.65, 0.85, 1.0], 0.25);
    cel_pedestal.outline_width = 0.0;

    let pbr_hero = Material3d::pbr([0.84, 0.28, 0.22], 0.18, 0.22);
    let cel_hero = Material3d::cel([0.22, 0.64, 0.92], [0.85, 0.95, 1.0], 0.55);

    let mut pbr_gold = Material3d::pbr([0.96, 0.76, 0.26], 0.92, 0.18);
    // Super-white HDR emissive core so HdrBloom3dFeature produces a measurable halo!
    pbr_gold.emissive_or_rim = [1.8, 1.25, 0.25];
    let cel_emerald = Material3d::cel([0.24, 0.84, 0.48], [0.95, 1.0, 0.75], 0.50);

    Scene3d {
        camera,
        sun,
        sky_horizon: [0.46, 0.68, 0.95],
        sky_zenith: [0.08, 0.22, 0.60],
        ground_ambient: [0.12, 0.13, 0.17],
        exposure: 1.05,
        tonemap_mode: TonemapMode::AcesFitted,
        bloom_threshold: 0.95,
        bloom_intensity: 0.42,
        debug_view: DebugView3d::Lit,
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
fn forward_plus_3d_clusters_shadows_outlines_bloom_debug_and_camera_relative_live() {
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
            enable_cel_outlines: true,
            enable_bloom: true,
            force_cpu_clusters: false,
            present_format: None,
        },
    )
    .expect("Renderer3d::new failed");

    let (floor, pedestal, hero, accent) = upload_meshes(&mut renderer, &mut gpu);
    let scene_origin = build_showcase_scene(floor, pedestal, hero, accent, [0.0, 0.0, 0.0]);

    // 1. Render full-featured origin frame (shadows + cel outlines + HDR bloom)
    let (stats, timings) = renderer
        .render_frame(&mut gpu, &scene_origin, None)
        .expect("render_frame origin failed");
    assert_eq!(stats.cluster_count, CLUSTER_COUNT);
    assert_eq!(stats.active_point_lights, 4);
    assert!(stats.shadows_enabled);
    assert!(stats.cel_outlines_enabled);
    assert!(stats.bloom_enabled);
    assert_eq!(stats.shadow_draws, 6);
    assert_eq!(stats.forward_draws, 7);
    assert_eq!(stats.outline_draws, 2);
    assert_eq!(
        stats.used_compute_clusters,
        caps.has_compute && caps.has_storage_buffers
    );
    assert!(timings.is_some());

    let origin_rgba = gpu
        .readback_rgba8(renderer.ldr_output_texture())
        .expect("origin readback failed");

    let sky = rgb_at(&origin_rgba, width, 160, 8);
    let pbr = rgb_at(&origin_rgba, width, 80, 96);
    let cel = rgb_at(&origin_rgba, width, 240, 96);
    eprintln!("[gpu_3d_proof] sky={sky:?} pbr={pbr:?} cel={cel:?}");
    assert!(
        sky[2] > sky[0] + 15,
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

    // 2. GPU @compute vs CPU 256-cluster bitmask bit-exact parity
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
        assert!(gpu_masks.non_empty_clusters() > 20);
        assert_eq!(gpu_masks, cpu_masks);
    }

    // 3. Camera-relative f64 world shift (+100_000 m): 100% bit-identical RGBA!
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

    // 4. Live DebugView3d::ClusterHeatmap & WorldNormal verification
    let mut heatmap_scene = scene_origin.clone();
    heatmap_scene.debug_view = DebugView3d::ClusterHeatmap;
    let (hm_stats, _) = renderer
        .render_frame(&mut gpu, &heatmap_scene, None)
        .expect("cluster heatmap render failed");
    assert!(!hm_stats.bloom_enabled);
    assert!(!hm_stats.cel_outlines_enabled);
    let heatmap_rgba = gpu
        .readback_rgba8(renderer.ldr_output_texture())
        .expect("heatmap readback failed");
    // Count pixels showing >= 2 lights (bright green/amber/magenta) vs 0-light dark navy!
    let mut active_cluster_px = 0u32;
    let mut zero_cluster_px = 0u32;
    for px in heatmap_rgba.as_chunks::<4>().0 {
        if px[1] > 180 || px[0] > 200 {
            active_cluster_px += 1;
        } else if px[2] > px[0] && px[1] < 100 {
            zero_cluster_px += 1;
        }
    }
    eprintln!(
        "[gpu_3d_proof] cluster_heatmap active_px={active_cluster_px} zero_px={zero_cluster_px}"
    );
    assert!(
        active_cluster_px > 1000 && zero_cluster_px > 500,
        "ClusterHeatmap must visually separate active light clusters from empty clusters"
    );

    let mut normal_scene = scene_origin.clone();
    normal_scene.debug_view = DebugView3d::WorldNormal;
    let _ = renderer
        .render_frame(&mut gpu, &normal_scene, None)
        .expect("normal debug render failed");
    let normal_rgba = gpu
        .readback_rgba8(renderer.ldr_output_texture())
        .expect("normal readback failed");
    // Floor at bottom center (160, 165) has unit normal (0, +1, 0) -> linear (0.5, 1.0, 0.5) -> sRGB (~188, 255, 188).
    let floor_n = rgb_at(&normal_rgba, width, 160, 165);
    assert!(
        floor_n[1] > 245 && floor_n[0] > 170 && floor_n[0] < 205,
        "expected +Y encoded floor normal (~188,255,188), got {floor_n:?}"
    );

    renderer.destroy(&mut gpu).expect("renderer destroy failed");

    // 5. Forced Tier0 CPU-cluster parity check on Tier1+ adapters
    if caps.has_compute && caps.has_storage_buffers {
        let mut cpu_renderer = Renderer3d::new(
            &mut gpu,
            Renderer3dConfig {
                width,
                height,
                shadow_map_size: 512,
                enable_shadows: true,
                enable_cel_outlines: true,
                enable_bloom: true,
                force_cpu_clusters: true,
                present_format: None,
            },
        )
        .unwrap();
        let (f2, p2, h2, a2) = upload_meshes(&mut cpu_renderer, &mut gpu);
        let scene2 = build_showcase_scene(f2, p2, h2, a2, [0.0, 0.0, 0.0]);
        let (cpu_stats, _) = cpu_renderer.render_frame(&mut gpu, &scene2, None).unwrap();
        assert!(!cpu_stats.used_compute_clusters);
        let cpu_rgba = gpu
            .readback_rgba8(cpu_renderer.ldr_output_texture())
            .unwrap();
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

    // 6. Removable CelOutline3dFeature proof: disabling outlines removes dark ink silhouette pixels
    //    exclusively on the right (Cel) side while keeping the left (PBR) half untouched!
    let mut no_outline_renderer = Renderer3d::new(
        &mut gpu,
        Renderer3dConfig {
            width,
            height,
            shadow_map_size: 512,
            enable_shadows: true,
            enable_cel_outlines: false,
            enable_bloom: true,
            force_cpu_clusters: false,
            present_format: None,
        },
    )
    .unwrap();
    assert!(
        !no_outline_renderer
            .compiled_feature_plan()
            .feature_statuses
            .contains_key("cel_outline_3d")
    );
    let (fo, po, ho, ao) = upload_meshes(&mut no_outline_renderer, &mut gpu);
    let scene_o = build_showcase_scene(fo, po, ho, ao, [0.0, 0.0, 0.0]);
    let (no_outline_stats, _) = no_outline_renderer
        .render_frame(&mut gpu, &scene_o, None)
        .unwrap();
    assert!(!no_outline_stats.cel_outlines_enabled);
    assert_eq!(no_outline_stats.outline_draws, 0);
    let no_outline_rgba = gpu
        .readback_rgba8(no_outline_renderer.ldr_output_texture())
        .unwrap();
    let mut cel_outline_pixels = 0u32;
    let mut pbr_half_outline_diffs = 0u32;
    for y in 0..height {
        for x in 0..width {
            let a = rgb_at(&origin_rgba, width, x, y);
            let b = rgb_at(&no_outline_rgba, width, x, y);
            let la = u32::from(a[0]) + u32::from(a[1]) + u32::from(a[2]);
            let lb = u32::from(b[0]) + u32::from(b[1]) + u32::from(b[2]);
            if lb > la + 60 {
                if x >= width / 2 {
                    cel_outline_pixels += 1;
                } else {
                    pbr_half_outline_diffs += 1;
                }
            }
        }
    }
    eprintln!(
        "[gpu_3d_proof] cel_outline_pixels={cel_outline_pixels} pbr_half_outline_diffs={pbr_half_outline_diffs}"
    );
    assert!(
        cel_outline_pixels > 150,
        "expected CelOutline3dFeature to draw > 150 dark silhouette pixels on Cel side, got {cel_outline_pixels}"
    );
    assert_eq!(
        pbr_half_outline_diffs, 0,
        "CelOutline3dFeature must not darken PBR half"
    );
    no_outline_renderer.destroy(&mut gpu).unwrap();

    // 7. Removable HdrBloom3dFeature proof: disabling bloom removes HDR glow spread!
    let mut no_bloom_renderer = Renderer3d::new(
        &mut gpu,
        Renderer3dConfig {
            width,
            height,
            shadow_map_size: 512,
            enable_shadows: true,
            enable_cel_outlines: true,
            enable_bloom: false,
            force_cpu_clusters: false,
            present_format: None,
        },
    )
    .unwrap();
    assert!(
        !no_bloom_renderer
            .compiled_feature_plan()
            .feature_statuses
            .contains_key("hdr_bloom_3d")
    );
    let (fb, pb, hb, ab) = upload_meshes(&mut no_bloom_renderer, &mut gpu);
    let scene_b = build_showcase_scene(fb, pb, hb, ab, [0.0, 0.0, 0.0]);
    let (no_bloom_stats, _) = no_bloom_renderer
        .render_frame(&mut gpu, &scene_b, None)
        .unwrap();
    assert!(!no_bloom_stats.bloom_enabled);
    let no_bloom_rgba = gpu
        .readback_rgba8(no_bloom_renderer.ldr_output_texture())
        .unwrap();
    let mut bloom_glow_pixels = 0u32;
    for (b_px, nb_px) in origin_rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(no_bloom_rgba.as_chunks::<4>().0.iter())
    {
        let b_lum = u32::from(b_px[0]) + u32::from(b_px[1]) + u32::from(b_px[2]);
        let nb_lum = u32::from(nb_px[0]) + u32::from(nb_px[1]) + u32::from(nb_px[2]);
        if b_lum > nb_lum + 20 {
            bloom_glow_pixels += 1;
        }
    }
    eprintln!("[gpu_3d_proof] bloom_glow_pixels={bloom_glow_pixels}");
    assert!(
        bloom_glow_pixels > 200,
        "expected HdrBloom3dFeature to brighten > 200 halo pixels around HDR highlights, got {bloom_glow_pixels}"
    );
    no_bloom_renderer.destroy(&mut gpu).unwrap();

    // 8. Removable DirectionalShadow3dFeature proof
    let mut noshadow_renderer = Renderer3d::new(
        &mut gpu,
        Renderer3dConfig {
            width,
            height,
            shadow_map_size: 512,
            enable_shadows: false,
            enable_cel_outlines: true,
            enable_bloom: true,
            force_cpu_clusters: false,
            present_format: None,
        },
    )
    .unwrap();
    assert!(
        !noshadow_renderer
            .compiled_feature_plan()
            .feature_statuses
            .contains_key("directional_shadow_3d")
    );
    let (f3, p3, h3, a3) = upload_meshes(&mut noshadow_renderer, &mut gpu);
    let scene3 = build_showcase_scene(f3, p3, h3, a3, [0.0, 0.0, 0.0]);
    let (noshadow_stats, _) = noshadow_renderer
        .render_frame(&mut gpu, &scene3, None)
        .unwrap();
    assert!(!noshadow_stats.shadows_enabled);
    assert_eq!(noshadow_stats.shadow_draws, 0);
    let noshadow_rgba = gpu
        .readback_rgba8(noshadow_renderer.ldr_output_texture())
        .unwrap();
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
        "expected directional shadow pass to darken > 400 pixels, got {shadow_affected_pixels}"
    );
    noshadow_renderer.destroy(&mut gpu).unwrap();

    // 9. Clean teardown check: zero leaked GPU handles!
    let leaked = gpu.resource_stats();
    assert_eq!(leaked.buffers, 0, "leaked buffers: {leaked:?}");
    assert_eq!(leaked.textures, 0, "leaked textures: {leaked:?}");
    assert_eq!(leaked.render_pipelines, 0, "leaked rpipes: {leaked:?}");
    assert_eq!(leaked.compute_pipelines, 0, "leaked cpipes: {leaked:?}");
    assert_eq!(leaked.bind_groups, 0, "leaked bind groups: {leaked:?}");

    let _ = TextureFormat::Rgba8Unorm;
}
