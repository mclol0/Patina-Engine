//! GPU geometry, material UBO, and sRGB/linear texture upload cache for 3D rendering
//! (`ADR-0010` §3.1 & §5.2).

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use engine_assets::{AssetEvent, AssetServer, Handle, ImageAsset};
use engine_core::{EventReader, Resources};
use engine_mesh::{
    Aabb3d, AlphaMode3d, IndexBuffer3d, MaterialUniform3d, MeshAsset, StandardMaterial3d,
    linear_channel_to_srgb, srgb_channel_to_linear,
};

use crate::gpu::GpuContext;

/// One uploaded GPU submesh range with `base_vertex` pre-baked to `0` so every WebGL2
/// `gl.drawElementsInstanced` call executes with `base_vertex == 0` and `first_instance == 0`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GpuSubMesh3d {
    pub first_index: u32,
    pub index_count: u32,
    pub material_slot: usize,
    pub local_aabb: Aabb3d,
}

/// Uploaded GPU vertex + index buffers for a validated [`MeshAsset`].
#[derive(Debug)]
pub(crate) struct GpuMesh3d {
    pub vertex_buffer: wgpu::Buffer,
    pub index_buffer: wgpu::Buffer,
    pub index_format: wgpu::IndexFormat,
    pub submeshes: Vec<GpuSubMesh3d>,
}

#[derive(Debug)]
struct GpuTex3d {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
}

/// Uploaded GPU material bind group (`@group(1)`) and rasterizer flags.
#[derive(Debug)]
pub(crate) struct GpuMaterial3d {
    pub uniform_buffer: wgpu::Buffer,
    pub uniform: MaterialUniform3d,
    pub tex_ids: [Option<u64>; 5],
    pub bind_group: wgpu::BindGroup,
    pub alpha_mode: AlphaMode3d,
    pub double_sided: bool,
}

/// Manages lazy GPU uploads and invalidation for [`MeshAsset`], [`StandardMaterial3d`], and 3D
/// `Rgba8UnormSrgb` / linear `Rgba8Unorm` textures.
pub struct Mesh3dGpuCache {
    material_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    white_srgb: GpuTex3d,
    white_linear: GpuTex3d,
    flat_normal: GpuTex3d,
    default_material: GpuMaterial3d,
    meshes: HashMap<u64, GpuMesh3d>,
    rejected_meshes: HashSet<u64>,
    materials: HashMap<u64, GpuMaterial3d>,
    srgb_textures: HashMap<u64, GpuTex3d>,
    linear_textures: HashMap<u64, GpuTex3d>,
    rejected_images: HashSet<u64>,
    mesh_reader: EventReader<AssetEvent<MeshAsset>>,
    material_reader: EventReader<AssetEvent<StandardMaterial3d>>,
}

impl std::fmt::Debug for Mesh3dGpuCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mesh3dGpuCache")
            .field("meshes", &self.meshes.len())
            .field("materials", &self.materials.len())
            .field("srgb_textures", &self.srgb_textures.len())
            .field("linear_textures", &self.linear_textures.len())
            .finish_non_exhaustive()
    }
}

