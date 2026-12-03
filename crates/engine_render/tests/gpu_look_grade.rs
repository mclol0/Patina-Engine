//! GPU readback suite for `LightingAndGrade` 3D-LUT colour grading (`T-135` M3).
#![cfg(not(target_arch = "wasm32"))]

use engine_assets::{AssetServer, Handle, ImageAsset};
use engine_core::{Color, RenderLayer, Resources, ScalingMode, ViewportConfig};
use engine_render::{
    ExternalTarget, ExtractedCamera, ExtractedLook, ExtractedSprite, ExtractedSprites,
    ExtractedView, FrameGlobals, GpuContext, GradeSettings, LookSettings, OutputPlan,
    RenderFrameStats, RenderSettings, RenderTarget, Renderer, SceneView, SpriteSortKey,
    composite_source_texel, grade_apply, grade_lut_from_fn, grade_lut_identity, read_texture_rgba8,
    sub_pixel_shift,
};
use glam::{IVec2, Mat2, UVec2, Vec2, Vec3};

type Rgba = [u8; 4];

const LOGICAL: UVec2 = UVec2::new(128, 72);
const CLEAR: Rgba = [10, 20, 30, 255];
const CAMERA: Vec2 = Vec2::new(64.0, 36.0);
const OUT_1090P: UVec2 = UVec2::new(1930, 1090);

const FORMATS: [wgpu::TextureFormat; 4] = [
    wgpu::TextureFormat::Rgba8Unorm,
    wgpu::TextureFormat::Bgra8Unorm,
    wgpu::TextureFormat::Rgba8UnormSrgb,
    wgpu::TextureFormat::Bgra8UnormSrgb,
];

fn gpu() -> GpuContext {
    let gpu = pollster::block_on(GpuContext::new_headless(&RenderSettings::default()))
        .expect("a GPU adapter is required for ENGINE_GPU_TESTS");
    let info = gpu.adapter.get_info();
    eprintln!("gpu_look_grade on {:?}: {}", info.backend, info.name);
    gpu
}

fn sprite(
    image: &Handle<ImageAsset>,
    x: f32,
    y: f32,
    layer: RenderLayer,
    id: u64,
) -> ExtractedSprite {
    ExtractedSprite {
        image: image.clone(),
        source_rect: None,
        flip_x: false,
        flip_y: false,
        tint: Color::WHITE,
        pivot: Vec2::ZERO,
        palette: None,
        translation: Vec3::new(x, y, 0.0),
        linear: Mat2::IDENTITY,
        sort_key: SpriteSortKey::new(layer, None, y),
        stable_id: id,
    }
}

fn pixel(data: &[u8], width: u32, x: u32, y: u32) -> Rgba {
    let i = ((y * width + x) * 4) as usize;
    [data[i], data[i + 1], data[i + 2], data[i + 3]]
}

fn expected_composite(
    scene: &[u8],
    scene_width: u32,
    plan: &OutputPlan,
    shift: IVec2,
    bgra: bool,
) -> Vec<u8> {
    let size = plan.layout.surface_size;
    let mut out = Vec::with_capacity((size.x * size.y * 4) as usize);
    for y in 0..size.y as i32 {
        for x in 0..size.x as i32 {
            let mut c = match composite_source_texel(&plan.layout, shift, IVec2::new(x, y)) {
                Some(t) => pixel(scene, scene_width, t.x as u32, t.y as u32),
                None => CLEAR,
            };
            c[3] = 255;
            if bgra {
                c.swap(0, 2);
            }
            out.extend_from_slice(&c);
        }
    }
    out
}

fn output_texture(gpu: &GpuContext, size: UVec2, format: wgpu::TextureFormat) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test_grade_output"),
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

fn assert_same(actual: &[u8], expected: &[u8], width: u32, label: &str) {
    assert_eq!(actual.len(), expected.len(), "{label}");
    for (i, (a, e)) in actual.chunks(4).zip(expected.chunks(4)).enumerate() {
        let (x, y) = (i as u32 % width, i as u32 / width);
        assert_eq!(a, e, "{label}: pixel ({x}, {y})");
    }
}

