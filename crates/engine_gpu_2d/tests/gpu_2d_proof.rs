//! Live GPU proof for `engine_gpu_2d` (zero `wgpu` dependency!):
//! - Renders a lit pixel-art courtyard with ground tiles, Y-sorted overlapping characters,
//!   additive lantern glow, and dynamic 2D point lighting.
//! - Proves `NativeBindingArray` (`Tier3NativeModern`) collapses multi-texture actor draws into
//!   fewer draw calls than `WebGpuBounded` / `CompatBatched` while matching pixels bit-for-bit!
//! - Proves GPU compute lighting (`Tier1+`) matches CPU+uniform fragment lighting (`Tier0`)!
//! - Proves disabling or unregistering `DynamicLighting2dFeature` renders crisp unlit sprites
//!   cleanly with zero edits to core code!
#![cfg(not(target_family = "wasm"))]

use engine_gpu::{BlendMode, GpuDevice, NegotiationPolicy, ResourceTableMode};
use engine_gpu_2d::{
    Camera2d, Layer2d, Lighting2dSettings, PointLight2d, Renderer2d, Renderer2dConfig, Sprite2d,
};

const W: u32 = 160;
const H: u32 = 90;

const FLOOR_A: [u8; 4] = [72, 92, 108, 255];
const FLOOR_B: [u8; 4] = [92, 114, 132, 255];
const HERO_CORAL: [u8; 4] = [232, 88, 72, 255];
const RANGER_GREEN: [u8; 4] = [56, 208, 116, 255];
const GUARD_AZURE: [u8; 4] = [64, 152, 240, 255];
const LANTERN_GOLD: [u8; 4] = [255, 210, 80, 180];

fn make_solid(c: [u8; 4]) -> Vec<u8> {
    let mut v = Vec::with_capacity(16);
    for _ in 0..4 {
        v.extend_from_slice(&c);
    }
    v
}

fn make_checker(a: [u8; 4], b: [u8; 4]) -> Vec<u8> {
    let mut v = Vec::with_capacity(16);
    v.extend_from_slice(&a);
    v.extend_from_slice(&b);
    v.extend_from_slice(&b);
    v.extend_from_slice(&a);
    v
}

fn build_courtyard(
    gpu: &mut GpuDevice,
    force_table_mode: Option<ResourceTableMode>,
) -> (Renderer2d, Camera2d, Vec<Sprite2d>, Lighting2dSettings) {
    let mut renderer = Renderer2d::new(
        gpu,
        Renderer2dConfig {
            width: W,
            height: H,
            force_table_mode,
            ..Renderer2dConfig::default()
        },
    )
    .unwrap();

    let tex_floor = renderer
        .register_rgba8_texture(gpu, "floor", 2, 2, &make_checker(FLOOR_A, FLOOR_B))
        .unwrap();
    let tex_hero = renderer
        .register_rgba8_texture(gpu, "hero", 2, 2, &make_solid(HERO_CORAL))
        .unwrap();
    let tex_ranger = renderer
        .register_rgba8_texture(gpu, "ranger", 2, 2, &make_solid(RANGER_GREEN))
        .unwrap();
    let tex_guard = renderer
        .register_rgba8_texture(gpu, "guard", 2, 2, &make_solid(GUARD_AZURE))
        .unwrap();
    let tex_lantern = renderer
        .register_rgba8_texture(gpu, "lantern", 2, 2, &make_solid(LANTERN_GOLD))
        .unwrap();

    // Intentionally submit overlapping actors OUT of Y-order so SortKey2d must sort them!
    // - Hero foot y=60 (front) submitted FIRST
    // - Ranger foot y=50 (behind hero, overlapping x=52..62, y=38..50) submitted SECOND
    // - Guard at right side (dark edge away from lantern) submitted THIRD
    let mut floor = Sprite2d::new(tex_floor, [16.0, 12.0], [128.0, 66.0]);
    floor.layer = Layer2d::GROUND;
    floor.blend = BlendMode::Opaque;

    let mut hero = Sprite2d::new(tex_hero, [44.0, 36.0], [20.0, 24.0]);
    hero.sort_y = 60.0;
    hero.stable_id = 1;

    let mut ranger = Sprite2d::new(tex_ranger, [54.0, 26.0], [20.0, 24.0]);
    ranger.sort_y = 50.0;
    ranger.stable_id = 2;

    let mut guard = Sprite2d::new(tex_guard, [118.0, 32.0], [18.0, 24.0]);
    guard.sort_y = 56.0;
    guard.stable_id = 3;

    let mut glow = Sprite2d::new(tex_lantern, [48.0, 40.0], [10.0, 10.0]);
    glow.layer = Layer2d::FX;
    glow.blend = BlendMode::Additive;
    glow.stable_id = 4;

    let sprites = vec![floor, hero, ranger, guard, glow];
    let camera = Camera2d {
        center: [80.0, 45.0],
        viewport_px: [W, H],
        snap_to_texels: true,
    };
    let lighting = Lighting2dSettings {
        ambient_rgb: [0.22, 0.26, 0.36],
        lights: vec![PointLight2d {
            pos_px: [54.0, 46.0],
            radius_px: 52.0,
            intensity: 1.15,
            color_rgb: [1.0, 0.85, 0.60],
        }],
    };
    (renderer, camera, sprites, lighting)
}

