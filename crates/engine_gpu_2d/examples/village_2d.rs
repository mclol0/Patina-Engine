//! Combined native + browser (`wasm32-unknown-unknown`) standalone 2D engine showcase:
//! frustum-culled stone tilemap chunk, exposed-edge 2D raycast shadows behind a stone pillar,
//! fixed-tick sprite-sheet animation, palette-swapped companion, deterministic ember particles,
//! 9-slice HUD banner, and built-in crisp 5x7 pixel font — zero direct `wgpu` dependency.

use engine_gpu::{BlendMode, GpuDevice, NegotiationPolicy};
use engine_gpu_2d::{
    Camera2d, IndexedImage2d, Layer2d, Lighting2dSettings, LoopMode2d, NineSlice2d, Palette2d,
    ParticleEmitterConfig2d, ParticlePool2d, PixelFont2d, PointLight2d, Renderer2d,
    Renderer2dConfig, Sprite2d, SpriteAnimator2d, SpriteClip2d, SpriteSheet2d, TILE_FLIP_X,
    TextAlign2d, TextStyle2d, TilemapChunk2d, generate_ui_frame_rgba8,
};

const W: u32 = 160;
const H: u32 = 90;

/// Generates a 2x1 pixel-art tileset (`32 x 16` RGBA8):
/// tile 1 = weathered cobblestone floor, tile 2 = chiseled dark-stone wall pillar.
fn generate_village_tileset_rgba8() -> (u32, u32, Vec<u8>) {
    let w = 32u32;
    let h = 16u32;
    let mut out = vec![0u8; usize::try_from(w * h * 4).unwrap()];
    for y in 0..h {
        for x in 0..w {
            let px = if x < 16 {
                // Cobblestone tile (two offset rows of stones + mortar lines)
                let row_off = if y >= 8 { 4 } else { 0 };
                let bx = (x + row_off) % 8;
                let by = y % 8;
                if bx == 0 || by == 0 {
                    [74, 82, 96, 255]
                } else if bx == 1 || by == 1 {
                    [138, 148, 164, 255]
                } else {
                    [116, 126, 142, 255]
                }
            } else {
                // Dark castle pillar brick
                let lx = x - 16;
                let border = lx == 0 || lx == 15 || y == 0 || y == 15;
                let mortar = y == 8 || (y < 8 && lx == 8) || (y >= 8 && lx == 4);
                if border {
                    [34, 40, 56, 255]
                } else if mortar {
                    [44, 52, 70, 255]
                } else if lx == 1 || y == 1 {
                    [92, 102, 126, 255]
                } else {
                    [66, 74, 96, 255]
                }
            };
            let idx = usize::try_from((y * w + x) * 4).unwrap();
            out[idx..idx + 4].copy_from_slice(&px);
        }
    }
    (w, h, out)
}

/// Builds a 2-frame `16 x 8` indexed-color pixel-art adventurer sprite sheet (`0` = transparent,
/// `1` = outline, `2` = tunic primary, `3` = skin/visor, `4` = trim/gold).
fn generate_hero_sheet_indexed() -> IndexedImage2d {
    const F0: [&str; 8] = [
        "..1111..", ".122221.", ".133331.", ".124421.", "12222221", ".122221.", ".11..11.",
        ".11..11.",
    ];
    const F1: [&str; 8] = [
        "..1111..", ".122221.", ".133331.", ".124421.", "12244221", ".122221.", "..1111..",
        ".11..11.",
    ];
    let mut indices = vec![0u8; 16 * 8];
    for (frame_i, rows) in [F0, F1].iter().enumerate() {
        for (y, row) in rows.iter().enumerate() {
            for (x, ch) in row.bytes().enumerate() {
                let v = match ch {
                    b'1' => 1,
                    b'2' => 2,
                    b'3' => 3,
                    b'4' => 4,
                    _ => 0,
                };
                let gx = frame_i * 8 + x;
                indices[y * 16 + gx] = v;
            }
        }
    }
    IndexedImage2d {
        width: 16,
        height: 8,
        indices,
    }
}

fn generate_spark_rgba8() -> Vec<u8> {
    let mut out = Vec::with_capacity(4 * 4 * 4);
    for y in 0..4u32 {
        for x in 0..4u32 {
            let core = (1..=2).contains(&x) && (1..=2).contains(&y);
            let px = if core {
                [255, 250, 200, 255]
            } else {
                [255, 170, 60, 120]
            };
            out.extend_from_slice(&px);
        }
    }
    out
}

