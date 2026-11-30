//! Offscreen `wgpu` Render-to-Texture Viewport (`EDITOR_DESIGN.md` `S5` & `docs/studio-design/`).
//!
//! Exposes:
//! - `ViewportRenderTarget` (`Rgba8UnormSrgb` `render_view` for scene rendering +
//!   gamma-space `Rgba8Unorm` `egui_view` registered with `egui_wgpu::Renderer` for zero double-gamma)
//! - `StudioAtlasData` (`512×256` RGBA pixel-art atlas combining committed `32 px` Wang tiles,
//!   villager/explorer/cottage/tree sprites, and procedural props for both `wgpu` and `egui` UI thumbnails)
//! - `WgpuViewportRenderer` (dual-grid 4-corner Wang autotiling, Y-sorted sprites, isometric & top-down views).

use bytemuck::{Pod, Zeroable};
use engine_core::{Entity, Transform};
use engine_ecs::Name;
use glam::{IVec2, Vec2};
use serde_json::Value;
use wgpu::util::DeviceExt;

use crate::sample::{PlayerSpawn, SampleNpc, SampleProp};
use crate::state::{GridProjection, StudioState, StudioTheme, StudioTool, extract_xy};

/// Atlas dimensions in texels (`16` columns × `32 px` = `512 px` wide, `256 px` tall).
pub const ATLAS_W: u32 = 512;
/// Atlas height in texels.
pub const ATLAS_H: u32 = 256;

/// UV rectangle `[u0, v0, u1, v1]` in normalized `[0.0, 1.0]` coordinates inside `StudioAtlasData`.
#[derive(Clone, Copy, Debug)]
pub struct AtlasUv {
    /// Minimum UV `(u0, v0)`.
    pub min: [f32; 2],
    /// Maximum UV `(u1, v1)`.
    pub max: [f32; 2],
    /// Pixel size `(width, height)` of the sprite/tile in native art pixels.
    pub px_size: [u32; 2],
}

impl AtlasUv {
    const fn from_px(x: u32, y: u32, w: u32, h: u32) -> Self {
        Self {
            min: [x as f32 / ATLAS_W as f32, y as f32 / ATLAS_H as f32],
            max: [
                (x + w) as f32 / ATLAS_W as f32,
                (y + h) as f32 / ATLAS_H as f32,
            ],
            px_size: [w, h],
        }
    }
}

/// UV lookup helpers shared by `WgpuViewportRenderer` and `egui` UI palette/inspector thumbnails.
pub mod atlas_uvs {
    use super::AtlasUv;

    /// Dirt-path Wang tile variant `0..16` (`6` = solid dirt path, `12` = pure grass).
    pub const fn path_variant(idx: usize) -> AtlasUv {
        let col = (idx % 16) as u32;
        AtlasUv::from_px(col * 32, 0, 32, 32)
    }

    /// Tall-grass Wang tile variant `0..16` (`6` = plain meadow grass, `12` = solid tall grass).
    pub const fn tall_variant(idx: usize) -> AtlasUv {
        let col = (idx % 16) as u32;
        AtlasUv::from_px(col * 32, 32, 32, 32)
    }

    /// Keyed-out tall-grass Wang variant `0..16` (meadow background transparent for Decor layering).
    pub const fn tall_keyed_variant(idx: usize) -> AtlasUv {
        let col = (idx % 16) as u32;
        AtlasUv::from_px(col * 32, 224, 32, 32)
    }

    /// Representative `32×32` thumbnail UV for `STUDIO_TILE_PALETTE` `tile_id` (`1..=8`).
    pub const fn palette_tile(tile_id: i32) -> AtlasUv {
        match tile_id {
            1 => tall_variant(6),  // Meadow Grass
            2 => tall_variant(12), // Tall Grass
            3 => path_variant(6),  // Dirt Path (or edge preview path_variant(3))
            4 => AtlasUv::from_px(0, 64, 32, 32),
            5 => AtlasUv::from_px(32, 64, 32, 32),
            6 => AtlasUv::from_px(64, 64, 32, 32),
            7 => AtlasUv::from_px(96, 64, 32, 32),
            _ => AtlasUv::from_px(128, 64, 32, 32),
        }
    }

    /// Edge-rich `32×32` terrain card preview UV (`Dirt Path` shows grass-to-dirt edge `tile_path_03`).
    pub const fn terrain_card_preview(tile_id: i32) -> AtlasUv {
        match tile_id {
            1 => tall_variant(6),
            2 => tall_variant(3),
            3 => path_variant(3),
            other => palette_tile(other),
        }
    }

    /// Explorer / Player Spawn sprite (`31×66`).
    pub const PLAYER_SOUTH: AtlasUv = AtlasUv::from_px(0, 96, 31, 66);
    /// Guide Rowan / Villager sprite (`27×67`).
    pub const NPC_ROWAN: AtlasUv = AtlasUv::from_px(64, 96, 27, 67);
    /// Meadow Oak Tree sprite (`54×76`).
    pub const OAK_TREE: AtlasUv = AtlasUv::from_px(128, 96, 54, 76);
    /// Village Cottage sprite (`97×91`).
    pub const COTTAGE: AtlasUv = AtlasUv::from_px(208, 96, 97, 91);
    /// Wooden Signpost (`32×32`).
    pub const SIGNPOST: AtlasUv = AtlasUv::from_px(160, 64, 32, 32);
    /// Mossy Boulder (`32×32`).
    pub const BOULDER: AtlasUv = AtlasUv::from_px(192, 64, 32, 32);
    /// Stone Waystone (`32×32`).
    pub const WAYSTONE: AtlasUv = AtlasUv::from_px(224, 64, 32, 32);
    /// Area Exit Milepost (`32×32`).
    pub const PORTAL_PAD: AtlasUv = AtlasUv::from_px(256, 64, 32, 32);
    /// Companion Follower sprite (`34×42`).
    pub const FOLLOWER_SOUTH: AtlasUv = AtlasUv::from_px(320, 96, 34, 42);
    /// Solid white texel for untextured rects & outlines.
    pub const SOLID_WHITE: AtlasUv = AtlasUv::from_px(492, 76, 8, 8);
}

