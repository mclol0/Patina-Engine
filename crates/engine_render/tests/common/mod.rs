//! Shared fail-closed GPU backend verification, pinned-driver `SHA-256` policy, and
//! conformant-rasterizer 2D fixture/texel assertions for `gpu_2d_cross_build_pin` and `gpu_3d_m2`.
#![allow(dead_code)]

use engine_assets::{AssetServer, ImageAsset};
use engine_core::{
    Color, RenderLayer, Resources, ScalingMode, Transform, ViewportConfig, World, YSort,
};
use engine_render::{Camera2d, GpuContext, RenderSettings, Sprite, wgpu};
use glam::{IVec2, UVec2, Vec2};

/// Checked-in 64-hex `SHA-256` of the `66×38` `Rgba8Unorm` `SceneTarget` (`10,032` bytes),
/// `STRICT` on Homebase Mesa `llvmpipe` (`LLVM 21.1.8`) across `Vulkan` (Lavapipe) and `GL`.
pub const EXPECTED_2D_SCENE_SHA256: &str =
    "45f4d3b9ef7c85a11fdc58461f8f1d785f34fd65fdc0a7f7af8184400be504bb";

/// Checked-in 64-hex `SHA-256` of the `128×72` `2×` `Rgba8Unorm` composite output (`36,864` bytes),
/// `STRICT` on Homebase Mesa `llvmpipe` (`LLVM 21.1.8`) across `Vulkan` (Lavapipe) and `GL`.
pub const EXPECTED_2D_OUTPUT_SHA256: &str =
    "d1a5b420af3ab98d2ca252cd8662d3724da306d90e44cc506f58da0d973d1c91";

pub const CANONICAL_LOGICAL_SIZE: UVec2 = UVec2::new(64, 36);
pub const CANONICAL_SCENE_SIZE: UVec2 = UVec2::new(66, 38);
pub const CANONICAL_OUTPUT_SIZE: UVec2 = UVec2::new(128, 72);

pub const CANONICAL_CLEAR_RGBA: [u8; 4] = [17, 34, 51, 255];
pub const CORAL_RGBA: [u8; 4] = [221, 85, 51, 255];
pub const GOLD_RGBA: [u8; 4] = [238, 187, 34, 255];
pub const AZURE_RGBA: [u8; 4] = [51, 153, 238, 255];

/// Resolves the required `wgpu::Backend` fail-closed:
/// - Prefers non-empty `PATINA_EXPECT_GPU_BACKEND`; falls back to non-empty `WGPU_BACKEND`.
/// - Fails closed when neither is set.
/// - Explicitly rejects shorthand/API aliases (`"vk"`, `"gles"`, `"opengl"`) with a clear error
///   naming `"vulkan"` or `"gl"` and echoing the raw un-lowercased environment value.
pub fn resolve_expected_backend(
    patina_expect: Option<&str>,
    wgpu_backend: Option<&str>,
) -> Result<(&'static str, wgpu::Backend), String> {
    let patina_non_empty = patina_expect.filter(|s| !s.trim().is_empty());
    let wgpu_non_empty = wgpu_backend.filter(|s| !s.trim().is_empty());
    let (source, raw_untrimmed) = match (patina_non_empty, wgpu_non_empty) {
        (Some(raw), _) => ("PATINA_EXPECT_GPU_BACKEND", raw),
        (None, Some(raw)) => ("WGPU_BACKEND", raw),
        (None, None) => {
            return Err(
                "GPU test fail-closed: neither PATINA_EXPECT_GPU_BACKEND nor WGPU_BACKEND is set; \
                 set one explicitly to \"vulkan\" or \"gl\""
                    .to_string(),
            );
        }
    };
    match raw_untrimmed.trim().to_ascii_lowercase().as_str() {
        "vulkan" => Ok((source, wgpu::Backend::Vulkan)),
        "gl" => Ok((source, wgpu::Backend::Gl)),
        "vk" | "gles" | "opengl" => Err(format!(
            "GPU test fail-closed: unsupported backend alias {source}={raw_untrimmed:?}; \
             aliases (\"vk\", \"gles\", \"opengl\") are rejected — specify exact \"vulkan\" or \"gl\""
        )),
        _ => Err(format!(
            "GPU test fail-closed: invalid {source}={raw_untrimmed:?}; expected exact \"vulkan\" or \"gl\""
        )),
    }
}

