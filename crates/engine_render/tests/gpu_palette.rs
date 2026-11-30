//! GPU readback test for indexed palette remap (ENGINE_REQUESTS #11 core subset).
//!
//! Ignored by default because CI may have no GPU. Run with:
//! `ENGINE_GPU_TESTS=1 cargo test -p engine_render --test gpu_palette`
//! (add `WGPU_BACKEND=gl` to exercise the GL / WebGL2-style path on desktop).
#![cfg(not(target_arch = "wasm32"))]

use std::collections::HashMap;

use engine_assets::{AssetServer, Handle, ImageAsset, PaletteAsset};
use engine_core::{Color, RenderLayer};
use engine_render::palette::encode_test_png;
use engine_render::{
    ExtractedSprite, GpuContext, RenderSettings, SceneTarget, SceneView, SpriteBatcher,
    SpritePalette, SpriteSortKey, decode_indexed_png, encode_world_2d_pass, index_texels,
    palette_lookup, read_texture_rgba8,
};
use glam::{IVec2, Mat2, UVec2, Vec2, Vec3};

type Rgba = [u8; 4];

const CLEAR: Rgba = [10, 20, 30, 255];
const LOGICAL: UVec2 = UVec2::new(32, 16);

/// Three palettes of four slots. Slot 0 is transparent in every row (per-slot alpha); slots 1
/// and 2 share a colour in row 0 (only raw indices can tell them apart).
fn palette_strip() -> PaletteAsset {
    let rows: [[Rgba; 4]; 3] = [
        [
            [0, 0, 0, 0],
            [200, 40, 40, 255],
            [200, 40, 40, 255],
            [20, 220, 90, 255],
        ],
        [
            [9, 9, 9, 0],
            [40, 60, 200, 255],
            [250, 250, 120, 255],
            [0, 0, 0, 255],
        ],
        [
            [1, 2, 3, 0],
            [255, 255, 255, 255],
            [128, 64, 32, 255],
            [70, 200, 210, 255],
        ],
    ];
    PaletteAsset {
        colors_per_row: 4,
        row_count: 3,
        rgba8: rows.iter().flatten().flatten().copied().collect(),
    }
}

fn sprite(
    image: &Handle<ImageAsset>,
    palette: Option<SpritePalette>,
    x: f32,
    y: f32,
    id: u64,
) -> ExtractedSprite {
    ExtractedSprite {
        image: image.clone(),
        source_rect: None,
        flip_x: false,
        flip_y: false,
        tint: Color::WHITE,
        pivot: Vec2::ZERO,
        palette,
        translation: Vec3::new(x, y, 0.0),
        linear: Mat2::IDENTITY,
        sort_key: SpriteSortKey::new(RenderLayer::ACTORS, None, 0.0),
        stable_id: id,
    }
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn palette_remap_renders_exact_pixels_with_per_instance_rows() {
    let gpu = GpuContext::new_headless_blocking(&RenderSettings::default())
        .expect("a GPU adapter is required for ENGINE_GPU_TESTS");
    let info = gpu.adapter.get_info();
    eprintln!("gpu_palette on {:?}: {}", info.backend, info.name);

    // A 3x2 PNG-8 (odd width: exercises unaligned R8 rows) whose own PLTE is irrelevant.
    let indices = [0u8, 1, 2, 3, 2, 1];
    let png = encode_test_png(
        3,
        2,
        3,
        8,
        &indices,
        Some(&[[9, 9, 9], [9, 9, 9], [9, 9, 9], [9, 9, 9]]),
        None,
    );
    let decoded = decode_indexed_png(&png).unwrap();
    assert_eq!(index_texels(&decoded.image).unwrap(), indices);

    let mut assets = AssetServer::new("");
    let index_image = assets.insert(decoded.image);
    let strip = palette_strip();
    let reference = strip.clone();
    let palette = assets.insert(strip);
    let plain = assets.insert(ImageAsset::solid(2, 2, [255, 128, 0, 255]));

    let row = |r: u32| Some(SpritePalette::new(palette.clone(), r));
    let mut flipped = sprite(&index_image, row(1), 9.0, 1.0, 3);
    flipped.flip_x = true; // pivot (0,0) mirrors to (3,0): covers world x 6..9
    let sprites = vec![
        sprite(&plain, None, 20.0, 1.0, 10),
        sprite(&index_image, row(0), 1.0, 1.0, 1),
        sprite(&index_image, row(2), 1.0, 5.0, 2),
        flipped,
        // Row beyond the strip clamps to the last row, like `palette_lookup`.
        sprite(&index_image, row(99), 12.0, 5.0, 4),
    ];

    // World (x, y) lands on target texel (x + 1, y + 1) with the camera at the view centre.
    let mut expected: HashMap<(u32, u32), Rgba> = HashMap::new();
    let mut put_indexed = |origin: (u32, u32), r: u32, flip_x: bool| {
        for y in 0..2u32 {
            for x in 0..3u32 {
                let src_x = if flip_x { 2 - x } else { x };
                let slot = indices[(y * 3 + src_x) as usize];
                let c = palette_lookup(&reference, r, slot).unwrap();
                if c[3] == 255 {
                    expected.insert((origin.0 + x, origin.1 + y), c);
                }
            }
        }
    };
    put_indexed((2, 2), 0, false);
    put_indexed((2, 6), 2, false);
    put_indexed((7, 2), 1, true);
    put_indexed((13, 6), 2, false);
    for (x, y) in [(21, 2), (22, 2), (21, 3), (22, 3)] {
        expected.insert((x, y), [255, 128, 0, 255]);
    }

    let target = SceneTarget::new(&gpu.device, LOGICAL);
    let mut batcher = SpriteBatcher::new(&gpu);
    let view = SceneView::new(LOGICAL.as_vec2() * 0.5, 1, LOGICAL);
    assert_eq!(view.snap.texel_origin, IVec2::ZERO);
    let stats = batcher.prepare(&gpu, &view, &sprites, &assets);
    assert_eq!((stats.drawn, stats.missing_image), (5, 0));
    // Four indexed sprites with three different rows share ONE batch; the plain one is another.
    assert_eq!(stats.batches, 2);
    assert_eq!(batcher.cached_palette_count(), 1);

    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    let clear = Color::from_rgba8(CLEAR[0], CLEAR[1], CLEAR[2], CLEAR[3]);
    assert_eq!(
        encode_world_2d_pass(&mut encoder, &target, &batcher, clear),
        2
    );
    gpu.queue.submit(std::iter::once(encoder.finish()));
    let data = read_texture_rgba8(&gpu, target.color_texture()).unwrap();

    let size = target.size();
    for y in 0..size.y {
        for x in 0..size.x {
            let i = ((y * size.x + x) * 4) as usize;
            let actual = [data[i], data[i + 1], data[i + 2], data[i + 3]];
            let want = expected.get(&(x, y)).copied().unwrap_or(CLEAR);
            assert_eq!(actual, want, "scene texel ({x}, {y})");
        }
    }
}