impl Mesh3dGpuCache {
    /// Creates the `@group(1)` bind-group layout, trilinear repeat sampler, 1×1 fallback textures,
    /// and default white PBR material.
    pub fn new(gpu: &GpuContext) -> Self {
        let tex_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let material_layout =
            gpu.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("mesh3d_material_bgl"),
                    entries: &[
                        wgpu::BindGroupLayoutEntry {
                            binding: 0,
                            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: std::num::NonZeroU64::new(std::mem::size_of::<
                                    MaterialUniform3d,
                                >(
                                )
                                    as u64),
                            },
                            count: None,
                        },
                        tex_entry(1),
                        tex_entry(2),
                        tex_entry(3),
                        tex_entry(4),
                        tex_entry(5),
                        wgpu::BindGroupLayoutEntry {
                            binding: 6,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                            count: None,
                        },
                    ],
                });

        let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("mesh3d_trilinear_repeat_sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });

        let white_srgb = upload_1x1_texture(
            gpu,
            "mesh3d_fallback_white_srgb",
            [255, 255, 255, 255],
            wgpu::TextureFormat::Rgba8UnormSrgb,
        );
        let white_linear = upload_1x1_texture(
            gpu,
            "mesh3d_fallback_white_linear",
            [255, 255, 255, 255],
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let flat_normal = upload_1x1_texture(
            gpu,
            "mesh3d_fallback_flat_normal",
            [128, 128, 255, 255],
            wgpu::TextureFormat::Rgba8Unorm,
        );

        let default_mat_asset = StandardMaterial3d::default();
        let default_material = build_gpu_material(
            gpu,
            &material_layout,
            &sampler,
            &default_mat_asset,
            [
                &white_srgb.view,
                &white_linear.view,
                &flat_normal.view,
                &white_linear.view,
                &white_srgb.view,
            ],
            [None; 5],
        );

        Self {
            material_layout,
            sampler,
            white_srgb,
            white_linear,
            flat_normal,
            default_material,
            meshes: HashMap::new(),
            rejected_meshes: HashSet::new(),
            materials: HashMap::new(),
            srgb_textures: HashMap::new(),
            linear_textures: HashMap::new(),
            rejected_images: HashSet::new(),
            mesh_reader: EventReader::default(),
            material_reader: EventReader::default(),
        }
    }

    pub(crate) fn material_layout(&self) -> &wgpu::BindGroupLayout {
        &self.material_layout
    }

    /// Consumes [`MeshAsset`] and [`StandardMaterial3d`] asset lifecycle events.
    pub fn handle_events(&mut self, res: &Resources) {
        if let Some(events) = res.events::<AssetEvent<MeshAsset>>() {
            for event in self.mesh_reader.read(events) {
                match event {
                    AssetEvent::Loaded(h) | AssetEvent::Modified(h) => {
                        let raw = h.id().raw();
                        self.meshes.remove(&raw);
                        self.rejected_meshes.remove(&raw);
                    }
                    AssetEvent::Unloaded(id) => {
                        let raw = id.raw();
                        self.meshes.remove(&raw);
                        self.rejected_meshes.remove(&raw);
                    }
                    AssetEvent::Failed { .. } => {}
                }
            }
        }
        if let Some(events) = res.events::<AssetEvent<StandardMaterial3d>>() {
            for event in self.material_reader.read(events) {
                match event {
                    AssetEvent::Loaded(h) | AssetEvent::Modified(h) => {
                        self.materials.remove(&h.id().raw());
                    }
                    AssetEvent::Unloaded(id) => {
                        self.materials.remove(&id.raw());
                    }
                    AssetEvent::Failed { .. } => {}
                }
            }
        }
    }

    /// Evicts a cached [`MeshAsset`] by raw id.
    pub fn invalidate_mesh(&mut self, mesh_id: u64) {
        self.meshes.remove(&mesh_id);
        self.rejected_meshes.remove(&mesh_id);
    }

    /// Evicts a cached [`ImageAsset`] (both sRGB and linear views) and any material bind groups
    /// referencing it.
    pub fn invalidate_image(&mut self, image_id: u64) {
        self.srgb_textures.remove(&image_id);
        self.linear_textures.remove(&image_id);
        self.rejected_images.remove(&image_id);
        self.materials
            .retain(|_, mat| !mat.tex_ids.contains(&Some(image_id)));
    }

    pub(crate) fn ensure_mesh(
        &mut self,
        gpu: &GpuContext,
        handle: &Handle<MeshAsset>,
        assets: &AssetServer,
    ) -> Option<&GpuMesh3d> {
        let id = handle.id().raw();
        if self.meshes.contains_key(&id) {
            return self.meshes.get(&id);
        }
        if self.rejected_meshes.contains(&id) {
            return None;
        }
        let asset = assets.get(handle)?;
        if let Err(err) = asset.validate() {
            log::warn!("engine_render::mesh3d: rejecting invalid MeshAsset {id}: {err}");
            self.rejected_meshes.insert(id);
            return None;
        }
        let uploaded = upload_mesh(gpu, asset);
        self.meshes.insert(id, uploaded);
        self.meshes.get(&id)
    }

    pub(crate) fn get_mesh(&self, id: u64) -> Option<&GpuMesh3d> {
        self.meshes.get(&id)
    }

    pub(crate) fn lookup_material_id(&self, handle: &Handle<StandardMaterial3d>) -> Option<u64> {
        let id = handle.id().raw();
        self.materials.contains_key(&id).then_some(id)
    }

    pub(crate) fn ensure_material(
        &mut self,
        gpu: &GpuContext,
        handle: &Handle<StandardMaterial3d>,
        assets: &AssetServer,
    ) -> Option<u64> {
        let id = handle.id().raw();
        let asset = assets.get(handle)?;
        let tex_handles = [
            asset.base_color_texture.as_ref(),
            asset.metallic_roughness_texture.as_ref(),
            asset.normal_texture.as_ref(),
            asset.occlusion_texture.as_ref(),
            asset.emissive_texture.as_ref(),
        ];
        let is_srgb = [true, false, false, false, true];
        let mut resolved_ids = [None; 5];
        for slot in 0..5 {
            if let Some(th) = tex_handles[slot]
                && self.ensure_texture(gpu, th, assets, is_srgb[slot])
            {
                resolved_ids[slot] = Some(th.id().raw());
            }
        }

        let mut uniform = asset.to_uniform();
        // Mask out texture presence flags for any texture handle still loading or rejected so the
        // shader never interprets a 1x1 fallback normal map as a bound tangent-space normal map.
        let slot_bits = [
            engine_mesh::MAT_TEX_BASE_COLOR,
            engine_mesh::MAT_TEX_METALLIC_ROUGHNESS,
            engine_mesh::MAT_TEX_NORMAL,
            engine_mesh::MAT_TEX_OCCLUSION,
            engine_mesh::MAT_TEX_EMISSIVE,
        ];
        for slot in 0..5 {
            if resolved_ids[slot].is_none() {
                uniform.flags[0] &= !slot_bits[slot];
            }
        }

        if let Some(existing) = self.materials.get_mut(&id) {
            if existing.tex_ids == resolved_ids {
                if existing.uniform != uniform {
                    gpu.queue.write_buffer(
                        &existing.uniform_buffer,
                        0,
                        bytemuck::bytes_of(&uniform),
                    );
                    existing.uniform = uniform;
                }
                existing.alpha_mode = asset.alpha_mode;
                existing.double_sided = asset.double_sided;
                return Some(id);
            }
            self.materials.remove(&id);
        }

        let view_for = |slot: usize, tex_id: Option<u64>| -> &wgpu::TextureView {
            match (slot, tex_id) {
                (0 | 4, Some(tid)) => self
                    .srgb_textures
                    .get(&tid)
                    .map_or(&self.white_srgb.view, |t| &t.view),
                (1 | 3, Some(tid)) => self
                    .linear_textures
                    .get(&tid)
                    .map_or(&self.white_linear.view, |t| &t.view),
                (2, Some(tid)) => self
                    .linear_textures
                    .get(&tid)
                    .map_or(&self.flat_normal.view, |t| &t.view),
                (0 | 4, None) => &self.white_srgb.view,
                (2, None) => &self.flat_normal.view,
                _ => &self.white_linear.view,
            }
        };

        let views = [
            view_for(0, resolved_ids[0]),
            view_for(1, resolved_ids[1]),
            view_for(2, resolved_ids[2]),
            view_for(3, resolved_ids[3]),
            view_for(4, resolved_ids[4]),
        ];
        let mut gpu_mat = build_gpu_material(
            gpu,
            &self.material_layout,
            &self.sampler,
            asset,
            views,
            resolved_ids,
        );
        if gpu_mat.uniform != uniform {
            gpu.queue
                .write_buffer(&gpu_mat.uniform_buffer, 0, bytemuck::bytes_of(&uniform));
            gpu_mat.uniform = uniform;
        }
        self.materials.insert(id, gpu_mat);
        Some(id)
    }

    pub(crate) fn get_material(&self, id: Option<u64>) -> &GpuMaterial3d {
        id.and_then(|k| self.materials.get(&k))
            .unwrap_or(&self.default_material)
    }

    fn ensure_texture(
        &mut self,
        gpu: &GpuContext,
        handle: &Handle<ImageAsset>,
        assets: &AssetServer,
        srgb: bool,
    ) -> bool {
        let id = handle.id().raw();
        let map = if srgb {
            &self.srgb_textures
        } else {
            &self.linear_textures
        };
        if map.contains_key(&id) {
            return true;
        }
        if self.rejected_images.contains(&id) {
            return false;
        }
        let Some(asset) = assets.get(handle) else {
            return false;
        };
        let format = if srgb {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let Some(uploaded) = upload_mipmapped_texture(gpu, asset, format, srgb) else {
            self.rejected_images.insert(id);
            return false;
        };
        if srgb {
            self.srgb_textures.insert(id, uploaded);
        } else {
            self.linear_textures.insert(id, uploaded);
        }
        true
    }
}

fn create_aligned_buffer(
    gpu: &GpuContext,
    label: &str,
    usage: wgpu::BufferUsages,
    bytes: &[u8],
) -> wgpu::Buffer {
    let align = wgpu::COPY_BUFFER_ALIGNMENT as usize;
    let padded_len = bytes.len().max(align).div_ceil(align) * align;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: padded_len as u64,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    if bytes.len().is_multiple_of(align) && !bytes.is_empty() {
        gpu.queue.write_buffer(&buffer, 0, bytes);
    } else {
        let mut scratch = vec![0u8; padded_len];
        scratch[..bytes.len()].copy_from_slice(bytes);
        gpu.queue.write_buffer(&buffer, 0, &scratch);
    }
    buffer
}

fn upload_mesh(gpu: &GpuContext, asset: &MeshAsset) -> GpuMesh3d {
    let vertex_bytes: &[u8] = bytemuck::cast_slice(&asset.vertices);
    let vertex_buffer = create_aligned_buffer(
        gpu,
        "mesh3d_vertex_buf",
        wgpu::BufferUsages::VERTEX,
        vertex_bytes,
    );

    let needs_base_bake = asset.submeshes.iter().any(|sm| sm.base_vertex != 0);
    let (baked_indices, submeshes) = if needs_base_bake {
        let mut flat = Vec::new();
        let mut out_sm = Vec::with_capacity(asset.submeshes.len());
        for sm in &asset.submeshes {
            let first = flat.len() as u32;
            for k in sm.first_index..(sm.first_index + sm.index_count) {
                let raw = asset.indices.get_u32(k as usize).unwrap_or(0);
                let resolved = (i64::from(raw) + i64::from(sm.base_vertex)).max(0) as u32;
                flat.push(resolved);
            }
            out_sm.push(GpuSubMesh3d {
                first_index: first,
                index_count: sm.index_count,
                material_slot: sm.material_slot,
                local_aabb: sm.aabb,
            });
        }
        (Some(IndexBuffer3d::from_u32_auto(flat)), out_sm)
    } else {
        let out_sm = asset
            .submeshes
            .iter()
            .map(|sm| GpuSubMesh3d {
                first_index: sm.first_index,
                index_count: sm.index_count,
                material_slot: sm.material_slot,
                local_aabb: sm.aabb,
            })
            .collect();
        (None, out_sm)
    };

    let idx_ref = baked_indices.as_ref().unwrap_or(&asset.indices);
    let index_format = if idx_ref.is_u16() {
        wgpu::IndexFormat::Uint16
    } else {
        wgpu::IndexFormat::Uint32
    };
    let index_buffer = create_aligned_buffer(
        gpu,
        "mesh3d_index_buf",
        wgpu::BufferUsages::INDEX,
        idx_ref.raw_bytes(),
    );

    GpuMesh3d {
        vertex_buffer,
        index_buffer,
        index_format,
        submeshes,
    }
}

fn upload_1x1_texture(
    gpu: &GpuContext,
    label: &str,
    rgba: [u8; 4],
    format: wgpu::TextureFormat,
) -> GpuTex3d {
    let extent = wgpu::Extent3d {
        width: 1,
        height: 1,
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
        &rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4),
            rows_per_image: Some(1),
        },
        extent,
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    GpuTex3d {
        _texture: texture,
        view,
    }
}

