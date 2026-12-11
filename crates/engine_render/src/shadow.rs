//! `World2d` cast shadows and contact ellipses (ADR-0006 §3, M2).

use std::collections::HashMap;
use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use engine_assets::{AssetServer, ImageAsset};
use glam::{Mat2, UVec2, Vec2};

use crate::components::{ShadowCaster, SpriteRect};
use crate::extract::ExtractedSprite;
use crate::gpu::GpuContext;
use crate::instance::{SpriteInstance, pack_sprite_instance_for_zoom, resolve_source_rect};
use crate::lighting::gpu_proxy::{Projection, ProxyFrame, ProxyMaskPass, implicit_parts};
use crate::look::{ExtractedShadowCaster, ShadowSettings};
use crate::math::SceneView;
use crate::palette::palette_lookup;
use crate::scene_cache::{PerSlot, SlotMask, SlotRef};
use crate::scene_target::SceneTarget;
use crate::sprite_batch::{SpriteBatch, SpriteBatcher, create_instance_buffer, overlaps};

pub(crate) const SHADOW_WGSL: &str = concat!(
    include_str!("shaders/sprite.wgsl"),
    "\n",
    include_str!("shaders/shadow.wgsl")
);
pub(crate) const SHADOW_RESOLVE_WGSL: &str = concat!(
    include_str!("shaders/fullscreen.wgsl"),
    "\n",
    include_str!("shaders/shadow_resolve.wgsl")
);

/// Non-colour mask; renderable + blendable on GLES/WebGL2 (`wgpu-hal-30.0.2` `gles/adapter.rs`).
pub const SHADOW_MASK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

const INITIAL_SHADOW_INSTANCE_CAPACITY: usize = 256;

/// Frame-relative opaque texel bounds, `max` exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpaqueBounds {
    pub min: UVec2,
    pub max: UVec2,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct ShadowResolveUniform {
    pub color_opacity: [f32; 4],
}
impl ShadowResolveUniform {
    pub fn new(s: &ShadowSettings) -> Self {
        Self {
            color_opacity: [s.color.r, s.color.g, s.color.b, s.opacity.clamp(0.0, 1.0)],
        }
    }
}

/// World-space shadow quads of one caster (`SpriteInstance` layout, drawn by `vs_main`):
/// the silhouette and one 1-texel-tall quad per contact-ellipse row.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CasterShadow {
    pub silhouette: Option<SpriteInstance>,
    pub contact: Vec<SpriteInstance>,
}

/// Opaque bounds of `rect` (already clamped) where `alpha(texel) / 255 > cutoff`.
#[doc(hidden)]
pub fn opaque_bounds(
    image: &ImageAsset,
    rect: SpriteRect,
    cutoff: f32,
    alpha: impl Fn(&[u8]) -> u8,
) -> Option<OpaqueBounds> {
    let w = image.width as usize;
    if image.rgba8.len() != w * image.height as usize * 4 {
        return None;
    }
    let (mut min, mut max) = (UVec2::MAX, UVec2::ZERO);
    for y in 0..rect.height {
        for x in 0..rect.width {
            let i = ((rect.y + y) as usize * w + (rect.x + x) as usize) * 4;
            if f32::from(alpha(&image.rgba8[i..i + 4])) / 255.0 > cutoff {
                min = min.min(UVec2::new(x, y));
                max = max.max(UVec2::new(x + 1, y + 1));
            }
        }
    }
    (max.x > min.x).then_some(OpaqueBounds { min, max })
}

/// Inclusive row spans `(x0, x1)` of Pillow's filled `ImageDraw.ellipse((0, 0, w - 1, h - 1))`:
/// an integer port of Pillow's `ellipse_new` (`Draw.c` `quarter_next`, Bresenham on a doubled grid,
/// `fill = true`). Identical to Pillow 12.3 for every `w` in `1..399`, `h` in `1..40` except `1x1`
/// (Pillow draws nothing there; this returns one texel).
#[doc(hidden)]
pub fn pillow_ellipse_rows(w: u32, h: u32) -> Vec<(u32, u32)> {
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let (a, b) = (i64::from(w) - 1, i64::from(h) - 1);
    let delta = |x: i64, y: i64| (a * a * y * y + b * b * x * x - a * a * b * b).abs();
    let mut rows = vec![(0u32, 0u32); h as usize];
    let (mut x, mut y, mut last_y) = (a, b % 2, -1);
    loop {
        if y != last_y {
            // The first point of each doubled row is its widest; mirror it to the upper half.
            let span = (((a - x) / 2) as u32, ((a + x) / 2) as u32);
            rows[((b + y) / 2) as usize] = span;
            rows[((b - y) / 2) as usize] = span;
            last_y = y;
        }
        if x == a % 2 && y == b {
            break;
        }
        let (mut nx, mut ny) = (x, y + 2);
        let mut nd = delta(nx, ny);
        if x > 1 {
            let d = delta(x - 2, y + 2);
            if nd > d {
                (nx, ny, nd) = (x - 2, y + 2, d);
            }
            if nd > delta(x - 2, y) {
                (nx, ny) = (x - 2, y);
            }
        }
        (x, y) = (nx, ny);
    }
    rows
}

