#![forbid(unsafe_code)]
//! Milestone M1 example: 500 small animated sprites, generated procedurally with
//! `AssetServer::insert`, Y-sorted and instanced by `engine_render` into a low-resolution scene
//! that is upscaled by a whole number. The camera drifts slowly so the sub-pixel composite
//! shift is visible: the world glides smoothly while every art pixel stays a crisp square.
//!
//! Runs natively and on `wasm32-unknown-unknown` (WebGPU, falling back to WebGL2).

use engine::glam::{UVec2, Vec2};
use engine::prelude::*;
use engine::render::{Camera2d, RenderFrameStats, RenderPlugin, Sprite, SpriteRect};

/// Internal art resolution (the 640x360 art frame, 32 px tiles); `Expand` fills any window at a
/// whole-number scale (x3 at 1080p, x4 at 1440p, x6 at 4K).
const INTERNAL: UVec2 = UVec2::new(640, 360);
/// The playfield is larger than the view so the camera has room to drift.
const WORLD: UVec2 = UVec2::new(1280, 720);
const SPRITE_COUNT: u32 = 500;
const FRAMES: u32 = 4;

/// One procedurally drawn animation: a horizontal strip of `FRAMES` frames inside the shared
/// atlas (one texture for every actor, so the Y-sorted actors batch into a single draw call).
#[derive(Clone, Copy)]
struct Sheet {
    row_y: u32,
    frame_size: UVec2,
    fps: f32,
}

impl Sheet {
    fn frame(&self, index: u32) -> SpriteRect {
        SpriteRect::new(
            index * self.frame_size.x,
            self.row_y,
            self.frame_size.x,
            self.frame_size.y,
        )
    }
}

/// Per-sprite motion and animation parameters.
struct Wander {
    home: Vec2,
    radius: Vec2,
    speed: f32,
    phase: f32,
    sheet: usize,
}

/// All generated sheets, kept as a resource so `Update` can pick animation frames.
struct Sheets(Vec<Sheet>);

/// Tiny deterministic PRNG (xorshift32) so the example needs no extra dependency.
struct Rng(u32);

impl Rng {
    fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    fn unit(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 / (1u32 << 24) as f32
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }
}

/// RGBA8 canvas helper for drawing the procedural art.
struct Canvas {
    width: u32,
    height: u32,
    rgba8: Vec<u8>,
}

impl Canvas {
    fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            rgba8: vec![0; (width * height * 4) as usize],
        }
    }

    fn set(&mut self, x: i32, y: i32, c: [u8; 4]) {
        if x >= 0 && y >= 0 && (x as u32) < self.width && (y as u32) < self.height {
            let i = ((y as u32 * self.width + x as u32) * 4) as usize;
            self.rgba8[i..i + 4].copy_from_slice(&c);
        }
    }

    fn get(&self, x: i32, y: i32) -> [u8; 4] {
        if x >= 0 && y >= 0 && (x as u32) < self.width && (y as u32) < self.height {
            let i = ((y as u32 * self.width + x as u32) * 4) as usize;
            [
                self.rgba8[i],
                self.rgba8[i + 1],
                self.rgba8[i + 2],
                self.rgba8[i + 3],
            ]
        } else {
            [0; 4]
        }
    }

    /// Adds a 1-pixel dark outline around every opaque region inside `[x0, x0+w)`.
    fn outline(&mut self, x0: i32, w: i32, color: [u8; 4]) {
        let mut edge = Vec::new();
        for y in 0..self.height as i32 {
            for x in x0..x0 + w {
                if self.get(x, y)[3] != 0 {
                    continue;
                }
                let touches = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dy)| {
                    let (nx, ny) = (x + dx, y + dy);
                    nx >= x0 && nx < x0 + w && self.get(nx, ny)[3] != 0
                });
                if touches {
                    edge.push((x, y));
                }
            }
        }
        for (x, y) in edge {
            self.set(x, y, color);
        }
    }

    /// Copies `other` into this canvas with its top-left corner at `(0, y)`.
    fn blit_rows(&mut self, other: &Canvas, y: u32) {
        for row in 0..other.height {
            let src = (row * other.width * 4) as usize;
            let dst = ((y + row) * self.width * 4) as usize;
            let len = (other.width * 4) as usize;
            self.rgba8[dst..dst + len].copy_from_slice(&other.rgba8[src..src + len]);
        }
    }

    fn into_image(self) -> ImageAsset {
        ImageAsset {
            width: self.width,
            height: self.height,
            rgba8: self.rgba8,
        }
    }
}

