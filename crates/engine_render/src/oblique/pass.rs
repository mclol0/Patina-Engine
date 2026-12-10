use super::ExtractedObliqueMeshes;
use crate::lighting::lit_pass::LitPass;
use crate::{GpuContext, SceneTarget, SceneView, SpriteBatcher};
use bytemuck::{Pod, Zeroable};
use engine_assets::AssetServer;
use std::ops::Range;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vertex {
    xyh: [f32; 3],
    uv: [f32; 2],
    tint: [f32; 4],
    cutoff: f32,
    normal: [f32; 3],
    mesh_index: u32,
}
pub(crate) struct ObliquePass {
    pipeline: wgpu::RenderPipeline,
    caster_pipeline: wgpu::RenderPipeline,
    lit_pipelines: Option<[wgpu::RenderPipeline; 2]>,
    camera: wgpu::Buffer,
    bind: wgpu::BindGroup,
    buffer: wgpu::Buffer,
    capacity: usize,
    vertices: Vec<Vertex>,
    batches: Vec<(u64, Range<u32>)>,
}
impl ObliquePass {
    pub fn new(gpu: &GpuContext, sprites: &SpriteBatcher) -> Self {
        let d = &gpu.device;
        let shader = d.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("oblique_world2d"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("../shaders/sprite.wgsl"),
                    "\n",
                    include_str!("mesh.wgsl")
                )
                .into(),
            ),
        });
        let pipeline = mesh_pipeline(d, sprites, &shader, None, "fs_mesh");
        let caster_pipeline = mesh_pipeline(d, sprites, &shader, None, "fs_mesh_caster");
        let camera = d.create_buffer(&wgpu::BufferDescriptor {
            label: Some("oblique_camera"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("oblique_camera"),
            layout: sprites.camera_layout(),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: camera.as_entire_binding(),
            }],
        });
        Self {
            pipeline,
            caster_pipeline,
            lit_pipelines: None,
            camera,
            bind,
            buffer: buffer(d, 1),
            capacity: 1,
            vertices: Vec::new(),
            batches: Vec::new(),
        }
    }
    pub fn release_lighting(&mut self) {
        self.lit_pipelines = None;
    }

    pub fn prepare(
        &mut self,
        gpu: &GpuContext,
        view: &SceneView,
        sprites: &mut SpriteBatcher,
        assets: &AssetServer,
        meshes: &ExtractedObliqueMeshes,
    ) {
        self.vertices.clear();
        self.batches.clear();
        let limit = (gpu.device.limits().max_buffer_size / (size_of::<Vertex>() as u64))
            .min(u64::from(u32::MAX)) as usize;
        for (mesh_index, draw) in meshes.0.iter().enumerate() {
            let m = &draw.mesh;
            let len = self.vertices.len().saturating_add(m.geometry.indices.len());
            if len > limit || sprites.ensure_plain_image(gpu, &m.image, assets).is_none() {
                continue;
            }
            let start = self.vertices.len() as u32;
            for triangle in m.geometry.indices.as_chunks::<3>().0 {
                let triangle = triangle.map(|index| {
                    let v = m.geometry.vertices[index as usize];
                    let p = draw
                        .transform
                        .transform_point3(v.position.truncate().extend(0.0));
                    let xyh =
                        glam::Vec3::new(p.x, p.y, m.base_height + v.position.z * m.height_scale);
                    (v, xyh)
                });
                let mut normal = (triangle[1].1 - triangle[0].1)
                    .cross(triangle[2].1 - triangle[0].1)
                    .normalize_or_zero();
                if normal.y + normal.z < 0.0 {
                    normal = -normal;
                }
                for (v, xyh) in triangle {
                    self.vertices.push(Vertex {
                        xyh: xyh.to_array(),
                        uv: v.uv.to_array(),
                        tint: v.tint.to_array(),
                        normal: normal.to_array(),
                        mesh_index: mesh_index as u32,
                        cutoff: m.alpha_cutoff.clamp(0.0, 1.0),
                    });
                }
            }
            let image = m.image.id().raw();
            if let Some((last, run)) = self.batches.last_mut()
                && *last == image
            {
                run.end = len as u32;
            } else {
                self.batches.push((image, start..len as u32));
            }
        }
        if self.vertices.len() > self.capacity {
            self.capacity = self
                .vertices
                .len()
                .checked_next_power_of_two()
                .unwrap_or(limit)
                .min(limit);
            self.buffer = buffer(&gpu.device, self.capacity);
        }
        if !self.vertices.is_empty() {
            gpu.queue
                .write_buffer(&self.buffer, 0, bytemuck::cast_slice(&self.vertices));
            gpu.queue.write_buffer(
                &self.camera,
                0,
                bytemuck::cast_slice(&view.view_proj_oblique().to_cols_array()),
            );
        }
    }
    pub fn prepare_lighting(&mut self, gpu: &GpuContext, sprites: &SpriteBatcher, lit: &LitPass) {
        self.lit_pipelines.get_or_insert_with(|| {
            let (shader, layout) = lit.mesh_pipeline_inputs();
            ["fs_lit_mesh", "fs_graded_mesh"]
                .map(|entry| mesh_pipeline(&gpu.device, sprites, shader, Some(layout), entry))
        });
    }
    pub fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        sprites: &SpriteBatcher,
        lit: Option<&LitPass>,
        graded: bool,
    ) -> u32 {
        if self.batches.is_empty() {
            return 0;
        }
        if let Some(lit) = lit {
            pass.set_pipeline(
                &self.lit_pipelines.as_ref().expect("prepared lit geometry")[usize::from(graded)],
            );
            pass.set_bind_group(2, lit.mesh_bindings(), &[]);
        } else {
            pass.set_pipeline(&self.pipeline);
        }
        self.draw_batches(pass, sprites, &self.bind)
    }
    pub fn draw_shadow(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        sprites: &SpriteBatcher,
        camera: &wgpu::BindGroup,
    ) -> u32 {
        if self.batches.is_empty() {
            return 0;
        }
        pass.set_pipeline(&self.caster_pipeline);
        self.draw_batches(pass, sprites, camera)
    }
    fn draw_batches(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        sprites: &SpriteBatcher,
        camera: &wgpu::BindGroup,
    ) -> u32 {
        pass.set_bind_group(0, camera, &[]);
        pass.set_vertex_buffer(0, self.buffer.slice(..));
        for (image, range) in &self.batches {
            pass.set_bind_group(
                1,
                sprites.bind_group(*image, None).expect("prepared image"),
                &[],
            );
            pass.draw(range.clone(), 0..1);
        }
        self.batches.len() as u32
    }
}
fn buffer(d: &wgpu::Device, n: usize) -> wgpu::Buffer {
    d.create_buffer(&wgpu::BufferDescriptor {
        label: Some("oblique_vertices"),
        size: (n * size_of::<Vertex>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn mesh_pipeline(
    d: &wgpu::Device,
    sprites: &SpriteBatcher,
    shader: &wgpu::ShaderModule,
    light: Option<&wgpu::BindGroupLayout>,
    entry: &str,
) -> wgpu::RenderPipeline {
    let caster = entry == "fs_mesh_caster";
    let graded = entry == "fs_graded_mesh";
    let groups = [
        Some(sprites.camera_layout()),
        Some(sprites.texture_layout()),
        light,
    ];
    let layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(entry),
        bind_group_layouts: &groups[..if light.is_some() { 3 } else { 2 }],
        immediate_size: 0,
    });
    let target = |format| {
        Some(wgpu::ColorTargetState {
            format,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        })
    };
    let targets = [
        target(SceneTarget::COLOR_FORMAT),
        target(wgpu::TextureFormat::R8Unorm),
    ];
    d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("oblique_world2d"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vs_mesh"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3,1 => Float32x2,2 => Float32x4,3 => Float32,4 => Float32x3,5 => Uint32],
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: if caster { wgpu::TextureFormat::Depth16Unorm } else { SceneTarget::DEPTH_FORMAT },
                depth_write_enabled: Some(true),
                depth_compare: Some(if caster { wgpu::CompareFunction::Greater } else { wgpu::CompareFunction::LessEqual }),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: shader, entry_point: Some(entry),
                compilation_options: Default::default(), targets: &targets[..if graded {2} else {1}],
            }),
            cache: None,
            multiview_mask: None,
        })
}
