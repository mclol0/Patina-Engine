//! Sorted, texture-grouped, instanced sprite drawing into the [`SceneTarget`].

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use engine_assets::{AssetServer, Handle, ImageAsset, PaletteAsset};
use glam::{UVec2, Vec2};

use crate::extract::ExtractedSprite;
use crate::gpu::GpuContext;
use crate::instance::{SpriteInstance, pack_sprite_instance_for_zoom};
use crate::math::SceneView;
use crate::palette::index_texels;
use crate::scene_target::SceneTarget;

/// A run of consecutive instances (in draw order) that share one texture binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpriteBatch {
    /// Raw `AssetId` of the image (the index image for palette batches).
    pub image: u64,
    /// Raw `AssetId` of the palette strip for indexed batches, `None` for plain RGBA.
    pub palette: Option<u64>,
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
    #[cfg(feature = "glyph-atlas")]
    msdf: bool,
    _texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    size: UVec2,
}

#[derive(Debug)]
#[allow(dead_code)]
pub(crate) struct GpuTexture {
    pub(crate) texture: wgpu::Texture,
    pub(crate) view: wgpu::TextureView,
    pub(crate) size: UVec2,
}

/// Uploads sprite images, sorts and packs sprites, and draws them as instanced quads.
///
/// Draw order is `(SpriteSortKey, image id, palette id, stable id)`; consecutive sprites with
/// the same image (and palette strip, for indexed sprites) form one [`SpriteBatch`]. Every
/// batch binds its own slice of the instance buffer, so no base-instance support is needed
/// (WebGL2).
///
/// Indexed sprites ([`SpritePalette`](crate::SpritePalette)) use a second pipeline whose
/// fragment shader reads the slot from an `R8Unorm` index texture and looks the colour up in
/// the palette strip; the palette row is per instance.
#[derive(Debug)]
pub struct SpriteBatcher {
    pipeline: wgpu::RenderPipeline,
    palette_pipeline: wgpu::RenderPipeline,
    #[cfg(feature = "glyph-atlas")]
    glyph_pipeline: wgpu::RenderPipeline,
    #[cfg(feature = "glyph-atlas")]
    glyph_sampler: wgpu::Sampler,
    camera_layout: wgpu::BindGroupLayout,
    texture_layout: wgpu::BindGroupLayout,
    palette_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    camera_buffer: wgpu::Buffer,
    camera_bind_group: wgpu::BindGroup,
    instance_buffer: wgpu::Buffer,
    instance_capacity: usize,
    images: HashMap<u64, GpuImage>,
    rejected_images: HashSet<u64>,
    #[cfg(feature = "materials")]
    source_keys: HashMap<u64, (u64, Option<u64>)>,
    index_images: HashMap<u64, GpuTexture>,
    rejected_index_images: HashSet<u64>,
    palettes: HashMap<u64, GpuTexture>,
    rejected_palettes: HashSet<u64>,
    palette_bind_groups: HashMap<(u64, u64), wgpu::BindGroup>,
    order: Vec<u32>,
    visible: Vec<u32>,
    instances: Vec<SpriteInstance>,
    batches: Vec<SpriteBatch>,
    split_batch: usize,
}

#[cfg(feature = "glyph-atlas")]
pub(crate) const SPRITE_SHADER: &str = concat!(
    include_str!("shaders/sprite.wgsl"),
    "\n",
    include_str!("shaders/glyph_msdf.wgsl")
);
#[cfg(not(feature = "glyph-atlas"))]
const SPRITE_SHADER: &str = include_str!("shaders/sprite.wgsl");

const INITIAL_INSTANCE_CAPACITY: usize = 1024;