const OUTLINE: [u8; 4] = [24, 20, 37, 255];

/// Squashing blob: an ellipse whose height breathes over 4 frames, with two eyes.
fn blob_sheet(body: [u8; 4], shade: [u8; 4]) -> (Canvas, UVec2) {
    let (fw, fh) = (12, 12);
    let mut c = Canvas::new(fw * FRAMES, fh);
    for f in 0..FRAMES as i32 {
        let x0 = f * fw as i32;
        let ry = [4.0, 3.5, 3.0, 3.5][f as usize];
        let rx = [4.0, 4.4, 4.8, 4.4][f as usize];
        let cy = 10.0 - ry;
        for y in 0..fh as i32 {
            for x in 0..fw as i32 {
                let dx = (x as f32 + 0.5 - 6.0) / rx;
                let dy = (y as f32 + 0.5 - cy) / ry;
                if dx * dx + dy * dy <= 1.0 {
                    let col = if dy > 0.35 { shade } else { body };
                    c.set(x0 + x, y, col);
                }
            }
        }
        let eye_y = (cy - 0.5) as i32;
        c.set(x0 + 4, eye_y, OUTLINE);
        c.set(x0 + 7, eye_y, OUTLINE);
        c.outline(x0, fw as i32, OUTLINE);
    }
    (c, UVec2::new(fw, fh))
}

/// Spinning gem: a diamond whose width cycles 4 → 2 → 1 → 2 over 4 frames.
fn gem_sheet(light: [u8; 4], dark: [u8; 4]) -> (Canvas, UVec2) {
    let (fw, fh) = (10, 12);
    let mut c = Canvas::new(fw * FRAMES, fh);
    for f in 0..FRAMES as i32 {
        let x0 = f * fw as i32;
        let half_w = [4, 3, 1, 3][f as usize];
        for y in 1..11 {
            let t = 1.0 - ((y as f32 - 5.5).abs() / 5.0);
            let w = (half_w as f32 * t).round() as i32;
            for x in (5 - w).max(1)..(5 + w).min(9) {
                let col = if x < 5 { light } else { dark };
                c.set(x0 + x, y, col);
            }
        }
        c.outline(x0, fw as i32, OUTLINE);
    }
    (c, UVec2::new(fw, fh))
}

/// Flickering flame: a teardrop whose tip sways over 4 frames.
fn flame_sheet() -> (Canvas, UVec2) {
    let (fw, fh) = (8, 12);
    let outer = [236, 110, 32, 255];
    let inner = [255, 214, 92, 255];
    let mut c = Canvas::new(fw * FRAMES, fh);
    for f in 0..FRAMES as i32 {
        let x0 = f * fw as i32;
        let sway = [0.0, 0.8, 0.0, -0.8][f as usize];
        for y in 1..11 {
            let t = (y as f32 - 1.0) / 9.0; // 0 at the tip, 1 at the base
            let cx = 4.0 + sway * (1.0 - t);
            let half = 0.6 + 2.6 * t.powf(0.7);
            for x in 0..fw as i32 {
                let d = (x as f32 + 0.5 - cx).abs();
                if d <= half {
                    let col = if d <= half * 0.45 && t > 0.35 {
                        inner
                    } else {
                        outer
                    };
                    c.set(x0 + x, y, col);
                }
            }
        }
        c.outline(x0, fw as i32, OUTLINE);
    }
    (c, UVec2::new(fw, fh))
}

/// Pulsing ring: a hollow circle whose radius grows and shrinks over 4 frames.
fn ring_sheet(color: [u8; 4]) -> (Canvas, UVec2) {
    let (fw, fh) = (11, 11);
    let mut c = Canvas::new(fw * FRAMES, fh);
    for f in 0..FRAMES as i32 {
        let x0 = f * fw as i32;
        let r = [3.0, 3.8, 4.6, 3.8][f as usize];
        for y in 0..fh as i32 {
            for x in 0..fw as i32 {
                let d = ((x as f32 + 0.5 - 5.5).powi(2) + (y as f32 + 0.5 - 5.5).powi(2)).sqrt();
                if (d - r).abs() <= 0.75 {
                    c.set(x0 + x, y, color);
                }
            }
        }
        c.outline(x0, fw as i32, OUTLINE);
    }
    (c, UVec2::new(fw, fh))
}

