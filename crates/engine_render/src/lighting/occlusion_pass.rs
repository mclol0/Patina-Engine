//! World-snapped light-space height and group maps for World2d (ADR-0007 §4).
//! All allocations use WebGL2 core formats. The depth attachment is render-only.

use super::cpu::{IRect, occlusion::map_rect, shapes::part_aabb};
use super::gpu_proxy::{Instance, Projection, ProxyStream, SHADER, ShadowLights, implicit_parts};
use super::{LightProxy, LitMode, LitSurface, ProxyPart};
use crate::components::SpriteRect;
use crate::extract::ExtractedSprite;
use crate::gpu::GpuContext;
use crate::instance::{pack_sprite_instance_for_zoom, resolve_source_rect};
use crate::look::LookQuality;
use crate::look_passes::LookFrame;
use crate::shadow::{BoundsCache, ShadowStats};
use crate::sprite_batch::{SpriteBatcher, overlaps};
use engine_core::RenderLayer;
use glam::{IVec2, Mat4, UVec2, Vec2, Vec4};
use std::collections::BTreeMap;

const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth16Unorm;

#[derive(Debug)]
struct Attachment {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}
impl Attachment {
    fn new(device: &wgpu::Device, size: UVec2, depth: bool) -> Self {
        let (label, format, usage) = if depth {
            (
                "proxy_map_depth",
                DEPTH,
                wgpu::TextureUsages::RENDER_ATTACHMENT,
            )
        } else {
            (
                "proxy_height_group_map",
                COLOR,
                wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
            )
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size.x,
                height: size.y,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        Self { texture, view }
    }
}

#[derive(Debug)]
struct Uniform {
    buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}
impl Uniform {
    fn new(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, size: u64) -> Self {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("proxy_map_uniform"),
            size,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("proxy_map_uniform"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        });
        Self { buffer, bind_group }
    }
}

#[derive(Debug, Copy, Clone)]
pub(crate) struct MapPlan {
    pub rect: IRect,
    pub offset: Vec2,
    pub light: u64,
}

