//! Cross-build 2D `SHA-256` byte-identity and conformant-rasterizer texel pin (`ADR-0010` §6).
//!
//! Compiled unconditionally on native targets (both default 2D builds without `mesh3d` and
//! `--features mesh3d` builds).
//! - Always enforces fail-closed backend selection (`PATINA_EXPECT_GPU_BACKEND` -> `WGPU_BACKEND`).
//! - Always enforces concrete conformant-rasterizer pixel invariants on **both** `SceneTarget`
//!   (`66×38`) and `2×` `Output` (`128×72`): full `1 px` outer clear margin ring, backdrop &
//!   ground boundary transitions, Y-sort overlap winner, and `1 px` actor pivot edges.
//! - Enforces the checked-in 64-hex `SHA-256` constants strictly on Homebase's pinned Mesa
//!   `llvmpipe (LLVM 21.1.8)` Vulkan & GL drivers (failing closed when
//!   `PATINA_REQUIRE_PINNED_SHA256=1` if the driver is unpinned), and logs an explicit `SKIP`
//!   banner on unpinned CI/hardware drivers.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use common::{
    CANONICAL_OUTPUT_SIZE, EXPECTED_2D_OUTPUT_SHA256, EXPECTED_2D_SCENE_SHA256,
    assert_conformant_canonical_2d_frame, build_canonical_2d_fixture,
    check_conformant_canonical_2d_frame, check_expected_backend, enforce_pinned_sha256_policy,
    format_unpinned_2d_sha256_skip_banner, gpu_with_info, is_pinned_llvmpipe_llvm_21_1_8,
    resolve_expected_backend, resolve_pinned_sha256_policy_from_env, sample_adapter_info,
    sha256_hex, synthesize_canonical_2d_buffers,
};
use engine_core::Resources;
use engine_render::{
    ExternalTarget, RenderTarget, Renderer, extract_lighting, extract_look, extract_sprites,
    extract_view_zoom, read_texture_rgba8, wgpu,
};
use glam::IVec2;