impl SpriteBatcher {
    /// Creates the sprite pipeline for [`SceneTarget::COLOR_FORMAT`] and
    /// [`SceneTarget::DEPTH_FORMAT`].
    pub fn new(gpu: &GpuContext) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sprite_shader"),
            source: wgpu::ShaderSource::Wgsl(SPRITE_SHADER.into()),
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
        let texture_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let sampler_entry = wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sprite_texture_bgl"),
            entries: &[texture_entry(0), sampler_entry],
        });
        // Index texture (R8Unorm) + sampler + palette strip (Rgba8Unorm, read with textureLoad).
        let palette_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sprite_palette_bgl"),
            entries: &[texture_entry(0), sampler_entry, texture_entry(2)],
        });
        let pipeline = create_sprite_pipeline(
            device,
            &shader,
            [&camera_layout, &texture_layout],
            "fs_main",
            "sprite_pipeline",
        );
        let palette_pipeline = create_sprite_pipeline(
            device,
            &shader,
            [&camera_layout, &palette_layout],
            "fs_palette",
            "sprite_palette_pipeline",
        );
        #[cfg(feature = "glyph-atlas")]
        let glyph_pipeline = create_sprite_pipeline(
            device,
            &shader,
            [&camera_layout, &texture_layout],
            "fs_msdf",
            "glyph_msdf_pipeline",
        );
        #[cfg(feature = "glyph-atlas")]
        let glyph_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("glyph_linear_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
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
            palette_pipeline,
            #[cfg(feature = "glyph-atlas")]
            glyph_pipeline,
            #[cfg(feature = "glyph-atlas")]
            glyph_sampler,
            camera_layout,
            texture_layout,
            palette_layout,
            sampler,
            camera_buffer,
            camera_bind_group,
            instance_buffer,
            instance_capacity: INITIAL_INSTANCE_CAPACITY,
            images: HashMap::new(),
            rejected_images: HashSet::new(),
            #[cfg(feature = "materials")]
            source_keys: HashMap::new(),
            index_images: HashMap::new(),
            rejected_index_images: HashSet::new(),
            palettes: HashMap::new(),
            rejected_palettes: HashSet::new(),
            palette_bind_groups: HashMap::new(),
            order: Vec::new(),
            visible: Vec::new(),
            instances: Vec::new(),
            batches: Vec::new(),
            split_batch: 0,
        }
    }

    /// Drops the cached GPU textures of `image` (RGBA and index uploads; re-uploaded on next
    /// use). Call on `AssetEvent::Modified` / `Unloaded`.
    pub fn invalidate_image(&mut self, image: u64) {
        self.images.remove(&image);
        #[cfg(feature = "materials")]
        self.source_keys.remove(&image);
        self.rejected_images.remove(&image);
        self.index_images.remove(&image);
        self.rejected_index_images.remove(&image);
        self.palette_bind_groups.retain(|(i, _), _| *i != image);
    }

    /// Drops the cached GPU texture of palette strip `palette`. Call on
    /// `AssetEvent<PaletteAsset>::Modified` / `Unloaded` (CPU palette cycling rewrites rows).
    pub fn invalidate_palette(&mut self, palette: u64) {
        self.palettes.remove(&palette);
        self.rejected_palettes.remove(&palette);
        self.palette_bind_groups.retain(|(_, p), _| *p != palette);
    }

    /// Number of images currently resident on the GPU (RGBA and index uploads).
    pub fn cached_image_count(&self) -> usize {
        self.images.len() + self.index_images.len()
    }

    /// Number of palette strips currently resident on the GPU.
    pub fn cached_palette_count(&self) -> usize {
        self.palettes.len()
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
        self.prepare_split(gpu, view, sprites, assets, None)
    }

    /// Like [`Self::prepare`], and never merges a batch across the first drawn sprite whose layer
    /// is `>= split_layer`.
    pub fn prepare_split(
        &mut self,
        gpu: &GpuContext,
        view: &SceneView,
        sprites: &[ExtractedSprite],
        assets: &AssetServer,
        split_layer: Option<i16>,
    ) -> SpritePrepareStats {
        self.prepare_frame(gpu, view, sprites, assets, split_layer, false)
    }
    pub(crate) fn visible_indices(&self) -> &[u32] {
        &self.visible
    }
    pub(crate) fn instance_buffer(&self) -> &wgpu::Buffer {
        &self.instance_buffer
    }
    pub(crate) fn prepare_frame(
        &mut self,
        gpu: &GpuContext,
        view: &SceneView,
        sprites: &[ExtractedSprite],
        assets: &AssetServer,
        split_layer: Option<i16>,
        keep_visible: bool,
    ) -> SpritePrepareStats {
        self.visible.clear();
        let mut stats = SpritePrepareStats {
            submitted: sprites.len() as u32,
            ..SpritePrepareStats::default()
        };
        gpu.queue.write_buffer(
            &self.camera_buffer,
            0,
            bytemuck::cast_slice(&view.view_proj().to_cols_array()),
        );

        #[cfg(feature = "materials")]
        sort_by_binding(sprites, &mut self.order, |s| {
            self.source_keys
                .get(&s.image.id().raw())
                .copied()
                .unwrap_or_else(|| original_binding(s))
        });
        #[cfg(not(feature = "materials"))]
        sort_draw_order(sprites, &mut self.order);

        let (view_min, view_max) = view.world_bounds();
        self.instances.clear();
        self.batches.clear();
        let mut split = None;
        let order = std::mem::take(&mut self.order);
        for &index in &order {
            let sprite = &sprites[index as usize];
            let image_id = sprite.image.id().raw();
            let palette_id = sprite.palette.as_ref().map(|p| p.palette.id().raw());
            let size = match &sprite.palette {
                None => self.ensure_plain_image(gpu, &sprite.image, assets),
                Some(palette) => self.ensure_indexed(gpu, &sprite.image, &palette.palette, assets),
            };
            let Some(size) = size else {
                stats.missing_image += 1;
                continue;
            };
            let Some(instance) = pack_sprite_instance_for_zoom(sprite, size, view.zoom) else {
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
            if keep_visible {
                self.visible.push(index);
            }
            append_batched(
                &mut self.batches,
                &mut split,
                split_layer,
                sprite.sort_key.layer(),
                image_id,
                palette_id,
                slot,
            );
        }
        self.order = order;
        self.split_batch = split.unwrap_or(self.batches.len());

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
        self.draw_batches(pass, 0..self.batches.len())
    }

    /// Records `range` of the prepared batches (clamped). The first batch always rebinds the
    /// pipeline and camera group 0, so this is safe right after a foreign draw (the shadow resolve).
    pub fn draw_batches(&self, pass: &mut wgpu::RenderPass<'_>, range: Range<usize>) -> u32 {
        self.draw_ranges(pass, range, 0..u32::MAX)
    }

    pub(crate) fn draw_slots(&self, pass: &mut wgpu::RenderPass<'_>, slots: Range<u32>) -> u32 {
        self.draw_ranges(pass, 0..self.batches.len(), slots)
    }

    fn draw_ranges(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        range: Range<usize>,
        slots: Range<u32>,
    ) -> u32 {
        let len = self.batches.len();
        let stride = std::mem::size_of::<SpriteInstance>() as u64;
        let mut draws = 0;
        let mut bound_pipeline = None;
        for batch in &self.batches[range.start.min(len)..range.end.min(len)] {
            let start = batch.instances.start.max(slots.start);
            let end = batch.instances.end.min(slots.end);
            if start >= end {
                continue;
            }
            let Some(bind_group) = self.bind_group(batch.image, batch.palette) else {
                continue;
            };
            let indexed = batch.palette.is_some();
            #[cfg(feature = "glyph-atlas")]
            let msdf = !indexed && self.images.get(&batch.image).is_some_and(|g| g.msdf);
            #[cfg(not(feature = "glyph-atlas"))]
            let msdf = false;
            if bound_pipeline != Some((indexed, msdf)) {
                pass.set_pipeline(if indexed {
                    &self.palette_pipeline
                } else {
                    #[cfg(feature = "glyph-atlas")]
                    if msdf {
                        &self.glyph_pipeline
                    } else {
                        &self.pipeline
                    }
                    #[cfg(not(feature = "glyph-atlas"))]
                    &self.pipeline
                });
                pass.set_bind_group(0, &self.camera_bind_group, &[]);
                bound_pipeline = Some((indexed, msdf));
            }
            let bytes = u64::from(start) * stride..u64::from(end) * stride;
            pass.set_bind_group(1, bind_group, &[]);
            pass.set_vertex_buffer(0, self.instance_buffer.slice(bytes));
            pass.draw(0..4, 0..end - start);
            draws += 1;
        }
        draws
    }

    /// First batch whose layer is at or above the split layer passed to [`Self::prepare_split`].
    pub fn split_batch(&self) -> usize {
        self.split_batch.min(self.batches.len())
    }

    pub(crate) fn camera_layout(&self) -> &wgpu::BindGroupLayout {
        &self.camera_layout
    }

    pub(crate) fn texture_layout(&self) -> &wgpu::BindGroupLayout {
        &self.texture_layout
    }

    pub(crate) fn palette_layout(&self) -> &wgpu::BindGroupLayout {
        &self.palette_layout
    }

    pub(crate) fn camera_bind_group(&self) -> &wgpu::BindGroup {
        &self.camera_bind_group
    }

    pub(crate) fn bind_group(&self, image: u64, palette: Option<u64>) -> Option<&wgpu::BindGroup> {
        match palette {
            None => self.images.get(&image).map(|i| &i.bind_group),
            Some(p) => self.palette_bind_groups.get(&(image, p)),
        }
    }

    /// Uploaded size; present for every submitted sprite even when culled (ensure precedes cull).
    pub(crate) fn resident_size(&self, image: u64, palette: Option<u64>) -> Option<UVec2> {
        match palette {
            None => self.images.get(&image).map(|i| i.size),
            Some(p) => self
                .palette_bind_groups
                .contains_key(&(image, p))
                .then(|| self.index_images.get(&image).map(|t| t.size))
                .flatten(),
        }
    }

    /// Returns the image size, uploading it first if needed; `None` while not loaded/invalid.
    pub(crate) fn ensure_plain_image(
        &mut self,
        gpu: &GpuContext,
        image: &Handle<ImageAsset>,
        assets: &AssetServer,
    ) -> Option<UVec2> {
        let id = image.id().raw();
        if let Some(image) = self.images.get(&id) {
            return Some(image.size);
        }
        if self.rejected_images.contains(&id) {
            return None;
        }
        let asset = assets.get(image)?;
        #[cfg(feature = "glyph-atlas")]
        let kind = assets.glyph_page_kind(image);
        match self.upload(
            gpu,
            asset,
            #[cfg(feature = "glyph-atlas")]
            kind,
        ) {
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

    #[cfg(feature = "materials")]
    pub(crate) fn surface_inputs(
        &mut self,
        gpu: &GpuContext,
        assets: &AssetServer,
        s: &ExtractedSprite,
    ) -> Option<(wgpu::TextureView, wgpu::TextureView)> {
        let image = s.image.id().raw();
        if let Some(p) = &s.palette {
            self.ensure_indexed(gpu, &s.image, &p.palette, assets)?;
            Some((
                self.index_images[&image].view.clone(),
                self.palettes[&p.palette.id().raw()].view.clone(),
            ))
        } else {
            self.ensure_plain_image(gpu, &s.image, assets)?;
            let view = self.images[&image]
                ._texture
                .create_view(&Default::default());
            Some((view.clone(), view))
        }
    }
    #[cfg(feature = "materials")]
    pub(crate) fn surface_page(
        &mut self,
        gpu: &GpuContext,
        h: &Handle<ImageAsset>,
        size: UVec2,
        sort: (u64, Option<u64>),
    ) -> wgpu::TextureView {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("material albedo atlas"),
            size: wgpu::Extent3d {
                width: size.x,
                height: size.y,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("material albedo"),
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
        self.images.insert(
            h.id().raw(),
            GpuImage {
                _texture: texture,
                bind_group,
                size,
                #[cfg(feature = "glyph-atlas")]
                msdf: false,
            },
        );
        self.source_keys.insert(h.id().raw(), sort);
        view
    }
    fn upload(
        &self,
        gpu: &GpuContext,
        asset: &ImageAsset,
        #[cfg(feature = "glyph-atlas")] kind: Option<engine_assets::GlyphImageKind>,
    ) -> Option<GpuImage> {
        let uploaded = upload_texture(
            gpu,
            "sprite_image",
            UVec2::new(asset.width, asset.height),
            wgpu::TextureFormat::Rgba8Unorm,
            &asset.rgba8,
        )?;
        #[cfg(feature = "glyph-atlas")]
        let sampler = if kind.is_some() {
            &self.glyph_sampler
        } else {
            &self.sampler
        };
        #[cfg(not(feature = "glyph-atlas"))]
        let sampler = &self.sampler;
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sprite_image_bg"),
            layout: &self.texture_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&uploaded.view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });
        Some(GpuImage {
            #[cfg(feature = "glyph-atlas")]
            msdf: kind == Some(engine_assets::GlyphImageKind::Msdf),
            _texture: uploaded.texture,
            bind_group,
            size: uploaded.size,
        })
    }

    /// Uploads the index image of an indexed sprite (its red channel, as `R8Unorm`) and its
    /// palette strip, and builds their bind group. Returns the index image size; `None` while
    /// either asset is not loaded (or invalid).
    fn ensure_indexed(
        &mut self,
        gpu: &GpuContext,
        image: &Handle<ImageAsset>,
        palette: &Handle<PaletteAsset>,
        assets: &AssetServer,
    ) -> Option<UVec2> {
        let image_id = image.id().raw();
        let palette_id = palette.id().raw();
        if !self.index_images.contains_key(&image_id) {
            if self.rejected_index_images.contains(&image_id) {
                return None;
            }
            let asset = assets.get(image)?;
            let uploaded = index_texels(asset).and_then(|texels| {
                upload_texture(
                    gpu,
                    "sprite_index_image",
                    UVec2::new(asset.width, asset.height),
                    wgpu::TextureFormat::R8Unorm,
                    &texels,
                )
            });
            let Some(uploaded) = uploaded else {
                self.rejected_index_images.insert(image_id);
                return None;
            };
            self.index_images.insert(image_id, uploaded);
        }
        if !self.palettes.contains_key(&palette_id) {
            if self.rejected_palettes.contains(&palette_id) {
                return None;
            }
            let asset = assets.get(palette)?;
            let uploaded = upload_texture(
                gpu,
                "sprite_palette",
                UVec2::new(asset.colors_per_row, asset.row_count),
                wgpu::TextureFormat::Rgba8Unorm,
                &asset.rgba8,
            );
            let Some(uploaded) = uploaded else {
                self.rejected_palettes.insert(palette_id);
                return None;
            };
            self.palettes.insert(palette_id, uploaded);
        }
        let index = self.index_images.get(&image_id)?;
        if !self
            .palette_bind_groups
            .contains_key(&(image_id, palette_id))
        {
            let strip = self.palettes.get(&palette_id)?;
            let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("sprite_palette_bg"),
                layout: &self.palette_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&index.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&strip.view),
                    },
                ],
            });
            self.palette_bind_groups
                .insert((image_id, palette_id), bind_group);
        }
        Some(index.size)
    }
}

