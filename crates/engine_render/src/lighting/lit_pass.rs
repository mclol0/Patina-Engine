//! Forward World2d lighting. The 64-byte sprite stream stays shared with the
//! regular renderer; a second 32-byte stream points at each visible material.
//! Numeric rows use nearest, unfiltered RGBA32F texture loads on WebGL2.

use super::cpu::srgb::{color_bytes, decode, srgb_tables, unit_tint};
use super::gpu_proxy::Instance as ProxyInstance;
use super::occlusion_pass::{GroupKey, OcclusionPass};
use super::{DirectionalLight, LightReference, LitMode, LitSurface, SkyLight};
use crate::gpu::GpuContext;
use crate::instance::{SpriteInstance, resolve_source_rect};
use crate::look_passes::LookFrame;
use crate::scene_target::SceneTarget;
use crate::sprite_batch::{SpriteBatcher, mask_test_stencil};
use bytemuck::{Pod, Zeroable};
use engine_assets::{AssetServer, Handle, ImageAsset};
use engine_core::{MaskInteraction, RenderLayer, SpriteMaskInteraction};
use glam::{Vec2, Vec3};
use std::collections::HashMap;
use std::ops::Range;

pub(crate) const SHADER: &str = concat!(
    include_str!("../shaders/sprite.wgsl"),
    "\n",
    include_str!("shape_interval.wgsl"),
    "\n",
    include_str!("world2d.wgsl"),
    "\n",
    include_str!("irradiance.wgsl"),
    "\n",
    include_str!("../oblique/receiver.wgsl"),
    "\n",
    include_str!("../oblique/mesh.wgsl"),
    "\n",
    include_str!("../oblique/lit_mesh.wgsl")
);

