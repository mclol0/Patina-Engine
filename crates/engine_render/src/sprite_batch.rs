//! Sorted, texture-grouped, instanced sprite drawing into the [`SceneTarget`].

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use engine_assets::{AssetServer, ImageAsset};
use glam::{UVec2, Vec2};

use crate::extract::ExtractedSprite;
use crate::gpu::GpuContext;
use crate::instance::{SpriteInstance, pack_sprite_instance};
use crate::math::SceneView;
use crate::scene_target::SceneTarget;

/// A run of consecutive instances (in draw order) that share one texture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpriteBatch {
    /// Raw `AssetId` of the image.
    pub image: u64,
    /// Instance range inside the frame's instance buffer.
    pub instances: Range<u32>,
}

/// Counters from [`SpriteBatcher::prepare`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpritePrepareStats {
    /// Sprites handed to `prepare`.
    pub submitted: u32,
    /// Sprites packed into the instance buffer.
    pub drawn: u32,
    /// Sprites outside the view.
    pub culled: u32,
    /// Sprites skipped because their image is not loaded (or invalid).
    pub missing_image: u32,
    /// Texture batches (one draw call each).
    pub batches: u32,
}

#[derive(Debug)]
struct GpuImage {
    _texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    size: UVec2,
}

/// Uploads sprite images, sorts and packs sprites, and draws them as instanced quads.
///
/// Draw order is `(SpriteSortKey, image id, stable id)`; consecutive sprites with the same
/// image form one [`SpriteBatch`]. Every batch binds its own slice of the instance buffer, so
/// no base-instance support is needed (WebGL2).
#[derive(Debug)]
pub struct SpriteBatcher {
    pipeline: wgpu::RenderPipeline,
    texture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    camera_buffer: wgpu::Buffer,
    camera_bind_group: wgpu::BindGroup,
    instance_buffer: wgpu::Buffer,
    instance_capacity: usize,
    images: HashMap<u64, GpuImage>,
    rejected_images: HashSet<u64>,
    order: Vec<u32>,
    instances: Vec<SpriteInstance>,
    batches: Vec<SpriteBatch>,
}

const INITIAL_INSTANCE_CAPACITY: usize = 1024;

impl SpriteBatcher {
    /// Creates the sprite pipeline for [`SceneTarget::COLOR_FORMAT`] and
    /// [`SceneTarget::DEPTH_FORMAT`].
    pub fn new(gpu: &GpuContext) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sprite_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/sprite.wgsl").into()),
        });
        let camera_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sprite_camera_bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(64),
                },
                count: None,
            }],
        });
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sprite_texture_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sprite_pipeline_layout"),
            bind_group_layouts: &[Some(&camera_layout), Some(&texture_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sprite_pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(SpriteInstance::layout())],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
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
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: SceneTarget::COLOR_FORMAT,
                    // Straight alpha: rgb = src*a + dst*(1-a); a = src + dst*(1-src).
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sprite_nearest_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let camera_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sprite_camera_uniform"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sprite_camera_bg"),
            layout: &camera_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: camera_buffer.as_entire_binding(),
            }],
        });
        let instance_buffer = create_instance_buffer(device, INITIAL_INSTANCE_CAPACITY);
        Self {
            pipeline,
            texture_layout,
            sampler,
            camera_buffer,
            camera_bind_group,
            instance_buffer,
            instance_capacity: INITIAL_INSTANCE_CAPACITY,
            images: HashMap::new(),
            rejected_images: HashSet::new(),
            order: Vec::new(),
            instances: Vec::new(),
            batches: Vec::new(),
        }
    }

    /// Drops the cached GPU texture of `image` (re-uploaded on next use). Call on
    /// `AssetEvent::Modified` / `Unloaded`.
    pub fn invalidate_image(&mut self, image: u64) {
        self.images.remove(&image);
        self.rejected_images.remove(&image);
    }

    /// Number of images currently resident on the GPU.
    pub fn cached_image_count(&self) -> usize {
        self.images.len()
    }

    /// Batches built by the last `prepare`.
    pub fn batches(&self) -> &[SpriteBatch] {
        &self.batches
    }

    /// Instances built by the last `prepare`, in draw order.
    pub fn instances(&self) -> &[SpriteInstance] {
        &self.instances
    }

    /// Sorts, culls, packs and uploads `sprites` for `view`, uploading images on first use.
    pub fn prepare(
        &mut self,
        gpu: &GpuContext,
        view: &SceneView,
        sprites: &[ExtractedSprite],
        assets: &AssetServer,
    ) -> SpritePrepareStats {
        let mut stats = SpritePrepareStats {
            submitted: sprites.len() as u32,
            ..SpritePrepareStats::default()
        };
        gpu.queue.write_buffer(
            &self.camera_buffer,
            0,
            bytemuck::cast_slice(&view.view_proj().to_cols_array()),
        );

        sort_draw_order(sprites, &mut self.order);

        let (view_min, view_max) = view.world_bounds();
        self.instances.clear();
        self.batches.clear();
        let order = std::mem::take(&mut self.order);
        for &index in &order {
            let sprite = &sprites[index as usize];
            let image_id = sprite.image.id().raw();
            let Some(size) = self.ensure_image(gpu, sprite, assets) else {
                stats.missing_image += 1;
                continue;
            };
            let Some(instance) = pack_sprite_instance(sprite, size) else {
                stats.missing_image += 1;
                continue;
            };
            let (min, max) = instance.world_aabb();
            if !overlaps(min, max, view_min, view_max) {
                stats.culled += 1;
                continue;
            }
            let slot = self.instances.len() as u32;
            self.instances.push(instance);
            match self.batches.last_mut() {
                Some(batch) if batch.image == image_id => batch.instances.end = slot + 1,
                _ => self.batches.push(SpriteBatch {
                    image: image_id,
                    instances: slot..slot + 1,
                }),
            }
        }
        self.order = order;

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
        stats.drawn = self.instances.len() as u32;
        stats.batches = self.batches.len() as u32;
        stats
    }

    /// Records the prepared batches into `pass` (whose targets must be a [`SceneTarget`]).
    /// Returns the number of draw calls.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) -> u32 {
        if self.batches.is_empty() {
            return 0;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.camera_bind_group, &[]);
        let stride = std::mem::size_of::<SpriteInstance>() as u64;
        let mut draws = 0;
        for batch in &self.batches {
            let Some(image) = self.images.get(&batch.image) else {
                continue;
            };
            let start = u64::from(batch.instances.start) * stride;
            let end = u64::from(batch.instances.end) * stride;
            pass.set_bind_group(1, &image.bind_group, &[]);
            pass.set_vertex_buffer(0, self.instance_buffer.slice(start..end));
            pass.draw(0..4, 0..batch.instances.len() as u32);
            draws += 1;
        }
        draws
    }

    /// Returns the image size, uploading it first if needed; `None` while not loaded/invalid.
    fn ensure_image(
        &mut self,
        gpu: &GpuContext,
        sprite: &ExtractedSprite,
        assets: &AssetServer,
    ) -> Option<UVec2> {
        let id = sprite.image.id().raw();
        if let Some(image) = self.images.get(&id) {
            return Some(image.size);
        }
        if self.rejected_images.contains(&id) {
            return None;
        }
        let asset = assets.get(&sprite.image)?;
        match self.upload(gpu, asset) {
            Some(image) => {
                let size = image.size;
                self.images.insert(id, image);
                Some(size)
            }
            None => {
                self.rejected_images.insert(id);
                None
            }
        }
    }

    fn upload(&self, gpu: &GpuContext, asset: &ImageAsset) -> Option<GpuImage> {
        let max = gpu.max_texture_dimension();
        let expected = asset.width as usize * asset.height as usize * 4;
        if asset.width == 0 || asset.height == 0 || asset.width > max || asset.height > max {
            log::warn!(
                "engine_render: image {}x{} is empty or exceeds the {max}px texture limit",
                asset.width,
                asset.height
            );
            return None;
        }
        if asset.rgba8.len() != expected {
            log::warn!(
                "engine_render: image has {} bytes, expected {expected}",
                asset.rgba8.len()
            );
            return None;
        }
        let size = wgpu::Extent3d {
            width: asset.width,
            height: asset.height,
            depth_or_array_layers: 1,
        };
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sprite_image"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &asset.rgba8,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(asset.width * 4),
                rows_per_image: Some(asset.height),
            },
            size,
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sprite_image_bg"),
            layout: &self.texture_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        Some(GpuImage {
            _texture: texture,
            bind_group,
            size: UVec2::new(asset.width, asset.height),
        })
    }
}

