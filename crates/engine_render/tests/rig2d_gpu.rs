//! Production GPU readback test for 2D skeletal rigging (`Rig2dPlugin` + `ObliqueMesh2d`):
//! verifies bone FK, analytic 2-bone IK arm reach, 4-bone linear-blend skinned cloak deformation,
//! and live sprite swapping (`lantern` -> `banner`) on Mesa Vulkan and Mesa GL.
#![cfg(not(target_family = "wasm"))]
mod common;

use engine_assets::AssetServer;
use engine_core::{Color, Resources, Rig2dConfig, Transform, ViewportConfig, World};
use engine_render::{
    Camera2d, ExternalTarget, RenderTarget, Renderer, extract_sprites,
    oblique::extract_oblique_meshes, read_texture_rgba8, step_rigs_2d,
};
use glam::{UVec2, Vec2};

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
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn rig2d_renders_ik_arm_skinned_cloak_and_live_sprite_swap_on_gpu() {
    let logical = UVec2::new(160, 120);
    let viewport = ViewportConfig {
        internal_size: logical,
        clear_color: Color::from_rgba8(18, 24, 34, 255),
        ..Default::default()
    };
    let mut renderer = Renderer::new(common::gpu(), None, &viewport);
    let output = renderer
        .gpu()
        .device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("rig2d_readback"),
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

    let mut world = World::new();
    world.spawn((Camera2d::new(Vec2::new(80.0, 60.0)),));
    let puppet = world.spawn((Rig2dConfig::sample_puppet(), Transform::from_xy(80.0, 84.0)));

    let mut res = Resources::new();
    res.insert(AssetServer::new(""));
    res.insert(viewport);
    let mut render_world = Resources::new();

    let mut render_frame = |world: &mut World, res: &mut Resources| -> Vec<u8> {
        step_rigs_2d(world, res);
        extract_oblique_meshes(world, res, &mut render_world);
        extract_sprites(world, res, &mut render_world);
        renderer.render_frame(&render_world, res, &target);
        read_texture_rgba8(renderer.gpu(), &output).expect("readback rig2d frame")
    };

    // Colors from Rig2dConfig::sample_puppet():
    // cloak = [0.76, 0.26, 0.34] -> [194, 66, 87]
    // lantern = [0.98, 0.74, 0.24] -> [250, 189, 61]
    // banner = [0.22, 0.88, 0.64] -> [56, 224, 163]
    let cloak = [194, 66, 87];
    let lantern = [250, 189, 61];
    let banner = [56, 224, 163];

    // 1. Initial frame: skinned crimson cloak + amber lantern at initial IK target (80+34, 84-28) = (114, 56).
    let frame0 = render_frame(&mut world, &mut res);
    assert!(
        count_color_in_rect(&frame0, logical.x, [50, 50, 32, 40], cloak, 4) >= 40,
        "expected skinned cloak pixels left of torso"
    );
    assert!(
        count_color_in_rect(&frame0, logical.x, [104, 46, 28, 24], lantern, 4) >= 40,
        "expected amber lantern pixels at initial IK hand reach"
    );

    // 2. Move 2-bone IK target upward to [30, -50] (world (110, 34)) and swap tool -> "banner".
    {
        let mut rig = world.get::<&mut Rig2dConfig>(puppet).unwrap();
        rig.set_ik_target("arm_reach", [30.0, -50.0]).unwrap();
        rig.set_slot_variant("tool", "banner").unwrap();
    }
    let frame1 = render_frame(&mut world, &mut res);
    assert!(
        count_color_in_rect(&frame1, logical.x, [98, 22, 28, 26], banner, 4) >= 40,
        "expected emerald banner pixels at raised 2-bone IK target"
    );
    assert_eq!(
        count_color_in_rect(&frame1, logical.x, [104, 46, 28, 24], lantern, 4),
        0,
        "swapped lantern pixels should no longer appear at old reach"
    );
}
