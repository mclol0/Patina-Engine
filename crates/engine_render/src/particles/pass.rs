use super::{ExtractedParticles, ParticleBlend};
use crate::{GpuContext, SceneTarget, SpriteBatcher, SpriteRect};
use bytemuck::{Pod, Zeroable};
use engine_assets::AssetServer;
use glam::Vec2;
use std::ops::Range;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Instance {
    origin_age: [f32; 4],
    motion: [f32; 4],
    sizes_ab: [f32; 4],
    size_c: [f32; 2],
    uv: [f32; 4],
    colors: [[u8; 4]; 3],
}

struct Batch {
    image: u64,
    blend: ParticleBlend,
    range: Range<u32>,
}
pub(crate) struct ParticlePass {
    pipelines: [wgpu::RenderPipeline; 2],
    graded: Option<[wgpu::RenderPipeline; 2]>,
    shader: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    buffer: wgpu::Buffer,
    capacity: usize,
    instances: Vec<Instance>,
    batches: Vec<Batch>,
}
impl ParticlePass {
    pub(crate) fn new(gpu: &GpuContext, sprites: &SpriteBatcher) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("world2d_particles"),
            source: wgpu::ShaderSource::Wgsl(include_str!("particles.wgsl").into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("world2d_particles"),
            bind_group_layouts: &[
                Some(sprites.camera_layout()),
                Some(sprites.texture_layout()),
            ],
            immediate_size: 0,
        });
        let pipelines = pipelines(device, &shader, &layout, false);
        Self {
            pipelines,
            graded: None,
            shader,
            layout,
            buffer: buffer(device, 1),
            capacity: 1,
            instances: Vec::new(),
            batches: Vec::new(),
        }
    }
    pub(crate) fn prepare(
        &mut self,
        gpu: &GpuContext,
        sprites: &mut SpriteBatcher,
        assets: &AssetServer,
        particles: &ExtractedParticles,
    ) {
        self.instances.clear();
        self.batches.clear();
        for p in &particles.0 {
            let style = &p.style;
            let Some(size) = sprites.ensure_plain_image(gpu, &style.image, assets) else {
                continue;
            };
            let rect = style.frame.unwrap_or(SpriteRect::new(0, 0, size.x, size.y));
            if rect.width == 0
                || rect.height == 0
                || rect.x.saturating_add(rect.width) > size.x
                || rect.y.saturating_add(rect.height) > size.y
            {
                continue;
            }
            if !style
                .sizes
                .iter()
                .all(|s| s.is_finite() && s.cmpge(Vec2::ZERO).all())
            {
                continue;
            }
            let min = Vec2::new(rect.x as f32, rect.y as f32) / size.as_vec2();
            let max = Vec2::new((rect.x + rect.width) as f32, (rect.y + rect.height) as f32)
                / size.as_vec2();
            let [a, b, c] = style.sizes;
            let index = self.instances.len() as u32;
            self.instances.push(Instance {
                origin_age: [p.origin.x, p.origin.y, p.seconds, p.fraction],
                motion: [
                    p.velocity.x,
                    p.velocity.y,
                    p.acceleration.x,
                    p.acceleration.y,
                ],
                sizes_ab: [a.x, a.y, b.x, b.y],
                size_c: c.to_array(),
                uv: [min.x, min.y, max.x, max.y],
                colors: style.colors.map(|color| {
                    color
                        .to_array()
                        .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
                }),
            });
            let image = style.image.id().raw();
            if let Some(last) = self.batches.last_mut()
                && last.image == image
                && last.blend == style.blend
            {
                last.range.end = index + 1;
            } else {
                self.batches.push(Batch {
                    image,
                    blend: style.blend,
                    range: index..index + 1,
                });
            }
        }
        if self.instances.len() > self.capacity {
            self.capacity = self.instances.len().next_power_of_two();
            self.buffer = buffer(&gpu.device, self.capacity);
        }
        if !self.instances.is_empty() {
            gpu.queue
                .write_buffer(&self.buffer, 0, bytemuck::cast_slice(&self.instances));
        }
    }
    pub(crate) fn release_graded(&mut self) {
        self.graded = None;
    }

    pub(crate) fn encode(
        &mut self,
        gpu: &GpuContext,
        share: Option<&wgpu::TextureView>,
        encoder: &mut wgpu::CommandEncoder,
        scene: &SceneTarget,
        sprites: &SpriteBatcher,
    ) -> u32 {
        if self.batches.is_empty() {
            return 0;
        }
        let pipelines = if share.is_some() {
            self.graded
                .get_or_insert_with(|| pipelines(&gpu.device, &self.shader, &self.layout, true))
        } else {
            &self.pipelines
        };
        let attachment = |view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })
        };
        let targets = [attachment(scene.color_view()), share.and_then(attachment)];
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("world2d_particles"),
            color_attachments: &targets[..if share.is_some() { 2 } else { 1 }],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        for batch in &self.batches {
            let texture = sprites
                .bind_group(batch.image, None)
                .expect("prepared image");
            pass.set_pipeline(match batch.blend {
                ParticleBlend::Alpha => &pipelines[0],
                ParticleBlend::Additive => &pipelines[1],
            });
            pass.set_bind_group(0, sprites.camera_bind_group(), &[]);
            pass.set_bind_group(1, texture, &[]);
            let stride = size_of::<Instance>() as u64;
            // Slice each run and start instances at zero (WebGL2 has no base-instance draw).
            pass.set_vertex_buffer(
                0,
                self.buffer.slice(
                    u64::from(batch.range.start) * stride..u64::from(batch.range.end) * stride,
                ),
            );
            pass.draw(0..4, 0..batch.range.len() as u32);
        }
        self.batches.len() as u32
    }
}
fn pipelines(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    graded: bool,
) -> [wgpu::RenderPipeline; 2] {
    let pipeline = |label, blend| {
        let target = |format| {
            Some(wgpu::ColorTargetState {
                format,
                blend: Some(blend),
                write_mask: wgpu::ColorWrites::ALL,
            })
        };
        let targets = [
            target(SceneTarget::COLOR_FORMAT),
            target(wgpu::TextureFormat::R8Unorm),
        ];
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor{
            label:Some(label), layout:Some(layout),
            vertex:wgpu::VertexState {
                module:shader,entry_point:Some("vs_main"),compilation_options:Default::default(),
                buffers:&[Some(wgpu::VertexBufferLayout{
                    array_stride:size_of::<Instance>() as u64,step_mode:wgpu::VertexStepMode::Instance,
                    attributes:&wgpu::vertex_attr_array![0=>Float32x4,1=>Float32x4,2=>Float32x4,3=>Float32x2,4=>Float32x4,5=>Unorm8x4,6=>Unorm8x4,7=>Unorm8x4],
                })]
            },
            primitive:wgpu::PrimitiveState{topology:wgpu::PrimitiveTopology::TriangleStrip,..Default::default()},
            depth_stencil:None,multisample:Default::default(),
            fragment:Some(wgpu::FragmentState {module:shader,entry_point:Some(if graded {"fs_graded"} else {"fs_main"}),compilation_options:Default::default(),
                targets:&targets[..if graded {2} else {1}]}),
            cache:None,multiview_mask:None,
        })
    };
    let alpha = pipeline("particles_alpha", wgpu::BlendState::ALPHA_BLENDING);
    let additive = pipeline(
        "particles_add",
        wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        },
    );
    [alpha, additive]
}

fn buffer(device: &wgpu::Device, n: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("particle_instances"),
        size: (n * size_of::<Instance>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}
