//! `PostLights`: additive 2D point lights evaluated per art texel on `PostTarget` (ADR-0006 §8).

use bytemuck::{Pod, Zeroable};
use glam::Vec2;

use crate::gpu::GpuContext;
use crate::look::ExtractedLight;
use crate::math::SceneView;
use crate::post::PostTarget;

pub(crate) const LIGHTS_WGSL: &str = concat!(
    include_str!("shaders/post_common.wgsl"),
    "\n",
    include_str!("shaders/lights.wgsl")
);

const INITIAL_LIGHT_CAPACITY: usize = 32;

/// Per-instance light vertex payload (32 bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct LightInstance {
    pub center: [f32; 2],
    pub radius: f32,
    pub bands: f32,
    pub color: [f32; 4],
}

impl LightInstance {
    pub const ATTRIBUTES: [wgpu::VertexAttribute; 3] =
        wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4];

    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: 32,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

/// Band intensity at `distance` world px (mirror of `fs_light`).
pub fn light_band(distance: f32, radius: f32, bands: u32) -> f32 {
    let t = (1.0 - distance / radius.max(1e-4)).clamp(0.0, 1.0);
    let b = bands.max(1) as f32;
    (t * b).ceil() / b
}

/// Snaps each centre to whole scene texels exactly like sprite origins (`instance.rs`),
/// culls the disc (+1 texel) against `SceneView::world_bounds`, and bakes `global` intensity in.
pub(crate) fn light_instances(
    lights: &[ExtractedLight],
    global: f32,
    view: &SceneView,
    out: &mut Vec<LightInstance>,
) {
    out.clear();
    if global <= 0.0 {
        return;
    }
    let z = view.zoom.max(1) as f32;
    let (min, max) = view.world_bounds();
    for l in lights {
        let center = (l.position * z + Vec2::splat(0.5)).floor() / z;
        let reach = l.radius + 1.0 / z;
        if center.x + reach <= min.x
            || center.x - reach >= max.x
            || center.y + reach <= min.y
            || center.y - reach >= max.y
        {
            continue;
        }
        out.push(LightInstance {
            center: center.to_array(),
            radius: l.radius,
            bands: l.bands.max(1) as f32,
            color: [
                l.color[0] * global,
                l.color[1] * global,
                l.color[2] * global,
                1.0,
            ],
        });
    }
}