/// Creates a sampled 2D texture of `format` (`Rgba8Unorm` or `R8Unorm`) and uploads `texels`.
/// `None` (with a warning) for empty, oversized or mis-sized data.
pub(crate) fn upload_texture(
    gpu: &GpuContext,
    label: &str,
    size: UVec2,
    format: wgpu::TextureFormat,
    texels: &[u8],
) -> Option<GpuTexture> {
    let max = gpu.max_texture_dimension();
    let bytes_per_texel = format.block_copy_size(None).unwrap_or(4);

    if size.x == 0 || size.y == 0 || size.x > max || size.y > max {
        log::warn!(
            "engine_render: {label} {}x{} is empty or exceeds the {max}px texture limit",
            size.x,
            size.y
        );
        return None;
    }
    let expected = u64::from(size.x)
        .checked_mul(u64::from(size.y))?
        .checked_mul(u64::from(bytes_per_texel))?;
    if u64::try_from(texels.len()).ok() != Some(expected) {
        log::warn!(
            "engine_render: {label} has {} bytes, expected {expected}",
            texels.len()
        );
        return None;
    }
    let extent = wgpu::Extent3d {
        width: size.x,
        height: size.y,
        depth_or_array_layers: 1,
    };
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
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
        texels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size.x * bytes_per_texel),
            rows_per_image: Some(size.y),
        },
        extent,
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    Some(GpuTexture {
        texture,
        view,
        size,
    })
}