/// Shadow geometry, snapped to `1 / zoom` world px (whole `SceneTarget` texels).
#[doc(hidden)]
pub fn caster_shadow(
    sprite: &ExtractedSprite,
    image_size: UVec2,
    b: OpaqueBounds,
    caster: &ShadowCaster,
    s: &ShadowSettings,
    zoom: u32,
) -> CasterShadow {
    let l = sprite.linear;
    // v1: rotated, mirrored-by-scale, vertically flipped or invisible casters do not cast.
    if sprite.flip_y
        || l.x_axis.y != 0.0
        || l.x_axis.x <= 0.0
        || l.y_axis.y <= 0.0
        || sprite.tint.a <= 0.0
    {
        return CasterShadow::default();
    }
    let zt = zoom.max(1) as f32;
    let snap = |v: f32| (v * zt + 0.5).floor() / zt;
    let snap_len = |v: f32| ((v * zt).round() / zt).max(1.0 / zt);
    // The shadow ignores sway: drop the shear column (`y_axis.x`).
    let base = ExtractedSprite {
        linear: Mat2::from_cols(l.x_axis, Vec2::new(0.0, l.y_axis.y)),
        ..sprite.clone()
    };
    let (Some(inst), Some(rect)) = (
        pack_sprite_instance_for_zoom(&base, image_size, zoom),
        resolve_source_rect(sprite.source_rect, image_size),
    ) else {
        return CasterShadow::default();
    };
    let (sx, sy) = (l.x_axis.x, l.y_axis.y);
    let frame = rect.size().as_vec2();
    let (bx0, bx1) = (b.min.x as f32, b.max.x as f32);
    let (c0, c1) = if sprite.flip_x {
        (frame.x - bx1, frame.x - bx0)
    } else {
        (bx0, bx1)
    };
    let left = snap(inst.origin[0] + c0 * sx);
    let width = snap_len((c1 - c0) * sx);
    // Pivot column from the packed quad, never from `translation.x` (D6).
    let pivot_x = inst.origin[0]
        + (if sprite.flip_x {
            frame.x - sprite.pivot.x
        } else {
            sprite.pivot.x
        }) * sx;
    let foot_rows = sprite.pivot.y;
    let foot = snap(inst.origin[1] + foot_rows * sy);
    let mut out = CasterShadow::default();

    let top = b.min.y as f32;
    let bottom = foot_rows.min(frame.y);
    let rows = bottom - top;
    if caster.length > 0.0 && rows >= 1.0 {
        // A pivot below the frame (hovering sprite) moves the shadow down (+Y) by gap * k.
        let drop = snap((foot_rows - bottom) * sy * caster.length);
        // +1e-3: decimal k as authored (225 * 0.16 = 36, never 35.999).
        let h = (rows * sy * caster.length * zt + 1e-3).floor().max(2.0) / zt;
        let inv = image_size.as_vec2().recip();
        let (mut u0, mut u1) = ((rect.x as f32 + bx0) * inv.x, (rect.x as f32 + bx1) * inv.x);
        if sprite.flip_x {
            std::mem::swap(&mut u0, &mut u1);
        }
        out.silhouette = Some(SpriteInstance {
            origin: [
                snap(left + s.shear_x * drop),
                snap(foot + s.anchor_offset_y + drop),
            ],
            axis_x: [width, 0.0],
            axis_y: [s.shear_x * h, h],
            depth: [0.0, sprite.palette.as_ref().map_or(0.0, |p| p.row as f32)],
            // v runs foot -> top: flipped at the foot line.
            uv_rect: [
                u0,
                (rect.y as f32 + bottom) * inv.y,
                u1,
                (rect.y as f32 + top) * inv.y,
            ],
            tint: [caster.alpha_cutoff, 0.0, 0.0, 1.0],
        });
    }
    if caster.contact {
        let w = snap_len(caster.contact_width.unwrap_or(width) + s.contact_pad_x);
        let h = snap_len(caster.contact_height.unwrap_or(s.contact_height));
        let x = match caster.contact_width {
            Some(_) => snap(pivot_x - w * 0.5),
            None => snap(left - s.contact_pad_x * 0.5),
        };
        // Keep the default ellipse's centre for any height: 10 -> foot-6, 8 -> foot-5, 7 -> foot-4.
        let y = snap(foot + s.contact_offset_y + (s.contact_height - h) * 0.5);
        let (tw, th) = ((w * zt).round() as u32, (h * zt).round() as u32);
        out.contact = pillow_ellipse_rows(tw, th)
            .into_iter()
            .enumerate()
            .map(|(j, (x0, x1))| SpriteInstance {
                origin: [x + x0 as f32 / zt, y + j as f32 / zt],
                axis_x: [(x1 - x0 + 1) as f32 / zt, 0.0],
                axis_y: [0.0, 1.0 / zt],
                depth: [0.0, 0.0],
                uv_rect: [0.0; 4],
                tint: [1.0; 4],
            })
            .collect();
    }
    out
}

/// Mirror of `shadow_mask_pass`: art-texel centres (`div_euclid(wt, density)`) inside each
/// parallelogram; nearest RGBA alpha `> tint[0]` for silhouettes (`Some(image)`), always covered
/// for contact rows (`None`).
#[doc(hidden)]
pub fn shadow_mask_cpu(
    view: &SceneView,
    density: u32,
    quads: &[(SpriteInstance, Option<&ImageAsset>)],
) -> Vec<u8> {
    let size = view.target_size();
    let mut mask = vec![0u8; (size.x * size.y) as usize];
    let target_origin = view.target_origin_texels();
    let origin = target_origin.as_vec2();
    let d = density.max(1) as i32;
    let art_zoom = (view.zoom / density.max(1)).max(1) as f32;
    let z = view.zoom as f32;
    let pad_texels = if d > 1 { z / art_zoom } else { 0.0 };
    for (q, image) in quads {
        let o_w = Vec2::from(q.origin);
        let (ax_w, ay_w) = (Vec2::from(q.axis_x), Vec2::from(q.axis_y));
        let inv_w = Mat2::from_cols(ax_w, ay_w).inverse();
        let o = o_w * z - origin;
        let (ax, ay) = (ax_w * z, ay_w * z);
        let c = [o, o + ax, o + ay, o + ax + ay];
        let lo = (c.iter().fold(Vec2::MAX, |m, p| m.min(*p)) - Vec2::splat(pad_texels))
            .floor()
            .max(Vec2::ZERO);
        let hi = (c.iter().fold(Vec2::MIN, |m, p| m.max(*p)) + Vec2::splat(pad_texels))
            .ceil()
            .min(size.as_vec2());
        for y in lo.y as u32..hi.y as u32 {
            for x in lo.x as u32..hi.x as u32 {
                let wt = target_origin + glam::IVec2::new(x as i32, y as i32);
                let art = glam::IVec2::new(wt.x.div_euclid(d), wt.y.div_euclid(d));
                let w_center = (art.as_vec2() + Vec2::splat(0.5)) / art_zoom;
                let uv = inv_w * (w_center - o_w);
                if uv.x < 0.0 || uv.x >= 1.0 || uv.y < 0.0 || uv.y >= 1.0 {
                    continue;
                }
                let hit = match image {
                    None => true,
                    Some(img) => {
                        let t = Vec2::new(
                            q.uv_rect[0] + (q.uv_rect[2] - q.uv_rect[0]) * uv.x,
                            q.uv_rect[1] + (q.uv_rect[3] - q.uv_rect[1]) * uv.y,
                        );
                        let tx = ((t.x * img.width as f32).floor() as i64)
                            .clamp(0, i64::from(img.width) - 1)
                            as usize;
                        let ty = ((t.y * img.height as f32).floor() as i64)
                            .clamp(0, i64::from(img.height) - 1)
                            as usize;
                        f32::from(img.rgba8[(ty * img.width as usize + tx) * 4 + 3]) / 255.0
                            > q.tint[0]
                    }
                };
                if hit {
                    mask[(y * size.x + x) as usize] = 255;
                }
            }
        }
    }
    mask
}

/// Mirror of the resolve blend for one receiver texel (`BlendState::ALPHA_BLENDING`, unorm).
#[doc(hidden)]
pub fn shadow_resolve_cpu(dst: [u8; 4], u: &ShadowResolveUniform) -> [u8; 4] {
    let a = u.color_opacity[3];
    let d = dst.map(|c| f32::from(c) / 255.0);
    let rgb = [0, 1, 2].map(|k| u.color_opacity[k] * a + d[k] * (1.0 - a));
    [rgb[0], rgb[1], rgb[2], a + d[3] * (1.0 - a)]
        .map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)
}

#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq)]
struct BoundsKey {
    image: u64,
    palette: Option<(u64, u32)>,
    rect: SpriteRect,
    cutoff: u32,
}