// 4-corner Wang lookup tables (`bit3 = TL, bit2 = TR, bit1 = BL, bit0 = BR`).
const PATH_WANG_BY_CORNERS: [usize; 16] = [12, 13, 0, 3, 8, 1, 14, 5, 15, 4, 11, 2, 9, 10, 7, 6];
const TALL_WANG_BY_CORNERS: [usize; 16] = [6, 7, 10, 9, 2, 11, 4, 15, 5, 14, 1, 8, 3, 0, 13, 12];

/// Decoded RGBA8 pixel-art atlas (`512×256`) shared between `wgpu` and `egui`.
pub struct StudioAtlasData {
    /// Raw RGBA8 pixels (`ATLAS_W * ATLAS_H * 4` bytes).
    pub rgba: Vec<u8>,
}

impl StudioAtlasData {
    /// Decodes the committed Studio pixel-art PNGs and procedural starter props into one `512×256` RGBA buffer.
    pub fn build() -> Self {
        let mut rgba = vec![0u8; (ATLAS_W * ATLAS_H * 4) as usize];

        let path_pngs: [&[u8]; 16] = [
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_00.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_01.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_02.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_03.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_04.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_05.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_06.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_07.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_08.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_09.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_10.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_11.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_12.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_13.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_14.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_path_15.png"),
        ];
        for (i, bytes) in path_pngs.iter().enumerate() {
            blit_png(&mut rgba, bytes, (i as u32) * 32, 0, false);
        }

        let tall_pngs: [&[u8]; 16] = [
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_00.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_01.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_02.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_03.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_04.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_05.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_06.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_07.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_08.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_09.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_10.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_11.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_12.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_13.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_14.png"),
            include_bytes!("../../../docs/studio-design/mockups/assets/tile_tall_15.png"),
        ];
        for (i, bytes) in tall_pngs.iter().enumerate() {
            blit_png(&mut rgba, bytes, (i as u32) * 32, 32, false);
            blit_png(&mut rgba, bytes, (i as u32) * 32, 224, true);
        }

        // Sprites (`y = 96..220`)
        blit_png(
            &mut rgba,
            include_bytes!("../../../docs/studio-design/mockups/assets/player64_south.png"),
            0,
            96,
            false,
        );
        blit_png(
            &mut rgba,
            include_bytes!("../../../docs/studio-design/mockups/assets/npc_rowan.png"),
            64,
            96,
            false,
        );
        blit_png(
            &mut rgba,
            include_bytes!("../../../docs/studio-design/mockups/assets/tree64x96.png"),
            128,
            96,
            false,
        );
        blit_png(
            &mut rgba,
            include_bytes!("../../../docs/studio-design/mockups/assets/cottage128.png"),
            208,
            96,
            false,
        );
        blit_png(
            &mut rgba,
            include_bytes!("../../../docs/studio-design/mockups/assets/follower48_south.png"),
            320,
            96,
            false,
        );

        paint_procedural_tiles_and_props(&mut rgba);

        Self { rgba }
    }

    /// Converts the RGBA buffer into an `egui::ColorImage` for nearest-neighbour UI thumbnails.
    pub fn to_egui_color_image(&self) -> egui::ColorImage {
        egui::ColorImage::from_rgba_unmultiplied([ATLAS_W as usize, ATLAS_H as usize], &self.rgba)
    }
}

fn blit_png(dst: &mut [u8], png_bytes: &[u8], dst_x: u32, dst_y: u32, key_meadow_bg: bool) {
    let decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    let Ok(mut reader) = decoder.read_info() else {
        return;
    };
    let mut buf = vec![0u8; reader.output_buffer_size().unwrap_or(0)];
    let Ok(info) = reader.next_frame(&mut buf) else {
        return;
    };
    let src = &buf[..info.buffer_size()];
    let w = info.width;
    let h = info.height;

    for y in 0..h {
        if dst_y + y >= ATLAS_H {
            break;
        }
        for x in 0..w {
            if dst_x + x >= ATLAS_W {
                break;
            }
            let px = match info.color_type {
                png::ColorType::Rgba => {
                    let o = ((y * w + x) * 4) as usize;
                    [src[o], src[o + 1], src[o + 2], src[o + 3]]
                }
                png::ColorType::Rgb => {
                    let o = ((y * w + x) * 3) as usize;
                    [src[o], src[o + 1], src[o + 2], 255]
                }
                _ => [255, 255, 255, 255],
            };
            // Key out light meadow-grass background (`g >= 182 && r >= 130 && b <= 135`) for Decor overlay row
            let out_px = if key_meadow_bg && px[1] >= 182 && px[0] >= 130 && px[2] <= 135 {
                [0, 0, 0, 0]
            } else {
                px
            };
            let di = (((dst_y + y) * ATLAS_W + (dst_x + x)) * 4) as usize;
            dst[di..di + 4].copy_from_slice(&out_px);
        }
    }
}