pub fn check_expected_backend(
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

pub fn has_exact_llvm_21_1_8_token(s: &str) -> bool {
    const TOKEN: &str = "LLVM 21.1.8";
    s.match_indices(TOKEN).any(|(idx, _)| {
        let before_ok = idx == 0
            || !s[..idx]
                .chars()
                .next_back()
                .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_');
        let after_ok = !s[idx + TOKEN.len()..]
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_digit() || ch == '.');
        before_ok && after_ok
    })
}

/// Returns `true` strictly on Homebase's pinned Mesa software rasterizer (`llvmpipe` +
/// `LLVM 21.1.8`, covering both `Vulkan` Lavapipe and `GL` llvmpipe).
pub fn is_pinned_llvmpipe_llvm_21_1_8(info: &wgpu::AdapterInfo) -> bool {
    let combined = format!("{} {} {}", info.name, info.driver, info.driver_info);
    combined.to_ascii_lowercase().contains("llvmpipe") && has_exact_llvm_21_1_8_token(&combined)
}

pub fn parse_require_pinned_sha256(raw: Option<&str>) -> Result<bool, String> {
    let Some(val) = raw else {
        return Ok(false);
    };
    match val.trim().to_ascii_lowercase().as_str() {
        "" | "0" | "false" => Ok(false),
        "1" | "true" => Ok(true),
        _ => Err(format!(
            "GPU test fail-closed: invalid PATINA_REQUIRE_PINNED_SHA256={val:?}; expected \"1\" or \"0\""
        )),
    }
}

/// Evaluates whether strict 64-hex `SHA-256` verification runs for `info`, failing closed if
/// `PATINA_REQUIRE_PINNED_SHA256=1` is set on an unpinned driver (protecting Homebase against
/// silent `STRICT -> SKIP` downgrade after an `apt` Mesa/LLVM upgrade).
pub fn enforce_pinned_sha256_policy(
    info: &wgpu::AdapterInfo,
    raw_require: Option<&str>,
) -> Result<bool, String> {
    let require_pinned = parse_require_pinned_sha256(raw_require)?;
    let is_pinned = is_pinned_llvmpipe_llvm_21_1_8(info);
    if require_pinned && !is_pinned {
        return Err(format!(
            "PATINA_REQUIRE_PINNED_SHA256=1 required pinned Mesa llvmpipe (LLVM 21.1.8), \
             got unpinned adapter: backend={:?} name={:?} driver={:?} driver_info={:?}",
            info.backend, info.name, info.driver, info.driver_info
        ));
    }
    Ok(is_pinned)
}

pub fn resolve_pinned_sha256_policy_from_env(info: &wgpu::AdapterInfo) -> bool {
    let raw = std::env::var("PATINA_REQUIRE_PINNED_SHA256").ok();
    match enforce_pinned_sha256_policy(info, raw.as_deref()) {
        Ok(pinned) => pinned,
        Err(msg) => panic!("{msg}"),
    }
}