#[derive(Debug, Default)]
pub(crate) struct BoundsCache(HashMap<BoundsKey, Option<OpaqueBounds>>);
impl BoundsCache {
    pub(crate) fn get(
        &mut self,
        sprite: &ExtractedSprite,
        rect: SpriteRect,
        cutoff: f32,
        assets: &AssetServer,
    ) -> Option<OpaqueBounds> {
        let image_id = sprite.image.id().raw();
        let key = BoundsKey {
            image: image_id,
            palette: sprite
                .palette
                .as_ref()
                .map(|p| (p.palette.id().raw(), p.row)),
            rect,
            cutoff: cutoff.to_bits(),
        };
        match self.0.get(&key).copied() {
            Some(cached) => cached,
            None => {
                let img = assets.get(&sprite.image)?;
                let computed = match &sprite.palette {
                    None => opaque_bounds(img, rect, cutoff, |t| t[3]),
                    Some(pal) => {
                        let strip = assets.get(&pal.palette)?;
                        opaque_bounds(img, rect, cutoff, |t| {
                            palette_lookup(strip, pal.row, t[0]).map_or(0, |rgba| rgba[3])
                        })
                    }
                };
                self.0.insert(key, computed);
                computed
            }
        }
    }
    pub(crate) fn invalidate_image(&mut self, id: u64) {
        self.0.retain(|k, _| k.image != id);
    }
    pub(crate) fn invalidate_palette(&mut self, id: u64) {
        self.0.retain(|k, _| k.palette.is_none_or(|(p, _)| p != id));
    }
}
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
struct ShadowGridUniform {
    target_origin: [i32; 2],
    density: i32,
    art_zoom: f32,
}

pub(crate) struct ShadowFrame<'a> {
    pub view: &'a SceneView,
    /// The scene-cache slot of this frame's scene target.
    pub slot: SlotRef,
    pub scene_size: UVec2,
    pub scene_density: u32,
    pub settings: &'a ShadowSettings,
    pub proxy: Option<ProxyFrame<'a>>,
    pub casters: &'a [ExtractedShadowCaster],
    pub sprites: &'a [ExtractedSprite],
    pub batcher: &'a SpriteBatcher,
    pub assets: &'a AssetServer,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ShadowStats {
    pub casters: u32,
    pub quads: u32,
    pub culled: u32,
}

/// The shadow mask of one scene-cache slot and the resolve bind group that reads it.
#[derive(Debug)]
struct ShadowMask {
    /// The slot id (`SlotRef::id`) the mask was built for.
    id: u64,
    size: UVec2,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    resolve_bind_group: wgpu::BindGroup,
}

#[derive(Debug)]
pub(crate) struct ShadowPass {
    masks: PerSlot<ShadowMask>,
    current: usize,
    allocations: u64,
    proxy: Option<ProxyMaskPass>,
    grid_layout: wgpu::BindGroupLayout,
    silhouette: wgpu::RenderPipeline,
    silhouette_palette: wgpu::RenderPipeline,
    contact: wgpu::RenderPipeline,
    grid_uniform: wgpu::Buffer,
    grid_bind_group: wgpu::BindGroup,
    resolve: wgpu::RenderPipeline,
    resolve_layout: wgpu::BindGroupLayout,
    resolve_uniform: wgpu::Buffer,
    instance_buffer: wgpu::Buffer,
    instance_capacity: usize,
    instances: Vec<SpriteInstance>,
    batches: Vec<SpriteBatch>,
    contact_range: Range<u32>,
    silhouettes: Vec<((Option<u64>, u64), SpriteInstance)>,
    contacts: Vec<SpriteInstance>,
    bounds: BoundsCache,
}