fn paint_procedural_tiles_and_props(rgba: &mut [u8]) {
    let mut set_px = |x: u32, y: u32, c: [u8; 4]| {
        if x < ATLAS_W && y < ATLAS_H {
            let idx = ((y * ATLAS_W + x) * 4) as usize;
            rgba[idx..idx + 4].copy_from_slice(&c);
        }
    };

    // Col 0 (0, 64): Sandy Shore
    for y in 0..32u32 {
        for x in 0..32u32 {
            let speck = ((x * 7 + y * 13) % 11) == 0;
            let c = if speck {
                [204, 182, 122, 255]
            } else {
                [232, 212, 152, 255]
            };
            set_px(x, 64 + y, c);
        }
    }

    // Col 1 (32, 64): Clear Water
    for y in 0..32u32 {
        for x in 0..32u32 {
            let ripple = (y % 8 == 2 && (4..14).contains(&(x % 16)))
                || (y % 8 == 6 && (9..18).contains(&(x % 20)));
            let c = if ripple {
                [142, 210, 248, 255]
            } else if (x + y).is_multiple_of(2) {
                [64, 146, 214, 255]
            } else {
                [56, 136, 204, 255]
            };
            set_px(32 + x, 64 + y, c);
        }
    }

    // Col 2 (64, 64): Wildflowers (transparent background so underlying Meadow Grass shines through!)
    for &(fx, fy, petal) in &[
        (8u32, 9u32, [250, 212, 84, 255]),
        (21, 14, [255, 246, 224, 255]),
        (12, 23, [244, 154, 178, 255]),
        (24, 25, [250, 212, 84, 255]),
    ] {
        set_px(64 + fx, 64 + fy + 2, [64, 142, 68, 255]);
        set_px(64 + fx, 64 + fy + 3, [64, 142, 68, 255]);
        for (dx, dy) in [(-1i32, 0), (1, 0), (0, -1), (0, 1)] {
            set_px(
                (64 + fx as i32 + dx) as u32,
                (64 + fy as i32 + dy) as u32,
                petal,
            );
        }
        set_px(64 + fx, 64 + fy, [238, 138, 44, 255]);
    }

    // Col 3 (96, 64): Timber Floor / Bridge planks
    for y in 0..32u32 {
        for x in 0..32u32 {
            let seam = y % 8 == 0 || (x == 16 && (y / 8) % 2 == 0) || (x == 8 && (y / 8) % 2 == 1);
            let grain = (x * 3 + y) % 9 == 0;
            let c = if seam {
                [92, 60, 36, 255]
            } else if grain {
                [142, 98, 62, 255]
            } else {
                [164, 116, 76, 255]
            };
            set_px(96 + x, 64 + y, c);
        }
    }

    // Col 4 (128, 64): Collision hatched overlay
    for y in 0..32u32 {
        for x in 0..32u32 {
            let border = x <= 1 || x >= 30 || y <= 1 || y >= 30;
            let hatch = (x + y) % 8 < 3;
            let c = if border {
                [242, 112, 95, 235]
            } else if hatch {
                [242, 112, 95, 165]
            } else {
                [28, 36, 44, 95]
            };
            set_px(128 + x, 64 + y, c);
        }
    }

    // Col 5 (160, 64): Wooden Signpost (32x32)
    for y in 16..30u32 {
        for x in 14..18u32 {
            set_px(160 + x, 64 + y, [112, 74, 42, 255]);
        }
    }
    for y in 5..18u32 {
        for x in 5..27u32 {
            let border = x == 5 || x == 26 || y == 5 || y == 17;
            let line = (y == 9 || y == 13) && (8..23).contains(&x);
            let c = if border {
                [76, 48, 26, 255]
            } else if line {
                [104, 68, 38, 255]
            } else {
                [198, 152, 96, 255]
            };
            set_px(160 + x, 64 + y, c);
        }
    }

    // Col 6 (192, 64): Mossy Boulder (32x32)
    for y in 6..29u32 {
        for x in 4..28u32 {
            let dx = x as f32 - 16.0;
            let dy = (y as f32 - 18.0) * 1.15;
            let d2 = dx * dx + dy * dy;
            if d2 <= 128.0 {
                let c = if d2 > 98.0 {
                    [58, 66, 74, 255]
                } else if y < 13 && (x + y).is_multiple_of(2) {
                    [96, 156, 88, 255]
                } else if x < 14 && y < 17 {
                    [156, 168, 180, 255]
                } else {
                    [116, 128, 140, 255]
                };
                set_px(192 + x, 64 + y, c);
            }
        }
    }

    // Col 7 (224, 64): Stone Waystone (32x32)
    for y in 4..30u32 {
        for x in 9..23u32 {
            let border = x == 9 || x == 22 || y == 4 || y == 29;
            let rune = (14..18).contains(&x) && (10..22).contains(&y);
            let c = if border {
                [56, 66, 76, 255]
            } else if rune {
                [61, 190, 163, 255]
            } else {
                [128, 140, 152, 255]
            };
            set_px(224 + x, 64 + y, c);
        }
    }

    // Col 8 (256, 64): Carved Stone Exit Milepost & Copper Lantern (32x32)
    for y in 6..30u32 {
        for x in 10..22u32 {
            let border = x == 10 || x == 21 || y == 6 || y == 29;
            let cap = (7..13).contains(&y) && (12..20).contains(&x);
            let arrow = (16..20).contains(&y) && (13..19).contains(&x);
            let c = if border {
                [46, 52, 58, 255]
            } else if cap {
                [218, 138, 82, 255]
            } else if arrow {
                [246, 214, 146, 255]
            } else {
                [134, 144, 154, 255]
            };
            set_px(256 + x, 64 + y, c);
        }
    }

    // Solid white patch at (488..504, 72..88)
    for y in 72..88u32 {
        for x in 488..504u32 {
            set_px(x, y, [255, 255, 255, 255]);
        }
    }
}

/// External viewport render target (`S5`) shared between `egui_wgpu` and the engine renderer.
pub struct ViewportRenderTarget {
    /// Underlying GPU texture (`Rgba8Unorm` with `Rgba8UnormSrgb` view capability).
    pub texture: wgpu::Texture,
    /// Linear-to-sRGB hardware encoding view (`Rgba8UnormSrgb`) passed to scene render passes.
    pub render_view: wgpu::TextureView,
    /// Gamma-space view (`Rgba8Unorm`) sampled by `egui_wgpu` without double-gamma washout.
    pub egui_view: wgpu::TextureView,
    /// Registered `egui::TextureId` displayed inside the Viewport panel.
    pub egui_texture_id: egui::TextureId,
    /// Current target width in physical pixels.
    pub width: u32,
    /// Current target height in physical pixels.
    pub height: u32,
}

impl ViewportRenderTarget {
    /// Format used by scene render pipelines targeting `self.render_view`.
    pub const RENDER_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

    /// Allocates and registers a new offscreen viewport render target.
    pub fn new(
        device: &wgpu::Device,
        egui_renderer: &mut egui_wgpu::Renderer,
        width: u32,
        height: u32,
    ) -> Self {
        let width = width.clamp(64, 4096);
        let height = height.clamp(64, 4096);
        let (texture, render_view, egui_view) =
            create_viewport_texture_and_views(device, width, height);
        let egui_texture_id =
            egui_renderer.register_native_texture(device, &egui_view, wgpu::FilterMode::Nearest);
        Self {
            texture,
            render_view,
            egui_view,
            egui_texture_id,
            width,
            height,
        }
    }

    /// Resizes the offscreen texture if `(width, height)` changed and rebinds `self.egui_texture_id`.
    pub fn ensure_size(
        &mut self,
        device: &wgpu::Device,
        egui_renderer: &mut egui_wgpu::Renderer,
        width: u32,
        height: u32,
    ) {
        let width = width.clamp(64, 4096);
        let height = height.clamp(64, 4096);
        if self.width == width && self.height == height {
            return;
        }
        let (texture, render_view, egui_view) =
            create_viewport_texture_and_views(device, width, height);
        egui_renderer.update_egui_texture_from_wgpu_texture(
            device,
            &egui_view,
            wgpu::FilterMode::Nearest,
            self.egui_texture_id,
        );
        self.texture = texture;
        self.render_view = render_view;
        self.egui_view = egui_view;
        self.width = width;
        self.height = height;
    }
}