#[repr(C)]
#[derive(Debug, Copy, Clone, Pod, Zeroable)]
struct Rig {
    sky: [f32; 4],
    bounce: [f32; 4],
    ref_sky: [f32; 4],
    ref_bounce: [f32; 4],
    ref_sun: [f32; 4],
    ref_ci: [f32; 4],
    params: [f32; 4],
    ao: [f32; 4],
    lights: [f32; 4],
    grid: [f32; 4],
    map0: [f32; 4],
    map1: [f32; 4],
    oblique: [f32; 4],
    srgb: [[f32; 4]; 256],
}
#[repr(C)]
#[derive(Debug, Copy, Clone, Pod, Zeroable)]
struct Instance {
    foot_scale: [f32; 4],
    meta: [u32; 4],
}
impl Instance {
    fn layout() -> wgpu::VertexBufferLayout<'static> {
        const ATTRS: [wgpu::VertexAttribute; 2] =
            wgpu::vertex_attr_array![6=>Float32x4,7=>Uint32x4];
        wgpu::VertexBufferLayout {
            array_stride: size_of::<Self>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &ATTRS,
        }
    }
}
#[derive(Debug)]
struct Texture {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}
impl Texture {
    fn new(gpu: &GpuContext, width: u32, height: u32, format: wgpu::TextureFormat) -> Self {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("lit_surface_data"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        Self { texture, view }
    }
    fn upload(&self, gpu: &GpuContext, bytes: &[u8], height: u32, bpp: u32) {
        let width = self.texture.width();
        gpu.queue.write_texture(
            self.texture.as_image_copy(),
            bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * bpp),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    }
}
fn texture_binding(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}
fn texture_entry(index: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding: index,
        resource: wgpu::BindingResource::TextureView(view),
    }
}
#[derive(Debug)]
struct Batch {
    image: u64,
    palette: Option<u64>,
    mask: Option<u64>,
    stencil_mask: SpriteMaskInteraction,
    range: Range<u32>,
}
#[derive(Debug)]
struct FrameBindings {
    views: [wgpu::TextureView; 4],
    bind_group: wgpu::BindGroup,
}
#[derive(Debug)]
struct Lamp {
    center: Vec3,
    radius: f32,
    index: u32,
    id: u64,
}
#[derive(Debug)]
pub(crate) struct LitPass {
    shader: wgpu::ShaderModule,
    oblique_pipelines: Option<[wgpu::RenderPipeline; 2]>,
    graded: bool,
    graded_pipelines: Option<[wgpu::RenderPipeline; 2]>,
    graded_oblique_pipelines: Option<[wgpu::RenderPipeline; 2]>,
    masked_pipelines: HashMap<(bool, bool, bool, u8), wgpu::RenderPipeline>,
    rgba: wgpu::RenderPipeline,
    palette: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    mask_layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    rig: Rig,
    table: Texture,
    zero: Texture,
    bindings: Option<FrameBindings>,
    default_mask: wgpu::BindGroup,
    masks: HashMap<u64, wgpu::BindGroup>,
    words: Vec<[f32; 4]>,
    lamps: Vec<Lamp>,
    candidates: Vec<(f32, u64, u32)>,
    instances: Vec<Instance>,
    buffer: wgpu::Buffer,
    batches: Vec<Batch>,
}
impl LitPass {
    pub fn new(gpu: &GpuContext, batcher: &SpriteBatcher) -> Self {
        let d = &gpu.device;
        let layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lit_globals"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(size_of::<Rig>() as u64),
                    },
                    count: None,
                },
                texture_binding(1),
                texture_binding(2),
                texture_binding(3),
                texture_binding(4),
            ],
        });
        let mask_layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lit_receiver_mask"),
            entries: &[texture_binding(0)],
        });
        let shader = d.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lit_world2d"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = |tex, entry| {
            sprite_pipeline(
                d,
                &shader,
                [batcher.camera_layout(), tex, &layout, &mask_layout],
                entry,
                wgpu::CompareFunction::Always,
                false,
                wgpu::StencilState::default(),
            )
        };
        let zero = Texture::new(gpu, 1, 1, wgpu::TextureFormat::R8Unorm);
        zero.upload(gpu, &[0], 1, 1);
        let default_mask = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lit_empty_mask"),
            layout: &mask_layout,
            entries: &[texture_entry(0, &zero.view)],
        });
        let mut rig = Rig::zeroed();
        let srgb = srgb_tables();
        for (i, slot) in rig.srgb.iter_mut().enumerate() {
            *slot = [
                srgb.decode[i],
                srgb.thresholds.get(i).copied().unwrap_or(f32::MAX),
                0.0,
                0.0,
            ];
        }
        Self {
            rgba: pipeline(batcher.texture_layout(), "fs_lit"),
            palette: pipeline(batcher.palette_layout(), "fs_lit_palette"),
            shader,
            oblique_pipelines: None,
            graded_pipelines: None,
            graded_oblique_pipelines: None,
            masked_pipelines: HashMap::new(),
            graded: false,
            layout,
            mask_layout,
            zero,
            default_mask,
            masks: HashMap::new(),
            rig,
            table: Texture::new(gpu, 256, 1, wgpu::TextureFormat::Rgba32Float),
            bindings: None,
            words: Vec::new(),
            instances: Vec::new(),
            lamps: Vec::new(),
            candidates: Vec::new(),
            batches: Vec::new(),
            uniform: d.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lit_rig"),
                size: size_of::<Rig>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            buffer: Self::buffer(gpu, 32),
        }
    }
    fn buffer(gpu: &GpuContext, n: usize) -> wgpu::Buffer {
        gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lit_sprite_instances"),
            size: (n * size_of::<Instance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }
    pub fn invalidate_image(&mut self, id: u64) {
        self.masks.remove(&id);
    }
    fn ensure_mask(
        &mut self,
        gpu: &GpuContext,
        assets: &AssetServer,
        handle: &Handle<ImageAsset>,
        size: glam::UVec2,
    ) -> Option<u64> {
        let id = handle.id().raw();
        let img = assets.get(handle)?;
        if (img.width, img.height) != (size.x, size.y) {
            return None;
        }
        if !self.masks.contains_key(&id) {
            let bytes: Vec<_> = img.rgba8.as_chunks::<4>().0.iter().map(|p| p[0]).collect();
            if bytes.len() != u64::from(img.width).checked_mul(u64::from(img.height))? as usize {
                return None;
            }
            let texture = Texture::new(gpu, img.width, img.height, wgpu::TextureFormat::R8Unorm);
            texture.upload(gpu, &bytes, img.height, 1);
            let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("lit_mask"),
                layout: &self.mask_layout,
                entries: &[texture_entry(0, &texture.view)],
            });
            self.masks.insert(id, bg);
        }
        Some(id)
    }
    pub fn prepare(
        &mut self,
        gpu: &GpuContext,
        f: &LookFrame<'_>,
        batcher: &SpriteBatcher,
        maps: Option<&OcclusionPass>,
        contact: Option<&wgpu::TextureView>,
    ) -> bool {
        let Some(look) = f.look else {
            return false;
        };
        let fallback;
        let lighting = match f.rig {
            Some(rig) => rig,
            None if f.oblique.is_some() => {
                fallback = Default::default();
                &fallback
            }
            None => return false,
        };
        if f.oblique.is_some() {
            self.oblique_pipelines.get_or_insert_with(|| {
                let make = |tex, entry| {
                    sprite_pipeline(
                        &gpu.device,
                        &self.shader,
                        [
                            batcher.camera_layout(),
                            tex,
                            &self.layout,
                            &self.mask_layout,
                        ],
                        entry,
                        wgpu::CompareFunction::LessEqual,
                        false,
                        wgpu::StencilState::default(),
                    )
                };
                [
                    make(batcher.texture_layout(), "fs_oblique_card"),
                    make(batcher.palette_layout(), "fs_oblique_palette"),
                ]
            });
            let matrix = f.view.view_proj_oblique();
            self.rig.oblique = [
                matrix.y_axis.z,
                matrix.w_axis.z,
                u8::from(f.active.lighting == super::LightingTier::Lit) as f32,
                0.0,
            ];
        }
        let settings = &look.settings.lighting;
        self.instances.clear();
        self.words.clear();
        self.batches.clear();
        self.lamps.clear();
        for l in &lighting.directionals {
            let slot = (0..2).find(|&i| {
                maps.and_then(|m| m.texture(i))
                    .is_some_and(|(_, _, id, _)| id == l.stable_id)
            });
            self.words.push(
                l.direction
                    .extend(slot.map_or(-1.0, |i| i as f32))
                    .to_array(),
            );
            self.words
                .push((l.color * l.intensity).extend(0.0).to_array());
        }
        let zoom = f.view.zoom as f32;
        for l in &lighting.point_lights {
            self.add_lamp(
                l.stable_id,
                l.center,
                zoom,
                l.radius,
                l.intensity,
                color_bytes(l.color),
                Vec3::ZERO,
                l.bands,
                [0.0; 4],
            );
        }
        for l in &lighting.spot_lights {
            if !l.outer_deg.is_finite()
                || !l.inner_deg.is_finite()
                || l.outer_deg <= 0.0
                || !l.direction.is_finite()
                || l.direction.length_squared() == 0.0
            {
                continue;
            }
            let outer = l.outer_deg.min(180.0);
            let inner = l.inner_deg.clamp(0.0, outer);
            self.add_lamp(
                l.stable_id,
                l.center,
                zoom,
                l.radius,
                l.intensity,
                color_bytes(l.color),
                l.direction.normalize(),
                l.bands,
                [inner.to_radians().cos(), outer.to_radians().cos(), 1.0, 0.0],
            );
        }
        let reference = lighting.reference.unwrap_or_else(|| {
            LightReference::new(&DirectionalLight::new(Vec3::Z), SkyLight::default())
        });
        let sky = |v: Vec3, i: f32| (v * i).extend(0.0).to_array();
        self.rig.sky = sky(lighting.sky.sky, lighting.sky.intensity);
        self.rig.bounce = sky(lighting.sky.ground_bounce, lighting.sky.intensity);
        self.rig.ref_sky = sky(reference.sky.sky, reference.sky.intensity);
        self.rig.ref_bounce = sky(reference.sky.ground_bounce, reference.sky.intensity);
        self.rig.ref_sun = reference.sun_direction.extend(0.0).to_array();
        self.rig.ref_ci = sky(reference.sun_color, reference.sun_intensity);
        self.rig.params = [
            settings.exposure,
            settings.max_gain,
            settings.sun_bands.max(1) as f32,
            u8::from(lighting.rig_is_reference) as f32,
        ];
        self.rig.ao = [
            settings.ao.reach.max(0.0001),
            settings.ao.strength,
            settings.ao.bands.max(1) as f32,
            settings.emissive_tint_gain,
        ];
        let g = look.settings.lights.intensity.max(0.0);
        self.rig.lights = [
            lighting.directionals.len() as f32,
            g,
            settings.shadow_bias_px,
            maps.map_or(0, OcclusionPass::len) as f32,
        ];
        let origin = f.view.target_origin_texels();
        let density = f.plan.layout.scene_density.max(1);
        self.rig.grid = [
            origin.x as f32,
            origin.y as f32,
            density as f32,
            (f.view.zoom / density).max(1) as f32,
        ];
        let map_params = |i| {
            maps.and_then(|m| m.texture(i))
                .map_or([0.0; 4], |(rect, d, _, _)| {
                    [rect.x0 as f32, rect.y0 as f32, d.x, d.y]
                })
        };
        self.rig.map0 = map_params(0);
        self.rig.map1 = map_params(1);
        let mut ordinary_ground = None;
        for (&index, packed) in batcher.visible_indices().iter().zip(batcher.instances()) {
            let sprite = &f.sprites[index as usize];
            let image = sprite.image.id().raw();
            let palette = sprite.palette.as_ref().map(|p| p.palette.id().raw());
            let size = batcher
                .resident_size(image, palette)
                .expect("packed sprite");
            let rect = resolve_source_rect(sprite.source_rect, size).expect("packed sprite");
            let entry = f
                .lit
                .binary_search_by_key(&index, |e| e.sprite)
                .ok()
                .map(|i| &f.lit[i]);
            let proxy = entry.and_then(|e| e.proxy.as_ref()).filter(|_| {
                !sprite.flip_y
                    && sprite.linear.x_axis.y == 0.0
                    && sprite.linear.x_axis.x > 0.0
                    && sprite.linear.y_axis.y > 0.0
            });
            let emissive = entry.and_then(|e| e.emissive.as_ref());
            let surface = entry.map_or_else(LitSurface::default, |e| e.surface);
            let mode = match surface.mode.resolve(
                RenderLayer(sprite.sort_key.layer()),
                proxy.is_some(),
                settings,
            ) {
                LitMode::Unlit => 0,
                LitMode::Ground => 1,
                LitMode::Card => 2,
                LitMode::Proxy => 3,
                LitMode::Absolute => 4,
                LitMode::Auto => unreachable!(),
            };
            let key = entry
                .and_then(|e| e.group)
                .map_or(GroupKey::Entity(sprite.stable_id), |g| GroupKey::Group(g.0));
            let group = maps.and_then(|m| m.groups.get(&key)).copied().unwrap_or(0);
            let xscale = sprite.linear.x_axis.x;
            let yscale = sprite.linear.y_axis.y;
            let texel = proxy.map_or(1.0, |p| p.texel_scale);
            let scale = Vec2::new(if sprite.flip_x { -xscale } else { xscale }, yscale) / texel;
            let pivot_x = if sprite.flip_x {
                rect.width as f32 - sprite.pivot.x
            } else {
                sprite.pivot.x
            };
            let foot = Vec2::from_array(packed.origin)
                + Vec2::from_array(packed.axis_x) * (pivot_x / rect.width as f32)
                + Vec2::from_array(packed.axis_y) * (sprite.pivot.y / rect.height as f32);
            let mask = proxy.and_then(|p| p.receiver_mask.as_ref());
            let mask_id = mask.and_then(|m| self.ensure_mask(gpu, f.assets, &m.image, size));
            let common = entry.is_none() && mode == 1 && self.lamps.is_empty();
            let address = if common && let Some(at) = ordinary_ground {
                at
            } else {
                let mat = self.words.len();
                let count = proxy.map_or(0, |p| p.parts.len());
                let rects = emissive.map_or(0, |e| e.rects.len());
                let tint = emissive
                    .and_then(|e| e.tint)
                    .map(|c| unit_tint(color_bytes(c)))
                    .unwrap_or([-1.0; 3]);
                self.words.extend([
                    [
                        proxy.map_or(settings.wrap, |p| p.wrap),
                        proxy.map_or(0.0, |p| p.normal_strength),
                        surface.readability_floor,
                        surface.base_height,
                    ],
                    [
                        count as f32,
                        mask.filter(|_| mask_id.is_some())
                            .map_or(-1.0, |m| f32::from(m.group.0)),
                        rects as f32,
                        emissive.map_or(0.0, |e| e.strength * g),
                    ],
                    [tint[0], tint[1], tint[2], 0.0],
                    [0.0; 4],
                    [
                        rect.x as f32 + sprite.pivot.x,
                        rect.y as f32 + sprite.pivot.y,
                        emissive.map_or(1.0, |e| e.texel_scale),
                        0.0,
                    ],
                ]);
                let mut hmax = (sprite.pivot.y * yscale).max(surface.base_height).max(0.0);
                if let Some(proxy) = proxy {
                    for (i, part) in proxy.parts.iter().enumerate() {
                        let mut words = ProxyInstance::shape_words(part.shape);
                        words[1][3] = part.exit_group.map_or((256 + i) as f32, |g| f32::from(g.0));
                        self.words.extend(words);
                        hmax = hmax
                            .max(super::cpu::shapes::part_aabb(&part.shape).1[2] as f32 * scale.y);
                    }
                }
                let rect_start = self.words.len();
                if let Some(em) = emissive {
                    for r in em.rects.iter() {
                        self.words.push([
                            r.min.x as f32,
                            r.min.y as f32,
                            r.max.x as f32,
                            r.max.y as f32,
                        ]);
                    }
                }
                let list = self.words.len();
                let (min, max) = packed.world_aabb();
                let min = min.extend(0.0);
                let max = Vec3::new(max.x, max.y + hmax, hmax);
                let count = self.append_lamps(min, max, settings.max_lights_clamped());
                self.words[mat + 3] = [rect_start as f32, list as f32, count as f32, 0.0];
                if common {
                    ordinary_ground = Some(mat);
                }
                mat
            };
            let slot = self.instances.len() as u32;
            self.instances.push(Instance {
                foot_scale: [foot.x, foot.y, scale.x, scale.y],
                meta: [address as u32, mode, u32::from(group), 0],
            });
            match self.batches.last_mut() {
                Some(b)
                    if b.image == image
                        && b.palette == palette
                        && b.mask == mask_id
                        && b.stencil_mask == sprite.mask_interaction =>
                {
                    b.range.end = slot + 1
                }
                _ => self.batches.push(Batch {
                    image,
                    palette,
                    mask: mask_id,
                    stencil_mask: sprite.mask_interaction,
                    range: slot..slot + 1,
                }),
            }
        }
        if let Some(meshes) = f.oblique {
            let base = self.words.len();
            self.rig.oblique[3] = base as f32;
            self.words.resize(base + meshes.len(), [0.0; 4]);
            for (i, (min, max)) in meshes.bounds().enumerate() {
                let list = self.words.len();
                let count = self.append_lamps(min, max, settings.max_lights_clamped());
                self.words[base + i] = [list as f32, count as f32, settings.wrap, 0.0];
            }
        } else if self.instances.is_empty() {
            return false;
        }
        let limit = gpu.device.limits().max_texture_dimension_2d;
        let width = if self.words.len() > 256 * limit as usize {
            limit
        } else {
            256
        };
        let rows = self.words.len().div_ceil(width as usize).max(1);
        if rows > limit as usize || self.words.len() > 1 << 24 {
            return false;
        }
        if self.table.texture.width() != width || self.table.texture.height() < rows as u32 {
            self.table = Texture::new(
                gpu,
                width,
                (rows as u32).next_power_of_two().min(limit),
                wgpu::TextureFormat::Rgba32Float,
            );
        }
        self.words.resize(rows * width as usize, [0.0; 4]);
        self.table
            .upload(gpu, bytemuck::cast_slice(&self.words), rows as u32, 16);
        let map_view = |index| maps.and_then(|m| m.view(index)).unwrap_or(&self.zero.view);
        let views = [
            self.table.view.clone(),
            map_view(0).clone(),
            map_view(1).clone(),
            contact.unwrap_or(&self.zero.view).clone(),
        ];
        if self.bindings.as_ref().is_none_or(|b| b.views != views) {
            let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("lit_frame"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.uniform.as_entire_binding(),
                    },
                    texture_entry(1, &views[0]),
                    texture_entry(2, &views[1]),
                    texture_entry(3, &views[2]),
                    texture_entry(4, &views[3]),
                ],
            });
            self.bindings = Some(FrameBindings { views, bind_group });
        }
        gpu.queue
            .write_buffer(&self.uniform, 0, bytemuck::bytes_of(&self.rig));
        let stream = bytemuck::cast_slice(&self.instances);
        if stream.len() as u64 > self.buffer.size() {
            self.buffer = Self::buffer(gpu, self.instances.len().next_power_of_two());
        }
        if !stream.is_empty() {
            gpu.queue.write_buffer(&self.buffer, 0, stream);
        }
        true
    }
    fn append_lamps(&mut self, min: Vec3, max: Vec3, limit: u32) -> usize {
        self.candidates.clear();
        for lamp in &self.lamps {
            let distance = lamp.center.distance_squared(lamp.center.clamp(min, max));
            if distance < lamp.radius * lamp.radius {
                self.candidates.push((distance, lamp.id, lamp.index));
            }
        }
        self.candidates
            .sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        self.candidates.truncate(limit as usize);
        self.candidates.sort_unstable_by_key(|c| c.1);
        for &(_, _, i) in &self.candidates {
            self.words.push([i as f32, 0.0, 0.0, 0.0]);
        }
        self.candidates.len()
    }
    pub(crate) fn mesh_pipeline_inputs(&self) -> (&wgpu::ShaderModule, &wgpu::BindGroupLayout) {
        (&self.shader, &self.layout)
    }
    pub(crate) fn mesh_bindings(&self) -> &wgpu::BindGroup {
        &self
            .bindings
            .as_ref()
            .expect("prepared World2d lighting")
            .bind_group
    }
    #[allow(clippy::too_many_arguments)]
    fn add_lamp(
        &mut self,
        id: u64,
        p: Vec3,
        zoom: f32,
        radius: f32,
        intensity: f32,
        color: [u8; 3],
        axis: Vec3,
        bands: u32,
        spot: [f32; 4],
    ) {
        if !p.is_finite() || !radius.is_finite() || !intensity.is_finite() {
            return;
        }
        let s = Vec3::new(zoom, zoom, 1.0);
        let center = (p * s + Vec3::splat(0.5)).floor() / s;
        let index = self.words.len() as u32;
        self.words.extend([
            center.extend(radius).to_array(),
            Vec3::from_array(color.map(decode))
                .extend(intensity)
                .to_array(),
            axis.extend(bands as f32).to_array(),
            spot,
        ]);
        self.lamps.push(Lamp {
            center,
            radius,
            index,
            id,
        });
    }
    pub fn prepare_grade(
        &mut self,
        gpu: &GpuContext,
        batcher: &SpriteBatcher,
        graded: bool,
        oblique: bool,
    ) {
        self.graded = graded;
        if graded {
            let (slot, compare, entries) = if oblique {
                (
                    &mut self.graded_oblique_pipelines,
                    wgpu::CompareFunction::LessEqual,
                    ["fs_graded_oblique_card", "fs_graded_oblique_palette"],
                )
            } else {
                (
                    &mut self.graded_pipelines,
                    wgpu::CompareFunction::Always,
                    ["fs_graded_sprite", "fs_graded_palette"],
                )
            };
            slot.get_or_insert_with(|| {
                let pipeline = |tex, entry| {
                    sprite_pipeline(
                        &gpu.device,
                        &self.shader,
                        [
                            batcher.camera_layout(),
                            tex,
                            &self.layout,
                            &self.mask_layout,
                        ],
                        entry,
                        compare,
                        true,
                        wgpu::StencilState::default(),
                    )
                };
                [
                    pipeline(batcher.texture_layout(), entries[0]),
                    pipeline(batcher.palette_layout(), entries[1]),
                ]
            });
        }
        // Lazily compile stencil-tested lit pipelines only for mask channels actually used.
        for b in &self.batches {
            if !b.stencil_mask.is_masked() {
                continue;
            }
            let indexed = b.palette.is_some();
            let channel = b.stencil_mask.clamped_channel();
            let key = (indexed, graded, oblique, channel);
            if self.masked_pipelines.contains_key(&key) {
                continue;
            }
            let (compare, entry) = match (oblique, graded, indexed) {
                (true, true, false) => (wgpu::CompareFunction::LessEqual, "fs_graded_oblique_card"),
                (true, true, true) => (
                    wgpu::CompareFunction::LessEqual,
                    "fs_graded_oblique_palette",
                ),
                (true, false, false) => (wgpu::CompareFunction::LessEqual, "fs_oblique_card"),
                (true, false, true) => (wgpu::CompareFunction::LessEqual, "fs_oblique_palette"),
                (false, true, false) => (wgpu::CompareFunction::Always, "fs_graded_sprite"),
                (false, true, true) => (wgpu::CompareFunction::Always, "fs_graded_palette"),
                (false, false, false) => (wgpu::CompareFunction::Always, "fs_lit"),
                (false, false, true) => (wgpu::CompareFunction::Always, "fs_lit_palette"),
            };
            let tex = if indexed {
                batcher.palette_layout()
            } else {
                batcher.texture_layout()
            };
            let pipeline = sprite_pipeline(
                &gpu.device,
                &self.shader,
                [
                    batcher.camera_layout(),
                    tex,
                    &self.layout,
                    &self.mask_layout,
                ],
                entry,
                compare,
                graded,
                mask_test_stencil(channel),
            );
            self.masked_pipelines.insert(key, pipeline);
        }
    }
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, batcher: &SpriteBatcher) -> u32 {
        self.draw_range(pass, batcher, 0..u32::MAX, false)
    }
    pub(crate) fn draw_range(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        batcher: &SpriteBatcher,
        slots: Range<u32>,
        oblique: bool,
    ) -> u32 {
        let Some(bindings) = &self.bindings else {
            return 0;
        };
        let mut draws = 0;
        for b in &self.batches {
            let start = slots.start.max(b.range.start);
            let end = slots.end.min(b.range.end);
            if start >= end {
                continue;
            }
            let Some(image) = batcher.bind_group(b.image, b.palette) else {
                continue;
            };
            let pipeline = if b.stencil_mask.is_masked() {
                let ch = b.stencil_mask.clamped_channel();
                let Some(p) =
                    self.masked_pipelines
                        .get(&(b.palette.is_some(), self.graded, oblique, ch))
                else {
                    continue;
                };
                let expected_ref = match b.stencil_mask.mode {
                    MaskInteraction::VisibleInsideMask => 1u32 << ch,
                    MaskInteraction::VisibleOutsideMask | MaskInteraction::None => 0,
                };
                pass.set_stencil_reference(expected_ref);
                p
            } else if oblique && self.graded {
                &self
                    .graded_oblique_pipelines
                    .as_ref()
                    .expect("prepared graded oblique pipelines")[usize::from(b.palette.is_some())]
            } else if oblique {
                &self
                    .oblique_pipelines
                    .as_ref()
                    .expect("prepared oblique receivers")[usize::from(b.palette.is_some())]
            } else if self.graded {
                &self
                    .graded_pipelines
                    .as_ref()
                    .expect("prepared graded sprite pipelines")[usize::from(b.palette.is_some())]
            } else if b.palette.is_some() {
                &self.palette
            } else {
                &self.rgba
            };
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, batcher.camera_bind_group(), &[]);
            pass.set_bind_group(1, image, &[]);
            pass.set_bind_group(2, &bindings.bind_group, &[]);
            pass.set_bind_group(
                3,
                b.mask
                    .and_then(|m| self.masks.get(&m))
                    .unwrap_or(&self.default_mask),
                &[],
            );
            let range =
                |stride: usize| u64::from(start) * stride as u64..u64::from(end) * stride as u64;
            pass.set_vertex_buffer(
                0,
                batcher
                    .instance_buffer()
                    .slice(range(size_of::<SpriteInstance>())),
            );
            pass.set_vertex_buffer(1, self.buffer.slice(range(size_of::<Instance>())));
            pass.draw(0..4, 0..end - start);
            draws += 1;
        }
        draws
    }
}

fn sprite_pipeline(
    d: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layouts: [&wgpu::BindGroupLayout; 4],
    entry: &str,
    compare: wgpu::CompareFunction,
    graded: bool,
    stencil: wgpu::StencilState,
) -> wgpu::RenderPipeline {
    let pipelines = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(entry),
        bind_group_layouts: &[
            Some(layouts[0]),
            Some(layouts[1]),
            Some(layouts[2]),
            Some(layouts[3]),
        ],
        immediate_size: 0,
    });
    let target = |format| {
        Some(wgpu::ColorTargetState {
            format,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        })
    };
    let targets = [
        target(SceneTarget::COLOR_FORMAT),
        target(wgpu::TextureFormat::R8Unorm),
    ];
    d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(entry),
        layout: Some(&pipelines),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_lit"),
            compilation_options: Default::default(),
            buffers: &[Some(SpriteInstance::layout()), Some(Instance::layout())],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: SceneTarget::DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(compare),
            stencil,
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets: &targets[..if graded { 2 } else { 1 }],
        }),
        multiview_mask: None,
        cache: None,
    })
}