impl ShadowPass {
    pub(crate) fn new(gpu: &GpuContext, batcher: &SpriteBatcher) -> Self {
        let device = &gpu.device;
        let mask_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shadow_mask_shader"),
            source: wgpu::ShaderSource::Wgsl(SHADOW_WGSL.into()),
        });
        let grid_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow_grid_bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(16),
                },
                count: None,
            }],
        });
        let grid_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shadow_grid_uniform"),
            size: std::mem::size_of::<ShadowGridUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let grid_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow_grid_bg"),
            layout: &grid_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: grid_uniform.as_entire_binding(),
            }],
        });
        let silhouette = mask_pipeline(
            device,
            &mask_shader,
            &[
                Some(batcher.camera_layout()),
                Some(batcher.texture_layout()),
                Some(&grid_layout),
            ],
            "vs_shadow",
            "fs_shadow",
            "shadow_silhouette_pipeline",
            SpriteInstance::layout(),
        );
        let silhouette_palette = mask_pipeline(
            device,
            &mask_shader,
            &[
                Some(batcher.camera_layout()),
                Some(batcher.palette_layout()),
                Some(&grid_layout),
            ],
            "vs_shadow",
            "fs_shadow_palette",
            "shadow_silhouette_palette_pipeline",
            SpriteInstance::layout(),
        );
        let contact = mask_pipeline(
            device,
            &mask_shader,
            &[Some(batcher.camera_layout())],
            "vs_main",
            "fs_shadow_contact",
            "shadow_contact_pipeline",
            SpriteInstance::layout(),
        );

        let resolve_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shadow_resolve_shader"),
            source: wgpu::ShaderSource::Wgsl(SHADOW_RESOLVE_WGSL.into()),
        });
        let resolve_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow_resolve_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(16),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let resolve_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shadow_resolve_layout"),
            bind_group_layouts: &[Some(&resolve_layout)],
            immediate_size: 0,
        });
        let resolve = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("shadow_resolve_pipeline"),
            layout: Some(&resolve_pipe_layout),
            vertex: wgpu::VertexState {
                module: &resolve_shader,
                entry_point: Some("vs_fullscreen"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: SceneTarget::DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &resolve_shader,
                entry_point: Some("fs_shadow_resolve"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: SceneTarget::COLOR_FORMAT,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let resolve_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shadow_resolve_uniform"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let instance_buffer = create_instance_buffer(device, INITIAL_SHADOW_INSTANCE_CAPACITY);

        Self {
            masks: PerSlot::default(),
            current: 0,
            allocations: 0,
            proxy: None,
            grid_layout,
            silhouette,
            silhouette_palette,
            contact,
            grid_uniform,
            grid_bind_group,
            resolve,
            resolve_layout,
            resolve_uniform,
            instance_buffer,
            instance_capacity: INITIAL_SHADOW_INSTANCE_CAPACITY,
            instances: Vec::new(),
            batches: Vec::new(),
            contact_range: 0..0,
            silhouettes: Vec::new(),
            contacts: Vec::new(),
            bounds: BoundsCache::default(),
        }
    }

    pub(crate) fn prepare(&mut self, gpu: &GpuContext, f: &ShadowFrame<'_>) -> ShadowStats {
        let size = f.scene_size.max(UVec2::ONE);
        self.current = f.slot.index;
        if self
            .masks
            .get(f.slot.index)
            .is_none_or(|m| m.id != f.slot.id || m.size != size)
        {
            let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("shadow_mask"),
                size: wgpu::Extent3d {
                    width: size.x,
                    height: size.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: SHADOW_MASK_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("shadow_resolve_bg"),
                layout: &self.resolve_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.resolve_uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                ],
            });
            self.masks.set(
                f.slot.index,
                ShadowMask {
                    id: f.slot.id,
                    size,
                    texture: tex,
                    view,
                    resolve_bind_group: bg,
                },
            );
            self.allocations += 1;
        }

        let density = f.scene_density.max(1);
        let art_zoom = (f.view.zoom / density).max(1);
        let grid_u = ShadowGridUniform {
            target_origin: f.view.target_origin_texels().to_array(),
            density: density as i32,
            art_zoom: art_zoom as f32,
        };
        gpu.queue
            .write_buffer(&self.grid_uniform, 0, bytemuck::bytes_of(&grid_u));

        let u = ShadowResolveUniform::new(f.settings);
        gpu.queue
            .write_buffer(&self.resolve_uniform, 0, bytemuck::bytes_of(&u));

        self.clear();
        self.silhouettes.clear();
        self.contacts.clear();
        let mut stats = ShadowStats::default();
        let (view_min, view_max) = f.view.world_bounds();

        let offset = f.proxy.as_ref().and_then(|p| p.direction);
        if let Some(frame) = &f.proxy {
            let pass = self
                .proxy
                .get_or_insert_with(|| ProxyMaskPass::new(gpu, f.batcher, &self.grid_layout));
            for entry in frame.lit {
                let Some(proxy) = &entry.proxy else { continue };
                if !proxy.casts {
                    continue;
                }
                let Some(sprite) = f.sprites.get(entry.sprite as usize) else {
                    continue;
                };
                let palette = sprite.palette.as_ref().map(|p| p.palette.id().raw());
                let Some(size) = f.batcher.resident_size(sprite.image.id().raw(), palette) else {
                    continue;
                };
                let Some(rect) = resolve_source_rect(sprite.source_rect, size) else {
                    continue;
                };
                pass.stream.append(
                    Projection {
                        sprite,
                        rect,
                        proxy: Some(proxy),
                        parts: &proxy.parts,
                        contact: true,
                        group: 0,
                    },
                    offset,
                    frame.settings.shadow_bias_px,
                    f.settings,
                    (view_min, view_max),
                    f.view.zoom,
                    &mut self.contacts,
                    &mut stats,
                );
            }
        }
        for c in f.casters {
            if f.proxy.as_ref().is_some_and(|p| {
                p.lit
                    .binary_search_by_key(&c.sprite, |e| e.sprite)
                    .is_ok_and(|i| p.lit[i].proxy.is_some())
            }) {
                continue;
            }

            let Some(sprite) = f.sprites.get(c.sprite as usize) else {
                continue;
            };
            let image_id = sprite.image.id().raw();
            let palette_id = sprite.palette.as_ref().map(|p| p.palette.id().raw());
            let Some(image_size) = f.batcher.resident_size(image_id, palette_id) else {
                continue;
            };
            let Some(rect) = resolve_source_rect(sprite.source_rect, image_size) else {
                continue;
            };
            let Some(bounds) = self
                .bounds
                .get(sprite, rect, c.caster.alpha_cutoff, f.assets)
            else {
                continue;
            };

            if let (Some(frame), Some(pass)) = (&f.proxy, &mut self.proxy) {
                let parts = implicit_parts(bounds, sprite.pivot, c.caster);
                pass.stream.append(
                    Projection {
                        sprite,
                        rect,
                        proxy: None,
                        parts: &parts,
                        contact: c.caster.contact,
                        group: 0,
                    },
                    offset.filter(|_| c.caster.length > 0.0),
                    frame.settings.shadow_bias_px,
                    f.settings,
                    (view_min, view_max),
                    f.view.zoom,
                    &mut self.contacts,
                    &mut stats,
                );
                continue;
            }
            let cs = caster_shadow(sprite, image_size, bounds, &c.caster, f.settings, art_zoom);
            if cs.silhouette.is_none() && cs.contact.is_empty() {
                continue;
            }
            stats.casters += 1;
            if let Some(sil) = cs.silhouette {
                let pad = if density > 1 {
                    Vec2::splat(1.0 / art_zoom as f32)
                } else {
                    Vec2::ZERO
                };
                let (min, max) = sil.world_aabb();
                if overlaps(min - pad, max + pad, view_min, view_max) {
                    self.silhouettes.push(((palette_id, image_id), sil));
                } else {
                    stats.culled += 1;
                }
            }
            for row_inst in cs.contact {
                let (min, max) = row_inst.world_aabb();
                if overlaps(min, max, view_min, view_max) {
                    self.contacts.push(row_inst);
                } else {
                    stats.culled += 1;
                }
            }
        }

        self.silhouettes.sort_by_key(|&(k, _)| k);
        for ((palette, image), inst) in self.silhouettes.drain(..) {
            let slot = self.instances.len() as u32;
            self.instances.push(inst);
            match self.batches.last_mut() {
                Some(b) if b.image == image && b.palette == palette => b.instances.end = slot + 1,
                _ => self.batches.push(SpriteBatch {
                    image,
                    palette,
                    mask: engine_core::SpriteMaskInteraction::NONE,
                    instances: slot..slot + 1,
                }),
            }
        }
        let contact_start = self.instances.len() as u32;
        self.instances.append(&mut self.contacts);
        self.contact_range = contact_start..self.instances.len() as u32;
        stats.quads = self.instances.len() as u32;
        if let Some(pass) = &mut self.proxy {
            stats.quads += pass.stream.len() as u32;
            pass.stream.upload(gpu);
        }

        if self.instances.len() > self.instance_capacity {
            self.instance_capacity = self.instances.len().next_power_of_two();
            self.instance_buffer = create_instance_buffer(&gpu.device, self.instance_capacity);
        }
        if !self.instances.is_empty() {
            gpu.queue.write_buffer(
                &self.instance_buffer,
                0,
                bytemuck::cast_slice(&self.instances),
            );
        }

        stats
    }

    pub(crate) fn clear(&mut self) {
        self.instances.clear();
        self.batches.clear();
        self.contact_range = 0..0;
        if let Some(pass) = &mut self.proxy {
            pass.stream.clear();
        }
    }

    pub(crate) fn release_proxies(&mut self) {
        self.proxy = None;
    }

    pub(crate) fn has_work(&self) -> bool {
        self.masks.get(self.current).is_some()
            && (!self.instances.is_empty()
                || self.proxy.as_ref().is_some_and(|p| p.stream.len() > 0))
    }

    pub(crate) fn mask_view(&self) -> Option<&wgpu::TextureView> {
        self.masks.get(self.current).map(|m| &m.view)
    }
    pub(crate) fn mask_texture(&self) -> Option<&wgpu::Texture> {
        self.masks.get(self.current).map(|m| &m.texture)
    }

    /// Drops the masks and bind groups of the evicted scene-cache slots.
    pub(crate) fn evict_slots(&mut self, mask: SlotMask) {
        self.masks.evict(mask);
    }

    /// Masks (each with its resolve bind group) created so far.
    pub(crate) fn allocations(&self) -> u64 {
        self.allocations
    }

    pub(crate) fn invalidate_image(&mut self, id: u64) {
        self.bounds.invalidate_image(id);
    }

    pub(crate) fn invalidate_palette(&mut self, id: u64) {
        self.bounds.invalidate_palette(id);
    }

    pub(crate) fn encode_mask(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        batcher: &SpriteBatcher,
    ) -> u32 {
        let Some(ShadowMask {
            view: mask_view, ..
        }) = self.masks.get(self.current)
        else {
            return 0;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("shadow_mask_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: mask_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        let stride = std::mem::size_of::<SpriteInstance>() as u64;
        let mut draws = 0;
        let mut bound_indexed = None;
        for batch in &self.batches {
            let Some(bg) = batcher.bind_group(batch.image, batch.palette) else {
                continue;
            };
            let indexed = batch.palette.is_some();
            if bound_indexed != Some(indexed) {
                pass.set_pipeline(if indexed {
                    &self.silhouette_palette
                } else {
                    &self.silhouette
                });
                pass.set_bind_group(0, batcher.camera_bind_group(), &[]);
                pass.set_bind_group(2, &self.grid_bind_group, &[]);
                bound_indexed = Some(indexed);
            }
            let start = u64::from(batch.instances.start) * stride;
            let end = u64::from(batch.instances.end) * stride;
            pass.set_bind_group(1, bg, &[]);
            pass.set_vertex_buffer(0, self.instance_buffer.slice(start..end));
            pass.draw(0..4, 0..batch.instances.len() as u32);
            draws += 1;
        }
        if let Some(proxy) = &self.proxy {
            draws += proxy.draw(&mut pass, batcher, &self.grid_bind_group);
        }
        if !self.contact_range.is_empty() {
            pass.set_pipeline(&self.contact);
            pass.set_bind_group(0, batcher.camera_bind_group(), &[]);
            let start = u64::from(self.contact_range.start) * stride;
            let end = u64::from(self.contact_range.end) * stride;
            pass.set_vertex_buffer(0, self.instance_buffer.slice(start..end));
            pass.draw(0..4, 0..self.contact_range.len() as u32);
            draws += 1;
        }
        draws
    }

    pub(crate) fn encode_resolve(&self, pass: &mut wgpu::RenderPass<'_>) -> u32 {
        let Some(ShadowMask {
            resolve_bind_group: bg,
            ..
        }) = self.masks.get(self.current)
        else {
            return 0;
        };
        pass.set_pipeline(&self.resolve);
        pass.set_bind_group(0, bg, &[]);
        pass.draw(0..3, 0..1);
        1
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn mask_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layouts: &[Option<&wgpu::BindGroupLayout>],
    vertex_entry: &str,
    fragment_entry: &str,
    label: &str,
    instance: wgpu::VertexBufferLayout<'_>,
) -> wgpu::RenderPipeline {
    const MAX: wgpu::BlendComponent = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Max,
    };
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: layouts,
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(vertex_entry),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(instance)],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fragment_entry),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: SHADOW_MASK_FORMAT,
                blend: Some(wgpu::BlendState {
                    color: MAX,
                    alpha: MAX,
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use engine_assets::{Handle, PaletteAsset};
    use engine_core::{Color, RenderLayer};
    use glam::Vec3;

    use super::*;
    use crate::math::SpriteSortKey;

    fn dummy_handle() -> Handle<ImageAsset> {
        let mut s = AssetServer::new("");
        s.insert(ImageAsset::solid(1, 1, [255; 4]))
    }

    fn make_sprite(
        image: Handle<ImageAsset>,
        pivot: Vec2,
        pos: Vec2,
        flip_x: bool,
    ) -> ExtractedSprite {
        ExtractedSprite {
            image,
            source_rect: None,
            flip_x,
            flip_y: false,
            tint: Color::WHITE,
            pivot,
            palette: None,
            translation: Vec3::new(pos.x, pos.y, 0.0),
            linear: Mat2::IDENTITY,
            sort_key: SpriteSortKey::new(RenderLayer::ACTORS, None, pos.y),
            stable_id: 1,
            mask_interaction: Default::default(),
        }
    }

    #[test]
    fn resolve_uniform_is_16_bytes() {
        assert_eq!(std::mem::size_of::<ShadowResolveUniform>(), 16);
    }

    #[test]
    fn opaque_bounds_crop_padding_and_respect_cutoff() {
        let mut rgba = vec![0u8; 8 * 6 * 4];
        let mut put = |x: usize, y: usize, a: u8| {
            let i = (y * 8 + x) * 4;
            rgba[i..i + 4].copy_from_slice(&[255, 255, 255, a]);
        };
        put(2, 1, 200);
        put(3, 2, 255);
        put(5, 4, 240);
        let img = ImageAsset {
            width: 8,
            height: 6,
            rgba8: rgba,
        };
        let full = SpriteRect::new(0, 0, 8, 6);
        assert_eq!(
            opaque_bounds(&img, full, 0.0, |t| t[3]),
            Some(OpaqueBounds {
                min: UVec2::new(2, 1),
                max: UVec2::new(6, 5),
            })
        );
        // Alpha 200 excluded at 230.5/255:
        assert_eq!(
            opaque_bounds(&img, full, 230.5 / 255.0, |t| t[3]),
            Some(OpaqueBounds {
                min: UVec2::new(3, 2),
                max: UVec2::new(6, 5),
            })
        );
        // Atlas sub-rect:
        let sub = SpriteRect::new(2, 1, 3, 3);
        assert_eq!(
            opaque_bounds(&img, sub, 0.0, |t| t[3]),
            Some(OpaqueBounds {
                min: UVec2::new(0, 0),
                max: UVec2::new(2, 2),
            })
        );
        // Fully transparent -> None:
        let empty = ImageAsset::solid(4, 4, [255, 0, 0, 0]);
        assert_eq!(
            opaque_bounds(&empty, SpriteRect::new(0, 0, 4, 4), 0.0, |t| t[3]),
            None
        );
    }

    #[test]
    fn opaque_bounds_of_indexed_frames_use_palette_alpha() {
        let strip = PaletteAsset {
            colors_per_row: 3,
            row_count: 1,
            rgba8: vec![0, 0, 0, 0, 10, 20, 30, 255, 40, 50, 60, 128],
        };
        let mut rgba = vec![0u8; 4 * 4 * 4];
        for px in rgba.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[0, 0, 0, 255]); // slot 0 has image a=255, but palette a=0!
        }
        rgba[(4 + 2) * 4] = 1;
        rgba[(2 * 4 + 3) * 4] = 2;
        let img = ImageAsset {
            width: 4,
            height: 4,
            rgba8: rgba,
        };
        let rect = SpriteRect::new(0, 0, 4, 4);
        assert_eq!(
            opaque_bounds(&img, rect, 0.0, |t| {
                palette_lookup(&strip, 0, t[0]).map_or(0, |c| c[3])
            }),
            Some(OpaqueBounds {
                min: UVec2::new(2, 1),
                max: UVec2::new(4, 3),
            })
        );
        assert_eq!(
            opaque_bounds(&img, rect, 200.5 / 255.0, |t| {
                palette_lookup(&strip, 0, t[0]).map_or(0, |c| c[3])
            }),
            Some(OpaqueBounds {
                min: UVec2::new(2, 1),
                max: UVec2::new(3, 2),
            })
        );
    }

    #[test]
    fn pillow_ellipse_rows_match_pillow() {
        assert_eq!(
            pillow_ellipse_rows(236, 10),
            vec![
                (66, 169),
                (31, 204),
                (14, 221),
                (4, 231),
                (0, 235),
                (0, 235),
                (4, 231),
                (14, 221),
                (31, 204),
                (66, 169),
            ]
        );
        assert_eq!(
            pillow_ellipse_rows(52, 10),
            vec![
                (15, 36),
                (7, 44),
                (3, 48),
                (1, 50),
                (0, 51),
                (0, 51),
                (1, 50),
                (3, 48),
                (7, 44),
                (15, 36),
            ]
        );
        assert_eq!(
            pillow_ellipse_rows(34, 7),
            vec![
                (8, 25),
                (3, 30),
                (1, 32),
                (0, 33),
                (1, 32),
                (3, 30),
                (8, 25),
            ]
        );
        assert_eq!(
            pillow_ellipse_rows(30, 8),
            vec![
                (8, 21),
                (3, 26),
                (1, 28),
                (0, 29),
                (0, 29),
                (1, 28),
                (3, 26),
                (8, 21),
            ]
        );

        // Contact-only caster reproduces `pillow_ellipse_rows` texel for texel via `shadow_mask_cpu`.
        let h = dummy_handle();
        let spr = make_sprite(h, Vec2::new(22.0, 20.0), Vec2::new(40.0, 30.0), false);
        let b = OpaqueBounds {
            min: UVec2::new(0, 0),
            max: UVec2::new(44, 20),
        };
        let cs = caster_shadow(
            &spr,
            UVec2::new(44, 20),
            b,
            &ShadowCaster::contact_only(),
            &ShadowSettings::default(),
            1,
        );
        assert!(cs.silhouette.is_none());
        let quads: Vec<_> = cs.contact.iter().map(|&q| (q, None)).collect();
        let view = SceneView::new(Vec2::new(40.0, 30.0), 1, UVec2::new(80, 60));
        let mask = shadow_mask_cpu(&view, 1, &quads);
        let size = view.target_size();
        let ox = (cs.contact[0].origin[0] as i32 - view.target_origin_texels().x) as u32;
        let oy = (cs.contact[0].origin[1] as i32 - view.target_origin_texels().y) as u32;
        // First row `j = 0` has origin.x = x + x0; base ellipse left is `40 - 44/2 - 4 = 14`.
        let base_x = (14 - view.target_origin_texels().x) as u32;
        let _ = ox;
        for (j, (x0, x1)) in pillow_ellipse_rows(52, 10).into_iter().enumerate() {
            let y = oy + j as u32;
            for x in 0..52u32 {
                let actual = mask[(y * size.x + base_x + x) as usize] != 0;
                let expected = x >= x0 && x <= x1;
                assert_eq!(actual, expected, "row {j}, col {x}");
            }
        }
    }

    #[test]
    fn reference_kit_geometry() {
        let h_img = dummy_handle();
        let s = ShadowSettings::default();
        let cases: &[(&str, u32, u32, f32, u32, u32, u32)] = &[
            ("clinic", 228, 218, 0.16, 34, 30, 236),
            ("courier_house", 241, 260, 0.16, 41, 36, 249),
            ("linden_tree", 156, 189, 0.30, 56, 50, 164),
            ("willow_tree", 156, 142, 0.30, 42, 37, 164),
            ("bush_round", 49, 44, 0.35, 15, 13, 57),
            ("fence_rail", 76, 39, 0.30, 11, 9, 84),
            ("barrel", 23, 33, 0.35, 11, 9, 31),
            ("crate", 30, 29, 0.35, 10, 9, 38),
            ("hay_bale", 34, 26, 0.35, 9, 8, 42),
            ("signpost", 23, 47, 0.30, 14, 12, 31),
            ("flower_patch", 58, 35, 0.0, 0, 0, 66),
            ("traveller", 38, 58, 0.32, 18, 16, 46),
        ];

        for &(name, w, h, k, exp_rows, exp_sx, exp_cw) in cases {
            let canvas = UVec2::new(w + 6, h + 9);
            let b = OpaqueBounds {
                min: UVec2::new(3, 4),
                max: UVec2::new(3 + w, 4 + h + 5),
            };
            let pivot = Vec2::new(3.0 + w as f32 * 0.5, 4.0 + h as f32);
            let spr = make_sprite(h_img.clone(), pivot, Vec2::new(300.0, 200.0), false);
            let cs = caster_shadow(&spr, canvas, b, &ShadowCaster::new(k), &s, 1);
            let bbox_left = (297.5 - w as f32 * 0.5).floor() + 3.0;

            if k > 0.0 {
                let sil = cs
                    .silhouette
                    .unwrap_or_else(|| panic!("{name}: missing silhouette"));
                assert_eq!(sil.origin, [bbox_left, 197.0], "{name}: origin");
                assert_eq!(sil.axis_x, [w as f32, 0.0], "{name}: axis_x");
                assert_eq!(sil.axis_y[1], exp_rows as f32, "{name}: rows");
                assert_eq!(sil.axis_y[0] as u32, exp_sx, "{name}: int(0.9*rows)");
                assert!((sil.axis_y[0] - 0.9 * exp_rows as f32).abs() < 1e-4);
            } else {
                assert!(cs.silhouette.is_none(), "{name}: expected contact only");
            }

            assert_eq!(cs.contact.len(), 10, "{name}: contact rows");
            let expected_spans = pillow_ellipse_rows(exp_cw, 10);
            for (j, (row_q, (x0, x1))) in cs.contact.iter().zip(expected_spans).enumerate() {
                assert_eq!(
                    row_q.origin,
                    [bbox_left - 4.0 + x0 as f32, 194.0 + j as f32],
                    "{name}: contact row {j} origin"
                );
                assert_eq!(
                    row_q.axis_x,
                    [(x1 - x0 + 1) as f32, 0.0],
                    "{name}: contact row {j} span"
                );
            }
        }

        // Decimal k edge cases: 225 * 0.16 == 36 (never 35); 2 * 0.16 == 2 (min floor 2).
        for (rows_in, exp_h) in [(225u32, 36.0f32), (2u32, 2.0f32)] {
            let spr = make_sprite(
                h_img.clone(),
                Vec2::new(4.0, rows_in as f32),
                Vec2::new(50.0, 50.0),
                false,
            );
            let b = OpaqueBounds {
                min: UVec2::ZERO,
                max: UVec2::new(8, rows_in),
            };
            let cs = caster_shadow(
                &spr,
                UVec2::new(8, rows_in),
                b,
                &ShadowCaster::new(0.16),
                &s,
                1,
            );
            assert_eq!(cs.silhouette.unwrap().axis_y[1], exp_h);
        }
    }

    #[test]
    fn silhouette_matches_pillow_reference_rules() {
        let h_img = dummy_handle();
        let s = ShadowSettings {
            anchor_offset_y: 0.0,
            ..ShadowSettings::default()
        };

        for r in [13u32, 21, 47] {
            let w = 15u32;
            let mut rgba = vec![0u8; (w * r * 4) as usize];
            for y in 0..r {
                for x in 0..w {
                    let on = ((x * 7 + y * 13 + (x ^ y)) % 3) != 0;
                    if on {
                        let i = ((y * w + x) * 4) as usize;
                        rgba[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
                    }
                }
            }
            let img = ImageAsset {
                width: w,
                height: r,
                rgba8: rgba,
            };
            let bounds = opaque_bounds(&img, SpriteRect::new(0, 0, w, r), 0.0, |t| t[3]).unwrap();
            let crop_w = bounds.max.x - bounds.min.x;
            let crop_r = r - bounds.min.y;

            for k in [0.16f32, 0.30, 0.32, 0.35] {
                let spr = make_sprite(
                    h_img.clone(),
                    Vec2::new(0.0, r as f32),
                    Vec2::new(10.0, 10.0),
                    false,
                );
                let cs = caster_shadow(
                    &spr,
                    UVec2::new(w, r),
                    bounds,
                    &ShadowCaster::new(k).without_contact(),
                    &s,
                    1,
                );
                let sil = cs.silhouette.unwrap();
                let view = SceneView::new(Vec2::new(40.0, 40.0), 1, UVec2::new(80, 80));
                let mask = shadow_mask_cpu(&view, 1, &[(sil, Some(&img))]);
                let tsize = view.target_size();
                let ox = (sil.origin[0] as i32 - view.target_origin_texels().x) as u32;
                let oy = (sil.origin[1] as i32 - view.target_origin_texels().y) as u32;

                let h = ((crop_r as f32 * k + 1e-3).floor().max(2.0)) as u32;
                let out_w = crop_w + (0.9 * h as f32).ceil() as u32 + 2;
                for y in 0..h {
                    let resized_j = h - 1 - y;
                    let src_row = bounds.min.y
                        + (((resized_j as f32 + 0.5) * crop_r as f32 / h as f32).floor() as u32);
                    for x in 0..out_w {
                        let xin = (x as f32 + 0.5) - 0.9 * (y as f32 + 0.5);
                        let expected = if xin >= 0.0 && xin < crop_w as f32 {
                            let sx = bounds.min.x + xin.floor() as u32;
                            img.rgba8[((src_row * w + sx) * 4 + 3) as usize] > 0
                        } else {
                            false
                        };
                        let actual = mask[((oy + y) * tsize.x + ox + x) as usize] != 0;
                        assert_eq!(
                            actual, expected,
                            "R={r}, k={k}, (x={x}, y={y}): got {actual}, want {expected}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn flip_x_mirrors_bounds_and_swaps_u() {
        let h_img = dummy_handle();
        let s = ShadowSettings::default();
        // Frame 20x10 with asymmetric opaque rect x=2..8 (left pad 2, right pad 12).
        let b = OpaqueBounds {
            min: UVec2::new(2, 0),
            max: UVec2::new(8, 10),
        };
        let unflipped = make_sprite(
            h_img.clone(),
            Vec2::new(10.0, 10.0),
            Vec2::new(50.0, 50.0),
            false,
        );
        let flipped = make_sprite(h_img, Vec2::new(10.0, 10.0), Vec2::new(50.0, 50.0), true);
        let c0 = caster_shadow(
            &unflipped,
            UVec2::new(20, 10),
            b,
            &ShadowCaster::new(0.5),
            &s,
            1,
        )
        .silhouette
        .unwrap();
        let c1 = caster_shadow(
            &flipped,
            UVec2::new(20, 10),
            b,
            &ShadowCaster::new(0.5),
            &s,
            1,
        )
        .silhouette
        .unwrap();
        // Unflipped inst.origin.x = 40, left = 40 + 2 = 42; flipped inst.origin.x = 40, left = 40 + (20 - 8) = 52.
        assert_eq!(c0.origin[0], 42.0);
        assert_eq!(c1.origin[0], 52.0);
        assert_eq!(c0.uv_rect[0], c1.uv_rect[2]);
        assert_eq!(c0.uv_rect[2], c1.uv_rect[0]);
    }

    #[test]
    fn sway_shear_is_ignored() {
        let h_img = dummy_handle();
        let s = ShadowSettings::default();
        let b = OpaqueBounds {
            min: UVec2::new(1, 1),
            max: UVec2::new(11, 21),
        };
        let base = make_sprite(h_img, Vec2::new(6.0, 21.0), Vec2::new(40.0, 60.0), false);
        let mut swayed = base.clone();
        swayed.linear.y_axis.x = 0.2;
        assert_eq!(
            caster_shadow(
                &base,
                UVec2::new(12, 22),
                b,
                &ShadowCaster::new(0.35),
                &s,
                1
            ),
            caster_shadow(
                &swayed,
                UVec2::new(12, 22),
                b,
                &ShadowCaster::new(0.35),
                &s,
                1
            )
        );
    }

    #[test]
    fn rotated_flip_y_and_invisible_casters_do_not_cast() {
        let h_img = dummy_handle();
        let s = ShadowSettings::default();
        let b = OpaqueBounds {
            min: UVec2::ZERO,
            max: UVec2::new(8, 16),
        };
        let base = make_sprite(h_img, Vec2::new(4.0, 16.0), Vec2::new(20.0, 20.0), false);

        let mut rot = base.clone();
        rot.linear = Mat2::from_angle(0.3);
        assert_eq!(
            caster_shadow(&rot, UVec2::new(8, 16), b, &ShadowCaster::new(0.35), &s, 1),
            CasterShadow::default()
        );

        let mut fy = base.clone();
        fy.flip_y = true;
        assert_eq!(
            caster_shadow(&fy, UVec2::new(8, 16), b, &ShadowCaster::new(0.35), &s, 1),
            CasterShadow::default()
        );

        let mut neg_scale = base.clone();
        neg_scale.linear = Mat2::from_diagonal(Vec2::new(-1.0, 1.0));
        assert_eq!(
            caster_shadow(
                &neg_scale,
                UVec2::new(8, 16),
                b,
                &ShadowCaster::new(0.35),
                &s,
                1
            ),
            CasterShadow::default()
        );

        let mut invis = base;
        invis.tint = Color::rgba(1.0, 1.0, 1.0, 0.0);
        assert_eq!(
            caster_shadow(
                &invis,
                UVec2::new(8, 16),
                b,
                &ShadowCaster::new(0.35),
                &s,
                1
            ),
            CasterShadow::default()
        );
    }

    #[test]
    fn tint_alpha_does_not_change_the_silhouette() {
        let h_img = dummy_handle();
        let s = ShadowSettings::default();
        let b = OpaqueBounds {
            min: UVec2::ZERO,
            max: UVec2::new(8, 16),
        };
        let full = make_sprite(h_img, Vec2::new(4.0, 16.0), Vec2::new(20.0, 20.0), false);
        let mut faded = full.clone();
        faded.tint = Color::rgba(0.2, 0.4, 0.6, 0.25);
        assert_eq!(
            caster_shadow(
                &full,
                UVec2::new(8, 16),
                b,
                &ShadowCaster::new(0.35).with_alpha_cutoff(0.5),
                &s,
                1
            ),
            caster_shadow(
                &faded,
                UVec2::new(8, 16),
                b,
                &ShadowCaster::new(0.35).with_alpha_cutoff(0.5),
                &s,
                1
            )
        );
    }

    #[test]
    fn contact_width_override_centres_on_the_pivot() {
        let h_img = dummy_handle();
        let s = ShadowSettings::default();
        let b = OpaqueBounds {
            min: UVec2::new(0, 0),
            max: UVec2::new(6, 16),
        };
        let c = ShadowCaster::new(0.32).with_contact_width(16.0);
        let spr_a = make_sprite(
            h_img.clone(),
            Vec2::new(8.0, 16.0),
            Vec2::new(50.0, 40.0),
            false,
        );
        // M4 pre-snapped fractional translation that still packs to the exact same `inst.origin.x = 42.0`:
        let spr_b = make_sprite(h_img, Vec2::new(8.0, 16.0), Vec2::new(50.25, 40.0), false);
        let cs_a = caster_shadow(&spr_a, UVec2::new(16, 16), b, &c, &s, 1);
        let cs_b = caster_shadow(&spr_b, UVec2::new(16, 16), b, &c, &s, 1);
        assert_eq!(cs_a.contact, cs_b.contact);
        // w = 16 + 8 = 24, pivot_x = 50 -> left edge = 50 - 12 = 38; middle row (j=4) x0=0 -> origin.x == 38.
        assert_eq!(cs_a.contact[4].origin[0], 38.0);
        assert_eq!(cs_a.contact[4].axis_x[0], 24.0);
    }

    #[test]
    fn contact_height_override_keeps_the_default_centre() {
        let h_img = dummy_handle();
        let s = ShadowSettings::default();
        let b = OpaqueBounds {
            min: UVec2::ZERO,
            max: UVec2::new(16, 16),
        };
        let spr = make_sprite(h_img, Vec2::new(8.0, 16.0), Vec2::new(30.0, 50.0), false);
        for (h_ovr, exp_top) in [(10.0, 44.0), (8.0, 45.0), (7.0, 46.0)] {
            let c = ShadowCaster::contact_only().with_contact_height(h_ovr);
            let cs = caster_shadow(&spr, UVec2::new(16, 16), b, &c, &s, 1);
            assert_eq!(cs.contact.len(), h_ovr as usize);
            assert_eq!(cs.contact[0].origin[1], exp_top, "height {h_ovr}");
        }
    }

    #[test]
    fn density_two_snaps_to_scene_texels() {
        let h_img = dummy_handle();
        let s = ShadowSettings::default();
        let r = 42u32;
        let b = OpaqueBounds {
            min: UVec2::ZERO,
            max: UVec2::new(20, r),
        };
        let mut spr = make_sprite(
            h_img,
            Vec2::new(10.0, r as f32),
            Vec2::new(30.25, 40.5),
            false,
        );
        spr.linear = Mat2::from_diagonal(Vec2::splat(0.5));
        let k = 0.35f32;
        let cs = caster_shadow(&spr, UVec2::new(20, r), b, &ShadowCaster::new(k), &s, 2);
        let sil = cs.silhouette.unwrap();
        assert_eq!((sil.origin[0] * 2.0).fract(), 0.0);
        assert_eq!((sil.origin[1] * 2.0).fract(), 0.0);
        let exp_h = (r as f32 * 0.5 * k * 2.0 + 1e-3).floor() / 2.0;
        assert_eq!(sil.axis_y[1], exp_h);
        assert_eq!(cs.contact.len(), 20);
        assert_eq!(cs.contact[0].axis_y[1], 0.5);
    }

    #[test]
    fn pivot_below_frame_moves_the_silhouette_down() {
        let h_img = dummy_handle();
        let s = ShadowSettings::default();
        let b = OpaqueBounds {
            min: UVec2::ZERO,
            max: UVec2::new(10, 12),
        };
        // Frame is 10x12, pivot.y = 22 (hovering 10 px above foot at y=50), k = 0.5 -> drop = 5 px!
        let spr = make_sprite(h_img, Vec2::new(5.0, 22.0), Vec2::new(30.0, 50.0), false);
        let cs = caster_shadow(&spr, UVec2::new(10, 12), b, &ShadowCaster::new(0.5), &s, 1);
        let sil = cs.silhouette.unwrap();
        // drop = 5 -> origin.y = 50 - 3 + 5 = 52; origin.x = 25 + round(0.9 * 5) = 25 + 5 = 30.
        assert_eq!(sil.origin, [30.0, 52.0]);
    }

    #[test]
    fn hd_scaled_caster_at_art_zoom_1_snaps_to_whole_art_texels() {
        let h_img = dummy_handle();
        let s = ShadowSettings::default();
        let b = OpaqueBounds {
            min: UVec2::new(4, 4),
            max: UVec2::new(30, 46),
        };
        let mut spr = make_sprite(h_img, Vec2::new(16.0, 46.0), Vec2::new(14.35, 24.6), false);
        spr.linear = Mat2::from_diagonal(Vec2::splat(0.5));
        let cs = caster_shadow(&spr, UVec2::new(34, 50), b, &ShadowCaster::new(0.35), &s, 1);
        let sil = cs.silhouette.unwrap();
        assert_eq!(sil.origin[0].fract(), 0.0);
        assert_eq!(sil.origin[1].fract(), 0.0);
        assert_eq!(sil.axis_x, [13.0, 0.0]);
        assert_eq!(sil.axis_y[1], 7.0);
        assert_eq!(cs.contact.len(), 10);
        assert_eq!(cs.contact[0].axis_y[1], 1.0);
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn vs_shadow_is_valid_and_webgl2_translatable() {
        use wgpu::naga;
        let module = naga::front::wgsl::parse_str(SHADOW_WGSL).expect("parse SHADOW_WGSL");
        let info = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("validate SHADOW_WGSL");
        let options = naga::back::glsl::Options {
            version: naga::back::glsl::Version::Embedded {
                version: 300,
                is_webgl: true,
            },
            ..naga::back::glsl::Options::default()
        };
        let pipeline = naga::back::glsl::PipelineOptions {
            shader_stage: naga::ShaderStage::Vertex,
            entry_point: "vs_shadow".to_owned(),
            multiview: None,
        };
        let mut glsl = String::new();
        naga::back::glsl::Writer::new(
            &mut glsl,
            &module,
            &info,
            &options,
            &pipeline,
            naga::proc::BoundsCheckPolicies::default(),
        )
        .and_then(|mut w| w.write())
        .expect("vs_shadow WebGL2 GLSL");
        assert!(glsl.starts_with("#version 300 es"));
    }
}