pub fn gpu_with_info() -> (GpuContext, wgpu::AdapterInfo) {
    let patina_env = std::env::var("PATINA_EXPECT_GPU_BACKEND").ok();
    let wgpu_env = std::env::var("WGPU_BACKEND").ok();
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

pub fn gpu() -> GpuContext {
    gpu_with_info().0
}

/// Pure-Rust FIPS 180-4 `SHA-256` digest returning a 64-character lowercase hex string.
pub fn sha256_hex(data: &[u8]) -> String {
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

#[inline]
pub fn canonical_ground_texel(gx: u32, gy: u32) -> [u8; 4] {
    [
        (17 * (2 + ((gx * 3 + gy * 5) % 6))) as u8,
        (17 * (5 + ((gx + gy * 2) % 6))) as u8,
        (17 * (3 + ((gx ^ gy) % 5))) as u8,
        255,
    ]
}

pub fn build_canonical_2d_fixture() -> (ViewportConfig, World, Resources) {
    let vp = ViewportConfig {
        internal_size: CANONICAL_LOGICAL_SIZE,
        scaling_mode: ScalingMode::Letterbox,
        scene_density: 1,
        clear_color: Color::from_rgba8(
            CANONICAL_CLEAR_RGBA[0],
            CANONICAL_CLEAR_RGBA[1],
            CANONICAL_CLEAR_RGBA[2],
            CANONICAL_CLEAR_RGBA[3],
        ),
        ..ViewportConfig::default()
    };

    let mut assets = AssetServer::new("");
    let mut ground_rgba = Vec::with_capacity(48 * 24 * 4);
    for gy in 0..24u32 {
        for gx in 0..48u32 {
            ground_rgba.extend_from_slice(&canonical_ground_texel(gx, gy));
        }
    }
    let ground_img = assets.insert(ImageAsset {
        width: 48,
        height: 24,
        rgba8: ground_rgba,
    });
    let coral_img = assets.insert(ImageAsset::solid(8, 12, CORAL_RGBA));
    let gold_img = assets.insert(ImageAsset::solid(8, 12, GOLD_RGBA));
    let azure_img = assets.insert(ImageAsset::solid(8, 12, AZURE_RGBA));

    let mut world = World::new();
    world.spawn((
        Sprite::new(ground_img).with_pivot(Vec2::ZERO),
        Transform::from_xy(8.0, 6.0),
        RenderLayer::GROUND,
    ));
    // Spawn out-of-order in Y so YSort ordering (gold y=26 in front of coral y=22) is exercised.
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

#[inline]
fn rgba_at(buf: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * width + x) * 4) as usize;
    [buf[idx], buf[idx + 1], buf[idx + 2], buf[idx + 3]]
}

fn check_world_texel_in_scene_and_out(
    scene_bytes: &[u8],
    out_bytes: &[u8],
    wx: u32,
    wy: u32,
    expected: [u8; 4],
    label: &str,
) -> Result<(), String> {
    let (sx, sy) = (wx + 1, wy + 1);
    let got_scene = rgba_at(scene_bytes, CANONICAL_SCENE_SIZE.x, sx, sy);
    if got_scene != expected {
        return Err(format!(
            "{label}: SceneTarget({sx}, {sy}) [world ({wx}, {wy})] expected {expected:?}, got {got_scene:?}"
        ));
    }
    for dy in 0..2u32 {
        for dx in 0..2u32 {
            let (ox, oy) = (wx * 2 + dx, wy * 2 + dy);
            let got_out = rgba_at(out_bytes, CANONICAL_OUTPUT_SIZE.x, ox, oy);
            if got_out != expected {
                return Err(format!(
                    "{label}: Output({ox}, {oy}) [2x of world ({wx}, {wy})] expected {expected:?}, got {got_out:?}"
                ));
            }
        }
    }
    Ok(())
}

/// Validates concrete conformant-rasterizer pixel invariants on **both** `scene_bytes` (`66×38`)
/// and `out_bytes` (`128×72` `2×` nearest upscale) unconditionally before any driver-specific
/// `SHA-256` check:
/// 1. Entire `1 px` outer clear margin ring on `scene_bytes` (`x in {0, 65}` or `y in {0, 37}`).
/// 2. Inner clear backdrop outside the `48×24` ground sprite + `1 px` ground boundary transitions.
/// 3. Exact Y-sort overlap texels (`gold` foot `y=26` winning over `coral` foot `y=22` on
///    `wx in 21..26, wy in 14..22`, while non-overlapped `coral` at `(20, 18)` stays `CORAL`).
/// 4. Tight `1 px` interior-vs-exterior pivot edge transitions around `coral`, `gold`, and `azure`
///    so any `±1 px` X or Y shift fails immediately in both `scene_bytes` and `out_bytes`.
pub fn check_conformant_canonical_2d_frame(
    scene_bytes: &[u8],
    out_bytes: &[u8],
) -> Result<(), String> {
    let expected_scene_len = (CANONICAL_SCENE_SIZE.x * CANONICAL_SCENE_SIZE.y * 4) as usize;
    let expected_out_len = (CANONICAL_OUTPUT_SIZE.x * CANONICAL_OUTPUT_SIZE.y * 4) as usize;
    if scene_bytes.len() != expected_scene_len {
        return Err(format!(
            "SceneTarget byte length {} != expected {}",
            scene_bytes.len(),
            expected_scene_len
        ));
    }
    if out_bytes.len() != expected_out_len {
        return Err(format!(
            "Output byte length {} != expected {}",
            out_bytes.len(),
            expected_out_len
        ));
    }

    // 1. Entire 1 px outer margin ring on SceneTarget (66x38) must remain untouched clear colour.
    for sx in 0..CANONICAL_SCENE_SIZE.x {
        for sy in [0u32, CANONICAL_SCENE_SIZE.y - 1] {
            let got = rgba_at(scene_bytes, CANONICAL_SCENE_SIZE.x, sx, sy);
            if got != CANONICAL_CLEAR_RGBA {
                return Err(format!(
                    "SceneTarget 1px margin ring dirty at ({sx}, {sy}): expected {CANONICAL_CLEAR_RGBA:?}, got {got:?}"
                ));
            }
        }
    }
    for sy in 0..CANONICAL_SCENE_SIZE.y {
        for sx in [0u32, CANONICAL_SCENE_SIZE.x - 1] {
            let got = rgba_at(scene_bytes, CANONICAL_SCENE_SIZE.x, sx, sy);
            if got != CANONICAL_CLEAR_RGBA {
                return Err(format!(
                    "SceneTarget 1px margin ring dirty at ({sx}, {sy}): expected {CANONICAL_CLEAR_RGBA:?}, got {got:?}"
                ));
            }
        }
    }

    // 2. Inner clear backdrop & 1 px ground sprite boundary transitions (ground at world 8..56 x 6..30).
    check_world_texel_in_scene_and_out(
        scene_bytes,
        out_bytes,
        0,
        0,
        CANONICAL_CLEAR_RGBA,
        "backdrop_top_left_corner",
    )?;
    check_world_texel_in_scene_and_out(
        scene_bytes,
        out_bytes,
        63,
        35,
        CANONICAL_CLEAR_RGBA,
        "backdrop_bottom_right_corner",
    )?;
    check_world_texel_in_scene_and_out(
        scene_bytes,
        out_bytes,
        7,
        6,
        CANONICAL_CLEAR_RGBA,
        "ground_left_exterior",
    )?;
    check_world_texel_in_scene_and_out(
        scene_bytes,
        out_bytes,
        8,
        5,
        CANONICAL_CLEAR_RGBA,
        "ground_top_exterior",
    )?;
    check_world_texel_in_scene_and_out(
        scene_bytes,
        out_bytes,
        8,
        6,
        canonical_ground_texel(0, 0),
        "ground_top_left_interior",
    )?;
    check_world_texel_in_scene_and_out(
        scene_bytes,
        out_bytes,
        55,
        29,
        canonical_ground_texel(47, 23),
        "ground_bottom_right_interior",
    )?;
    check_world_texel_in_scene_and_out(
        scene_bytes,
        out_bytes,
        56,
        29,
        CANONICAL_CLEAR_RGBA,
        "ground_right_exterior",
    )?;
    check_world_texel_in_scene_and_out(
        scene_bytes,
        out_bytes,
        55,
        30,
        CANONICAL_CLEAR_RGBA,
        "ground_bottom_exterior",
    )?;
    check_world_texel_in_scene_and_out(
        scene_bytes,
        out_bytes,
        33,
        16,
        canonical_ground_texel(25, 10),
        "ground_open_interior_sample",
    )?;

    // 3. Y-sort overlap: gold (foot 25,26 -> 21..29 x 14..26) MUST occlude coral (foot 22,22 -> 18..26 x 10..22).
    check_world_texel_in_scene_and_out(
        scene_bytes,
        out_bytes,
        23,
        18,
        GOLD_RGBA,
        "ysort_overlap_center_gold_wins_over_coral",
    )?;
    check_world_texel_in_scene_and_out(
        scene_bytes,
        out_bytes,
        21,
        14,
        GOLD_RGBA,
        "ysort_overlap_top_left_gold_edge",
    )?;
    check_world_texel_in_scene_and_out(
        scene_bytes,
        out_bytes,
        20,
        18,
        CORAL_RGBA,
        "coral_visible_1px_left_of_gold_overlap",
    )?;
    check_world_texel_in_scene_and_out(
        scene_bytes,
        out_bytes,
        23,
        13,
        CORAL_RGBA,
        "coral_visible_1px_above_gold_overlap",
    )?;

    // 4. Tight 1 px interior vs exterior transitions around actor pivots (any 1 px shift fails).
    // Coral: world [18..26, 10..22]
    check_world_texel_in_scene_and_out(
        scene_bytes,
        out_bytes,
        18,
        10,
        CORAL_RGBA,
        "coral_top_left_interior",
    )?;
    check_world_texel_in_scene_and_out(
        scene_bytes,
        out_bytes,
        17,
        10,
        canonical_ground_texel(9, 4),
        "coral_left_1px_exterior",
    )?;
    check_world_texel_in_scene_and_out(
        scene_bytes,
        out_bytes,
        18,
        9,
        canonical_ground_texel(10, 3),
        "coral_top_1px_exterior",
    )?;

    // Gold: world [21..29, 14..26]
    check_world_texel_in_scene_and_out(
        scene_bytes,
        out_bytes,
        28,
        25,
        GOLD_RGBA,
        "gold_bottom_right_interior",
    )?;
    check_world_texel_in_scene_and_out(
        scene_bytes,
        out_bytes,
        29,
        25,
        canonical_ground_texel(21, 19),
        "gold_right_1px_exterior",
    )?;
    check_world_texel_in_scene_and_out(
        scene_bytes,
        out_bytes,
        28,
        26,
        canonical_ground_texel(20, 20),
        "gold_bottom_1px_exterior",
    )?;

    // Azure: foot (44, 24), pivot (4, 12), size 8x12 -> world [40..48, 12..24]
    for (wx, wy, label) in [
        (40, 12, "azure_top_left_interior"),
        (47, 12, "azure_top_right_interior"),
        (40, 23, "azure_bottom_left_interior"),
        (47, 23, "azure_bottom_right_interior"),
    ] {
        check_world_texel_in_scene_and_out(scene_bytes, out_bytes, wx, wy, AZURE_RGBA, label)?;
    }
    for (wx, wy, label) in [
        (39, 12, "azure_left_1px_exterior"),
        (48, 12, "azure_right_1px_exterior"),
        (40, 11, "azure_top_1px_exterior"),
        (47, 24, "azure_bottom_1px_exterior"),
    ] {
        check_world_texel_in_scene_and_out(
            scene_bytes,
            out_bytes,
            wx,
            wy,
            canonical_ground_texel(wx - 8, wy - 6),
            label,
        )?;
    }

    Ok(())
}

pub fn assert_conformant_canonical_2d_frame(scene_bytes: &[u8], out_bytes: &[u8]) {
    if let Err(msg) = check_conformant_canonical_2d_frame(scene_bytes, out_bytes) {
        panic!("conformant 2D rasterizer assertion failed: {msg}");
    }
}

/// CPU analytical synthesis of the canonical 2D `SceneTarget` (`66×38`) and `Output` (`128×72`)
/// buffers with configurable `actor_shift` and `reverse_ysort` for unit/mutation testing.
pub fn synthesize_canonical_2d_buffers(
    actor_shift: IVec2,
    reverse_ysort: bool,
) -> (Vec<u8>, Vec<u8>) {
    let (sw, sh) = (
        CANONICAL_SCENE_SIZE.x as usize,
        CANONICAL_SCENE_SIZE.y as usize,
    );
    let mut scene = vec![CANONICAL_CLEAR_RGBA; sw * sh];

    for gy in 0..24u32 {
        for gx in 0..48u32 {
            let (wx, wy) = (8 + gx, 6 + gy);
            let (sx, sy) = ((wx + 1) as usize, (wy + 1) as usize);
            scene[sy * sw + sx] = canonical_ground_texel(gx, gy);
        }
    }

    let mut actors = [
        (22i32, 22i32, CORAL_RGBA),
        (44i32, 24i32, AZURE_RGBA),
        (25i32, 26i32, GOLD_RGBA),
    ];
    actors.sort_by_key(|a| if reverse_ysort { -a.1 } else { a.1 });
    for (fx, fy, rgba) in actors {
        for ay in 0..12i32 {
            for ax in 0..8i32 {
                let wx = fx - 4 + ax + actor_shift.x;
                let wy = fy - 12 + ay + actor_shift.y;
                let sx = wx + 1;
                let sy = wy + 1;
                if (1..65).contains(&sx) && (1..37).contains(&sy) {
                    scene[(sy as usize) * sw + (sx as usize)] = rgba;
                }
            }
        }
    }

    let mut scene_bytes = Vec::with_capacity(sw * sh * 4);
    for px in &scene {
        scene_bytes.extend_from_slice(px);
    }

    let (ow, oh) = (
        CANONICAL_OUTPUT_SIZE.x as usize,
        CANONICAL_OUTPUT_SIZE.y as usize,
    );
    let mut out_bytes = Vec::with_capacity(ow * oh * 4);
    for oy in 0..oh {
        let sy = 1 + (oy / 2);
        for ox in 0..ow {
            let sx = 1 + (ox / 2);
            out_bytes.extend_from_slice(&scene[sy * sw + sx]);
        }
    }
    (scene_bytes, out_bytes)
}

pub fn sample_adapter_info(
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

/// Formats the centralized informative `SKIP` banner printed on unpinned adapters/drivers
/// (including GitHub Actions `ubuntu-24.04` software Mesa), always reporting both `scene_sha256`
/// and `output_sha256` digests alongside `digest_matches_pinned=<bool>`.
pub fn format_unpinned_2d_sha256_skip_banner(
    suite_tag: &str,
    info: &wgpu::AdapterInfo,
    mesh3d_enabled: bool,
    scene_sha: &str,
    out_sha: &str,
    verified_invariants_note: &str,
) -> String {
    let digest_matches_pinned =
        scene_sha == EXPECTED_2D_SCENE_SHA256 && out_sha == EXPECTED_2D_OUTPUT_SHA256;
    format!(
        "[{suite_tag}] SKIP exact SHA-256 digest check on unpinned adapter/driver:          backend={:?} mesh3d={mesh3d_enabled} name={:?} driver={:?} driver_info={:?}          scene_sha256={scene_sha} output_sha256={out_sha}          digest_matches_pinned={digest_matches_pinned}          ({verified_invariants_note}; digests pinned to Mesa llvmpipe LLVM 21.1.8)",
        info.backend, info.name, info.driver, info.driver_info
    )
}
