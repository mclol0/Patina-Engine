//! GPU readback tests for 2D atomic `SortingGroup`s and hardware stencil `SpriteMask`s
//! (unlit RGBA, indexed palette masks, multi-channel isolation, and Lit World2d proxy lighting).
//!
//! Run with:
//! `ENGINE_GPU_TESTS=1 cargo test -p engine_render --test gpu_sorting_masks -- --test-threads=1`
//! (add `WGPU_BACKEND=gl` to exercise the Mesa GL / WebGL2-class path).
#![cfg(not(target_family = "wasm"))]

use engine_assets::{AssetServer, ImageAsset, PaletteAsset};
use engine_core::{
    Color, GlobalTransform, RenderLayer, Resources, ScalingMode, SortingGroup, SpriteMask,
    SpriteMaskInteraction, Transform, ViewportConfig, World, YSort,
};
use engine_ecs::{Parent, propagate_transforms_and_visibility};
use engine_render::{
    Camera2d, DirectionalLight, ExternalTarget, GpuContext, LightReference, LightingSettings,
    LightingTier, LookQuality, LookSettings, Renderer, ShadowSettings, SkyLight, Sprite,
    extract_lighting, extract_look, extract_sprites, read_texture_rgba8,
};
use glam::{UVec2, Vec2, Vec3};

mod common;

type Rgba = [u8; 4];

const CLEAR: Rgba = [16, 20, 28, 255];
const RED: Rgba = [240, 48, 48, 255];
const GREEN: Rgba = [48, 224, 96, 255];
const BLUE: Rgba = [48, 112, 240, 255];
const YELLOW: Rgba = [248, 216, 48, 255];
const TEAL: Rgba = [32, 184, 176, 255];
const SIZE: UVec2 = UVec2::new(64, 64);

fn gpu() -> GpuContext {
    common::gpu()
}

fn viewport() -> ViewportConfig {
    ViewportConfig {
        internal_size: SIZE,
        scaling_mode: ScalingMode::Letterbox,
        clear_color: Color::from_rgba8(CLEAR[0], CLEAR[1], CLEAR[2], CLEAR[3]),
        ..ViewportConfig::default()
    }
}

fn output_texture(gpu: &GpuContext, size: UVec2, format: wgpu::TextureFormat) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sorting_masks_readback"),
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
    })
}

fn render_world_to_pixels(
    gpu: GpuContext,
    world: &mut World,
    res: &mut Resources,
) -> (Vec<u8>, UVec2) {
    propagate_transforms_and_visibility(world, res);

    let mut render_world = Resources::new();
    extract_look(world, res, &mut render_world);
    extract_lighting(world, res, &mut render_world);
    extract_sprites(world, res, &mut render_world);

    let vp = res
        .get::<ViewportConfig>()
        .cloned()
        .unwrap_or_else(viewport);
    let mut renderer = Renderer::new(gpu, None, &vp);
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let texture = output_texture(renderer.gpu(), SIZE, format);
    let target = ExternalTarget {
        view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
        size: SIZE,
        format,
    };
    renderer.render_to_external(&render_world, res, &target);
    let pixels = read_texture_rgba8(renderer.gpu(), &texture).expect("readback rgba8");
    (pixels, SIZE)
}

fn pixel(pixels: &[u8], size: UVec2, x: u32, y: u32) -> Rgba {
    let i = ((y * size.x + x) * 4) as usize;
    [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "requires ENGINE_GPU_TESTS=1")]