/// Fills `order` with indices into `sprites` in draw order: `(sort_key, image id, stable id)`,
/// with a stable sort so fully identical entries keep extraction order.
fn sort_draw_order(sprites: &[ExtractedSprite], order: &mut Vec<u32>) {
    order.clear();
    order.extend(0..sprites.len() as u32);
    order.sort_by(|&a, &b| {
        let (a, b) = (&sprites[a as usize], &sprites[b as usize]);
        a.sort_key
            .cmp(&b.sort_key)
            .then_with(|| a.image.id().raw().cmp(&b.image.id().raw()))
            .then_with(|| a.stable_id.cmp(&b.stable_id))
    });
}

fn overlaps(a_min: Vec2, a_max: Vec2, b_min: Vec2, b_max: Vec2) -> bool {
    a_min.x < b_max.x && a_max.x > b_min.x && a_min.y < b_max.y && a_max.y > b_min.y
}

fn create_instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sprite_instances"),
        size: (capacity.max(1) * std::mem::size_of::<SpriteInstance>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::SpriteSortKey;
    use engine_assets::Handle;
    use engine_core::Color;
    use glam::{Mat2, Vec3};

    fn sprite(image: &Handle<ImageAsset>, layer: i16, y: f32, stable_id: u64) -> ExtractedSprite {
        ExtractedSprite {
            image: image.clone(),
            source_rect: None,
            flip_x: false,
            flip_y: false,
            tint: Color::WHITE,
            pivot: Vec2::ZERO,
            translation: Vec3::new(0.0, y, 0.0),
            linear: Mat2::IDENTITY,
            sort_key: SpriteSortKey::from_parts(layer, 0.0, y, 0),
            stable_id,
        }
    }

    #[test]
    fn draw_order_sorts_by_key_then_texture_then_stable_id() {
        let mut server = AssetServer::new("assets");
        let a = server.insert(ImageAsset::solid(1, 1, [255; 4]));
        let b = server.insert(ImageAsset::solid(1, 1, [255; 4]));
        let sprites = vec![
            sprite(&b, 0, 5.0, 1),  // 0
            sprite(&a, 1, -9.0, 2), // 1: higher layer wins over y
            sprite(&a, 0, 5.0, 9),  // 2: same key as 0, texture a < b
            sprite(&a, 0, 5.0, 3),  // 3: same key and texture as 2, lower stable id
            sprite(&b, 0, -2.0, 4), // 4: smallest y in layer 0
        ];
        let mut order = Vec::new();
        sort_draw_order(&sprites, &mut order);
        assert_eq!(order, vec![4, 3, 2, 0, 1]);
    }
}