/// Ground: a 32 px (one tile) checkerboard with grass speckles and a 128 px grid, so camera
/// motion and texel crispness are easy to judge.
fn ground_image() -> ImageAsset {
    let mut c = Canvas::new(WORLD.x, WORLD.y);
    let mut rng = Rng(0x9e37_79b9);
    for y in 0..WORLD.y as i32 {
        for x in 0..WORLD.x as i32 {
            let checker = ((x / 32) + (y / 32)) % 2 == 0;
            let mut col = if checker {
                [62, 137, 72, 255]
            } else {
                [56, 124, 66, 255]
            };
            if rng.next_u32().is_multiple_of(23) {
                col = [92, 166, 84, 255];
            }
            if x % 128 == 0 || y % 128 == 0 {
                col = [44, 98, 60, 255];
            }
            c.set(x, y, col);
        }
    }
    c.into_image()
}

fn setup(world: &mut World, res: &mut Resources) {
    let Some(server) = res.get_mut::<AssetServer>() else {
        log::error!("sprites example: AssetServer missing (add AssetPlugin)");
        return;
    };
    // Pack every animation strip into one atlas, one strip per row band.
    let strips = [
        (blob_sheet([120, 220, 96, 255], [72, 160, 80, 255]), 6.0),
        (blob_sheet([232, 120, 160, 255], [176, 80, 128, 255]), 7.0),
        (gem_sheet([150, 220, 255, 255], [72, 130, 220, 255]), 8.0),
        (gem_sheet([255, 236, 140, 255], [224, 168, 48, 255]), 8.0),
        (flame_sheet(), 10.0),
        (ring_sheet([200, 140, 255, 255]), 5.0),
    ];
    let atlas_width = strips.iter().map(|((c, _), _)| c.width).max().unwrap_or(1);
    let atlas_height = strips.iter().map(|((c, _), _)| c.height).sum::<u32>();
    let mut atlas = Canvas::new(atlas_width, atlas_height);
    let mut sheets = Vec::new();
    let mut row_y = 0;
    for ((canvas, frame_size), fps) in &strips {
        atlas.blit_rows(canvas, row_y);
        sheets.push(Sheet {
            row_y,
            frame_size: *frame_size,
            fps: *fps,
        });
        row_y += canvas.height;
    }
    let atlas = server.insert(atlas.into_image());
    let ground = server.insert(ground_image());

    world.spawn((
        Sprite::new(ground),
        Transform::from_xy(0.0, 0.0),
        RenderLayer::GROUND,
    ));

    let mut rng = Rng(0x1234_5678);
    for _ in 0..SPRITE_COUNT {
        let sheet_index = (rng.next_u32() as usize) % sheets.len();
        let sheet = &sheets[sheet_index];
        let home = Vec2::new(
            rng.range(24.0, WORLD.x as f32 - 24.0),
            rng.range(24.0, WORLD.y as f32 - 16.0),
        );
        let frame = sheet.frame_size;
        world.spawn((
            Sprite::new(atlas.clone())
                .with_source_rect(sheet.frame(0))
                // Bottom-centre pivot: the transform is the sprite's foot.
                .with_pivot(Vec2::new((frame.x / 2) as f32, frame.y as f32)),
            Transform::from_xy(home.x, home.y),
            RenderLayer::ACTORS,
            YSort::default(),
            Wander {
                home,
                radius: Vec2::new(rng.range(8.0, 40.0), rng.range(4.0, 20.0)),
                speed: rng.range(0.3, 1.2),
                phase: rng.range(0.0, std::f32::consts::TAU),
                sheet: sheet_index,
            },
        ));
    }

    world.spawn((Camera2d::new(WORLD.as_vec2() * 0.5),));
    res.insert(Sheets(sheets));
    log::info!("sprites example: spawned {SPRITE_COUNT} animated sprites");
}

fn animate(world: &mut World, res: &mut Resources) {
    let t = res.get::<Time>().map_or(0.0, Time::elapsed_secs);
    let Some(Sheets(sheets)) = res.get::<Sheets>() else {
        return;
    };
    for (wander, transform, sprite) in world.query_mut::<(&Wander, &mut Transform, &mut Sprite)>() {
        let a = t * wander.speed + wander.phase;
        let offset = Vec2::new(a.cos() * wander.radius.x, (a * 1.3).sin() * wander.radius.y);
        let velocity_x = -a.sin();
        transform.position.x = wander.home.x + offset.x;
        transform.position.y = wander.home.y + offset.y;
        sprite.flip_x = velocity_x < 0.0;

        let sheet = &sheets[wander.sheet];
        let frame = ((t * sheet.fps + wander.phase * 3.0) as u32) % FRAMES;
        sprite.source_rect = Some(sheet.frame(frame));
    }

    // Slow Lissajous drift (at most ~12 px/s): the scene snaps to whole texels and the
    // remainder is applied at upscale, so motion stays smooth at 4x, 6x or 8x.
    let centre = WORLD.as_vec2() * 0.5;
    for camera in world.query_mut::<&mut Camera2d>() {
        camera.position = centre + Vec2::new((t * 0.04).sin() * 300.0, (t * 0.03).cos() * 170.0);
    }
}