fn viewport(scaling_mode: ScalingMode) -> ViewportConfig {
    ViewportConfig {
        internal_size: LOGICAL,
        scaling_mode,
        clear_color: Color::from_rgba8(CLEAR[0], CLEAR[1], CLEAR[2], CLEAR[3]),
        ..ViewportConfig::default()
    }
}

/// 64x64 ramp holding the full 16^3 RGB cube with channels `k * 17`.
fn ramp_16_cube() -> ImageAsset {
    let mut rgba8 = Vec::with_capacity(64 * 64 * 4);
    for i in 0..4096u32 {
        let r = ((i & 15) * 17) as u8;
        let g = (((i >> 4) & 15) * 17) as u8;
        let b = (((i >> 8) & 15) * 17) as u8;
        rgba8.extend_from_slice(&[r, g, b, 255]);
    }
    ImageAsset {
        width: 64,
        height: 64,
        rgba8,
    }
}

struct Harness {
    renderer: Renderer,
    res: Resources,
    render_world: Resources,
}

impl Harness {
    fn new(gpu: GpuContext, scaling_mode: ScalingMode) -> Self {
        let vp = viewport(scaling_mode);
        let mut assets = AssetServer::new("");
        let ramp = assets.insert(ramp_16_cube());
        let sprites = vec![sprite(&ramp, 32.0, 4.0, RenderLayer::ACTORS, 1)];
        let mut res = Resources::new();
        res.insert(assets);
        let mut render_world = Resources::new();
        render_world.insert(ExtractedSprites { sprites });
        render_world.insert(ExtractedView {
            camera: ExtractedCamera {
                position: CAMERA,
                zoom: 1,
            },
            viewport: vp.clone(),
        });
        Self {
            renderer: Renderer::new(gpu, None, &vp),
            res,
            render_world,
        }
    }

    fn insert_lut(&mut self, lut: ImageAsset) -> Handle<ImageAsset> {
        self.res.get_mut::<AssetServer>().unwrap().insert(lut)
    }