fn create_light_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("post_lights_instances"),
        size: (capacity.max(1) * std::mem::size_of::<LightInstance>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[derive(Debug)]
pub(crate) struct LightsPass {
    pipeline: wgpu::RenderPipeline,
    buffer: wgpu::Buffer,
    capacity: usize,
    count: u32,
}

impl LightsPass {
    pub(crate) fn new(gpu: &GpuContext, post_view_bgl: &wgpu::BindGroupLayout) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post_lights_shader"),
            source: wgpu::ShaderSource::Wgsl(LIGHTS_WGSL.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post_lights_layout"),
            bind_group_layouts: &[Some(post_view_bgl)],
            immediate_size: 0,
        });
        const ADD: wgpu::BlendComponent = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("post_lights_pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_light"),
                compilation_options: Default::default(),
                buffers: &[Some(LightInstance::layout())],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_light"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: PostTarget::FORMAT,
                    blend: Some(wgpu::BlendState {
                        color: ADD,
                        alpha: ADD,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            buffer: create_light_buffer(device, INITIAL_LIGHT_CAPACITY),
            capacity: INITIAL_LIGHT_CAPACITY,
            count: 0,
        }
    }

    pub(crate) fn upload(&mut self, gpu: &GpuContext, instances: &[LightInstance]) {
        self.count = instances.len() as u32;
        if instances.is_empty() {
            return;
        }
        if instances.len() > self.capacity {
            self.capacity = instances.len().next_power_of_two();
            self.buffer = create_light_buffer(&gpu.device, self.capacity);
        }
        gpu.queue
            .write_buffer(&self.buffer, 0, bytemuck::cast_slice(instances));
    }

    pub(crate) fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        post_view_bg: &wgpu::BindGroup,
        scissor: [u32; 4],
    ) -> u32 {
        if self.count == 0 {
            return 0;
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("post_lights_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, post_view_bg, &[]);
        pass.set_scissor_rect(scissor[0], scissor[1], scissor[2], scissor[3]);
        let bytes = u64::from(self.count) * std::mem::size_of::<LightInstance>() as u64;
        pass.set_vertex_buffer(0, self.buffer.slice(..bytes));
        pass.draw(0..4, 0..self.count);
        1
    }
}

#[cfg(test)]
mod tests {
    use engine_assets::{AssetServer, ImageAsset};
    use engine_core::{Color, RenderLayer};
    use glam::{Mat2, UVec2, Vec3};

    use super::*;
    use crate::extract::ExtractedSprite;
    use crate::instance::pack_sprite_instance_for_zoom;
    use crate::math::SpriteSortKey;

    #[test]
    fn light_instance_is_32_bytes() {
        assert_eq!(std::mem::size_of::<LightInstance>(), 32);
        assert_eq!(std::mem::offset_of!(LightInstance, center), 0);
        assert_eq!(std::mem::offset_of!(LightInstance, radius), 8);
        assert_eq!(std::mem::offset_of!(LightInstance, bands), 12);
        assert_eq!(std::mem::offset_of!(LightInstance, color), 16);
    }

    #[test]
    fn light_band_has_four_steps() {
        assert_eq!(light_band(0.0, 10.0, 4), 1.0);
        assert_eq!(light_band(7.4, 10.0, 4), 0.5);
        assert_eq!(light_band(9.9, 10.0, 4), 0.25);
        assert_eq!(light_band(10.0, 10.0, 4), 0.0);
        let mut seen = Vec::new();
        for i in 0..1000 {
            let v = light_band(i as f32 * 0.01, 10.0, 4);
            if v > 0.0 && !seen.contains(&v.to_bits()) {
                seen.push(v.to_bits());
            }
        }
        seen.sort();
        let mut want = [0.25f32, 0.5, 0.75, 1.0].map(f32::to_bits).to_vec();
        want.sort();
        assert_eq!(seen, want);
    }

    #[test]
    fn lights_are_culled_and_scaled() {
        let view = SceneView::new(Vec2::new(50.0, 50.0), 1, UVec2::new(100, 100));
        let lights = [
            ExtractedLight {
                position: Vec2::new(50.0, 50.0),
                color: [1.0, 0.5, 0.25, 1.0],
                radius: 20.0,
                bands: 4,
            },
            // Far outside view (bounds -1..101):
            ExtractedLight {
                position: Vec2::new(200.0, 50.0),
                color: [1.0, 1.0, 1.0, 1.0],
                radius: 10.0,
                bands: 4,
            },
        ];
        let mut out = Vec::new();
        light_instances(&lights, 0.5, &view, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].color, [0.5, 0.25, 0.125, 1.0]);

        light_instances(&lights, 0.0, &view, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn light_centre_snaps_like_sprites() {
        let mut server = AssetServer::new("");
        let img = server.insert(ImageAsset::solid(1, 1, [255; 4]));
        for zoom in [1u32, 2] {
            let view = SceneView::new(Vec2::new(50.0, 50.0), zoom, UVec2::new(200, 200));
            for i in 0..50 {
                let pos = Vec2::new(10.0 + i as f32 * 0.37, 12.0 + i as f32 * 0.53);
                let spr = ExtractedSprite {
                    image: img.clone(),
                    source_rect: None,
                    flip_x: false,
                    flip_y: false,
                    tint: Color::WHITE,
                    pivot: Vec2::ZERO,
                    palette: None,
                    translation: Vec3::new(pos.x, pos.y, 0.0),
                    linear: Mat2::IDENTITY,
                    sort_key: SpriteSortKey::new(RenderLayer::ACTORS, None, pos.y),
                    stable_id: 1,
                    mask_interaction: Default::default(),
                };
                let packed = pack_sprite_instance_for_zoom(&spr, UVec2::ONE, zoom).unwrap();
                let mut out = Vec::new();
                light_instances(
                    &[ExtractedLight {
                        position: pos,
                        color: [1.0; 4],
                        radius: 16.0,
                        bands: 4,
                    }],
                    1.0,
                    &view,
                    &mut out,
                );
                assert_eq!(out[0].center, packed.origin, "zoom={zoom}, pos={pos:?}");
            }
        }
    }
}
