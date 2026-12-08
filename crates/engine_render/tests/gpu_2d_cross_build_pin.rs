//! Cross-build 2D `SHA-256` byte-identity pin (`ADR-0010` §6 Standing Gate #1).
//!
//! Compiled unconditionally on native targets (both default 2D builds without `mesh3d` and
//! `--features mesh3d` builds). Renders a deterministic integer-snapped 2D scene (`64×36` logical
//! `SceneTarget` `66×38` + `2×` `128×72` `Rgba8Unorm` composite output with ground + 3 Y-sorted
//! overlapping actor sprites).
//!
//! - Fails closed whenever `gpu()` runs without a valid explicit backend expectation
//!   (`PATINA_EXPECT_GPU_BACKEND`, falling back to `WGPU_BACKEND` when unset).
//! - On Homebase's pinned Mesa software driver (`llvmpipe` + `LLVM 21.1.8` across both `Vulkan`
//!   Lavapipe and `GL` llvmpipe), strictly asserts the checked-in 64-hex `SHA-256` constants
//!   across default-Vulkan, default-GL, `mesh3d`-Vulkan, and `mesh3d`-GL.
//! - On unpinned adapters or other Mesa/LLVM versions (such as GitHub Actions `ubuntu-24.04` apt
//!   Mesa), still enforces the backend assertion and verifies rendered 2D readback geometry while
//!   logging an explicit `SKIP` banner instead of weakening the pinned 64-hex digest.
#![cfg(not(target_arch = "wasm32"))]

use engine_assets::{AssetServer, ImageAsset};
use engine_core::{
    Color, RenderLayer, Resources, ScalingMode, Transform, ViewportConfig, World, YSort,
};
use engine_render::{
    Camera2d, ExternalTarget, GpuContext, RenderSettings, RenderTarget, Renderer, Sprite,
    extract_lighting, extract_look, extract_sprites, extract_view_zoom, read_texture_rgba8, wgpu,
};
use glam::{UVec2, Vec2};

/// Checked-in 64-hex `SHA-256` of the `66×38` `Rgba8Unorm` `SceneTarget` (`10,032` bytes),
/// pinned to Mesa `llvmpipe` (`LLVM 21.1.8`) across both `Vulkan` (Lavapipe) and `GL` (`llvmpipe`).
pub const EXPECTED_2D_SCENE_SHA256: &str =
    "45f4d3b9ef7c85a11fdc58461f8f1d785f34fd65fdc0a7f7af8184400be504bb";

/// Checked-in 64-hex `SHA-256` of the `128×72` `2×` `Rgba8Unorm` composite output (`36,864` bytes),
/// pinned to Mesa `llvmpipe` (`LLVM 21.1.8`) across both `Vulkan` (Lavapipe) and `GL` (`llvmpipe`).
pub const EXPECTED_2D_OUTPUT_SHA256: &str =
    "d1a5b420af3ab98d2ca252cd8662d3724da306d90e44cc506f58da0d973d1c91";

const LOGICAL_SIZE: UVec2 = UVec2::new(64, 36);
const OUTPUT_SIZE: UVec2 = UVec2::new(128, 72);

/// Resolves the required `wgpu::Backend` fail-closed: prefers non-empty
/// `PATINA_EXPECT_GPU_BACKEND`, falls back to non-empty `WGPU_BACKEND`, and returns `Err` when
/// neither is set or when the configured value is not `"vulkan"` or `"gl"`.
fn resolve_expected_backend(
    patina_expect: Option<&str>,
    wgpu_backend: Option<&str>,
) -> Result<(&'static str, wgpu::Backend), String> {
    let patina_clean = patina_expect.map(str::trim).filter(|s| !s.is_empty());
    let wgpu_clean = wgpu_backend.map(str::trim).filter(|s| !s.is_empty());
    let (source, raw) = match (patina_clean, wgpu_clean) {
        (Some(val), _) => ("PATINA_EXPECT_GPU_BACKEND", val),
        (None, Some(val)) => ("WGPU_BACKEND", val),
        (None, None) => {
            return Err(
                "GPU test fail-closed: neither PATINA_EXPECT_GPU_BACKEND nor WGPU_BACKEND is set; \
                 set one explicitly to \"vulkan\" or \"gl\""
                    .to_string(),
            );
        }
    };
    match raw.to_ascii_lowercase().as_str() {
        "vulkan" => Ok((source, wgpu::Backend::Vulkan)),
        "gl" => Ok((source, wgpu::Backend::Gl)),
        other => Err(format!(
            "GPU test fail-closed: invalid {source}={other:?}; expected \"vulkan\" or \"gl\""
        )),
    }
}