fn create_viewport_texture_and_views(
    device: &wgpu::Device,
    width: u32,
    height: u32,
) -> (wgpu::Texture, wgpu::TextureView, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("patina_studio_viewport_texture"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureFormat::Rgba8UnormSrgb,
        ],
    });
    let render_view = texture.create_view(&wgpu::TextureViewDescriptor {
        label: Some("patina_studio_viewport_srgb_render_view"),
        format: Some(wgpu::TextureFormat::Rgba8UnormSrgb),
        ..Default::default()
    });
    let egui_view = texture.create_view(&wgpu::TextureViewDescriptor {
        label: Some("patina_studio_viewport_gamma_egui_view"),
        format: Some(wgpu::TextureFormat::Rgba8Unorm),
        ..Default::default()
    });
    (texture, render_view, egui_view)
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ViewportUniforms {
    camera_center: [f32; 2],
    viewport_size: [f32; 2],
    zoom_scale: f32,
    _pad: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct QuadInstance {
    world_min: [f32; 2],
    world_size: [f32; 2],
    uv_min: [f32; 2],
    uv_max: [f32; 2],
    tint: [f32; 4],
    shape_flags: [f32; 4], // [0] = 1.0 for 2:1 isometric diamond clip, 2.0 for diamond outline
}

const VIEWPORT_WGSL: &str = r#"
struct Uniforms {
    camera_center: vec2<f32>,
    viewport_size: vec2<f32>,
    zoom_scale: f32,
    _pad0: f32,
    _pad1: f32,
    _pad2: f32,
};

@group(0) @binding(0) var<uniform> u_view: Uniforms;
@group(0) @binding(1) var t_atlas: texture_2d<f32>;
@group(0) @binding(2) var s_atlas: sampler;

struct InstanceIn {
    @location(0) world_min: vec2<f32>,
    @location(1) world_size: vec2<f32>,
    @location(2) uv_min: vec2<f32>,
    @location(3) uv_max: vec2<f32>,
    @location(4) tint: vec4<f32>,
    @location(5) shape_flags: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) tint: vec4<f32>,
    @location(2) local_uv: vec2<f32>,
    @location(3) shape_mode: f32,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, inst: InstanceIn) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );
    let c = corners[vid];
    let world_pos = inst.world_min + c * inst.world_size;
    let screen_px = round((world_pos - u_view.camera_center) * u_view.zoom_scale + u_view.viewport_size * 0.5);
    let ndc = vec2<f32>(
        (screen_px.x / u_view.viewport_size.x) * 2.0 - 1.0,
        1.0 - (screen_px.y / u_view.viewport_size.y) * 2.0,
    );

    var out: VsOut;
    out.clip_pos = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = mix(inst.uv_min, inst.uv_max, c);
    out.tint = inst.tint;
    out.local_uv = c;
    out.shape_mode = inst.shape_flags.x;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let manhattan = abs(in.local_uv.x - 0.5) + abs(in.local_uv.y - 0.5);
    if (in.shape_mode > 0.5 && manhattan > 0.5) {
        discard;
    }
    if (in.shape_mode > 1.5 && manhattan < 0.455) {
        discard;
    }
    let texel = textureSample(t_atlas, s_atlas, in.uv);
    var out_col = texel * in.tint;
    if (in.shape_mode > 0.5 && in.shape_mode < 1.5 && manhattan > 0.468) {
        out_col = vec4<f32>(out_col.rgb * 0.78, out_col.a);
    }
    if (out_col.a <= 0.005) {
        discard;
    }
    return out_col;
}
"#;

/// Built-in pixel-crisp `wgpu` scene & gizmo renderer targeting `ViewportRenderTarget`.
pub struct WgpuViewportRenderer {
    pipeline: wgpu::RenderPipeline,
    uniform_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    instance_buffer: wgpu::Buffer,
    instance_capacity: usize,
    instances: Vec<QuadInstance>,
}