fn build_village(
    gpu: &mut GpuDevice,
) -> Result<(Renderer2d, Camera2d, Vec<Sprite2d>, Lighting2dSettings, u64), engine_gpu::GpuError> {
    let mut renderer = Renderer2d::new(
        gpu,
        Renderer2dConfig {
            width: W,
            height: H,
            ..Renderer2dConfig::default()
        },
    )?;

    let (ts_w, ts_h, ts_rgba) = generate_village_tileset_rgba8();
    let tex_tiles = renderer.register_rgba8_texture(gpu, "village_tiles", ts_w, ts_h, &ts_rgba)?;

    let hero_indexed = generate_hero_sheet_indexed();
    let pal_crimson = Palette2d {
        entries: vec![
            [0, 0, 0, 0],
            [24, 22, 34, 255],
            [228, 68, 74, 255],
            [248, 214, 178, 255],
            [250, 208, 92, 255],
        ],
    };
    let pal_emerald = Palette2d {
        entries: vec![
            [0, 0, 0, 0],
            [20, 30, 34, 255],
            [52, 208, 120, 255],
            [240, 218, 186, 255],
            [175, 245, 255, 255],
        ],
    };
    let tex_hero = renderer.register_rgba8_texture(
        gpu,
        "hero_sheet",
        hero_indexed.width,
        hero_indexed.height,
        &pal_crimson.bake_rgba8(&hero_indexed),
    )?;
    // Prove hot palette swap behind a live slot handle for the emerald ranger!
    let tex_ranger = renderer.register_rgba8_texture(
        gpu,
        "ranger_sheet",
        hero_indexed.width,
        hero_indexed.height,
        &pal_crimson.bake_rgba8(&hero_indexed),
    )?;
    renderer.replace_rgba8_texture(
        gpu,
        tex_ranger,
        "ranger_sheet_emerald",
        hero_indexed.width,
        hero_indexed.height,
        &pal_emerald.bake_rgba8(&hero_indexed),
    )?;

    let tex_spark =
        renderer.register_rgba8_texture(gpu, "ember_spark", 4, 4, &generate_spark_rgba8())?;
    let tex_panel = renderer.register_rgba8_texture(
        gpu,
        "hud_panel",
        16,
        16,
        &generate_ui_frame_rgba8(
            16,
            [242, 204, 108, 255],
            [92, 120, 176, 255],
            [22, 28, 48, 236],
        ),
    )?;
    let font = PixelFont2d::upload_builtin(&mut renderer, gpu)?;

    let cam = Camera2d {
        center: [80.0, 45.0],
        viewport_px: [W, H],
        snap_to_texels: true,
    };

    // 14x8 tilemap (16x16 tiles) -> 10x6 visible + 52 off-screen frustum-culled!
    let mut chunk = TilemapChunk2d::new([0.0, 0.0], [16.0, 16.0], 14, 8, 2, 1, tex_tiles);
    for r in 0..8 {
        for c in 0..14 {
            let t = if (c + r) % 2 == 0 { 1 } else { 1 | TILE_FLIP_X };
            chunk.set_tile(c, r, t);
        }
    }
    // Stone shadow-casting wall pillar at col=6, row=2..4 (x=96..112, y=32..64)
    chunk.set_tile(6, 2, 2);
    chunk.set_tile(6, 3, 2);

    let mut sprites = Vec::new();
    let _visible_tiles = chunk.emit_visible_sprites(&cam, &mut sprites);
    let occluders = chunk.extract_wall_occluders(&cam, |id| id == 2);

    // Fixed-tick sprite-sheet animation (Hero frame 1, Ranger frame 0)
    let hero_sheet = SpriteSheet2d::from_grid(tex_hero, [16, 8], 2, 1);
    let ranger_sheet = SpriteSheet2d::from_grid(tex_ranger, [16, 8], 2, 1);
    let idle_clip = SpriteClip2d::uniform("idle", &[0, 1], 12, LoopMode2d::PingPong);
    let mut anim = SpriteAnimator2d::default();
    anim.advance_ticks(14);
    let mut hero_sp =
        hero_sheet.sprite_for_frame(anim.current_frame(&idle_clip), [32.0, 44.0], [16.0, 16.0]);
    hero_sp.stable_id = 1001;
    sprites.push(hero_sp);

    let mut ranger_sp = ranger_sheet.sprite_for_frame(0, [124.0, 44.0], [16.0, 16.0]);
    ranger_sp.flip_x = true;
    ranger_sp.stable_id = 1002;
    sprites.push(ranger_sp);

    // Deterministic fixed-tick brazier ember particles at (68, 52)
    let mut embers = ParticlePool2d::new(
        ParticleEmitterConfig2d {
            origin_px: [68.0, 52.0],
            spawn_jitter_px: [4.0, 2.0],
            base_vel_px_per_tick: [0.02, -0.52],
            vel_jitter_px_per_tick: [0.22, 0.16],
            size_start_end_px: [4.0, 1.5],
            ..ParticleEmitterConfig2d::default()
        },
        32,
        0x5041_5449_4E41_3244,
    );
    for _ in 0..28 {
        embers.spawn(1);
        embers.step_tick();
    }
    let sim_digest = embers.state_digest_u64();
    let _ = embers.emit_sprites(tex_spark, 2000, &mut sprites);

    // Brazier glow core
    let mut brazier_core = Sprite2d::new(tex_spark, [62.0, 47.0], [12.0, 12.0]);
    brazier_core.layer = Layer2d::FX;
    brazier_core.blend = BlendMode::Additive;
    brazier_core.tint = [1.0, 0.85, 0.35, 1.0];
    brazier_core.stable_id = 2500;
    sprites.push(brazier_core);

    // Crisp 9-slice HUD banner + centered built-in 5x7 PixelFont2d title
    let panel = NineSlice2d::new(tex_panel, [16, 16], [3, 3, 3, 3]);
    let _ = panel.emit_sprites([6.0, 4.0], [148.0, 20.0], 3000, &mut sprites);
    let title_style = TextStyle2d {
        scale: 1,
        color: [1.0, 0.96, 0.78, 1.0],
        align: TextAlign2d::Center,
        max_width_px: Some(140.0),
        ..TextStyle2d::default()
    };
    let _ = font.emit_sprites(
        "PATINA 2D SHADOWS",
        [10.0, 10.0],
        &title_style,
        4000,
        &mut sprites,
    );

    let lighting = Lighting2dSettings {
        ambient_rgb: [0.22, 0.26, 0.38],
        lights: vec![PointLight2d {
            pos_px: [68.0, 50.0],
            radius_px: 88.0,
            intensity: 1.45,
            color_rgb: [1.0, 0.88, 0.58],
        }],
        occluders,
    };

    Ok((renderer, cam, sprites, lighting, sim_digest))
}