/// Raising the effective elevation shrinks the asymmetric map while retaining
/// every visible receiver. If even a vertical ray cannot fit, report the miss.
fn fit_map(view: IRect, height: f64, offset: Vec2, limit: u32) -> Option<(IRect, Vec2, bool)> {
    let at = |scale: f32| map_rect((offset * scale).to_array(), height, view);
    let fits = |r: IRect| {
        i64::from(r.x1) - i64::from(r.x0) <= i64::from(limit)
            && i64::from(r.y1) - i64::from(r.y0) <= i64::from(limit)
            && r.x1 > r.x0
            && r.y1 > r.y0
    };
    let full = at(1.0);
    if fits(full) {
        return Some((full, offset, false));
    }
    if !fits(at(0.0)) {
        return None;
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..24 {
        let mid = (lo + hi) * 0.5;
        if fits(at(mid)) { lo = mid } else { hi = mid }
    }
    Some((at(lo), offset * lo, true))
}

enum Parts<'a> {
    Explicit(&'a LightProxy),
    Implicit([ProxyPart; 2]),
}
struct Caster<'a> {
    sprite: &'a ExtractedSprite,
    rect: SpriteRect,
    parts: Parts<'a>,
    group: u16,
}
impl<'a> Caster<'a> {
    fn projection(&'a self) -> Projection<'a> {
        let (proxy, parts) = match &self.parts {
            Parts::Explicit(p) => (Some(*p), p.parts.as_ref()),
            Parts::Implicit(parts) => (None, parts.as_slice()),
        };
        Projection {
            sprite: self.sprite,
            rect: self.rect,
            proxy,
            parts,
            contact: false,
            group: self.group,
        }
    }
}

/// Explicit LightGroup keys and per-entity ids occupy disjoint namespaces.
#[derive(PartialOrd, Ord, PartialEq, Eq, Copy, Clone, Debug)]
pub(crate) enum GroupKey {
    Group(u32),
    Entity(u64),
}

#[derive(Debug)]
struct Map {
    plan: MapPlan,
    color: Attachment,
    camera: Uniform,
    mesh_camera: Option<Uniform>,
    grid: Uniform,
    stream: ProxyStream,
}
impl Map {
    fn new(
        gpu: &GpuContext,
        batcher: &SpriteBatcher,
        grid: &wgpu::BindGroupLayout,
        plan: MapPlan,
    ) -> Self {
        Self {
            color: Attachment::new(
                &gpu.device,
                UVec2::new(plan.rect.width(), plan.rect.height()),
                false,
            ),
            plan,
            mesh_camera: None,
            camera: Uniform::new(&gpu.device, batcher.camera_layout(), 64),
            grid: Uniform::new(&gpu.device, grid, 16),
            stream: ProxyStream::new(gpu),
        }
    }
    fn update(&mut self, gpu: &GpuContext, plan: MapPlan) {
        self.plan = plan;
        let (w, h) = (plan.rect.width(), plan.rect.height());
        if (self.color.texture.width(), self.color.texture.height()) != (w, h) {
            self.color = Attachment::new(&gpu.device, UVec2::new(w, h), false);
        }
        let (sx, sy) = (2.0 / f64::from(w), -2.0 / f64::from(h));
        let tx = (-f64::from(plan.rect.x0) * sx - 1.0) as f32;
        let ty = (-f64::from(plan.rect.y0) * sy + 1.0) as f32;
        let matrix = Mat4::from_cols(
            Vec4::X * sx as f32,
            Vec4::Y * sy as f32,
            Vec4::Z,
            Vec4::new(tx, ty, 0.5, 1.0),
        );
        gpu.queue.write_buffer(
            &self.camera.buffer,
            0,
            bytemuck::cast_slice(&matrix.to_cols_array()),
        );
        let grid = [plan.rect.x0, plan.rect.y0, 1, 1.0f32.to_bits() as i32];
        gpu.queue
            .write_buffer(&self.grid.buffer, 0, bytemuck::cast_slice(&grid));
        self.stream.clear();
    }
}

#[derive(Debug)]
pub(crate) struct OcclusionPass {
    rgba: wgpu::RenderPipeline,
    palette: wgpu::RenderPipeline,
    grid: wgpu::BindGroupLayout,
    maps: Vec<Map>,
    // Maps can have different sizes. Reuse the depth attachment when extents match.
    depth: Vec<Attachment>,
    active: usize,
    pub groups: BTreeMap<GroupKey, u16>,
    pub bounds: BoundsCache,
    pub elevation_adjustments: u32,
    pub oversized_maps: u32,
}
impl OcclusionPass {
    pub fn new(gpu: &GpuContext, batcher: &SpriteBatcher) -> Self {
        let device = &gpu.device;
        let grid = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("proxy_occlusion_grid"),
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
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("proxy_occlusion"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = |texture_layout, entry| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(entry),
                bind_group_layouts: &[
                    Some(batcher.camera_layout()),
                    Some(texture_layout),
                    Some(&grid),
                ],
                immediate_size: 0,
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_proxy"),
                    compilation_options: Default::default(),
                    buffers: &[Some(Instance::layout())],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Greater),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            rgba: pipeline(batcher.texture_layout(), "fs_occlusion"),
            palette: pipeline(batcher.palette_layout(), "fs_occlusion_palette"),
            grid,
            maps: Vec::new(),
            depth: Vec::new(),
            active: 0,
            groups: BTreeMap::new(),
            bounds: BoundsCache::default(),
            elevation_adjustments: 0,
            oversized_maps: 0,
        }
    }
    pub fn clear(&mut self) {
        self.active = 0;
        self.groups.clear();
        self.elevation_adjustments = 0;
        self.oversized_maps = 0;
    }
    pub fn len(&self) -> usize {
        self.active
    }
    pub fn view(&self, index: usize) -> Option<&wgpu::TextureView> {
        self.maps[..self.active].get(index).map(|m| &m.color.view)
    }
    pub fn texture_bytes(&self) -> u64 {
        let texels = |t: &wgpu::Texture| u64::from(t.width()) * u64::from(t.height());
        self.maps
            .iter()
            .map(|m| texels(&m.color.texture) * 4)
            .sum::<u64>()
            + self
                .depth
                .iter()
                .map(|d| texels(&d.texture) * 2)
                .sum::<u64>()
    }
    pub fn texture(&self, index: usize) -> Option<(IRect, Vec2, u64, &wgpu::Texture)> {
        let map = self.maps.get(..self.active)?.get(index)?;
        Some((
            map.plan.rect,
            map.plan.offset,
            map.plan.light,
            &map.color.texture,
        ))
    }
    pub fn prepare(
        &mut self,
        gpu: &GpuContext,
        f: &LookFrame<'_>,
        batcher: &SpriteBatcher,
        lights: ShadowLights,
    ) {
        self.clear();
        let Some(look) = f.look else {
            return;
        };
        let settings = &look.settings.lighting;
        if lights[0].is_none() {
            return;
        }
        let mut casters = Vec::new();
        let (vmin, vmax) = f.view.world_bounds();
        let origin = vmin.floor().as_ivec2();
        let end = vmax.ceil().as_ivec2();
        let view = IRect::new(origin.x, origin.y, end.x, end.y);
        let mut receiver_height = 0.0f64;
        let mut depth_range = 1.0f32;
        for (i, sprite) in f.sprites.iter().enumerate() {
            let Some(size) = batcher.resident_size(
                sprite.image.id().raw(),
                sprite.palette.as_ref().map(|p| p.palette.id().raw()),
            ) else {
                continue;
            };
            let Some(rect) = resolve_source_rect(sprite.source_rect, size) else {
                continue;
            };
            let entry = f
                .lit
                .binary_search_by_key(&(i as u32), |e| e.sprite)
                .ok()
                .map(|i| &f.lit[i]);
            let proxy = entry.and_then(|e| e.proxy.as_ref());
            let surface = entry.map_or_else(LitSurface::default, |e| e.surface);
            let mode = surface.mode.resolve(
                RenderLayer(sprite.sort_key.layer()),
                proxy.is_some(),
                settings,
            );
            let scale = sprite.linear.y_axis.y.abs();
            let max_part = proxy.map_or(0.0, |p| {
                p.parts
                    .iter()
                    .map(|part| (part_aabb(&part.shape).1[2] as f32) * scale / p.texel_scale)
                    .fold(0.0, f32::max)
            });
            if let Some(quad) = pack_sprite_instance_for_zoom(sprite, size, f.view.zoom) {
                let (min, max) = quad.world_aabb();
                if overlaps(min, max, vmin, vmax) {
                    let height = match mode {
                        LitMode::Ground => surface.base_height,
                        LitMode::Card | LitMode::Proxy | LitMode::Absolute => {
                            (sprite.pivot.y * scale).max(max_part)
                        }
                        _ => 0.0,
                    };
                    receiver_height = receiver_height.max(f64::from(height));
                }
            }
            let parts = if let Some(proxy) = proxy {
                if !proxy.casts || !proxy.parts.iter().any(|p| p.casts) {
                    continue;
                }
                depth_range = depth_range.max(max_part);
                Parts::Explicit(proxy)
            } else {
                let Ok(ci) = f.casters.binary_search_by_key(&(i as u32), |c| c.sprite) else {
                    continue;
                };
                let legacy = f.casters[ci].caster;
                if legacy.length <= 0.0 {
                    continue;
                }
                let Some(bounds) = self.bounds.get(sprite, rect, legacy.alpha_cutoff, f.assets)
                else {
                    continue;
                };
                let parts = implicit_parts(bounds, sprite.pivot, legacy);
                for part in &parts {
                    depth_range = depth_range.max(part_aabb(&part.shape).1[2] as f32 * scale);
                }
                Parts::Implicit(parts)
            };
            let key = entry
                .and_then(|e| e.group)
                .map_or(GroupKey::Entity(sprite.stable_id), |g| GroupKey::Group(g.0));
            self.groups.insert(key, 0);
            casters.push((
                key,
                Caster {
                    sprite,
                    rect,
                    parts,
                    group: 0,
                },
            ));
        }
        if let Some(meshes) = f.oblique {
            for (lo, hi) in meshes.bounds() {
                let min = Vec2::new(lo.x, lo.y - hi.z);
                let max = Vec2::new(hi.x, hi.y - lo.z);
                if overlaps(min, max, vmin, vmax) {
                    receiver_height = receiver_height.max(f64::from(hi.z));
                }
                depth_range = depth_range.max(hi.z);
            }
        }
        if casters.is_empty() && f.oblique.is_none() {
            return;
        }
        // 0 = empty, 0xffff is reserved. Never wrap and accidentally share ids.
        for (i, value) in self.groups.values_mut().take(0xfffe).enumerate() {
            *value = (i + 1) as u16;
        }
        casters.sort_unstable_by_key(|(_, c)| c.sprite.stable_id);
        for (key, c) in &mut casters {
            c.group = self.groups[key];
        }
        let quality = match gpu.backend() {
            wgpu::Backend::Gl | wgpu::Backend::BrowserWebGpu => {
                look.settings.quality.min(look.settings.gl_quality_cap)
            }
            _ => look.settings.quality,
        };
        let cap = if quality == LookQuality::High { 2 } else { 1 };
        for (light, d) in lights.into_iter().take(cap).flatten() {
            let Some((rect, offset, adjusted)) = fit_map(
                view,
                receiver_height,
                d,
                gpu.device.limits().max_texture_dimension_2d,
            ) else {
                self.oversized_maps += 1;
                continue;
            };
            self.elevation_adjustments += u32::from(adjusted);
            let plan = MapPlan {
                rect,
                offset,
                light,
            };
            let idx = self.active;
            if idx == self.maps.len() {
                self.maps.push(Map::new(gpu, batcher, &self.grid, plan));
            }
            let map = &mut self.maps[idx];
            map.update(gpu, plan);
            if f.oblique.is_some() {
                let camera = map
                    .mesh_camera
                    .get_or_insert_with(|| Uniform::new(&gpu.device, batcher.camera_layout(), 64));
                let sx = 2.0 / rect.width() as f32;
                let sy = -2.0 / rect.height() as f32;
                let matrix = Mat4::from_cols(
                    Vec4::X * sx,
                    Vec4::Y * sy,
                    Vec4::new(offset.x * sx, offset.y * sy, 1.0 / depth_range, 0.0),
                    Vec4::new(
                        -rect.x0 as f32 * sx - 1.0,
                        -rect.y0 as f32 * sy + 1.0,
                        0.0,
                        1.0,
                    ),
                );
                gpu.queue.write_buffer(
                    &camera.buffer,
                    0,
                    bytemuck::cast_slice(&matrix.to_cols_array()),
                );
            }
            let min = IVec2::new(rect.x0, rect.y0).as_vec2();
            let max = IVec2::new(rect.x1, rect.y1).as_vec2();
            let zoom = f.view.zoom;
            for (_, c) in &casters {
                if c.group != 0 {
                    map.stream.append(
                        c.projection(),
                        Some(offset),
                        depth_range,
                        &look.settings.shadows,
                        (min, max),
                        zoom,
                        &mut Vec::new(),
                        &mut ShadowStats::default(),
                    );
                }
            }
            map.stream.upload(gpu);
            self.active += 1;
        }
        let sizes: Vec<_> = self.maps[..self.active]
            .iter()
            .map(|m| UVec2::new(m.plan.rect.width(), m.plan.rect.height()))
            .collect();
        self.depth
            .retain(|d| sizes.contains(&UVec2::new(d.texture.width(), d.texture.height())));
        for size in sizes {
            if !self
                .depth
                .iter()
                .any(|d| (d.texture.width(), d.texture.height()) == (size.x, size.y))
            {
                self.depth.push(Attachment::new(&gpu.device, size, true));
            }
        }
    }
    pub fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        batcher: &SpriteBatcher,
        meshes: Option<&crate::oblique::ObliquePass>,
    ) -> u32 {
        let mut draws = 0;
        for map in &self.maps[..self.active] {
            let depth = self
                .depth
                .iter()
                .find(|d| d.texture.size() == map.color.texture.size())
                .expect("prepared extent");
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("world2d_proxy_occlusion"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &map.color.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth.view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if let (Some(meshes), Some(cam)) = (meshes, &map.mesh_camera) {
                draws += meshes.draw_shadow(&mut pass, batcher, &cam.bind_group);
            }
            draws += map.stream.draw(
                &mut pass,
                batcher,
                &map.camera.bind_group,
                &map.grid.bind_group,
                &self.rgba,
                &self.palette,
            );
        }
        draws
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn elevation_raises_only_to_fit_the_world_grid() {
        let view = IRect::new(-64, -20, 32, 44);
        let (full, d, clamped) = fit_map(view, 20.0, Vec2::new(-1.0, 0.5), 128).unwrap();
        assert_eq!(full, IRect::new(-84, -20, 32, 74));
        assert_eq!(d, Vec2::new(-1.0, 0.5));
        assert!(!clamped);
        let (small, d, clamped) = fit_map(view, 20.0, Vec2::new(-1.0, 0.5), 105).unwrap();
        assert_eq!(small.width(), 105);
        assert_eq!(d.x, -d.y * 2.0);
        assert!(clamped);
        assert!(fit_map(view, 60.0, Vec2::ZERO, 105).is_none());
    }
}
