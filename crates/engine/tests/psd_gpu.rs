//! Production GPU readback test for layered PSD import (`decode_psd` + `cook` +
//! `build_animation_set` + `Renderer`): verifies PackBits RLE decoding, group folder visibility,
//! Multiply blend shading, hidden layer exclusion, and `Layout::PsdLayers` on Mesa Vulkan & GL.
#![cfg(all(
    feature = "sprite-import",
    feature = "render",
    not(target_family = "wasm")
))]

use engine::assets::AssetServer;
use engine::core::{Color, Resources, Transform, ViewportConfig, World};
use engine::glam::{UVec2, Vec2};
use engine::render::{
    Camera2d, ExternalTarget, GpuContext, RenderSettings, RenderTarget, Renderer, Sprite,
    extract_sprites, read_texture_rgba8,
};
use engine::sprite::{
    import::{
        PsdBlendMode, PsdSourceOptions, PsdWriteEntry, Recipe, cook, decode_psd, encode_psd_rgba8,
    },
    png_import::build_animation_set,
};

fn count_color_in_rect(
    rgba: &[u8],
    width: u32,
    rect: [u32; 4],
    expected: [u8; 3],
    tol: u8,
) -> usize {
    let mut hits = 0usize;
    for y in rect[1]..(rect[1] + rect[3]) {
        for x in rect[0]..(rect[0] + rect[2]) {
            let idx = ((y * width + x) * 4) as usize;
            let px = &rgba[idx..idx + 3];
            if px.iter().zip(expected).all(|(&a, b)| a.abs_diff(b) <= tol) {
                hits += 1;
            }
        }
    }
    hits
}

#[test]
#[ignore = "needs a GPU: run with -- --ignored"]
fn layered_psd_composite_and_per_layer_frames_render_on_gpu() {
    let gpu = pollster::block_on(GpuContext::new_headless(&RenderSettings::default()))
        .expect("headless GPU");
    if let Ok(expect) = std::env::var("PATINA_EXPECT_GPU_BACKEND") {
        let got = format!("{:?}", gpu.adapter.get_info().backend).to_ascii_lowercase();
        assert_eq!(got, expect.to_ascii_lowercase());
    }

    let logical = UVec2::new(160, 120);
    let viewport = ViewportConfig {
        internal_size: logical,
        clear_color: Color::from_rgba8(20, 26, 36, 255),
        ..Default::default()
    };
    let mut renderer = Renderer::new(gpu, None, &viewport);
    let output = renderer
        .gpu()
        .device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("psd_gpu_readback"),
            size: wgpu::Extent3d {
                width: logical.x,
                height: logical.y,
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
        view: output.create_view(&Default::default()),
        size: logical,
        format: output.format(),
    });

    let solid = |rgba: [u8; 4], w: usize, h: usize| -> Vec<u8> {
        let mut out = Vec::with_capacity(w * h * 4);
        for _ in 0..(w * h) {
            out.extend_from_slice(&rgba);
        }
        out
    };
    let body = solid([210, 72, 64, 255], 32, 32);
    let shade = solid([128, 128, 128, 255], 16, 16);
    let helmet = solid([52, 188, 240, 255], 20, 10);
    let guide = solid([240, 48, 224, 255], 32, 32);
    let psd_bytes = encode_psd_rgba8(
        32,
        32,
        &[
            PsdWriteEntry::Pixel {
                name: "Body",
                left: 0,
                top: 0,
                width: 32,
                height: 32,
                opacity: 255,
                visible: true,
                blend: PsdBlendMode::Normal,
                rgba8: &body,
            },
            PsdWriteEntry::GroupEnd,
            PsdWriteEntry::Pixel {
                name: "Shading",
                left: 0,
                top: 16,
                width: 16,
                height: 16,
                opacity: 255,
                visible: true,
                blend: PsdBlendMode::Multiply,
                rgba8: &shade,
            },
            PsdWriteEntry::Pixel {
                name: "Helmet",
                left: 6,
                top: 2,
                width: 20,
                height: 10,
                opacity: 255,
                visible: true,
                blend: PsdBlendMode::Normal,
                rgba8: &helmet,
            },
            PsdWriteEntry::GroupHeader {
                name: "Armor",
                visible: true,
                opacity: 255,
            },
            PsdWriteEntry::Pixel {
                name: "GuideGrid",
                left: 0,
                top: 0,
                width: 32,
                height: 32,
                opacity: 255,
                visible: false,
                blend: PsdBlendMode::Normal,
                rgba8: &guide,
            },
        ],
        true,
    )
    .unwrap();

    let doc = decode_psd(&psd_bytes).unwrap();
    let merged = doc.composite(&PsdSourceOptions::default()).unwrap();

    let recipe = Recipe::from_json(
        br#"{
            "version": 1,
            "id": "knight_layers",
            "name": "Knight",
            "sources": [{"id": "s", "path": "knight.psd"}],
            "layout": {"kind": "psd_layers", "source": "s", "include_hidden": false},
            "clips": [{"id": "helm", "name": "Helm", "frames": [{"frame": "s@Armor/Helmet"}]}]
        }"#,
    )
    .unwrap();
    let cooked = cook(&recipe, |_| Ok(psd_bytes.clone())).unwrap();

    let mut res = Resources::new();
    let mut assets = AssetServer::new("");
    let merged_handle = assets.insert(merged);
    let anim_set = build_animation_set(cooked, &mut assets);
    let helm_rect = anim_set.frames()[0].rect;
    let helm_handle = anim_set.image;
    res.insert(assets);
    res.insert(viewport);

    let mut world = World::new();
    world.spawn((Camera2d::new(logical.as_vec2() * 0.5),));
    world.spawn((
        Sprite::new(merged_handle).with_pivot(Vec2::splat(16.0)),
        Transform::from_xy(48.0, 60.0),
    ));
    world.spawn((
        Sprite::new(helm_handle)
            .with_source_rect(helm_rect)
            .with_pivot(Vec2::splat(16.0)),
        Transform::from_xy(112.0, 60.0),
    ));

    let mut render_world = Resources::new();
    extract_sprites(&world, &res, &mut render_world);
    renderer.render_frame(&render_world, &res, &target);
    let rgba = read_texture_rgba8(renderer.gpu(), &output).expect("readback psd frame");

    // Left sprite at [32..64, 44..76]: cyan Helmet, Multiply Shading, exposed Body, zero GuideGrid.
    assert!(count_color_in_rect(&rgba, logical.x, [38, 46, 20, 10], [52, 188, 240], 4) >= 160);
    assert!(count_color_in_rect(&rgba, logical.x, [32, 60, 16, 16], [105, 36, 32], 4) >= 200);
    assert!(count_color_in_rect(&rgba, logical.x, [48, 60, 16, 16], [210, 72, 64], 4) >= 200);
    assert_eq!(
        count_color_in_rect(&rgba, logical.x, [32, 44, 32, 32], [240, 48, 224], 4),
        0
    );

    // Right sprite at [96..128, 44..76]: extracted Armor/Helmet layer ONLY (cyan top, no Body).
    assert!(count_color_in_rect(&rgba, logical.x, [102, 46, 20, 10], [52, 188, 240], 4) >= 160);
    assert_eq!(
        count_color_in_rect(&rgba, logical.x, [96, 60, 32, 16], [210, 72, 64], 4),
        0
    );
}