#[cfg(not(target_family = "wasm"))]
fn parse_capture_path() -> Option<String> {
    let mut capture = std::env::var("SPRITES_CAPTURE")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--capture"
            && let Some(p) = args.next()
        {
            capture = Some(p);
        }
    }
    capture
}

#[cfg(not(target_family = "wasm"))]
fn bmp(size: UVec2, rgba: &[u8]) -> Vec<u8> {
    let row = (size.x * 3).div_ceil(4) * 4;
    let data = row * size.y;
    let mut out = Vec::with_capacity(54 + data as usize);
    out.extend_from_slice(b"BM");
    for v in [54 + data, 0, 54, 40] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&(size.x as i32).to_le_bytes());
    out.extend_from_slice(&(size.y as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    for v in [0u32, data, 2835, 2835, 0, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for y in (0..size.y).rev() {
        let start = out.len();
        for x in 0..size.x {
            let i = ((y * size.x + x) * 4) as usize;
            out.extend_from_slice(&[rgba[i + 2], rgba[i + 1], rgba[i]]);
        }
        out.resize(start + row as usize, 0);
    }
    out
}

#[cfg(not(target_family = "wasm"))]
fn capture_system(
    path: String,
    at_frame: u64,
) -> impl FnMut(&Resources, &Resources, &mut Resources) {
    use engine::render::{ExternalTarget, Renderer, read_texture_rgba8, wgpu};
    let mut frame = 0u64;
    move |render_world, res, render_res| {
        frame += 1;
        if frame != at_frame {
            return;
        }
        let Some(renderer) = render_res.get_mut::<Renderer>() else {
            return;
        };
        let size = res
            .get::<WindowResource>()
            .map_or(UVec2::new(1280, 720), |w| w.physical_size);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let texture = renderer
            .gpu()
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("sprites_capture"),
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
            });
        let target = ExternalTarget {
            view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
            size,
            format,
        };
        renderer.render_to_external(render_world, res, &target);
        match read_texture_rgba8(renderer.gpu(), &texture) {
            Ok(rgba) => match std::fs::write(&path, bmp(size, &rgba)) {
                Ok(()) => log::info!("sprites: saved {path}"),
                Err(e) => log::error!("sprites: cannot write {path}: {e}"),
            },
            Err(e) => log::error!("sprites: readback failed: {e}"),
        }
        std::process::exit(0);
    }
}

fn main() {
    #[cfg(not(target_family = "wasm"))]
    let capture_path = parse_capture_path();

    let mut app = App::new(AppConfig {
        title: "Engine M1 — Sprites".to_owned(),
        viewport: ViewportConfig {
            internal_size: INTERNAL,
            scaling_mode: ScalingMode::Expand,
            clear_color: Color::from_hex("#181425").unwrap(),
            ..ViewportConfig::default()
        },
        ..AppConfig::default()
    });

    app.add_plugin(HierarchyPlugin)
        .add_plugin(PlatformPlugin::default())
        .add_plugin(AssetPlugin::default())
        .add_plugin(RenderPlugin::default());

    app.add_system(Stage::Startup, setup);
    app.add_system(Stage::Update, animate);

    // Log what the renderer did every ~2 seconds (runs after RenderPlugin's render system).
    let mut frame: u64 = 0;
    app.add_render_system(move |_render_world, _res, render_res| {
        frame += 1;
        if frame.is_multiple_of(120)
            && let Some(stats) = render_res.get::<RenderFrameStats>()
            && stats.rendered
        {
            log::info!(
                "{:?} {:?}: {}x{} scene at x{} (shift {:?}), {} drawn, {} culled, {} draw calls",
                stats.backend,
                stats.output_format,
                stats.logical_size.x,
                stats.logical_size.y,
                stats.scale,
                stats.shift,
                stats.sprites.drawn,
                stats.sprites.culled,
                stats.draw_calls,
            );
        }
    });

    #[cfg(not(target_family = "wasm"))]
    if let Some(path) = capture_path {
        app.add_render_system(capture_system(path, 30));
    }

    #[cfg(feature = "debug")]
    app.add_plugin(DebugPlugin);

    app.run();
}