fn check_expected_backend(
    actual: wgpu::Backend,
    adapter_name: &str,
    patina_expect: Option<&str>,
    wgpu_backend: Option<&str>,
) -> Result<wgpu::Backend, String> {
    let (source, expected) = resolve_expected_backend(patina_expect, wgpu_backend)?;
    if actual == expected {
        Ok(expected)
    } else {
        Err(format!(
            "{source} required {expected:?} adapter, got {actual:?} ({adapter_name})"
        ))
    }
}

fn has_exact_llvm_21_1_8_token(s: &str) -> bool {
    const TOKEN: &str = "LLVM 21.1.8";
    s.match_indices(TOKEN).any(|(idx, _)| {
        !s[idx + TOKEN.len()..]
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_digit() || ch == '.')
    })
}

/// Returns `true` strictly on Homebase's pinned Mesa software rasterizer (`llvmpipe` +
/// `LLVM 21.1.8`, covering both `Vulkan` Lavapipe and `GL` llvmpipe).
fn is_pinned_llvmpipe_llvm_21_1_8(info: &wgpu::AdapterInfo) -> bool {
    let combined = format!("{} {} {}", info.name, info.driver, info.driver_info);
    combined.to_ascii_lowercase().contains("llvmpipe") && has_exact_llvm_21_1_8_token(&combined)
}

fn gpu_with_info() -> (GpuContext, wgpu::AdapterInfo) {
    let patina_env = std::env::var("PATINA_EXPECT_GPU_BACKEND").ok();
    let wgpu_env = std::env::var("WGPU_BACKEND").ok();
    // Fail closed before adapter selection if neither env var specifies `"vulkan"` or `"gl"`.
    if let Err(msg) = resolve_expected_backend(patina_env.as_deref(), wgpu_env.as_deref()) {
        panic!("{msg}");
    }
    let gpu = pollster::block_on(GpuContext::new_headless(&RenderSettings::default()))
        .expect("a GPU adapter is required for ENGINE_GPU_TESTS");
    let info = gpu.adapter.get_info();
    println!(
        "[gpu_backend] backend={:?} name={} driver={} driver_info={}",
        info.backend, info.name, info.driver, info.driver_info
    );
    if let Err(msg) = check_expected_backend(
        info.backend,
        &info.name,
        patina_env.as_deref(),
        wgpu_env.as_deref(),
    ) {
        panic!("{msg}");
    }
    (gpu, info)
}

/// Pure-Rust FIPS 180-4 `SHA-256` digest returning a 64-character lowercase hex string.
fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64) * 8;
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0x00);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (word, bytes) in w.iter_mut().take(16).zip(chunk.as_chunks::<4>().0) {
            *word = u32::from_be_bytes(*bytes);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = String::with_capacity(64);
    for word in h {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{word:08x}");
    }
    out
}