/// One level in a CPU-generated RGBA8 mipmap chain (`ADR-0010` §5.2 `M3`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuMipLevel {
    /// Mip level width in texels (`>= 1`).
    pub width: u32,
    /// Mip level height in texels (`>= 1`).
    pub height: u32,
    /// Tightly packed `width * height * 4` RGBA8 bytes (sRGB-encoded when `srgb == true`, linear
    /// otherwise).
    pub rgba8: Vec<u8>,
}

/// Builds a full `1 + max(width, height).ilog2()` CPU box-filter mipmap chain down to `1×1`:
/// - `srgb == true` (`Rgba8UnormSrgb` base-colour and emissive textures): converts each RGB tap
///   sRGB -> linear before averaging, then re-encodes linear -> sRGB (`alpha` stays linear).
/// - `srgb == false` (`Rgba8Unorm` metallic-roughness, normal, and occlusion maps): averages all
///   four channels directly in linear space.
/// - Handles both power-of-two (`2×2` exact taps) and non-power-of-two / odd dimensions without
///   dropping trailing edge texels (`WebGL2`-safe, zero compute/render-to-mip dependency).
pub fn build_cpu_mipmap_chain(asset: &ImageAsset, srgb: bool) -> Option<Vec<CpuMipLevel>> {
    if asset.width == 0 || asset.height == 0 {
        return None;
    }
    let expected = (asset.width as usize)
        .checked_mul(asset.height as usize)?
        .checked_mul(4)?;
    if asset.rgba8.len() != expected {
        return None;
    }

    let mip_level_count = (1 + asset.width.max(asset.height).ilog2()) as usize;
    let mut chain = Vec::with_capacity(mip_level_count);
    chain.push(CpuMipLevel {
        width: asset.width,
        height: asset.height,
        rgba8: asset.rgba8.clone(),
    });

    for _ in 1..mip_level_count {
        let prev = chain.last()?;
        let next_w = (prev.width / 2).max(1);
        let next_h = (prev.height / 2).max(1);
        let next_bytes =
            downsample_box_rgba8(&prev.rgba8, prev.width, prev.height, next_w, next_h, srgb);
        chain.push(CpuMipLevel {
            width: next_w,
            height: next_h,
            rgba8: next_bytes,
        });
    }
    Some(chain)
}