fn create_sprite_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    [camera_layout, texture_layout]: [&wgpu::BindGroupLayout; 2],
    fragment_entry: &str,
    label: &str,
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(camera_layout), Some(texture_layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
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
            module: shader,
            entry_point: Some(fragment_entry),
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
    })
}

/// Fills `order` with indices into `sprites` in draw order:
/// `(sort_key, image id, palette id, stable id)` (plain RGBA before indexed for the same
/// image), with a stable sort so fully identical entries keep extraction order.
fn original_binding(s: &ExtractedSprite) -> (u64, Option<u64>) {
    (
        s.image.id().raw(),
        s.palette.as_ref().map(|p| p.palette.id().raw()),
    )
}
#[cfg(any(test, not(feature = "materials")))]
fn sort_draw_order(sprites: &[ExtractedSprite], order: &mut Vec<u32>) {
    sort_by_binding(sprites, order, original_binding);
}
fn sort_by_binding(
    sprites: &[ExtractedSprite],
    order: &mut Vec<u32>,
    binding: impl Fn(&ExtractedSprite) -> (u64, Option<u64>),
) {
    order.clear();
    order.extend(0..sprites.len() as u32);
    order.sort_by(|&a, &b| {
        let (a, b) = (&sprites[a as usize], &sprites[b as usize]);
        a.sort_key
            .cmp(&b.sort_key)
            .then_with(|| binding(a).cmp(&binding(b)))
            .then_with(|| a.stable_id.cmp(&b.stable_id))
    });
}