fn build_canonical_2d_fixture() -> (ViewportConfig, World, Resources) {
    let vp = ViewportConfig {
        internal_size: LOGICAL_SIZE,
        scaling_mode: ScalingMode::Letterbox,
        scene_density: 1,
        clear_color: Color::from_rgba8(17, 34, 51, 255),
        ..ViewportConfig::default()
    };

    let mut assets = AssetServer::new("");
    let mut ground_rgba = Vec::with_capacity(48 * 24 * 4);
    for gy in 0..24u32 {
        for gx in 0..48u32 {
            ground_rgba.extend_from_slice(&[
                (17 * (2 + ((gx * 3 + gy * 5) % 6))) as u8,
                (17 * (5 + ((gx + gy * 2) % 6))) as u8,
                (17 * (3 + ((gx ^ gy) % 5))) as u8,
                255,
            ]);
        }
    }
    let ground_img = assets.insert(ImageAsset {
        width: 48,
        height: 24,
        rgba8: ground_rgba,
    });
    let coral_img = assets.insert(ImageAsset::solid(8, 12, [221, 85, 51, 255]));
    let gold_img = assets.insert(ImageAsset::solid(8, 12, [238, 187, 34, 255]));
    let azure_img = assets.insert(ImageAsset::solid(8, 12, [51, 153, 238, 255]));

    let mut world = World::new();
    world.spawn((
        Sprite::new(ground_img).with_pivot(Vec2::ZERO),
        Transform::from_xy(8.0, 6.0),
        RenderLayer::GROUND,
    ));
    // Spawn out-of-order in Y so YSort ordering is actively exercised.
    for (img, x, y) in [
        (gold_img, 25.0, 26.0),
        (coral_img, 22.0, 22.0),
        (azure_img, 44.0, 24.0),
    ] {
        world.spawn((
            Sprite::new(img).with_pivot(Vec2::new(4.0, 12.0)),
            Transform::from_xy(x, y),
            RenderLayer::ACTORS,
            YSort::default(),
        ));
    }

    let mut res = Resources::new();
    res.insert(vp.clone());
    res.insert(Camera2d::new(Vec2::new(32.0, 18.0)));
    res.insert(assets);
    (vp, world, res)
}

fn sample_adapter_info(
    name: &str,
    driver: &str,
    driver_info: &str,
    backend: wgpu::Backend,
) -> wgpu::AdapterInfo {
    wgpu::AdapterInfo {
        name: name.to_string(),
        vendor: 0,
        device: 0,
        device_type: wgpu::DeviceType::Cpu,
        device_pci_bus_id: String::new(),
        driver: driver.to_string(),
        driver_info: driver_info.to_string(),
        backend,
        subgroup_min_size: 4,
        subgroup_max_size: 64,
        transient_saves_memory: None,
        limit_bucket: None,
    }
}