fn sorting_group_keeps_hierarchy_and_shared_group_atomic_on_gpu() {
    let run = |root_y: f32, shared_anchor_y: f32| {
        let mut assets = AssetServer::new("assets");
        let red = assets.insert(ImageAsset::solid(16, 16, RED));
        let yellow = assets.insert(ImageAsset::solid(16, 16, YELLOW));
        let teal = assets.insert(ImageAsset::solid(16, 16, TEAL));

        let mut world = World::new();
        world.spawn((Camera2d::new(Vec2::new(32.0, 32.0)),));

        // 1. Hierarchy SortingGroup on left half (x=8..24): root at `root_y`,
        //    cape at y-4 (RED, z_bias -1) and hat at y+6 (YELLOW, z_bias +1),
        //    intersecting ungrouped teal pillar at y=32.
        let root = world.spawn((
            Transform::from_xy(8.0, root_y),
            GlobalTransform::default(),
            SortingGroup::new(RenderLayer::ACTORS, 0),
        ));
        world.spawn((
            Sprite::new(red.clone()),
            Transform::from_xy(0.0, -4.0),
            GlobalTransform::default(),
            Parent(root),
            YSort {
                z_bias: -1,
                ..Default::default()
            },
        ));
        world.spawn((
            Sprite::new(yellow.clone()),
            Transform::from_xy(0.0, 6.0),
            GlobalTransform::default(),
            Parent(root),
            YSort {
                z_bias: 1,
                ..Default::default()
            },
        ));
        world.spawn((Sprite::new(teal.clone()), Transform::from_xy(8.0, 32.0)));

        // 2. Shared group_id=7 flat SortingGroup on right half (x=40..56):
        //    anchor at `shared_anchor_y` (RED, z_bias -1), second member at y=40 (YELLOW, z_bias +1),
        //    intersecting ungrouped teal pillar at y=32.
        world.spawn((
            Sprite::new(red),
            Transform::from_xy(40.0, shared_anchor_y),
            SortingGroup::shared(7, RenderLayer::ACTORS, 0),
            YSort {
                z_bias: -1,
                ..Default::default()
            },
        ));
        world.spawn((
            Sprite::new(yellow),
            Transform::from_xy(40.0, 40.0),
            SortingGroup::shared(7, RenderLayer::ACTORS, 0),
            YSort {
                z_bias: 1,
                ..Default::default()
            },
        ));
        world.spawn((Sprite::new(teal), Transform::from_xy(40.0, 32.0)));

        let mut res = Resources::new();
        res.insert(viewport());
        res.insert(assets);
        render_world_to_pixels(gpu(), &mut world, &mut res)
    };

    // Behind pillar (root_y = 30 < 32): entire group draws BEFORE pillar even though hat is at y=36 / y=40!
    let (behind, size) = run(30.0, 30.0);
    assert_eq!(
        pixel(&behind, size, 16, 40),
        TEAL,
        "hierarchy group must stay behind pillar"
    );
    assert_eq!(
        pixel(&behind, size, 48, 44),
        TEAL,
        "shared group_id must stay behind pillar"
    );

    // In front of pillar (root_y = 34 > 32): entire group draws AFTER pillar, and hat (YELLOW) draws over cape (RED).
    let (front, size) = run(34.0, 34.0);
    assert_eq!(
        pixel(&front, size, 16, 44),
        YELLOW,
        "hierarchy group must flip atomically in front"
    );
    assert_eq!(
        pixel(&front, size, 48, 44),
        YELLOW,
        "shared group_id must flip atomically in front"
    );
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "requires ENGINE_GPU_TESTS=1")]
fn sprite_mask_inside_outside_alpha_cutoff_and_multi_channel_on_gpu() {
    let mut assets = AssetServer::new("assets");

    // 24x24 mask on channel 0:
    // - center 8x8 (8..16, 8..16): alpha = 255 (1.0 > 0.5 -> INSIDE)
    // - mid ring (4..20, 4..20 minus center): alpha = 100 (0.39 <= 0.5 -> OUTSIDE)
    // - outer border: alpha = 0 (OUTSIDE)
    let mut mask0_bytes = vec![0u8; 24 * 24 * 4];
    for y in 0..24u32 {
        for x in 0..24u32 {
            let a = if (8..16).contains(&x) && (8..16).contains(&y) {
                255
            } else if (4..20).contains(&x) && (4..20).contains(&y) {
                100
            } else {
                0
            };
            let i = ((y * 24 + x) * 4) as usize;
            mask0_bytes[i..i + 4].copy_from_slice(&[255, 255, 255, a]);
        }
    }
    let mask0_img = assets.insert(ImageAsset {
        width: 24,
        height: 24,
        rgba8: mask0_bytes,
    });

    // Indexed palette mask on channel 1 (16x16): slot 0 transparent, slot 1 opaque in right half (8..16).
    let mut idx_bytes = vec![0u8; 16 * 16 * 4];
    for y in 0..16u32 {
        for x in 8..16u32 {
            let i = ((y * 16 + x) * 4) as usize;
            idx_bytes[i] = 1; // palette slot 1 in R channel
            idx_bytes[i + 3] = 255;
        }
    }
    let mask1_idx = assets.insert(ImageAsset {
        width: 16,
        height: 16,
        rgba8: idx_bytes,
    });
    let palette = assets.insert(PaletteAsset {
        colors_per_row: 2,
        row_count: 1,
        rgba8: vec![0, 0, 0, 0, 255, 255, 255, 255],
    });

    let red = assets.insert(ImageAsset::solid(24, 24, RED));
    let blue = assets.insert(ImageAsset::solid(24, 24, BLUE));
    let green = assets.insert(ImageAsset::solid(16, 16, GREEN));

    let mut world = World::new();
    world.spawn((Camera2d::new(Vec2::new(32.0, 32.0)),));

    // Channel 0 mask placed at (8, 20) -> center (16..24, 28..36), mid-ring (12..28, 24..40).
    world.spawn((
        Sprite::new(mask0_img),
        Transform::from_xy(8.0, 20.0),
        SpriteMask::new(0).with_alpha_cutoff(0.5),
    ));
    // RED visible INSIDE channel 0, BLUE visible OUTSIDE channel 0 (both cover 8..32, 20..44).
    world.spawn((
        Sprite::new(red),
        Transform::from_xy(8.0, 20.0),
        SpriteMaskInteraction::visible_inside(0),
    ));
    world.spawn((
        Sprite::new(blue),
        Transform::from_xy(8.0, 20.0),
        SpriteMaskInteraction::visible_outside(0),
    ));

    // Independent channel 1 indexed mask at (24, 20) -> opaque right half (32..40, 20..36).
    world.spawn((
        Sprite::indexed(mask1_idx, palette, 0),
        Transform::from_xy(24.0, 20.0),
        SpriteMask::new(1).with_alpha_cutoff(0.5),
    ));
    // GREEN visible INSIDE channel 1 at (24..40, 20..36) -> overlaps BLUE on (24..32) without disturbing it!
    world.spawn((
        Sprite::new(green),
        Transform::from_xy(24.0, 20.0),
        RenderLayer::OVERHEAD,
        SpriteMaskInteraction::visible_inside(1),
    ));

    let mut res = Resources::new();
    res.insert(viewport());
    res.insert(assets);
    let (pixels, size) = render_world_to_pixels(gpu(), &mut world, &mut res);

    // Channel 0 probes:
    assert_eq!(
        pixel(&pixels, size, 20, 32),
        RED,
        "center alpha=1.0 > 0.5 must show inside RED"
    );
    assert_eq!(
        pixel(&pixels, size, 14, 32),
        BLUE,
        "mid-ring alpha=0.39 <= 0.5 must show outside BLUE"
    );
    assert_eq!(
        pixel(&pixels, size, 10, 22),
        BLUE,
        "corner alpha=0.0 must show outside BLUE"
    );

    // Channel 1 indexed mask probes (isolated from channel 0):
    assert_eq!(
        pixel(&pixels, size, 28, 28),
        BLUE,
        "channel 1 left half (slot 0) must not draw GREEN over BLUE"
    );
    assert_eq!(
        pixel(&pixels, size, 36, 28),
        GREEN,
        "channel 1 right half (slot 1) must reveal GREEN"
    );
    assert_eq!(
        pixel(&pixels, size, 4, 4),
        CLEAR,
        "unoccupied background must stay clear"
    );
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "requires ENGINE_GPU_TESTS=1")]
fn sprite_mask_clips_lit_world2d_proxy_sprites_on_gpu() {
    let mut assets = AssetServer::new("assets");
    let mask_img = assets.insert(ImageAsset::solid(16, 16, [255, 255, 255, 255]));
    let red = assets.insert(ImageAsset::solid(32, 32, RED));

    let mut world = World::new();
    world.spawn((Camera2d::new(Vec2::new(32.0, 32.0)),));

    // Reference directional rig so lit neutral sprites reproduce exact RED inside the mask.
    let dir = Vec3::new(-0.4, 0.7, 0.55).normalize();
    let sky = SkyLight::new(Vec3::new(0.35, 0.43, 0.55), Vec3::new(0.24, 0.20, 0.18));
    let sun = DirectionalLight::new(dir)
        .with_color(Vec3::new(1.0, 0.96, 0.88))
        .with_intensity(1.0);
    world.spawn((sun,));

    // Mask covering (24..40, 24..40) on channel 0.
    world.spawn((
        Sprite::new(mask_img),
        Transform::from_xy(24.0, 24.0),
        SpriteMask::new(0),
    ));
    // Lit sprite covering (16..48, 16..48), visible ONLY inside channel 0.
    world.spawn((
        Sprite::new(red),
        Transform::from_xy(16.0, 16.0),
        SpriteMaskInteraction::visible_inside(0),
    ));

    let mut res = Resources::new();
    res.insert(viewport());
    res.insert(assets);
    res.insert(sky);
    res.insert(LightReference::new(&sun, sky));
    res.insert(LookSettings {
        quality: LookQuality::High,
        shadows: ShadowSettings {
            enabled: false,
            ..Default::default()
        },
        lighting: LightingSettings {
            enabled: true,
            mode_cap: LightingTier::Lit,
            ..Default::default()
        },
        ..Default::default()
    });

    let (pixels, size) = render_world_to_pixels(gpu(), &mut world, &mut res);
    assert_eq!(
        pixel(&pixels, size, 32, 32),
        RED,
        "lit sprite inside channel 0 mask must render at exact reference RED"
    );
    assert_eq!(
        pixel(&pixels, size, 18, 18),
        CLEAR,
        "lit sprite outside channel 0 mask must be clipped to clear background"
    );
}