/// Extends the last batch with `slot` when it shares the binding, unless `slot` is the first
/// instance at or above `split_layer`; that one opens a new batch whose index goes to `split`.
fn append_batched(
    batches: &mut Vec<SpriteBatch>,
    split: &mut Option<usize>,
    split_layer: Option<i16>,
    layer: i16,
    image: u64,
    palette: Option<u64>,
    slot: u32,
) {
    let opens = split.is_none() && split_layer.is_some_and(|l| layer >= l);
    if opens {
        *split = Some(batches.len());
    }
    match batches.last_mut() {
        Some(b) if !opens && b.image == image && b.palette == palette => b.instances.end = slot + 1,
        _ => batches.push(SpriteBatch {
            image,
            palette,
            instances: slot..slot + 1,
        }),
    }
}

pub(crate) fn overlaps(a_min: Vec2, a_max: Vec2, b_min: Vec2, b_max: Vec2) -> bool {
    a_min.x < b_max.x && a_max.x > b_min.x && a_min.y < b_max.y && a_max.y > b_min.y
}

pub(crate) fn create_instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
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
            palette: None,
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

    #[test]
    fn indexed_sprites_sort_after_plain_ones_of_the_same_image() {
        let mut server = AssetServer::new("assets");
        let a = server.insert(ImageAsset::solid(1, 1, [255; 4]));
        let strip = server.insert(PaletteAsset {
            colors_per_row: 1,
            row_count: 2,
            rgba8: vec![255; 8],
        });
        let mut indexed_row1 = sprite(&a, 0, 5.0, 1);
        indexed_row1.palette = Some(crate::SpritePalette::new(strip.clone(), 1));
        let mut indexed_row0 = sprite(&a, 0, 5.0, 2);
        indexed_row0.palette = Some(crate::SpritePalette::new(strip, 0));
        let plain = sprite(&a, 0, 5.0, 3);
        let sprites = vec![indexed_row1, plain, indexed_row0];
        let mut order = Vec::new();
        sort_draw_order(&sprites, &mut order);
        // Plain first; both indexed sprites are adjacent (one batch, rows differ per instance).
        assert_eq!(order, vec![1, 0, 2]);
    }

    #[test]
    fn append_batched_without_split_matches_old_merging() {
        let mut batches = Vec::new();
        let mut split = None;
        for (slot, (layer, img, pal)) in [
            (-10, 1u64, None),
            (-10, 1, None),
            (0, 1, None),
            (0, 1, Some(9)),
            (0, 1, Some(9)),
            (10, 2, None),
        ]
        .into_iter()
        .enumerate()
        {
            append_batched(&mut batches, &mut split, None, layer, img, pal, slot as u32);
        }
        assert_eq!(split, None);
        assert_eq!(
            batches,
            vec![
                SpriteBatch {
                    image: 1,
                    palette: None,
                    instances: 0..3,
                },
                SpriteBatch {
                    image: 1,
                    palette: Some(9),
                    instances: 3..5,
                },
                SpriteBatch {
                    image: 2,
                    palette: None,
                    instances: 5..6,
                },
            ]
        );
    }

    #[test]
    fn append_batched_never_merges_across_the_split() {
        let mut batches = Vec::new();
        let mut split = None;
        append_batched(&mut batches, &mut split, Some(0), -10, 1, None, 0);
        append_batched(&mut batches, &mut split, Some(0), -5, 1, None, 1);
        append_batched(&mut batches, &mut split, Some(0), 0, 1, None, 2);
        append_batched(&mut batches, &mut split, Some(0), 10, 1, None, 3);
        assert_eq!(split, Some(1));
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].instances, 0..2);
        assert_eq!(batches[1].instances, 2..4);

        let mut below_only = Vec::new();
        let mut split_none = None;
        append_batched(&mut below_only, &mut split_none, Some(0), -10, 1, None, 0);
        append_batched(&mut below_only, &mut split_none, Some(0), -1, 1, None, 1);
        assert_eq!(split_none, None);
        assert_eq!(below_only.len(), 1);
    }
}