impl WgpuViewportRenderer {
    /// Compiles the WGSL instanced sprite/tile pipeline and uploads `atlas` (`512×256` RGBA8).
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, atlas: &StudioAtlasData) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("patina_studio_viewport_shader"),
            source: wgpu::ShaderSource::Wgsl(VIEWPORT_WGSL.into()),
        });

        let atlas_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("patina_studio_starter_atlas"),
            size: wgpu::Extent3d {
                width: ATLAS_W,
                height: ATLAS_H,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &atlas_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &atlas.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(ATLAS_W * 4),
                rows_per_image: Some(ATLAS_H),
            },
            wgpu::Extent3d {
                width: ATLAS_W,
                height: ATLAS_H,
                depth_or_array_layers: 1,
            },
        );
        let atlas_view = atlas_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let atlas_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("patina_studio_nearest_sampler"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let uniform_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("patina_studio_viewport_uniforms"),
            contents: bytemuck::bytes_of(&ViewportUniforms::zeroed()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("patina_studio_viewport_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("patina_studio_viewport_bg"),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&atlas_sampler),
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("patina_studio_viewport_pl"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("patina_studio_viewport_pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<QuadInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x2,
                        1 => Float32x2,
                        2 => Float32x2,
                        3 => Float32x2,
                        4 => Float32x4,
                        5 => Float32x4,
                    ],
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: ViewportRenderTarget::RENDER_FORMAT,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });

        let instance_capacity = 16384;
        let instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("patina_studio_viewport_instances"),
            size: (instance_capacity * std::mem::size_of::<QuadInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            pipeline,
            uniform_buffer,
            bind_group,
            instance_buffer,
            instance_capacity,
            instances: Vec::with_capacity(4096),
        }
    }

    /// Renders `studio` (authoring scene OR live `PreviewSession` world) into `target.render_view`.
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &ViewportRenderTarget,
        studio: &StudioState,
        hovered_world: Option<Vec2>,
    ) {
        self.instances.clear();

        let vp_size = Vec2::new(target.width as f32, target.height as f32);
        let zoom = studio.camera.effective_px_scale().max(0.25);
        let ts = studio.doc.tile_size.max(1) as f32;
        let is_iso = studio.camera.projection == GridProjection::Isometric2to1;

        let (min_tx, max_tx, min_ty, max_ty) = if is_iso {
            let corners = [
                studio.camera.screen_to_world(Vec2::ZERO, vp_size, ts),
                studio
                    .camera
                    .screen_to_world(Vec2::new(vp_size.x, 0.0), vp_size, ts),
                studio
                    .camera
                    .screen_to_world(Vec2::new(0.0, vp_size.y), vp_size, ts),
                studio.camera.screen_to_world(vp_size, vp_size, ts),
            ];
            let mut min_l = corners[0];
            let mut max_l = corners[0];
            for c in &corners[1..] {
                min_l = min_l.min(*c);
                max_l = max_l.max(*c);
            }
            (
                ((min_l.x / ts).floor() as i32 - 2).max(-64),
                ((max_l.x / ts).ceil() as i32 + 2).min(64),
                ((min_l.y / ts).floor() as i32 - 2).max(-64),
                ((max_l.y / ts).ceil() as i32 + 2).min(64),
            )
        } else {
            let half_world = (vp_size * 0.5) / zoom + Vec2::splat(ts * 2.0);
            let world_min = studio.camera.center_world - half_world;
            let world_max = studio.camera.center_world + half_world;
            (
                (world_min.x / ts).floor() as i32 - 1,
                (world_max.x / ts).ceil() as i32 + 1,
                (world_min.y / ts).floor() as i32 - 1,
                (world_max.y / ts).ceil() as i32 + 1,
            )
        };

        let tile_box_at = |logical_min: Vec2| -> (Vec2, Vec2, f32) {
            if is_iso {
                let top_center = studio.camera.logical_to_view(logical_min, ts);
                (
                    Vec2::new(top_center.x - ts * 0.5, top_center.y),
                    Vec2::new(ts, ts * 0.5),
                    1.0,
                )
            } else {
                (logical_min, Vec2::splat(ts), 0.0)
            }
        };

        let tile_box = |tx: i32, ty: i32| tile_box_at(Vec2::new(tx as f32 * ts, ty as f32 * ts));

        // 1. Subtle studio dot-matrix canvas outside painted tiles (`map-workspace-dark`).
        if studio.pie.is_none() && !is_iso {
            let dot_col = match studio.theme {
                StudioTheme::PatinaDark => srgb_u8_to_linear([36, 42, 46, 255]),
                StudioTheme::PatinaLight => srgb_u8_to_linear([176, 184, 188, 255]),
            };
            let dot_sz = (2.0 / zoom).max(1.0);
            for ty in min_ty..=max_ty {
                for tx in min_tx..=max_tx {
                    self.push_solid_rect(
                        Vec2::new(tx as f32 * ts, ty as f32 * ts),
                        Vec2::splat(dot_sz),
                        dot_col,
                    );
                }
            }
        }

        // 2. Render visible Ground and Decor tile layers (with seamless 4-corner Wang autotiling!).
        let (map_min, map_max) = studio.painted_map_tile_bounds();
        let wang_min_x = (min_tx - 1).max(map_min.x);
        let wang_max_x = max_tx.min((map_max.x - 1).max(map_min.x));
        let wang_min_y = (min_ty - 1).max(map_min.y);
        let wang_max_y = max_ty.min((map_max.y - 1).max(map_min.y));

        let ground_visible = studio
            .layer_visibility
            .get("Ground")
            .copied()
            .unwrap_or(true);
        if ground_visible && let Some(ground) = studio.doc.layer("Ground") {
            // Base pass: draw Meadow Grass under any painted Ground cell (`1` or `3`), or exact tile (`4..=8`).
            for ty in min_ty..=max_ty {
                for tx in min_tx..=max_tx {
                    let tid = ground.get_tile(IVec2::new(tx, ty));
                    if tid <= 0 {
                        continue;
                    }
                    let (bmin, bsize, mode) = tile_box(tx, ty);
                    let uv = match tid {
                        1 | 3 => atlas_uvs::tall_variant(6), // Seamless Meadow Grass base
                        2 => atlas_uvs::tall_variant(12),
                        other => atlas_uvs::palette_tile(other),
                    };
                    self.push_uv_shaped(bmin, bsize, uv, [1.0, 1.0, 1.0, 1.0], mode);
                }
            }

            // Dual-grid 4-corner Wang pass for Dirt Path (`tid == 3`) clamped within painted bounds!
            for ty in wang_min_y..=wang_max_y {
                for tx in wang_min_x..=wang_max_x {
                    let tl = usize::from(ground.get_tile(IVec2::new(tx, ty)) == 3);
                    let tr = usize::from(ground.get_tile(IVec2::new(tx + 1, ty)) == 3);
                    let bl = usize::from(ground.get_tile(IVec2::new(tx, ty + 1)) == 3);
                    let br = usize::from(ground.get_tile(IVec2::new(tx + 1, ty + 1)) == 3);
                    let mask = (tl << 3) | (tr << 2) | (bl << 1) | br;
                    if mask == 0 {
                        continue;
                    }
                    let variant = PATH_WANG_BY_CORNERS[mask];
                    let dual_logical = Vec2::new((tx as f32 + 0.5) * ts, (ty as f32 + 0.5) * ts);
                    let (bmin, bsize, mode) = tile_box_at(dual_logical);
                    self.push_uv_shaped(
                        bmin,
                        bsize,
                        atlas_uvs::path_variant(variant),
                        [1.0, 1.0, 1.0, 1.0],
                        mode,
                    );
                }
            }
        }

        let decor_visible = studio
            .layer_visibility
            .get("Decor")
            .copied()
            .unwrap_or(true);
        if decor_visible && let Some(decor) = studio.doc.layer("Decor") {
            // Dual-grid 4-corner Wang pass for Tall Grass (`tid == 2`)!
            for ty in wang_min_y..=wang_max_y {
                for tx in wang_min_x..=wang_max_x {
                    let tl = usize::from(decor.get_tile(IVec2::new(tx, ty)) == 2);
                    let tr = usize::from(decor.get_tile(IVec2::new(tx + 1, ty)) == 2);
                    let bl = usize::from(decor.get_tile(IVec2::new(tx, ty + 1)) == 2);
                    let br = usize::from(decor.get_tile(IVec2::new(tx + 1, ty + 1)) == 2);
                    let mask = (tl << 3) | (tr << 2) | (bl << 1) | br;
                    if mask == 0 {
                        continue;
                    }
                    let variant = TALL_WANG_BY_CORNERS[mask];
                    let dual_logical = Vec2::new((tx as f32 + 0.5) * ts, (ty as f32 + 0.5) * ts);
                    let (bmin, bsize, mode) = tile_box_at(dual_logical);
                    self.push_uv_shaped(
                        bmin,
                        bsize,
                        atlas_uvs::tall_keyed_variant(variant),
                        [1.0, 1.0, 1.0, 1.0],
                        mode,
                    );
                }
            }

            // Other Decor tiles (`Wildflowers`, `Dirt`, etc.)
            for ty in min_ty..=max_ty {
                for tx in min_tx..=max_tx {
                    let tid = decor.get_tile(IVec2::new(tx, ty));
                    if tid <= 0 || tid == 2 {
                        continue;
                    }
                    let (bmin, bsize, mode) = tile_box(tx, ty);
                    self.push_uv_shaped(
                        bmin,
                        bsize,
                        atlas_uvs::palette_tile(tid),
                        [1.0, 1.0, 1.0, 1.0],
                        mode,
                    );
                }
            }
        }

        // 3. Optional Collision overlay (when toggled, visible in Layers, or actively painting Collision).
        let col_layer_vis = studio
            .layer_visibility
            .get("Collision")
            .copied()
            .unwrap_or(false);
        let draw_collision = studio.pie.is_none()
            && (studio.camera.show_collision
                || col_layer_vis
                || studio.active_layer == "Collision");
        if draw_collision && let Some(col_layer) = studio.doc.layer("Collision") {
            for ty in min_ty..=max_ty {
                for tx in min_tx..=max_tx {
                    if col_layer.get_tile(IVec2::new(tx, ty)) != 0 {
                        let (bmin, bsize, mode) = tile_box(tx, ty);
                        self.push_uv_shaped(
                            bmin,
                            bsize,
                            atlas_uvs::palette_tile(8),
                            [1.0, 1.0, 1.0, 0.85],
                            mode,
                        );
                    }
                }
            }
        }

        // 4. Crisp tile grid lines over the map bounds (Edit mode).
        let (map_min, map_max) = studio.painted_map_tile_bounds();
        let gmin_x = map_min.x.max(min_tx);
        let gmax_x = (map_max.x + 1).min(max_tx);
        let gmin_y = map_min.y.max(min_ty);
        let gmax_y = (map_max.y + 1).min(max_ty);

        if studio.camera.show_grid
            && studio.pie.is_none()
            && !is_iso
            && gmin_x <= gmax_x
            && gmin_y <= gmax_y
        {
            let line_w = (1.0 / zoom).max(0.5);
            let grid_col = srgb_u8_to_linear([24, 52, 28, 48]);
            for tx in gmin_x..=gmax_x {
                let x = tx as f32 * ts;
                self.push_solid_rect(
                    Vec2::new(x, gmin_y as f32 * ts),
                    Vec2::new(line_w, (gmax_y - gmin_y) as f32 * ts),
                    grid_col,
                );
            }
            for ty in gmin_y..=gmax_y {
                let y = ty as f32 * ts;
                self.push_solid_rect(
                    Vec2::new(gmin_x as f32 * ts, y),
                    Vec2::new((gmax_x - gmin_x) as f32 * ts, line_w),
                    grid_col,
                );
            }
        } else if studio.camera.show_grid && studio.pie.is_none() && is_iso {
            let grid_col = srgb_u8_to_linear([36, 68, 44, 72]);
            for ty in map_min.y..=map_max.y {
                for tx in map_min.x..=map_max.x {
                    let (bmin, bsize, _) = tile_box(tx, ty);
                    self.push_solid_rect_shaped(bmin, bsize, grid_col, 2.0);
                }
            }
        }

        // 5. Collect and Y-sort entities (from isolated PreviewSession during Play, or SceneDocument during Edit!).
        struct DrawableEntity {
            scene_id: Option<engine_scene::SceneEntityId>,
            pos: Vec2,
            uv: AtlasUv,
            tint: [f32; 4],
        }
        let mut drawables = Vec::new();

        if let Some(pie) = &studio.pie {
            let w = pie.session.world();
            for (e, tf) in w.query::<(Entity, &Transform)>().iter() {
                let pos = tf.position.truncate();
                let (uv, tint) = if let Ok(sp) = w.get::<&PlayerSpawn>(e) {
                    drawables.push(DrawableEntity {
                        scene_id: None,
                        pos: pos + Vec2::new(ts * 0.95, 2.0),
                        uv: atlas_uvs::FOLLOWER_SOUTH,
                        tint: [1.0, 1.0, 1.0, 1.0],
                    });
                    (atlas_uvs::PLAYER_SOUTH, sp.tint)
                } else if w.get::<&SampleNpc>(e).is_ok() {
                    let is_ranger = w
                        .get::<&Name>(e)
                        .map(|n| n.0.contains("Ranger") || n.0.contains("Rowan"))
                        .unwrap_or(false);
                    let npc_tint = if is_ranger {
                        [1.0, 1.0, 1.0, 1.0]
                    } else {
                        [0.86, 0.96, 1.0, 1.0]
                    };
                    (atlas_uvs::NPC_ROWAN, npc_tint)
                } else if let Ok(prop) = w.get::<&SampleProp>(e) {
                    (prop_uv(&prop.sprite_kind), [1.0, 1.0, 1.0, 1.0])
                } else {
                    (atlas_uvs::WAYSTONE, [1.0, 1.0, 1.0, 1.0])
                };
                drawables.push(DrawableEntity {
                    scene_id: pie.session.map.ecs_to_scene.get(&e).copied(),
                    pos,
                    uv,
                    tint,
                });
            }
        } else {
            for (&id, rec) in &studio.doc.entities {
                let Ok(resolved) = rec.resolve_components(&studio.registry, &studio.prefabs) else {
                    continue;
                };
                let visible = resolved
                    .get("engine.visibility")
                    .and_then(|v| v.get("visible"))
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                if !visible {
                    continue;
                }
                let pos = extract_xy(&resolved);
                let (uv, tint) = if let Some(sp) = resolved.get("sample.player_spawn") {
                    drawables.push(DrawableEntity {
                        scene_id: None,
                        pos: pos + Vec2::new(ts * 0.95, 2.0),
                        uv: atlas_uvs::FOLLOWER_SOUTH,
                        tint: [1.0, 1.0, 1.0, 1.0],
                    });
                    let t = sp
                        .get("tint")
                        .and_then(Value::as_array)
                        .map(|a| {
                            [
                                a.first().and_then(Value::as_f64).unwrap_or(1.0) as f32,
                                a.get(1).and_then(Value::as_f64).unwrap_or(1.0) as f32,
                                a.get(2).and_then(Value::as_f64).unwrap_or(1.0) as f32,
                                a.get(3).and_then(Value::as_f64).unwrap_or(1.0) as f32,
                            ]
                        })
                        .unwrap_or([1.0, 1.0, 1.0, 1.0]);
                    (atlas_uvs::PLAYER_SOUTH, t)
                } else if resolved.contains_key("sample.npc") {
                    let is_ranger = rec.prefab.as_deref() == Some("npc.ranger");
                    let npc_tint = if is_ranger {
                        [1.0, 1.0, 1.0, 1.0]
                    } else {
                        [0.86, 0.96, 1.0, 1.0]
                    };
                    (atlas_uvs::NPC_ROWAN, npc_tint)
                } else if let Some(prop) = resolved.get("sample.prop") {
                    let kind = prop
                        .get("sprite_kind")
                        .and_then(Value::as_str)
                        .unwrap_or("oak_tree");
                    (prop_uv(kind), [1.0, 1.0, 1.0, 1.0])
                } else {
                    (atlas_uvs::WAYSTONE, [1.0, 1.0, 1.0, 1.0])
                };
                drawables.push(DrawableEntity {
                    scene_id: Some(id),
                    pos,
                    uv,
                    tint,
                });
            }
        }

        drawables.sort_by(|a, b| {
            let ay = studio.camera.logical_to_view(a.pos, ts).y;
            let by = studio.camera.logical_to_view(b.pos, ts).y;
            ay.total_cmp(&by)
        });

        let show_transform_handles =
            matches!(studio.active_tool, StudioTool::Select | StudioTool::Move);

        for d in &drawables {
            let sprite_size = Vec2::new(d.uv.px_size[0] as f32, d.uv.px_size[1] as f32);
            let foot_center = if is_iso {
                studio
                    .camera
                    .logical_to_view(d.pos + Vec2::splat(ts * 0.5), ts)
            } else {
                Vec2::new(d.pos.x + ts * 0.5, d.pos.y + ts)
            };
            let draw_min = Vec2::new(
                (foot_center.x - sprite_size.x * 0.5).round(),
                (foot_center.y - sprite_size.y).round(),
            );

            // Soft foliage-tinted contact shadow beneath entity
            let shadow_w = (sprite_size.x * 0.72).min(ts * 1.6);
            self.push_solid_rect(
                Vec2::new(foot_center.x - shadow_w * 0.5, foot_center.y - 5.0),
                Vec2::new(shadow_w, 6.0),
                srgb_u8_to_linear([18, 56, 26, 86]),
            );
            self.push_uv_shaped(draw_min, sprite_size, d.uv, d.tint, 0.0);

            // Selection outline & gizmo (`README.md` §Notes: handles & gizmo ONLY while Select or Move is active!)
            if studio.pie.is_none() && d.scene_id.is_some() && d.scene_id == studio.selected_entity
            {
                let box_min = draw_min - Vec2::splat(3.0);
                let box_size = sprite_size + Vec2::splat(6.0);
                if show_transform_handles {
                    // 4px dark under-stroke + 2px crisp white selection box + 4 corner handles + X/Y gizmo
                    self.push_outline_rect(
                        box_min - Vec2::splat(1.0 / zoom),
                        box_size + Vec2::splat(2.0 / zoom),
                        (3.0 / zoom).max(1.5),
                        srgb_u8_to_linear([8, 18, 14, 205]),
                    );
                    self.push_outline_rect(
                        box_min,
                        box_size,
                        (1.75 / zoom).max(1.0),
                        [1.0, 1.0, 1.0, 1.0],
                    );
                    let hs = (6.0 / zoom).max(3.0);
                    for corner in [
                        box_min,
                        Vec2::new(box_min.x + box_size.x, box_min.y),
                        Vec2::new(box_min.x, box_min.y + box_size.y),
                        box_min + box_size,
                    ] {
                        self.push_solid_rect(
                            corner - Vec2::splat(hs * 0.5),
                            Vec2::splat(hs),
                            [1.0, 1.0, 1.0, 1.0],
                        );
                    }
                    // X arrow (`#FF8A5C`) and Y arrow (`#5CC8FF`) from foot pivot
                    let bar = (3.0 / zoom).max(1.5);
                    let len = ts * 1.15;
                    self.push_solid_rect(
                        Vec2::new(foot_center.x, foot_center.y - bar * 0.5),
                        Vec2::new(len, bar),
                        srgb_u8_to_linear([255, 138, 92, 255]),
                    );
                    self.push_solid_rect(
                        Vec2::new(foot_center.x - bar * 0.5, foot_center.y),
                        Vec2::new(bar, len),
                        srgb_u8_to_linear([92, 200, 255, 255]),
                    );
                } else {
                    // Passive context outline while painting (`Brush` / `Eraser` / `Fill`) — zero handles or gizmo!
                    self.push_outline_rect(
                        box_min,
                        box_size,
                        (1.25 / zoom).max(0.75),
                        srgb_u8_to_linear([255, 255, 255, 160]),
                    );
                }
            }
        }

        // 6. Hovered tile brush footprint (`1x1`, `2x2`, `3x3`) / placement preview ghost in Edit mode.
        if studio.pie.is_none()
            && let Some(hw) = hovered_world
        {
            let tc = studio.world_to_tile(hw);
            let fp = i32::from(studio.brush_footprint.clamp(1, 3));
            let half = fp / 2;
            match studio.active_tool {
                StudioTool::Brush | StudioTool::Fill => {
                    let span = if studio.active_tool == StudioTool::Brush {
                        fp
                    } else {
                        1
                    };
                    let span_half = if studio.active_tool == StudioTool::Brush {
                        half
                    } else {
                        0
                    };
                    let uv = atlas_uvs::palette_tile(studio.selected_tile_id);
                    for dy in 0..span {
                        for dx in 0..span {
                            let (cmin, csize, mode) =
                                tile_box(tc.x + dx - span_half, tc.y + dy - span_half);
                            self.push_uv_shaped(cmin, csize, uv, [1.0, 1.0, 1.0, 0.78], mode);
                        }
                    }
                    if !is_iso {
                        let omin = Vec2::new(
                            (tc.x - span_half) as f32 * ts,
                            (tc.y - span_half) as f32 * ts,
                        );
                        let osize = Vec2::splat(span as f32 * ts);
                        self.push_outline_rect(
                            omin,
                            osize,
                            (2.0 / zoom).max(1.0),
                            [1.0, 1.0, 1.0, 0.92],
                        );
                    } else {
                        let (cmin, csize, _) = tile_box(tc.x, tc.y);
                        self.push_solid_rect_shaped(
                            cmin,
                            csize,
                            srgb_u8_to_linear([61, 190, 163, 240]),
                            2.0,
                        );
                    }
                }
                StudioTool::Eraser => {
                    let (cell_min, cell_size, _) = tile_box(tc.x, tc.y);
                    if is_iso {
                        self.push_solid_rect_shaped(
                            cell_min,
                            cell_size,
                            srgb_u8_to_linear([242, 112, 95, 240]),
                            2.0,
                        );
                    } else {
                        self.push_outline_rect(
                            cell_min,
                            cell_size,
                            (2.0 / zoom).max(1.0),
                            srgb_u8_to_linear([242, 112, 95, 235]),
                        );
                    }
                }
                StudioTool::Select | StudioTool::Move => {}
            }
        }

        // 7. 640×360 HD-2D game camera frame guide (`art-2p5d-4k` v2).
        if studio.pie.is_none() && studio.camera.show_camera_frame && !is_iso {
            let cam_half = Vec2::new(320.0, 180.0);
            self.push_outline_rect(
                -cam_half,
                cam_half * 2.0,
                (1.25 / zoom).max(0.75),
                srgb_u8_to_linear([218, 138, 82, 135]),
            );
        }

        let uniforms = ViewportUniforms {
            camera_center: studio.camera.center_world.to_array(),
            viewport_size: vp_size.to_array(),
            zoom_scale: zoom,
            _pad: [0.0; 3],
        };
        queue.write_buffer(&self.uniform_buffer, 0, bytemuck::bytes_of(&uniforms));

        if self.instances.len() > self.instance_capacity {
            self.instance_capacity = self.instances.len().next_power_of_two();
            self.instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("patina_studio_viewport_instances_grown"),
                size: (self.instance_capacity * std::mem::size_of::<QuadInstance>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !self.instances.is_empty() {
            queue.write_buffer(
                &self.instance_buffer,
                0,
                bytemuck::cast_slice(&self.instances),
            );
        }

        let clear_color = if studio.pie.is_some() {
            wgpu::Color {
                r: 0.008,
                g: 0.014,
                b: 0.012,
                a: 1.0,
            }
        } else {
            match studio.theme {
                StudioTheme::PatinaDark => wgpu::Color {
                    r: 0.0044, // sRGB #0E1011 (`bg_canvas`) in linear light!
                    g: 0.0052,
                    b: 0.0056,
                    a: 1.0,
                },
                StudioTheme::PatinaLight => wgpu::Color {
                    r: 0.610, // sRGB #CDD4D5 (`bg_canvas`) in linear light!
                    g: 0.658,
                    b: 0.665,
                    a: 1.0,
                },
            }
        };

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("patina_studio_viewport_scene_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.render_view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear_color),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        if !self.instances.is_empty() {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.set_vertex_buffer(0, self.instance_buffer.slice(..));
            pass.draw(0..6, 0..self.instances.len() as u32);
        }
    }

    fn push_uv_shaped(
        &mut self,
        world_min: Vec2,
        world_size: Vec2,
        uv: AtlasUv,
        tint: [f32; 4],
        shape_mode: f32,
    ) {
        self.instances.push(QuadInstance {
            world_min: world_min.to_array(),
            world_size: world_size.to_array(),
            uv_min: uv.min,
            uv_max: uv.max,
            tint,
            shape_flags: [shape_mode, 0.0, 0.0, 0.0],
        });
    }

    fn push_solid_rect(&mut self, world_min: Vec2, world_size: Vec2, color: [f32; 4]) {
        self.push_solid_rect_shaped(world_min, world_size, color, 0.0);
    }

    fn push_solid_rect_shaped(
        &mut self,
        world_min: Vec2,
        world_size: Vec2,
        color: [f32; 4],
        shape_mode: f32,
    ) {
        self.push_uv_shaped(
            world_min,
            world_size,
            atlas_uvs::SOLID_WHITE,
            color,
            shape_mode,
        );
    }

    fn push_outline_rect(
        &mut self,
        world_min: Vec2,
        world_size: Vec2,
        thickness: f32,
        color: [f32; 4],
    ) {
        let t = thickness.max(0.5);
        self.push_solid_rect(world_min, Vec2::new(world_size.x, t), color);
        self.push_solid_rect(
            Vec2::new(world_min.x, world_min.y + world_size.y - t),
            Vec2::new(world_size.x, t),
            color,
        );
        self.push_solid_rect(world_min, Vec2::new(t, world_size.y), color);
        self.push_solid_rect(
            Vec2::new(world_min.x + world_size.x - t, world_min.y),
            Vec2::new(t, world_size.y),
            color,
        );
    }
}

fn prop_uv(kind: &str) -> AtlasUv {
    match kind {
        "cottage" => atlas_uvs::COTTAGE,
        "signpost" => atlas_uvs::SIGNPOST,
        "boulder" => atlas_uvs::BOULDER,
        "waystone" => atlas_uvs::WAYSTONE,
        "portal_pad" => atlas_uvs::PORTAL_PAD,
        _ => atlas_uvs::OAK_TREE,
    }
}

fn srgb_channel_to_linear(c: u8) -> f32 {
    let x = f32::from(c) / 255.0;
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

fn srgb_u8_to_linear([r, g, b, a]: [u8; 4]) -> [f32; 4] {
    [
        srgb_channel_to_linear(r),
        srgb_channel_to_linear(g),
        srgb_channel_to_linear(b),
        f32::from(a) / 255.0,
    ]
}