fn upload_mipmapped_texture(
    gpu: &GpuContext,
    asset: &ImageAsset,
    format: wgpu::TextureFormat,
    srgb: bool,
) -> Option<GpuTex3d> {
    let max = gpu.max_texture_dimension();
    if asset.width == 0 || asset.height == 0 || asset.width > max || asset.height > max {
        log::warn!(
            "engine_render::mesh3d: texture {}x{} empty or exceeds {max}px limit",
            asset.width,
            asset.height
        );
        return None;
    }
    let Some(chain) = build_cpu_mipmap_chain(asset, srgb) else {
        log::warn!(
            "engine_render::mesh3d: invalid RGBA8 byte length {} for {}x{} texture",
            asset.rgba8.len(),
            asset.width,
            asset.height
        );
        return None;
    };

    let mip_level_count = chain.len() as u32;
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(if srgb {
            "mesh3d_tex_srgb"
        } else {
            "mesh3d_tex_linear"
        }),
        size: wgpu::Extent3d {
            width: asset.width,
            height: asset.height,
            depth_or_array_layers: 1,
        },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });

    for (mip_idx, level) in chain.iter().enumerate() {
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: mip_idx as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &level.rgba8,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(level.width * 4),
                rows_per_image: Some(level.height),
            },
            wgpu::Extent3d {
                width: level.width,
                height: level.height,
                depth_or_array_layers: 1,
            },
        );
    }

    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    Some(GpuTex3d {
        _texture: texture,
        view,
    })
}