    fn render(
        &mut self,
        grade: Option<GradeSettings>,
        out_size: UVec2,
        out_format: wgpu::TextureFormat,
    ) -> (RenderFrameStats, Vec<u8>, Vec<u8>) {
        match grade {
            Some(grade) => {
                self.render_world.insert(ExtractedLook {
                    settings: LookSettings {
                        grade,
                        ..LookSettings::default()
                    },
                    globals: FrameGlobals::default(),
                    reduced_motion: false,
                });
            }
            None => {
                self.render_world.remove::<ExtractedLook>();
            }
        }
        let tex = output_texture(self.renderer.gpu(), out_size, out_format);
        let target = RenderTarget::External(ExternalTarget {
            view: tex.create_view(&wgpu::TextureViewDescriptor::default()),
            size: out_size,
            format: out_format,
        });
        let stats = self
            .renderer
            .render_frame(&self.render_world, &self.res, &target);
        let scene = read_texture_rgba8(
            self.renderer.gpu(),
            self.renderer.scene_target().color_texture(),
        )
        .expect("scene readback");
        let out = read_texture_rgba8(self.renderer.gpu(), &tex).expect("output readback");
        (stats, scene, out)
    }
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn grade_identity_lut_is_bit_exact() {
    let mut h = Harness::new(gpu(), ScalingMode::Letterbox);
    let id_lut = h.insert_lut(grade_lut_identity(32));
    for format in FORMATS {
        let (_, s0, out0) = h.render(None, OUT_1090P, format);
        let (_, s1, out1) = h.render(
            Some(GradeSettings {
                enabled: true,
                lut: Some(id_lut.clone()),
                ..GradeSettings::default()
            }),
            OUT_1090P,
            format,
        );
        assert!(h.renderer.look_stats().graded);
        assert_same(
            &s1,
            &s0,
            h.renderer.scene_target().size().x,
            &format!("identity scene {format:?}"),
        );
        assert_same(
            &out1,
            &out0,
            OUT_1090P.x,
            &format!("identity output {format:?}"),
        );
    }
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn grade_affine_lut_is_exact() {
    let mut h = Harness::new(gpu(), ScalingMode::Letterbox);
    let (_, s0, _) = h.render(None, LOGICAL, wgpu::TextureFormat::Rgba8Unorm);
    assert_eq!(h.renderer.scene_target().size(), UVec2::new(130, 74));

    for n in [32u32, 2] {
        let lut = h.insert_lut(grade_lut_from_fn(n, |[r, g, b]| [b, 255 - r, g]));
        let (_, s1, _) = h.render(
            Some(GradeSettings {
                enabled: true,
                lut: Some(lut),
                ..GradeSettings::default()
            }),
            LOGICAL,
            wgpu::TextureFormat::Rgba8Unorm,
        );
        // Check every texel across 130x74, including margin corners (0, 0) and (129, 73).
        for y in 0..74u32 {
            for x in 0..130u32 {
                let [r, g, b, a] = pixel(&s0, 130, x, y);
                let got = pixel(&s1, 130, x, y);
                assert_eq!(got, [b, 255 - r, g, a], "n={n} texel ({x}, {y})");
            }
        }
        assert_eq!(pixel(&s1, 130, 0, 0), [30, 245, 20, 255]);
        assert_eq!(pixel(&s1, 130, 129, 73), [30, 245, 20, 255]);
    }
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn grade_matches_cpu_mirror_and_leaves_bars_untouched() {
    let mut h = Harness::new(gpu(), ScalingMode::Letterbox);
    let (_, s0, _) = h.render(None, OUT_1090P, wgpu::TextureFormat::Rgba8Unorm);

    let lut_a_img = grade_lut_from_fn(32, |[r, g, b]| {
        [
            ((u32::from(r) * u32::from(r) + 127) / 255) as u8,
            255 - g,
            b / 2 + 64,
        ]
    });
    let lut_b_img = grade_lut_from_fn(32, |[r, g, b]| [g, r.saturating_add(b / 2), 255 - b]);
    let lut_a = h.insert_lut(lut_a_img.clone());
    let lut_b = h.insert_lut(lut_b_img.clone());
    let settings = GradeSettings {
        enabled: true,
        lut: Some(lut_a),
        lut_b: Some(lut_b),
        blend: 0.25,
        strength: 0.75,
    };

    for format in FORMATS {
        let (_, s1, out1) = h.render(Some(settings.clone()), OUT_1090P, format);
        let mut exact_texels = 0usize;
        let total_texels = 130 * 74;
        for i in 0..total_texels {
            let p0 = [s0[i * 4], s0[i * 4 + 1], s0[i * 4 + 2], s0[i * 4 + 3]];
            let p1 = [s1[i * 4], s1[i * 4 + 1], s1[i * 4 + 2], s1[i * 4 + 3]];
            let want = grade_apply(
                &lut_a_img,
                Some(&lut_b_img),
                0.25,
                0.75,
                [p0[0], p0[1], p0[2]],
            )
            .unwrap();
            assert_eq!(p1[3], p0[3], "alpha changed at texel {i}");
            for k in 0..3 {
                assert!(
                    p1[k].abs_diff(want[k]) <= 1,
                    "{format:?} texel {i} ch {k}: got {p1:?}, want {want:?}"
                );
            }
            if [p1[0], p1[1], p1[2]] == want {
                exact_texels += 1;
            }
        }
        assert!(
            exact_texels * 100 >= total_texels * 99,
            "expected >=99% exact texels, got {exact_texels}/{total_texels}"
        );

        let vp = viewport(ScalingMode::Letterbox);
        let plan = OutputPlan::new(
            &vp,
            OUT_1090P,
            format,
            h.renderer.gpu().max_texture_dimension(),
        );
        let view = SceneView::new(CAMERA, 1, plan.layout.logical_size);
        let shift = sub_pixel_shift(view.snap.frac, plan.layout.scale);
        let bgra = matches!(
            format,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        );
        let expected_out = expected_composite(&s1, 130, &plan, shift, bgra);
        assert_same(
            &out1,
            &expected_out,
            OUT_1090P.x,
            &format!("composite {format:?}"),
        );

        let bar_px = pixel(&out1, OUT_1090P.x, 0, 0);
        let want_bar = if bgra { [30, 20, 10, 255] } else { CLEAR };
        assert_eq!(bar_px, want_bar, "bar pixel (0,0) on {format:?}");
    }
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn grade_rebinds_on_resize_and_lut_swap() {
    let mut h = Harness::new(gpu(), ScalingMode::Expand);
    let lut1_img = grade_lut_from_fn(16, |[r, g, b]| [b, 255 - r, g]);
    let lut2_img = grade_lut_from_fn(16, |[r, g, b]| [255 - g, b, 255 - r]);
    let lut1 = h.insert_lut(lut1_img.clone());
    let lut2 = h.insert_lut(lut2_img.clone());

    for (out_size, lut_h, lut_img) in [
        (OUT_1090P, lut1.clone(), &lut1_img),
        (UVec2::new(1000, 700), lut1, &lut1_img),
        (UVec2::new(1000, 700), lut2, &lut2_img),
    ] {
        let (_, s0, _) = h.render(None, out_size, wgpu::TextureFormat::Rgba8Unorm);
        let (_, s1, _) = h.render(
            Some(GradeSettings {
                enabled: true,
                lut: Some(lut_h),
                ..GradeSettings::default()
            }),
            out_size,
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let sz = h.renderer.scene_target().size();
        for i in 0..(sz.x * sz.y) as usize {
            let p0 = [s0[i * 4], s0[i * 4 + 1], s0[i * 4 + 2]];
            let p1 = [s1[i * 4], s1[i * 4 + 1], s1[i * 4 + 2]];
            assert_eq!(p1, grade_apply(lut_img, None, 0.0, 1.0, p0).unwrap());
        }
    }
}

#[test]
#[cfg_attr(not(engine_gpu_tests), ignore = "needs a GPU: set ENGINE_GPU_TESTS=1")]
fn grade_invalid_or_missing_lut_is_skipped() {
    let mut h = Harness::new(gpu(), ScalingMode::Letterbox);
    let bad_lut = h.insert_lut(ImageAsset::solid(30, 30, [255; 4]));
    let good_lut = h.insert_lut(grade_lut_from_fn(8, |[r, g, b]| {
        [255 - r, 255 - g, 255 - b]
    }));

    let (base_stats, s0, out0) = h.render(None, LOGICAL, wgpu::TextureFormat::Rgba8Unorm);

    for (label, settings) in [
        (
            "30x30 invalid",
            GradeSettings {
                enabled: true,
                lut: Some(bad_lut),
                ..GradeSettings::default()
            },
        ),
        (
            "None lut",
            GradeSettings {
                enabled: true,
                lut: None,
                ..GradeSettings::default()
            },
        ),
        (
            "disabled",
            GradeSettings {
                enabled: false,
                lut: Some(good_lut.clone()),
                ..GradeSettings::default()
            },
        ),
        (
            "strength 0",
            GradeSettings {
                enabled: true,
                lut: Some(good_lut),
                strength: 0.0,
                ..GradeSettings::default()
            },
        ),
    ] {
        let (stats, s1, out1) = h.render(Some(settings), LOGICAL, wgpu::TextureFormat::Rgba8Unorm);
        assert!(!h.renderer.look_stats().graded, "{label}: graded");
        assert_eq!(
            h.renderer.look_stats().extra_passes,
            0,
            "{label}: extra_passes"
        );
        assert_eq!(
            stats.draw_calls, base_stats.draw_calls,
            "{label}: draw_calls"
        );
        assert_same(&s1, &s0, 130, label);
        assert_same(&out1, &out0, LOGICAL.x, label);
    }
}
