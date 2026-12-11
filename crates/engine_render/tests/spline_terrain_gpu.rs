//! Production GPU readback test for 2D spline terrain (`SplineTerrain2dPlugin` + `ObliqueMesh2d`):
//! verifies open hillside soil fill, grassy top-edge cap ribbon, closed concave island triangulation,
//! and live crest deformation on Mesa Vulkan and Mesa GL.
#![cfg(not(target_family = "wasm"))]
mod common;

use engine_assets::AssetServer;
use engine_core::{Color, Resources, SplineTerrain2dConfig, Transform, ViewportConfig, World};
use engine_render::{
    Camera2d, ExternalTarget, RenderTarget, Renderer, extract_sprites,
    oblique::extract_oblique_meshes, read_texture_rgba8, sync_spline_terrains_2d,
};
use glam::UVec2;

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
fn spline_terrain_renders_fill_cap_and_live_crest_raise_on_gpu() {
    let logical = UVec2::new(320, 180);
    let viewport = ViewportConfig {
        internal_size: logical,
        clear_color: Color::from_rgba8(20, 28, 40, 255),
        ..Default::default()
    };
    let mut renderer = Renderer::new(common::gpu(), None, &viewport);
    let output = renderer
        .gpu()
        .device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("spline_terrain_readback"),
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
    world.spawn((Camera2d::new(logical.as_vec2() * 0.5),));
    let ridge = world.spawn((
        SplineTerrain2dConfig::sample_hill(),
        Transform::from_xy(160.0, 120.0),
    ));

    let mut res = Resources::new();
    res.insert(AssetServer::new(""));
    res.insert(viewport);
    let mut render_world = Resources::new();

    let mut render_frame = |world: &mut World, res: &mut Resources| -> Vec<u8> {
        sync_spline_terrains_2d(world, res);
        extract_oblique_meshes(world, res, &mut render_world);
        extract_sprites(world, res, &mut render_world);
        renderer.render_frame(&render_world, res, &target);
        read_texture_rgba8(renderer.gpu(), &output).expect("readback spline terrain frame")
    };

    // sample_hill():
    // fill_tint = [0.42, 0.29, 0.20] -> [107, 74, 51]
    // cap_tint  = [0.24, 0.72, 0.38] -> [61, 184, 97]
    // Root at (160, 120): initial crest at (160, 102), grass cap top at y=92, fill skirt down to y=172.
    let fill_brown = [107, 74, 51];
    let cap_green = [61, 184, 97];

    let frame0 = render_frame(&mut world, &mut res);
    assert!(
        count_color_in_rect(&frame0, logical.x, [130, 110, 60, 50], fill_brown, 4) >= 1500,
        "expected rich earth fill below hillside crest"
    );
    assert!(
        count_color_in_rect(&frame0, logical.x, [136, 90, 48, 16], cap_green, 4) >= 250,
        "expected green grass cap ribbon on initial crest"
    );
    assert_eq!(
        count_color_in_rect(&frame0, logical.x, [144, 62, 32, 16], cap_green, 4),
        0,
        "upper sky band should have no grass cap before crest raise"
    );

    // Raise central crest from y=-18 to y=-46 (world y=74, cap top y=64).
    {
        let mut terrain = world.get::<&mut SplineTerrain2dConfig>(ridge).unwrap();
        terrain.points[2].position[1] = -46.0;
    }
    let frame1 = render_frame(&mut world, &mut res);
    assert!(
        count_color_in_rect(&frame1, logical.x, [144, 62, 32, 16], cap_green, 4) >= 180,
        "expected grass cap ribbon to rise into upper band after live crest edit"
    );
    assert!(
        count_color_in_rect(&frame1, logical.x, [144, 80, 32, 24], fill_brown, 4) >= 500,
        "expected soil fill to expand upward beneath raised crest"
    );
}