struct SrgbMipLuts {
    srgb_to_lin: [f32; 256],
    lin_to_srgb: [u8; 16_385],
}

fn srgb_mip_luts() -> &'static SrgbMipLuts {
    static LUTS: OnceLock<SrgbMipLuts> = OnceLock::new();
    LUTS.get_or_init(|| {
        let mut srgb_to_lin = [0.0f32; 256];
        for (b, slot) in srgb_to_lin.iter_mut().enumerate() {
            *slot = srgb_channel_to_linear(b as f32 / 255.0);
        }
        let mut lin_to_srgb = [0u8; 16_385];
        for (i, slot) in lin_to_srgb.iter_mut().enumerate() {
            let lin = i as f32 / 16_384.0;
            *slot = (linear_channel_to_srgb(lin) * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
        }
        SrgbMipLuts {
            srgb_to_lin,
            lin_to_srgb,
        }
    })
}

#[inline]
fn encode_linear_to_srgb_u8(luts: &SrgbMipLuts, lin: f32) -> u8 {
    let idx = (lin.clamp(0.0, 1.0) * 16_384.0 + 0.5) as usize;
    luts.lin_to_srgb[idx.min(16_384)]
}

fn downsample_box_rgba8(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    srgb: bool,
) -> Vec<u8> {
    let mut dst = vec![0u8; (dst_w * dst_h * 4) as usize];

    // Fast exact 2x2 path for even power-of-two / halved dimensions (eliminates per-pixel u64 div
    // and per-tap `powf` so a 4096x4096 13-level sRGB mip chain builds in tens of milliseconds).
    if src_w == dst_w * 2 && src_h == dst_h * 2 {
        let src_row_bytes = (src_w as usize) * 4;
        let dst_row_bytes = (dst_w as usize) * 4;
        if srgb {
            let luts = srgb_mip_luts();
            let s2l = &luts.srgb_to_lin;
            for dy in 0..(dst_h as usize) {
                let r0 = &src[(dy * 2) * src_row_bytes..(dy * 2 + 1) * src_row_bytes];
                let r1 = &src[(dy * 2 + 1) * src_row_bytes..(dy * 2 + 2) * src_row_bytes];
                let out_row = &mut dst[dy * dst_row_bytes..(dy + 1) * dst_row_bytes];
                for dx in 0..(dst_w as usize) {
                    let s_off = dx * 8;
                    let d_off = dx * 4;
                    let p00 = &r0[s_off..s_off + 4];
                    let p10 = &r0[s_off + 4..s_off + 8];
                    let p01 = &r1[s_off..s_off + 4];
                    let p11 = &r1[s_off + 4..s_off + 8];

                    let a00 = u32::from(p00[3]);
                    let a10 = u32::from(p10[3]);
                    let a01 = u32::from(p01[3]);
                    let a11 = u32::from(p11[3]);
                    let sum_a = a00 + a10 + a01 + a11;

                    let (lr, lg, lb) = if sum_a == 1020 {
                        (
                            0.25 * (s2l[p00[0] as usize]
                                + s2l[p10[0] as usize]
                                + s2l[p01[0] as usize]
                                + s2l[p11[0] as usize]),
                            0.25 * (s2l[p00[1] as usize]
                                + s2l[p10[1] as usize]
                                + s2l[p01[1] as usize]
                                + s2l[p11[1] as usize]),
                            0.25 * (s2l[p00[2] as usize]
                                + s2l[p10[2] as usize]
                                + s2l[p01[2] as usize]
                                + s2l[p11[2] as usize]),
                        )
                    } else if sum_a > 0 {
                        let w00 = a00 as f32;
                        let w10 = a10 as f32;
                        let w01 = a01 as f32;
                        let w11 = a11 as f32;
                        let inv_a = 1.0 / (sum_a as f32);
                        (
                            (s2l[p00[0] as usize] * w00
                                + s2l[p10[0] as usize] * w10
                                + s2l[p01[0] as usize] * w01
                                + s2l[p11[0] as usize] * w11)
                                * inv_a,
                            (s2l[p00[1] as usize] * w00
                                + s2l[p10[1] as usize] * w10
                                + s2l[p01[1] as usize] * w01
                                + s2l[p11[1] as usize] * w11)
                                * inv_a,
                            (s2l[p00[2] as usize] * w00
                                + s2l[p10[2] as usize] * w10
                                + s2l[p01[2] as usize] * w01
                                + s2l[p11[2] as usize] * w11)
                                * inv_a,
                        )
                    } else {
                        (
                            0.25 * (s2l[p00[0] as usize]
                                + s2l[p10[0] as usize]
                                + s2l[p01[0] as usize]
                                + s2l[p11[0] as usize]),
                            0.25 * (s2l[p00[1] as usize]
                                + s2l[p10[1] as usize]
                                + s2l[p01[1] as usize]
                                + s2l[p11[1] as usize]),
                            0.25 * (s2l[p00[2] as usize]
                                + s2l[p10[2] as usize]
                                + s2l[p01[2] as usize]
                                + s2l[p11[2] as usize]),
                        )
                    };
                    out_row[d_off] = encode_linear_to_srgb_u8(luts, lr);
                    out_row[d_off + 1] = encode_linear_to_srgb_u8(luts, lg);
                    out_row[d_off + 2] = encode_linear_to_srgb_u8(luts, lb);
                    out_row[d_off + 3] = ((sum_a + 2) / 4) as u8;
                }
            }
        } else {
            for dy in 0..(dst_h as usize) {
                let r0 = &src[(dy * 2) * src_row_bytes..(dy * 2 + 1) * src_row_bytes];
                let r1 = &src[(dy * 2 + 1) * src_row_bytes..(dy * 2 + 2) * src_row_bytes];
                let out_row = &mut dst[dy * dst_row_bytes..(dy + 1) * dst_row_bytes];
                for dx in 0..(dst_w as usize) {
                    let s_off = dx * 8;
                    let d_off = dx * 4;
                    for c in 0..4 {
                        let sum = u32::from(r0[s_off + c])
                            + u32::from(r0[s_off + 4 + c])
                            + u32::from(r1[s_off + c])
                            + u32::from(r1[s_off + 4 + c]);
                        out_row[d_off + c] = ((sum + 2) / 4) as u8;
                    }
                }
            }
        }
        return dst;
    }

    // General NPOT / odd-dimension fallback (also LUT-accelerated + alpha-weighted for `srgb`).
    let luts_opt = srgb.then(srgb_mip_luts);
    let sw = u64::from(src_w);
    let sh = u64::from(src_h);
    let dw = u64::from(dst_w.max(1));
    let dh = u64::from(dst_h.max(1));

    for dy in 0..dst_h {
        let y_start = ((u64::from(dy) * sh) / dh) as u32;
        let y_end = ((((u64::from(dy) + 1) * sh) / dh) as u32)
            .max(y_start + 1)
            .min(src_h);
        for dx in 0..dst_w {
            let x_start = ((u64::from(dx) * sw) / dw) as u32;
            let x_end = ((((u64::from(dx) + 1) * sw) / dw) as u32)
                .max(x_start + 1)
                .min(src_w);
            let out_idx = ((dy * dst_w + dx) * 4) as usize;

            if let Some(luts) = luts_opt {
                let s2l = &luts.srgb_to_lin;
                let mut weighted_rgb = [0.0f32; 3];
                let mut unweighted_rgb = [0.0f32; 3];
                let mut sum_a = 0u32;
                let mut count = 0u32;
                for ty in y_start..y_end {
                    for tx in x_start..x_end {
                        let idx = ((ty * src_w + tx) * 4) as usize;
                        let lr = s2l[src[idx] as usize];
                        let lg = s2l[src[idx + 1] as usize];
                        let lb = s2l[src[idx + 2] as usize];
                        let a_u8 = u32::from(src[idx + 3]);
                        let w = a_u8 as f32;
                        weighted_rgb[0] += lr * w;
                        weighted_rgb[1] += lg * w;
                        weighted_rgb[2] += lb * w;
                        unweighted_rgb[0] += lr;
                        unweighted_rgb[1] += lg;
                        unweighted_rgb[2] += lb;
                        sum_a += a_u8;
                        count += 1;
                    }
                }
                let denom_count = count.max(1);
                let (avg_r, avg_g, avg_b) = if sum_a > 0 {
                    let inv_a = 1.0 / (sum_a as f32);
                    (
                        weighted_rgb[0] * inv_a,
                        weighted_rgb[1] * inv_a,
                        weighted_rgb[2] * inv_a,
                    )
                } else {
                    let inv_c = 1.0 / (denom_count as f32);
                    (
                        unweighted_rgb[0] * inv_c,
                        unweighted_rgb[1] * inv_c,
                        unweighted_rgb[2] * inv_c,
                    )
                };
                dst[out_idx] = encode_linear_to_srgb_u8(luts, avg_r);
                dst[out_idx + 1] = encode_linear_to_srgb_u8(luts, avg_g);
                dst[out_idx + 2] = encode_linear_to_srgb_u8(luts, avg_b);
                dst[out_idx + 3] = ((sum_a + denom_count / 2) / denom_count) as u8;
            } else {
                let mut sum_rgba = [0u32; 4];
                let mut count = 0u32;
                for ty in y_start..y_end {
                    for tx in x_start..x_end {
                        let idx = ((ty * src_w + tx) * 4) as usize;
                        sum_rgba[0] += u32::from(src[idx]);
                        sum_rgba[1] += u32::from(src[idx + 1]);
                        sum_rgba[2] += u32::from(src[idx + 2]);
                        sum_rgba[3] += u32::from(src[idx + 3]);
                        count += 1;
                    }
                }
                let denom = count.max(1);
                for c in 0..4 {
                    dst[out_idx + c] = ((sum_rgba[c] + denom / 2) / denom) as u8;
                }
            }
        }
    }
    dst
}

fn build_gpu_material(
    gpu: &GpuContext,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    material: &StandardMaterial3d,
    views: [&wgpu::TextureView; 5],
    tex_ids: [Option<u64>; 5],
) -> GpuMaterial3d {
    let uniform = material.to_uniform();
    let uniform_buffer = create_aligned_buffer(
        gpu,
        "mesh3d_material_ubo",
        wgpu::BufferUsages::UNIFORM,
        bytemuck::bytes_of(&uniform),
    );
    let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("mesh3d_material_bg"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(views[0]),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(views[1]),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(views[2]),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(views[3]),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::TextureView(views[4]),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    });
    GpuMaterial3d {
        uniform_buffer,
        uniform,
        tex_ids,
        bind_group,
        alpha_mode: material.alpha_mode,
        double_sided: material.double_sided,
    }
}