#[cfg(not(target_family = "wasm"))]
fn main() {
    env_logger::init();
    let mut gpu = GpuDevice::new_headless_blocking(&NegotiationPolicy::default())
        .expect("headless GPU device");
    println!("{}", gpu.diagnostic_report());
    let (mut renderer, cam, sprites, lighting, sim_digest) =
        build_village(&mut gpu).expect("build_village");
    let (tex, stats) = renderer
        .render(&mut gpu, &cam, &sprites, Some(&lighting))
        .expect("render");
    let pixels = gpu.readback_rgba8(tex).expect("readback");
    println!("village_2d stats={stats:?} sim_digest={sim_digest:#018x}");
    if let Some(out) = std::env::args().nth(1) {
        let file = std::fs::File::create(&out).expect("create PNG");
        let mut enc = png::Encoder::new(file, W, H);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().expect("header");
        w.write_image_data(&pixels).expect("pixels");
        println!("wrote 2D village PNG to {out}");
    }
    renderer.destroy(&mut gpu).expect("destroy");
}

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
fn main() {
    console_error_panic_hook::set_once();
    let _ = console_log::init_with_level(log::Level::Info);

    wasm_bindgen_futures::spawn_local(async {
        use wasm_bindgen::JsCast;

        let window = web_sys::window().expect("window");
        let doc = window.document().expect("document");
        let canvas = doc
            .get_element_by_id("engine-canvas")
            .expect("#engine-canvas")
            .dyn_into::<web_sys::HtmlCanvasElement>()
            .expect("HtmlCanvasElement");
        let cw = W * 2;
        let ch = H * 2;
        canvas.set_width(cw);
        canvas.set_height(ch);

        let cfg = engine_gpu::SurfaceConfig {
            width: cw,
            height: ch,
            vsync: true,
            prefer_srgb: false,
        };
        let (mut gpu, mut surface) =
            match GpuDevice::new_for_canvas(canvas.clone(), &cfg, &NegotiationPolicy::default())
                .await
            {
                Ok(pair) => pair,
                Err(err) => {
                    let _ = canvas.set_attribute("data-patina-gpu-error", &err.to_string());
                    return;
                }
            };

        let (mut renderer, cam, sprites, lighting, sim_digest) = match build_village(&mut gpu) {
            Ok(s) => s,
            Err(err) => {
                let _ = canvas.set_attribute("data-patina-gpu-error", &err.to_string());
                return;
            }
        };

        let (out_tex, stats) = match renderer.render(&mut gpu, &cam, &sprites, Some(&lighting)) {
            Ok(res) => res,
            Err(err) => {
                let _ = canvas.set_attribute("data-patina-gpu-error", &err.to_string());
                return;
            }
        };

        if let Some(frame) = surface.acquire(&gpu).expect("acquire") {
            renderer
                .present_to_surface(&mut gpu, surface.format(), &frame, out_tex)
                .expect("present_to_surface");
            gpu.present(frame);
        }

        let report_json = serde_json::to_string(gpu.diagnostic_report()).unwrap_or_default();
        let stats_json = serde_json::to_string(&stats).unwrap_or_default();
        let _ = canvas.set_attribute(
            "data-patina-32bit-golden",
            &format!("ptr_bits={}:sim_digest={sim_digest:#018x}", usize::BITS),
        );
        let _ = canvas.set_attribute("data-patina-gpu-report", &report_json);
        let _ = canvas.set_attribute("data-patina-2d-stats", &stats_json);
        let _ = canvas.set_attribute("data-patina-gpu-ready", "1");
    });
}

#[cfg(all(target_family = "wasm", not(target_os = "unknown")))]
fn main() {}