#[test]
fn cpu_sha256_fail_closed_backend_and_pinned_driver_self_test() {
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(EXPECTED_2D_SCENE_SHA256.len(), 64);
    assert_eq!(EXPECTED_2D_OUTPUT_SHA256.len(), 64);

    // R2.1 Item 2: Fail-closed backend resolution & fallback tests.
    assert!(
        check_expected_backend(wgpu::Backend::Vulkan, "lavapipe", None, None).is_err(),
        "(None, None) must fail closed"
    );
    assert!(
        check_expected_backend(wgpu::Backend::Vulkan, "lavapipe", Some(" "), Some("")).is_err(),
        "empty/whitespace env vars must fail closed"
    );
    assert_eq!(
        check_expected_backend(wgpu::Backend::Vulkan, "lavapipe", None, Some("vulkan")).unwrap(),
        wgpu::Backend::Vulkan,
        "(None, Some(vulkan)) must fall back to WGPU_BACKEND"
    );
    assert_eq!(
        check_expected_backend(wgpu::Backend::Gl, "llvmpipe", Some(""), Some("GL")).unwrap(),
        wgpu::Backend::Gl,
        "empty PATINA_EXPECT_GPU_BACKEND must fall back to WGPU_BACKEND"
    );
    assert_eq!(
        check_expected_backend(wgpu::Backend::Gl, "llvmpipe", Some("gl"), Some("vulkan")).unwrap(),
        wgpu::Backend::Gl,
        "PATINA_EXPECT_GPU_BACKEND must take precedence over WGPU_BACKEND"
    );
    assert!(
        check_expected_backend(wgpu::Backend::Gl, "llvmpipe", Some("vulkan"), Some("gl")).is_err(),
        "adapter mismatch against PATINA_EXPECT_GPU_BACKEND must fail"
    );
    assert!(
        check_expected_backend(wgpu::Backend::Gl, "llvmpipe", None, Some("vulkan")).is_err(),
        "adapter mismatch against WGPU_BACKEND fallback must fail"
    );
    assert!(
        check_expected_backend(
            wgpu::Backend::Vulkan,
            "lavapipe",
            Some("dx12"),
            Some("vulkan")
        )
        .is_err(),
        "invalid PATINA_EXPECT_GPU_BACKEND must fail closed"
    );
    assert!(
        check_expected_backend(wgpu::Backend::Vulkan, "lavapipe", None, Some("vulkan,gl")).is_err(),
        "ambiguous multi-backend WGPU_BACKEND list must fail closed"
    );

    // R2.1 Item 3: Pinned Mesa llvmpipe LLVM 21.1.8 detection vs unpinned CI / hardware drivers.
    let homebase_vk = sample_adapter_info(
        "llvmpipe (LLVM 21.1.8, 256 bits)",
        "llvmpipe",
        "Mesa 25.3.0 (LLVM 21.1.8)",
        wgpu::Backend::Vulkan,
    );
    let homebase_gl = sample_adapter_info(
        "llvmpipe (LLVM 21.1.8, 256 bits)",
        "",
        "",
        wgpu::Backend::Gl,
    );
    assert!(is_pinned_llvmpipe_llvm_21_1_8(&homebase_vk));
    assert!(is_pinned_llvmpipe_llvm_21_1_8(&homebase_gl));

    let gha_ubuntu24_llvm19 = sample_adapter_info(
        "llvmpipe (LLVM 19.1.1, 256 bits)",
        "llvmpipe",
        "Mesa 24.2.8-1ubuntu1~24.04.1 (LLVM 19.1.1)",
        wgpu::Backend::Vulkan,
    );
    let gha_ubuntu24_llvm17 = sample_adapter_info(
        "llvmpipe (LLVM 17.0.6, 256 bits)",
        "llvmpipe",
        "Mesa 24.0.9-0ubuntu0.3 (LLVM 17.0.6)",
        wgpu::Backend::Gl,
    );
    let prefix_collision = sample_adapter_info(
        "llvmpipe (LLVM 21.1.80, 256 bits)",
        "llvmpipe",
        "",
        wgpu::Backend::Vulkan,
    );
    let hw_gpu = sample_adapter_info(
        "NVIDIA GeForce RTX 4080",
        "NVIDIA",
        "560.35.03",
        wgpu::Backend::Vulkan,
    );
    assert!(!is_pinned_llvmpipe_llvm_21_1_8(&gha_ubuntu24_llvm19));
    assert!(!is_pinned_llvmpipe_llvm_21_1_8(&gha_ubuntu24_llvm17));
    assert!(!is_pinned_llvmpipe_llvm_21_1_8(&prefix_collision));
    assert!(!is_pinned_llvmpipe_llvm_21_1_8(&hw_gpu));
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn cross_build_2d_frame_matches_checked_in_sha256_on_vulkan_and_gl() {
    let (vp, world, res) = build_canonical_2d_fixture();
    let (gpu, adapter_info) = gpu_with_info();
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
                width: OUTPUT_SIZE.x,
                height: OUTPUT_SIZE.y,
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
        size: OUTPUT_SIZE,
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
    assert_eq!(scene_bytes.len(), 66 * 38 * 4);
    assert_eq!(out_bytes.len(), 128 * 72 * 4);
    assert!(
        scene_bytes
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| *px != [17, 34, 51, 255]),
        "rendered 2D SceneTarget must contain non-clear sprite pixels"
    );

    let scene_sha = sha256_hex(&scene_bytes);
    let out_sha = sha256_hex(&out_bytes);
    let mesh3d_enabled = cfg!(feature = "mesh3d");

    if is_pinned_llvmpipe_llvm_21_1_8(&adapter_info) {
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
            "[gpu_2d_cross_build_pin] SKIP exact SHA-256 digest check on unpinned adapter/driver: backend={:?} mesh3d={mesh3d_enabled} name={:?} driver={:?} driver_info={:?} scene_sha256={scene_sha} output_sha256={out_sha} (digests pinned to Mesa llvmpipe LLVM 21.1.8)",
            adapter_info.backend, adapter_info.name, adapter_info.driver, adapter_info.driver_info
        );
    }
}
