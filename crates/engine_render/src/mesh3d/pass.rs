//! `Route A2` (`PixelArtSceneTarget`) `Opaque3d` render pass, frustum culling, and WebGL2-safe
//! instanced batching (`ADR-0010` §4.1.2).

use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use engine_assets::AssetServer;
use engine_core::{Color, Resources};
use engine_mesh::{AlphaMode3d, Camera3d, Frustum3d, MeshInstanceGpu, Vertex3d};
use glam::Mat4;

use super::extract::{ExtractedScene3d, MAX_DIR_LIGHTS_3D};
use super::gpu_cache::Mesh3dGpuCache;
use crate::gpu::GpuContext;
use crate::scene_target::SceneTarget;

/// WGSL source of the Milestone `M2` 3D surface shader (`mesh3d.wgsl`).
pub const MESH3D_WGSL: &str = include_str!("../shaders/mesh3d.wgsl");

/// Tone-mapping operator applied to `ShadingModel3d::Pbr` linear radiance before `sRGB` encode.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Tonemap3d {
    /// Clamped linear -> sRGB without highlight compression.
    None = 0,
    /// Khronos PBR Neutral highlight compression (preserves hue/saturation up to `0.76` linear).
    #[default]
    PbrNeutral = 1,
    /// Fitted ACES filmic curve.
    AcesFitted = 2,
}