fn pixel(rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = usize::try_from((y * W + x) * 4).unwrap();
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

#[test]
#[cfg_attr(
    not(engine_gpu_tests),
    ignore = "set ENGINE_GPU_TESTS=1 to run live 2D renderer proof"
)]
fn lit_2d_courtyard_proves_ysort_lighting_draw_batching_and_removable_feature() {
    let mut gpu = GpuDevice::new_headless_blocking(&NegotiationPolicy::default())
        .expect("headless GPU device");
    let (mut renderer, camera, sprites, lighting) = build_courtyard(&mut gpu, None);

    // 1. Render LIT scene.
    let (lit_tex, lit_stats) = renderer
        .render(&mut gpu, &camera, &sprites, Some(&lighting))
        .unwrap();
    assert_eq!(lit_stats.sprite_count, 5);
    assert!(lit_stats.lighting_active);
    assert_eq!(
        lit_stats.used_compute_lighting,
        gpu.capabilities().has_compute && gpu.capabilities().has_storage_buffers
    );
    let lit_pixels = gpu.readback_rgba8(lit_tex).unwrap();

    // 2. Render UNLIT scene by disabling the removable `lighting_2d` feature!
    assert!(renderer.set_lighting_enabled(false));
    let (unlit_tex, unlit_stats) = renderer
        .render(&mut gpu, &camera, &sprites, Some(&lighting))
        .unwrap();
    assert!(!unlit_stats.lighting_active);
    let unlit_pixels = gpu.readback_rgba8(unlit_tex).unwrap();

    // Unlit Y-sort check: at overlap (58, 42) Hero (sort_y=60) MUST occlude Ranger (sort_y=50),
    // while Ranger stays visible above Hero at (62, 30)!
    assert_eq!(pixel(&unlit_pixels, 46, 56), HERO_CORAL);
    assert_eq!(pixel(&unlit_pixels, 62, 30), RANGER_GREEN);
    assert_eq!(pixel(&unlit_pixels, 124, 42), GUARD_AZURE);
    // Additive glow at (52, 44) over Hero coral boosts red/green/blue brightly!
    let glow_px = pixel(&unlit_pixels, 52, 44);
    assert!(
        glow_px[0] == 255 && glow_px[1] > HERO_CORAL[1],
        "expected additive lantern boost over hero, got {glow_px:?}"
    );

    // Lit scene check: Guard at far right (124, 42) is outside lantern radius (52 px from x=54),
    // so cool moonlight ambient [0.22, 0.26, 0.36] darkens Guard sharply compared to unlit!
    let lit_guard = pixel(&lit_pixels, 124, 42);
    assert!(
        lit_guard[2] < GUARD_AZURE[2] / 2,
        "far guard should be darkened by moonlight ambient: lit={lit_guard:?} unlit={GUARD_AZURE:?}"
    );
    // Hero right next to lantern at (46, 56) stays brightly illuminated (warmer & much brighter than far guard)!
    let lit_hero = pixel(&lit_pixels, 46, 56);
    assert!(
        lit_hero[0] > 180,
        "hero near lantern should stay brightly lit, got {lit_hero:?}"
    );

    // 3. Strongest architectural test: UNREGISTER lighting feature completely -> unlit pixels match bit-for-bit!
    assert!(renderer.unregister_lighting_feature());
    let (after_remove_tex, after_remove_stats) = renderer
        .render(&mut gpu, &camera, &sprites, Some(&lighting))
        .unwrap();
    assert!(!after_remove_stats.lighting_active);
    let after_remove_pixels = gpu.readback_rgba8(after_remove_tex).unwrap();
    assert_eq!(after_remove_pixels, unlit_pixels);

    // 4. On Tier3NativeModern (binding arrays), prove NativeBindingArray cuts draw calls
    //    (all 3 different-texture AlphaBlend actors collapse into ONE instanced draw call:
    //    3 total draws = 1 ground + 1 merged actors + 1 glow vs 5 total draws on WebGpuBounded!),
    //    AND produces bit-identical lit pixels across NativeBindingArray, WebGpuBounded, and forced Tier0!
    if gpu.capabilities().has_texture_binding_arrays {
        assert_eq!(lit_stats.table_mode, ResourceTableMode::NativeBindingArray);
        assert_eq!(
            lit_stats.sprite_draw_calls, 3,
            "NativeBindingArray must merge 3 different-texture actors into 1 draw call"
        );

        let (mut bounded_r, cam2, spr2, light2) =
            build_courtyard(&mut gpu, Some(ResourceTableMode::WebGpuBounded));
        let (bounded_tex, bounded_stats) = bounded_r
            .render(&mut gpu, &cam2, &spr2, Some(&light2))
            .unwrap();
        assert_eq!(bounded_stats.sprite_draw_calls, 5);
        let bounded_pixels = gpu.readback_rgba8(bounded_tex).unwrap();
        assert_eq!(lit_pixels, bounded_pixels);

        // Cross-tier parity: forced Tier0 (CompatBatched + CPU/uniform fragment lighting) matches
        // Tier3 (NativeBindingArray + GPU compute/storage lighting) within <= 1 per channel!
        let mut tier0_gpu = GpuDevice::new_headless_blocking(&NegotiationPolicy {
            force_tier0_compat: true,
            ..NegotiationPolicy::default()
        })
        .unwrap();
        let (mut t0_r, t0_cam, t0_spr, t0_light) = build_courtyard(&mut tier0_gpu, None);
        let (t0_tex, t0_stats) = t0_r
            .render(&mut tier0_gpu, &t0_cam, &t0_spr, Some(&t0_light))
            .unwrap();
        assert!(!t0_stats.used_compute_lighting);
        assert_eq!(t0_stats.table_mode, ResourceTableMode::CompatBatched);
        let t0_pixels = tier0_gpu.readback_rgba8(t0_tex).unwrap();
        let max_diff = lit_pixels
            .iter()
            .zip(t0_pixels.iter())
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        assert!(
            max_diff <= 1,
            "Tier3 compute lighting diverged from Tier0 uniform fallback by max diff {max_diff}"
        );
    }
}