#[test]
fn cpu_backend_fail_closed_real_homebase_driver_and_1px_shift_mutation_self_test() {
    // 1. FIPS 180-4 SHA-256 & analytical baseline check.
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let (base_scene, base_out) = synthesize_canonical_2d_buffers(IVec2::ZERO, false);
    assert_conformant_canonical_2d_frame(&base_scene, &base_out);
    assert_eq!(sha256_hex(&base_scene), EXPECTED_2D_SCENE_SHA256);
    assert_eq!(sha256_hex(&base_out), EXPECTED_2D_OUTPUT_SHA256);

    // 2. Mutation pins (Item 2): every 1 px cardinal shift, reversed Y-sort, dirty 1 px margin
    //    ring, or broken 2x output upscale MUST fail `check_conformant_canonical_2d_frame` even
    //    when `is_pinned == false`!
    for shift in [
        IVec2::new(1, 0),
        IVec2::new(-1, 0),
        IVec2::new(0, 1),
        IVec2::new(0, -1),
    ] {
        let (shifted_scene, shifted_out) = synthesize_canonical_2d_buffers(shift, false);
        assert!(
            check_conformant_canonical_2d_frame(&shifted_scene, &shifted_out).is_err(),
            "1 px actor shift {shift:?} must fail conformant-rasterizer texel assertions"
        );
    }
    let (bad_ysort_scene, bad_ysort_out) = synthesize_canonical_2d_buffers(IVec2::ZERO, true);
    assert!(
        check_conformant_canonical_2d_frame(&bad_ysort_scene, &bad_ysort_out).is_err(),
        "reversed Y-sort overlap must fail conformant-rasterizer texel assertions"
    );
    let mut dirty_margin_scene = base_scene.clone();
    dirty_margin_scene[0] = 0;
    assert!(
        check_conformant_canonical_2d_frame(&dirty_margin_scene, &base_out).is_err(),
        "dirty 1 px outer SceneTarget margin ring must fail"
    );
    let mut broken_out = base_out.clone();
    // Corrupt one upscaled gold overlap pixel in out_bytes while scene_bytes stays valid.
    let out_idx = ((18 * 2 * 128 + 23 * 2) * 4) as usize;
    broken_out[out_idx] = 0;
    assert!(
        check_conformant_canonical_2d_frame(&base_scene, &broken_out).is_err(),
        "corrupted 2x output pixel must fail even when scene_bytes is intact"
    );

    // 3. Fail-closed backend resolution & explicit alias rejection (Nit 2).
    assert!(check_expected_backend(wgpu::Backend::Vulkan, "lavapipe", None, None).is_err());
    assert!(
        check_expected_backend(wgpu::Backend::Vulkan, "lavapipe", Some(" "), Some("")).is_err()
    );
    assert_eq!(
        check_expected_backend(wgpu::Backend::Vulkan, "lavapipe", None, Some("vulkan")).unwrap(),
        wgpu::Backend::Vulkan
    );
    assert_eq!(
        check_expected_backend(wgpu::Backend::Gl, "llvmpipe", Some(""), Some("GL")).unwrap(),
        wgpu::Backend::Gl
    );
    assert_eq!(
        check_expected_backend(wgpu::Backend::Gl, "llvmpipe", Some("gl"), Some("vulkan")).unwrap(),
        wgpu::Backend::Gl
    );
    for alias in ["vk", "VK", "gles", "GLES", "opengl", "OpenGL"] {
        let err = resolve_expected_backend(Some(alias), None).unwrap_err();
        assert!(
            err.contains(alias) && err.contains("\"vulkan\"") && err.contains("\"gl\""),
            "alias {alias:?} error must echo raw value and name \"vulkan\"/\"gl\", got: {err}"
        );
    }
    let raw_mixed = "DirectX12_Custom";
    let err_invalid = resolve_expected_backend(None, Some(raw_mixed)).unwrap_err();
    assert!(
        err_invalid.contains(raw_mixed),
        "error must echo raw un-lowercased env value {raw_mixed:?}, got: {err_invalid}"
    );

    // 4. Exact real captured Homebase AdapterInfo strings (Nit 1) & unpinned rejections +
    //    `PATINA_REQUIRE_PINNED_SHA256=1` fail-closed policy (Item 1).
    let real_homebase_vk = sample_adapter_info(
        "llvmpipe (LLVM 21.1.8, 256 bits)",
        "llvmpipe",
        "Mesa 26.0.8-1ubuntu0.3 (LLVM 21.1.8)",
        wgpu::Backend::Vulkan,
    );
    let real_homebase_gl = sample_adapter_info(
        "llvmpipe (LLVM 21.1.8, 256 bits)",
        "",
        "4.5 (Core Profile) Mesa 26.0.8-1ubuntu0.3",
        wgpu::Backend::Gl,
    );
    assert!(is_pinned_llvmpipe_llvm_21_1_8(&real_homebase_vk));
    assert!(is_pinned_llvmpipe_llvm_21_1_8(&real_homebase_gl));
    assert!(enforce_pinned_sha256_policy(&real_homebase_vk, Some("1")).unwrap());
    assert!(enforce_pinned_sha256_policy(&real_homebase_gl, Some("1")).unwrap());

    let noble_updates_llvm20 = sample_adapter_info(
        "llvmpipe (LLVM 20.1.2, 256 bits)",
        "llvmpipe",
        "Mesa 25.2.8-0ubuntu0.24.04.1 (LLVM 20.1.2)",
        wgpu::Backend::Vulkan,
    );
    let gha_llvm19 = sample_adapter_info(
        "llvmpipe (LLVM 19.1.1, 256 bits)",
        "llvmpipe",
        "Mesa 24.2.8-1ubuntu1~24.04.1 (LLVM 19.1.1)",
        wgpu::Backend::Vulkan,
    );
    let llvm_21_1_80 = sample_adapter_info(
        "llvmpipe (LLVM 21.1.80, 256 bits)",
        "llvmpipe",
        "Mesa 26.0.8 (LLVM 21.1.80)",
        wgpu::Backend::Vulkan,
    );
    let llvm_21_1_8_1 = sample_adapter_info(
        "llvmpipe (LLVM 21.1.8.1, 256 bits)",
        "llvmpipe",
        "Mesa 26.0.8 (LLVM 21.1.8.1)",
        wgpu::Backend::Gl,
    );
    let hw_gpu = sample_adapter_info(
        "NVIDIA GeForce RTX 4080",
        "NVIDIA",
        "560.35.03",
        wgpu::Backend::Vulkan,
    );
    for unpinned in [
        &noble_updates_llvm20,
        &gha_llvm19,
        &llvm_21_1_80,
        &llvm_21_1_8_1,
        &hw_gpu,
    ] {
        assert!(!is_pinned_llvmpipe_llvm_21_1_8(unpinned));
        assert!(
            !enforce_pinned_sha256_policy(unpinned, None).unwrap(),
            "unset PATINA_REQUIRE_PINNED_SHA256 must permit CI SKIP on unpinned driver"
        );
        assert!(
            enforce_pinned_sha256_policy(unpinned, Some("1")).is_err(),
            "PATINA_REQUIRE_PINNED_SHA256=1 must fail closed on unpinned driver {:?}",
            unpinned.name
        );
    }
    assert!(enforce_pinned_sha256_policy(&real_homebase_vk, Some("invalid")).is_err());

    // 5. Informative SKIP banner formatting (R2.3 Item 3: both SHA-256 digests + digest_matches_pinned).
    let skip_matching = format_unpinned_2d_sha256_skip_banner(
        "gpu_2d_cross_build_pin",
        &noble_updates_llvm20,
        false,
        EXPECTED_2D_SCENE_SHA256,
        EXPECTED_2D_OUTPUT_SHA256,
        "conformant texel/overlap/margin-ring pins verified",
    );
    assert!(skip_matching.contains(&format!("scene_sha256={EXPECTED_2D_SCENE_SHA256}")));
    assert!(skip_matching.contains(&format!("output_sha256={EXPECTED_2D_OUTPUT_SHA256}")));
    assert!(skip_matching.contains("digest_matches_pinned=true"));

    let altered_sha = "0000000000000000000000000000000000000000000000000000000000000000";
    let skip_differing_out = format_unpinned_2d_sha256_skip_banner(
        "gpu_2d_cross_build_pin",
        &noble_updates_llvm20,
        true,
        EXPECTED_2D_SCENE_SHA256,
        altered_sha,
        "conformant texel/overlap/margin-ring pins verified",
    );
    assert!(skip_differing_out.contains(&format!("scene_sha256={EXPECTED_2D_SCENE_SHA256}")));
    assert!(skip_differing_out.contains(&format!("output_sha256={altered_sha}")));
    assert!(skip_differing_out.contains("digest_matches_pinned=false"));

    let skip_differing_scene = format_unpinned_2d_sha256_skip_banner(
        "gpu_3d_m2",
        &noble_updates_llvm20,
        true,
        altered_sha,
        EXPECTED_2D_OUTPUT_SHA256,
        "conformant texel/overlap/margin-ring pins + round-trip 2D byte-identity verified",
    );
    assert!(skip_differing_scene.contains(&format!("scene_sha256={altered_sha}")));
    assert!(skip_differing_scene.contains(&format!("output_sha256={EXPECTED_2D_OUTPUT_SHA256}")));
    assert!(skip_differing_scene.contains("digest_matches_pinned=false"));
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn cross_build_2d_frame_matches_checked_in_sha256_on_vulkan_and_gl() {
    let (vp, world, res) = build_canonical_2d_fixture();
    let (gpu, adapter_info) = gpu_with_info();
    let strict_pinned = resolve_pinned_sha256_policy_from_env(&adapter_info);
    let mut renderer = Renderer::new(gpu, None, &vp);

    let mut rw = Resources::new();
    extract_look(&world, &res, &mut rw);
    extract_lighting(&world, &res, &mut rw);
    extract_sprites(&world, &res, &mut rw);
    extract_view_zoom(&world, &res, &mut rw);
    #[cfg(feature = "mesh3d")]
    {
        engine_render::mesh3d::extract_mesh3d(&world, &res, &mut rw);
        assert!(
            rw.get::<engine_render::mesh3d::ExtractedScene3d>()
                .is_none(),
            "ExtractedScene3d must remain absent in pure 2D worlds"
        );
    }

    let out_tex = renderer
        .gpu()
        .device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("gpu_2d_cross_build_pin_out"),
            size: wgpu::Extent3d {
                width: CANONICAL_OUTPUT_SIZE.x,
                height: CANONICAL_OUTPUT_SIZE.y,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
    let target = RenderTarget::External(ExternalTarget {
        view: out_tex.create_view(&wgpu::TextureViewDescriptor::default()),
        size: CANONICAL_OUTPUT_SIZE,
        format: wgpu::TextureFormat::Rgba8Unorm,
    });

    let stats = renderer.render_frame(&rw, &res, &target);
    assert!(stats.rendered);
    assert_eq!(stats.sprites.drawn, 4);
    assert_eq!(stats.scale, 2);
    #[cfg(feature = "mesh3d")]
    assert_eq!(renderer.mesh3d_stats(), Default::default());

    let scene_bytes =
        read_texture_rgba8(renderer.gpu(), renderer.scene_target().color_texture()).unwrap();
    let out_bytes = read_texture_rgba8(renderer.gpu(), &out_tex).unwrap();

    // Unconditional conformant-rasterizer texel, Y-sort overlap, 1 px margin ring, and 2x output
    // upscale assertions on BOTH pinned and unpinned/CI drivers!
    assert_conformant_canonical_2d_frame(&scene_bytes, &out_bytes);

    let scene_sha = sha256_hex(&scene_bytes);
    let out_sha = sha256_hex(&out_bytes);
    let mesh3d_enabled = cfg!(feature = "mesh3d");

    if strict_pinned {
        assert_eq!(
            scene_sha,
            EXPECTED_2D_SCENE_SHA256,
            "2D SceneTarget SHA-256 mismatch on pinned driver backend={:?} (mesh3d={mesh3d_enabled})",
            renderer.gpu().backend()
        );
        assert_eq!(
            out_sha,
            EXPECTED_2D_OUTPUT_SHA256,
            "2D composite output SHA-256 mismatch on pinned driver backend={:?} (mesh3d={mesh3d_enabled})",
            renderer.gpu().backend()
        );
        println!(
            "[gpu_2d_cross_build_pin] STRICT SHA-256 verified on pinned driver: backend={:?} mesh3d={mesh3d_enabled} name={:?} scene_sha256={scene_sha} output_sha256={out_sha}",
            adapter_info.backend, adapter_info.name
        );
    } else {
        println!(
            "{}",
            format_unpinned_2d_sha256_skip_banner(
                "gpu_2d_cross_build_pin",
                &adapter_info,
                mesh3d_enabled,
                &scene_sha,
                &out_sha,
                "conformant texel/overlap/margin-ring pins verified",
            )
        );
    }
}