/// Per-frame 3D counters stored in `RenderResources` when `mesh3d` is enabled.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Mesh3dFrameStats {
    /// Whether `Route A2` (`Opaque3d` into `SceneTarget`) executed this frame.
    pub active: bool,
    /// Submesh instances drawn after frustum culling.
    pub drawn_submeshes: u32,
    /// Submesh instances culled by [`Frustum3d`].
    pub culled_submeshes: u32,
    /// Indexed instanced draw calls recorded inside `Opaque3d`.
    pub draw_calls: u32,
    /// Directional lights packed into `LightRig3dUniform`.
    pub directional_lights: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct Frame3dUniform {
    view_proj: [[f32; 4]; 4],
    view: [[f32; 4]; 4],
    inv_view_proj: [[f32; 4]; 4],
    camera_pos_exposure: [f32; 4],
    viewport_near_far: [f32; 4],
    flags: [u32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct LightRig3dUniform {
    sky_color_intensity: [f32; 4],
    ground_bounce_lamp_scale: [f32; 4],
    stylized_ref_e_up: [f32; 4],
    stylized_ref_exposure: [f32; 4],
    counts: [u32; 4],
    dir_directions: [[f32; 4]; MAX_DIR_LIGHTS_3D],
    dir_colors: [[f32; 4]; MAX_DIR_LIGHTS_3D],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct PipelineKey3d {
    mirrored_cw: bool,
    double_sided: bool,
    alpha_blend: bool,
}

impl PipelineKey3d {
    fn index(self) -> usize {
        (usize::from(self.alpha_blend) << 2)
            | (usize::from(self.double_sided) << 1)
            | usize::from(self.mirrored_cw)
    }

    fn from_index(idx: usize) -> Self {
        Self {
            mirrored_cw: (idx & 1) != 0,
            double_sided: (idx & 2) != 0,
            alpha_blend: (idx & 4) != 0,
        }
    }
}

#[derive(Debug, Clone)]
struct PreparedDraw3d {
    pipeline: PipelineKey3d,
    mesh_id: u64,
    first_index: u32,
    index_count: u32,
    material_id: Option<u64>,
    sort_depth_sq: f32,
    instance: MeshInstanceGpu,
}

#[derive(Debug, Clone)]
struct InstancedBatch3d {
    pipeline: PipelineKey3d,
    mesh_id: u64,
    first_index: u32,
    index_count: u32,
    material_id: Option<u64>,
    instances: Range<u32>,
}

/// Lazy GPU state for 3D rendering, instantiated by [`crate::Renderer`] only on the first frame an
/// [`ExtractedScene3d`] is present so pure 2D apps incur zero GPU pipeline or buffer allocations.
pub struct Mesh3dState {
    cache: Mesh3dGpuCache,
    frame_buffer: wgpu::Buffer,
    lights_buffer: wgpu::Buffer,
    frame_bind_group: wgpu::BindGroup,
    pipelines: [wgpu::RenderPipeline; 8],
    instance_buffer: wgpu::Buffer,
    instance_capacity: usize,
    instances: Vec<MeshInstanceGpu>,
    scratch_opaque: Vec<PreparedDraw3d>,
    scratch_blend: Vec<PreparedDraw3d>,
    batches: Vec<InstancedBatch3d>,
    clear_color: Color,
    tonemap: Tonemap3d,
    stats: Mesh3dFrameStats,
}

impl std::fmt::Debug for Mesh3dState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mesh3dState")
            .field("cache", &self.cache)
            .field("instance_capacity", &self.instance_capacity)
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

const VERTEX3D_ATTRIBUTES: [wgpu::VertexAttribute; 5] = [
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x3,
        offset: Vertex3d::OFFSET_POSITION,
        shader_location: 0,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x3,
        offset: Vertex3d::OFFSET_NORMAL,
        shader_location: 1,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x2,
        offset: Vertex3d::OFFSET_UV0,
        shader_location: 2,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: Vertex3d::OFFSET_TANGENT,
        shader_location: 3,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: Vertex3d::OFFSET_COLOR0,
        shader_location: 4,
    },
];

const INSTANCE3D_ATTRIBUTES: [wgpu::VertexAttribute; 8] = [
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 0,
        shader_location: 5,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 16,
        shader_location: 6,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 32,
        shader_location: 7,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 48,
        shader_location: 8,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 64,
        shader_location: 9,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 80,
        shader_location: 10,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 96,
        shader_location: 11,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 112,
        shader_location: 12,
    },
];

impl Mesh3dState {
    /// Compiles `mesh3d.wgsl` and creates the 8 `(FrontFace::Ccw|Cw, cull, blend)` pipelines
    /// targeting `SceneTarget` (`Rgba8Unorm` + `Depth24Plus`).
    pub fn new(gpu: &GpuContext) -> Self {
        let cache = Mesh3dGpuCache::new(gpu);

        let frame_layout = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("mesh3d_frame_bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: std::num::NonZeroU64::new(std::mem::size_of::<
                                Frame3dUniform,
                            >(
                            )
                                as u64),
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: std::num::NonZeroU64::new(std::mem::size_of::<
                                LightRig3dUniform,
                            >(
                            )
                                as u64),
                        },
                        count: None,
                    },
                ],
            });

        let frame_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mesh3d_frame_ubo"),
            size: std::mem::size_of::<Frame3dUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let lights_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mesh3d_lights_ubo"),
            size: std::mem::size_of::<LightRig3dUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let frame_bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mesh3d_frame_bg"),
            layout: &frame_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: frame_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: lights_buffer.as_entire_binding(),
                },
            ],
        });

        let shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("mesh3d.wgsl"),
                source: wgpu::ShaderSource::Wgsl(MESH3D_WGSL.into()),
            });
        let pipeline_layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("mesh3d_pipeline_layout"),
                bind_group_layouts: &[Some(&frame_layout), Some(cache.material_layout())],
                immediate_size: 0,
            });

        let pipelines = std::array::from_fn(|idx| {
            let key = PipelineKey3d::from_index(idx);
            create_mesh3d_pipeline(&gpu.device, &shader, &pipeline_layout, key)
        });

        let initial_cap = 64usize;
        let instance_buffer = create_instance_buffer(&gpu.device, initial_cap);

        Self {
            cache,
            frame_buffer,
            lights_buffer,
            frame_bind_group,
            pipelines,
            instance_buffer,
            instance_capacity: initial_cap,
            instances: Vec::new(),
            scratch_opaque: Vec::new(),
            scratch_blend: Vec::new(),
            batches: Vec::new(),
            clear_color: Color::BLACK,
            tonemap: Tonemap3d::PbrNeutral,
            stats: Mesh3dFrameStats::default(),
        }
    }

    /// Consumes 3D mesh/material asset events.
    pub fn handle_events(&mut self, res: &Resources) {
        self.cache.handle_events(res);
    }

    /// Evicts a modified/unloaded [`engine_assets::ImageAsset`] from 3D texture caches.
    pub fn invalidate_image(&mut self, image_id: u64) {
        self.cache.invalidate_image(image_id);
    }

    /// Last frame's 3D draw/cull statistics.
    pub fn stats(&self) -> Mesh3dFrameStats {
        self.stats
    }

    /// Resets per-frame stats when a frame renders pure 2D after an earlier 3D frame.
    pub fn reset_inactive_frame(&mut self) {
        self.stats = Mesh3dFrameStats::default();
    }

    /// Uploads frame/light uniforms, frustum-culls visible submeshes, and packs WebGL2-safe
    /// instanced draw batches for `Route A2` (`PixelArtSceneTarget` inner `W*D × H*D` region).
    pub fn prepare(
        &mut self,
        gpu: &GpuContext,
        extracted: &ExtractedScene3d,
        scene_target: &SceneTarget,
        viewport_clear: Color,
        assets: &AssetServer,
    ) -> Mesh3dFrameStats {
        self.instances.clear();
        self.scratch_opaque.clear();
        self.scratch_blend.clear();
        self.batches.clear();
        self.clear_color = extracted.resolve_clear_color(viewport_clear);

        let inner = scene_target.logical_size().max(glam::UVec2::ONE);
        let aspect = inner.x as f32 / inner.y as f32;
        let cam = &extracted.camera.camera;
        let cam_tr = &extracted.camera.transform;
        let view = Camera3d::view_matrix(cam_tr);
        let proj = cam.projection_matrix(aspect);
        let view_proj = proj * view;
        let inv_view_proj = if view_proj.determinant().abs() > 1e-12 {
            view_proj.inverse()
        } else {
            Mat4::IDENTITY
        };
        let (near, far) = cam.projection.near_far();

        let frame_u = Frame3dUniform {
            view_proj: view_proj.to_cols_array_2d(),
            view: view.to_cols_array_2d(),
            inv_view_proj: inv_view_proj.to_cols_array_2d(),
            camera_pos_exposure: [
                cam_tr.position.x,
                cam_tr.position.y,
                cam_tr.position.z,
                cam.exposure.max(1e-4),
            ],
            viewport_near_far: [inner.x as f32, inner.y as f32, near, far],
            // `SceneTarget` is raw `Rgba8Unorm`, so `encode_srgb = 1` (`ADR-0010` §5.2).
            flags: [self.tonemap as u32, 1, 0, 0],
        };
        gpu.queue
            .write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&frame_u));

        let rig = &extracted.lights;
        let dir_count = rig.directionals.len().min(MAX_DIR_LIGHTS_3D);
        let mut dir_directions = [[0.0f32; 4]; MAX_DIR_LIGHTS_3D];
        let mut dir_colors = [[0.0f32; 4]; MAX_DIR_LIGHTS_3D];
        for (k, d) in rig.directionals.iter().take(dir_count).enumerate() {
            dir_directions[k] = [
                d.direction_yup.x,
                d.direction_yup.y,
                d.direction_yup.z,
                if d.shadows { 1.0 } else { 0.0 },
            ];
            dir_colors[k] = [
                d.color_times_intensity.x,
                d.color_times_intensity.y,
                d.color_times_intensity.z,
                d.intensity,
            ];
        }
        let lights_u = LightRig3dUniform {
            sky_color_intensity: [
                rig.sky.sky.x,
                rig.sky.sky.y,
                rig.sky.sky.z,
                rig.sky.intensity.max(0.0),
            ],
            ground_bounce_lamp_scale: [
                rig.sky.ground_bounce.x,
                rig.sky.ground_bounce.y,
                rig.sky.ground_bounce.z,
                rig.lamp_scale,
            ],
            stylized_ref_e_up: [
                rig.stylized_e_ref_up.x,
                rig.stylized_e_ref_up.y,
                rig.stylized_e_ref_up.z,
                rig.max_gain,
            ],
            stylized_ref_exposure: [
                rig.rig_exposure,
                if rig.has_reference { 1.0 } else { 0.0 },
                rig.ref_wrap,
                rig.ref_sun_bands as f32,
            ],
            counts: [dir_count as u32, 0, 0, 0],
            dir_directions,
            dir_colors,
        };
        gpu.queue
            .write_buffer(&self.lights_buffer, 0, bytemuck::bytes_of(&lights_u));

        let frustum = Frustum3d::from_view_proj(view_proj);
        let cam_pos = cam_tr.position;
        let mut culled_submeshes = 0u32;

        for item in &extracted.meshes {
            let Some(gpu_mesh) = self.cache.ensure_mesh(gpu, &item.mesh, assets) else {
                continue;
            };
            let submeshes = gpu_mesh.submeshes.clone();
            let mesh_id = item.mesh.id().raw();

            for sm in submeshes {
                let world_aabb = sm.local_aabb.transformed(item.world_matrix);
                if !frustum.intersects_aabb(&world_aabb) {
                    culled_submeshes += 1;
                    continue;
                }
                let mat_id = item
                    .materials
                    .get(sm.material_slot)
                    .or_else(|| item.materials.first())
                    .and_then(|mh| self.cache.ensure_material(gpu, mh, assets));
                let gpu_mat = self.cache.get_material(mat_id);
                let alpha_blend = matches!(gpu_mat.alpha_mode, AlphaMode3d::Blend);
                let pipeline = PipelineKey3d {
                    mirrored_cw: item.mirrored,
                    double_sided: gpu_mat.double_sided,
                    alpha_blend,
                };
                let center_ws = world_aabb.center();
                let sort_depth_sq = (center_ws - cam_pos).length_squared();
                let draw = PreparedDraw3d {
                    pipeline,
                    mesh_id,
                    first_index: sm.first_index,
                    index_count: sm.index_count,
                    material_id: mat_id,
                    sort_depth_sq,
                    instance: item.instance,
                };
                if alpha_blend {
                    self.scratch_blend.push(draw);
                } else {
                    self.scratch_opaque.push(draw);
                }
            }
        }

        // Sort opaque/alpha-mask draws by `(pipeline, material_id, mesh_id, first_index, index_count)`
        // so identical `(mesh, submesh, material)` items coalesce into single instanced draw calls.
        self.scratch_opaque.sort_by(|a, b| {
            (
                a.pipeline,
                a.material_id,
                a.mesh_id,
                a.first_index,
                a.index_count,
            )
                .cmp(&(
                    b.pipeline,
                    b.material_id,
                    b.mesh_id,
                    b.first_index,
                    b.index_count,
                ))
        });

        // Sort blended draws back-to-front by squared distance to camera.
        self.scratch_blend.sort_by(|a, b| {
            b.sort_depth_sq
                .partial_cmp(&a.sort_depth_sq)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        for draw in self.scratch_opaque.iter().chain(self.scratch_blend.iter()) {
            let inst_idx = self.instances.len() as u32;
            self.instances.push(draw.instance);
            let can_coalesce = !draw.pipeline.alpha_blend
                && self.batches.last().is_some_and(|last| {
                    last.pipeline == draw.pipeline
                        && last.mesh_id == draw.mesh_id
                        && last.first_index == draw.first_index
                        && last.index_count == draw.index_count
                        && last.material_id == draw.material_id
                        && last.instances.end == inst_idx
                });
            if can_coalesce {
                if let Some(last) = self.batches.last_mut() {
                    last.instances.end = inst_idx + 1;
                }
            } else {
                self.batches.push(InstancedBatch3d {
                    pipeline: draw.pipeline,
                    mesh_id: draw.mesh_id,
                    first_index: draw.first_index,
                    index_count: draw.index_count,
                    material_id: draw.material_id,
                    instances: inst_idx..(inst_idx + 1),
                });
            }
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

        self.stats = Mesh3dFrameStats {
            active: true,
            drawn_submeshes: self.instances.len() as u32,
            culled_submeshes,
            draw_calls: self.batches.len() as u32,
            directional_lights: dir_count as u32,
        };
        self.stats
    }

    /// Encodes `RenderPhase::Opaque3d` into `scene` (`Route A2`):
    /// clears the entire `(W*D + 2) × (H*D + 2)` `SceneTarget` (clearing the `1 px` margin ring)
    /// and `Depth24Plus` (`1.0`), restricts viewport & scissor to the inner `W*D × H*D` region at
    /// offset `(1, 1)`, and records all instanced draws with `base_vertex = 0` and
    /// `first_instance = 0`.
    pub fn encode_route_a2(&self, encoder: &mut wgpu::CommandEncoder, scene: &SceneTarget) -> u32 {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("opaque_3d_route_a2_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: scene.color_view(),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: f64::from(self.clear_color.r),
                        g: f64::from(self.clear_color.g),
                        b: f64::from(self.clear_color.b),
                        a: f64::from(self.clear_color.a),
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: scene.depth_view(),
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        let inner = scene.logical_size().max(glam::UVec2::ONE);
        let m = SceneTarget::MARGIN;
        pass.set_viewport(m as f32, m as f32, inner.x as f32, inner.y as f32, 0.0, 1.0);
        pass.set_scissor_rect(m, m, inner.x, inner.y);

        let stride = MeshInstanceGpu::STRIDE;
        let mut bound_pipeline: Option<PipelineKey3d> = None;
        let mut bound_material: Option<Option<u64>> = None;
        let mut bound_mesh: Option<u64> = None;
        let mut draws = 0u32;

        for batch in &self.batches {
            let Some(gpu_mesh) = self.cache.get_mesh(batch.mesh_id) else {
                continue;
            };
            if bound_pipeline != Some(batch.pipeline) {
                pass.set_pipeline(&self.pipelines[batch.pipeline.index()]);
                pass.set_bind_group(0, &self.frame_bind_group, &[]);
                bound_pipeline = Some(batch.pipeline);
            }
            if bound_material != Some(batch.material_id) {
                let gpu_mat = self.cache.get_material(batch.material_id);
                pass.set_bind_group(1, &gpu_mat.bind_group, &[]);
                bound_material = Some(batch.material_id);
            }
            if bound_mesh != Some(batch.mesh_id) {
                pass.set_vertex_buffer(0, gpu_mesh.vertex_buffer.slice(..));
                pass.set_index_buffer(gpu_mesh.index_buffer.slice(..), gpu_mesh.index_format);
                bound_mesh = Some(batch.mesh_id);
            }
            let inst_start = u64::from(batch.instances.start) * stride;
            let inst_end = u64::from(batch.instances.end) * stride;
            pass.set_vertex_buffer(1, self.instance_buffer.slice(inst_start..inst_end));
            // Strictly `base_vertex = 0` and `instances = 0..count` for universal WebGL2 support.
            pass.draw_indexed(
                batch.first_index..(batch.first_index + batch.index_count),
                0,
                0..(batch.instances.end - batch.instances.start),
            );
            draws += 1;
        }
        draws
    }
}

fn create_instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("mesh3d_instance_buf"),
        size: (capacity.max(1) as u64) * MeshInstanceGpu::STRIDE,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn create_mesh3d_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    key: PipelineKey3d,
) -> wgpu::RenderPipeline {
    let front_face = if key.mirrored_cw {
        wgpu::FrontFace::Cw
    } else {
        wgpu::FrontFace::Ccw
    };
    let cull_mode = if key.double_sided {
        None
    } else {
        Some(wgpu::Face::Back)
    };
    let blend = if key.alpha_blend {
        Some(wgpu::BlendState::ALPHA_BLENDING)
    } else {
        None
    };

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("mesh3d_route_a2_pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: Vertex3d::STRIDE,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &VERTEX3D_ATTRIBUTES,
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: MeshInstanceGpu::STRIDE,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &INSTANCE3D_ATTRIBUTES,
                }),
            ],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face,
            cull_mode,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: SceneTarget::DEPTH_FORMAT,
            depth_write_enabled: Some(!key.alpha_blend),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: SceneTarget::COLOR_FORMAT,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

// Keep `Vec4` import used cleanly in compile-time layout assertions.
#[cfg(test)]
mod tests {
    use glam::Vec4;

    use super::*;

    #[test]
    fn uniform_sizes_are_16_byte_webgl2_aligned() {
        assert_eq!(std::mem::size_of::<Frame3dUniform>(), 240);
        assert_eq!(
            std::mem::size_of::<Frame3dUniform>() % std::mem::size_of::<Vec4>(),
            0
        );
        assert_eq!(std::mem::size_of::<LightRig3dUniform>(), 208);
        assert_eq!(
            std::mem::size_of::<LightRig3dUniform>() % std::mem::size_of::<Vec4>(),
            0
        );
        assert_eq!(VERTEX3D_ATTRIBUTES.len() + INSTANCE3D_ATTRIBUTES.len(), 13);
    }
}
