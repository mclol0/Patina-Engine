//! The `Ui` phase (ADR-0004): retained-UI quads are drawn into their own integer-scaled canvas
//! ([`UiTarget`]) and composited crisp-nearest over the output.
//!
//! A UI crate (for example `engine_ui`) writes an [`ExtractedUi`] draw list into the render
//! world during `Stage::Extract`. Quads are in **UI pixels**: `(0, 0)` is the top-left corner of
//! the output, +Y is down, and one UI pixel covers `UiTarget::scale × UiTarget::scale` output
//! pixels. Quads are drawn in list order (painter's algorithm); positions and sizes are whole
//! UI pixels, so every UI texel lands on an exact `S × S` block of the output.

use bytemuck::{Pod, Zeroable};
use engine_assets::{AssetServer, Handle, ImageAsset};
use engine_core::Color;
use glam::{IVec2, Mat2, UVec2, Vec2, Vec3};

use crate::components::SpriteRect;
use crate::extract::ExtractedSprite;
use crate::gpu::GpuContext;
use crate::math::{SceneView, SpriteSortKey};
use crate::phases::UiTarget;
use crate::scene_target::SceneTarget;
use crate::sprite_batch::{SpriteBatcher, SpritePrepareStats};

/// One textured UI rectangle in UI pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct UiQuad {
    /// Straight-alpha `RGBA8` image to sample.
    pub image: Handle<ImageAsset>,
    /// Source rectangle inside the image; `None` uses the whole image.
    pub source: Option<SpriteRect>,
    /// Top-left corner of the destination in whole UI pixels.
    pub position: IVec2,
    /// Destination size in UI pixels. When it differs from the source size the source is
    /// stretched with nearest sampling (9-slice stretch edges, solid fills from a 1×1 image).
    pub size: UVec2,
    /// Multiplied with every texel (raw sRGB, straight alpha). `WHITE` is exact.
    pub tint: Color,
    /// Mirror horizontally.
    pub flip_x: bool,
    /// Mirror vertically.
    pub flip_y: bool,
}

impl UiQuad {
    /// A quad drawing `source` of `image` unscaled at `position`.
    pub fn new(image: Handle<ImageAsset>, source: SpriteRect, position: IVec2) -> Self {
        Self {
            image,
            source: Some(source),
            position,
            size: source.size(),
            tint: Color::WHITE,
            flip_x: false,
            flip_y: false,
        }
    }

    /// Builder: sets the destination size (stretching the source).
    #[must_use]
    pub fn with_size(mut self, size: UVec2) -> Self {
        self.size = size;
        self
    }

    /// Builder: sets the tint.
    #[must_use]
    pub fn with_tint(mut self, tint: Color) -> Self {
        self.tint = tint;
        self
    }

    /// Converts the quad into a sprite snapshot for the batcher. `order` becomes the sort key,
    /// so the batcher keeps list order (consecutive quads of one image still share a batch).
    /// `image_size` is needed to resolve a `None` source; returns `None` for empty quads.
    pub fn to_extracted(&self, order: u32, image_size: UVec2) -> Option<ExtractedSprite> {
        let source = self
            .source
            .unwrap_or_else(|| SpriteRect::new(0, 0, image_size.x, image_size.y));
        if source.width == 0 || source.height == 0 || self.size.x == 0 || self.size.y == 0 {
            return None;
        }
        let scale = Vec2::new(
            self.size.x as f32 / source.width as f32,
            self.size.y as f32 / source.height as f32,
        );
        Some(ExtractedSprite {
            image: self.image.clone(),
            source_rect: Some(source),
            flip_x: self.flip_x,
            flip_y: self.flip_y,
            tint: self.tint,
            pivot: Vec2::ZERO,
            palette: None,
            translation: Vec3::new(self.position.x as f32, self.position.y as f32, 0.0),
            linear: Mat2::from_diagonal(scale),
            sort_key: SpriteSortKey::from_parts(0, 0.0, order as f32, 0),
            stable_id: u64::from(order),
            mask_interaction: engine_core::SpriteMaskInteraction::NONE,
        })
    }
}

/// UI draw list for the current frame, stored in the render world. The UI crate's extract
/// system clears and refills it every frame; without it the `Ui` phase draws nothing.
#[derive(Debug, Clone, Default)]
pub struct ExtractedUi {
    /// Quads in painter's order (first drawn first).
    pub quads: Vec<UiQuad>,
    /// Optional explicit UI scale overriding `ViewportConfig::ui_scale` / the world scale for
    /// this frame (the UI crate passes the scale its layout was computed for).
    pub scale: Option<u32>,
}

/// Uniform block of `ui_composite.wgsl` (32 bytes, std140-compatible).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct UiCompositeUniform {
    /// Output size in physical pixels.
    pub surface_size: [f32; 2],
    /// UI canvas size in UI pixels.
    pub ui_size: [i32; 2],
    /// Integer UI scale.
    pub scale: i32,
    /// `1` when the output is sRGB (the shader pre-linearises), else `0`.
    pub srgb_output: u32,
    /// Padding.
    pub _pad: [u32; 2],
}

impl UiCompositeUniform {
    /// Builds the uniform for an output of `surface_size` pixels.
    pub fn new(surface_size: UVec2, target: &UiTarget, srgb_output: bool) -> Self {
        Self {
            surface_size: surface_size.as_vec2().to_array(),
            ui_size: target.logical_size.as_ivec2().to_array(),
            scale: target.scale.max(1) as i32,
            srgb_output: u32::from(srgb_output),
            _pad: [0; 2],
        }
    }
}

/// UI pixel shown at output pixel `pixel`, or `None` outside the canvas. Mirrors
/// `ui_composite.wgsl` exactly.
pub fn ui_source_pixel(target: &UiTarget, pixel: IVec2) -> Option<IVec2> {
    let ui = pixel.div_euclid(IVec2::splat(target.scale.max(1) as i32));
    let size = target.logical_size.as_ivec2();
    (pixel.x >= 0 && pixel.y >= 0 && ui.x < size.x && ui.y < size.y).then_some(ui)
}

/// Scene view placing UI pixel `(0, 0)` on the canvas texel `(1, 1)` (inside the margin).
pub(crate) fn ui_view(logical_size: UVec2) -> SceneView {
    let logical_size = logical_size.max(UVec2::ONE);
    SceneView::new((logical_size / 2).as_vec2(), 1, logical_size)
}

/// GPU state of the `Ui` phase: the canvas, a sprite batcher and per-format composites.
#[derive(Debug)]
pub(crate) struct UiLayer {
    canvas: SceneTarget,
    batcher: SpriteBatcher,
    composites: Vec<UiCompositePass>,
    sprites: Vec<ExtractedSprite>,
}

impl UiLayer {
    pub(crate) fn new(gpu: &GpuContext, logical_size: UVec2) -> Self {
        Self {
            canvas: SceneTarget::new(&gpu.device, logical_size),
            batcher: SpriteBatcher::new(gpu),
            composites: Vec::new(),
            sprites: Vec::new(),
        }
    }

    pub(crate) fn invalidate_image(&mut self, image: u64) {
        self.batcher.invalidate_image(image);
    }

    /// Converts and uploads `ui` for a canvas of `target.logical_size`.
    pub(crate) fn prepare(
        &mut self,
        gpu: &GpuContext,
        target: &UiTarget,
        ui: &ExtractedUi,
        assets: &AssetServer,
    ) -> SpritePrepareStats {
        self.canvas.ensure_size(&gpu.device, target.logical_size);
        self.sprites.clear();
        let mut missing = 0;
        for (order, quad) in ui.quads.iter().enumerate() {
            let size = match quad.source {
                Some(_) => UVec2::ONE,
                None => match assets.get(&quad.image) {
                    Some(image) => UVec2::new(image.width, image.height),
                    None => {
                        missing += 1;
                        continue;
                    }
                },
            };
            if let Some(sprite) = quad.to_extracted(order as u32, size) {
                self.sprites.push(sprite);
            }
        }
        let view = ui_view(target.logical_size);
        let mut stats = self.batcher.prepare(gpu, &view, &self.sprites, assets);
        stats.missing_image += missing;
        stats.submitted += missing;
        stats
    }

    /// Records the canvas pass and the composite over `output`. Returns the draw calls.
    pub(crate) fn encode(
        &mut self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        output: &wgpu::TextureView,
        output_format: wgpu::TextureFormat,
        uniform: &UiCompositeUniform,
    ) -> u32 {
        let mut draws = {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ui_canvas_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: self.canvas.color_view(),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: self.canvas.depth_view(),
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0),
                        store: wgpu::StoreOp::Discard,
                    }),
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.batcher.draw(&mut pass)
        };
        let index = match self
            .composites
            .iter()
            .position(|c| c.format == output_format)
        {
            Some(i) => i,
            None => {
                self.composites
                    .push(UiCompositePass::new(&gpu.device, output_format));
                self.composites.len() - 1
            }
        };
        let composite = &mut self.composites[index];
        composite.prepare(&gpu.device, &gpu.queue, &self.canvas, uniform);
        composite.encode(encoder, output);
        draws += 1;
        draws
    }
}

#[derive(Debug)]
struct UiCompositePass {
    format: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    uniform_buffer: wgpu::Buffer,
    bind_group: Option<(u64, wgpu::BindGroup)>,
}

impl UiCompositePass {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ui_composite_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/ui_composite.wgsl").into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ui_composite_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<
                            UiCompositeUniform,
                        >() as u64),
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
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ui_composite_layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let premultiplied = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ui_composite_pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState {
                        color: premultiplied,
                        alpha: premultiplied,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ui_composite_uniform"),
            size: std::mem::size_of::<UiCompositeUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            format,
            pipeline,
            bind_group_layout,
            uniform_buffer,
            bind_group: None,
        }
    }

    fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        canvas: &SceneTarget,
        uniform: &UiCompositeUniform,
    ) {
        queue.write_buffer(&self.uniform_buffer, 0, bytemuck::bytes_of(uniform));
        if self
            .bind_group
            .as_ref()
            .is_none_or(|(generation, _)| *generation != canvas.generation())
        {
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("ui_composite_bg"),
                layout: &self.bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.uniform_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(canvas.color_view()),
                    },
                ],
            });
            self.bind_group = Some((canvas.generation(), bind_group));
        }
    }

    fn encode(&self, encoder: &mut wgpu::CommandEncoder, output: &wgpu::TextureView) {
        let Some((_, bind_group)) = &self.bind_group else {
            return;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ui_composite_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: output,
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
        pass.set_bind_group(0, bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instance::pack_sprite_instance;

    #[test]
    fn uniform_matches_wgsl_layout() {
        assert_eq!(std::mem::size_of::<UiCompositeUniform>(), 32);
        assert_eq!(std::mem::offset_of!(UiCompositeUniform, ui_size), 8);
        assert_eq!(std::mem::offset_of!(UiCompositeUniform, scale), 16);
        assert_eq!(std::mem::offset_of!(UiCompositeUniform, srgb_output), 20);
    }

    #[test]
    fn ui_view_maps_ui_origin_to_the_first_inner_texel() {
        let view = ui_view(UVec2::new(641, 361));
        assert_eq!(view.world_to_target(Vec2::ZERO), Vec2::ONE);
        assert_eq!(
            view.world_to_target(Vec2::new(640.0, 360.0)),
            Vec2::new(641.0, 361.0)
        );
    }

    #[test]
    fn quads_keep_list_order_and_stretch_to_whole_pixels() {
        let mut server = AssetServer::new("");
        let image = server.insert(ImageAsset::solid(3, 3, [255; 4]));
        let quad = UiQuad::new(image, SpriteRect::new(1, 1, 1, 1), IVec2::new(7, 9))
            .with_size(UVec2::new(13, 5));
        let a = quad.to_extracted(4, UVec2::ONE).unwrap();
        let b = quad.to_extracted(5, UVec2::ONE).unwrap();
        assert!(a.sort_key < b.sort_key);
        let inst = pack_sprite_instance(&a, UVec2::new(3, 3)).unwrap();
        assert_eq!(inst.origin, [7.0, 9.0]);
        assert_eq!(inst.axis_x, [13.0, 0.0]);
        assert_eq!(inst.axis_y, [0.0, 5.0]);
        assert!(
            quad.clone()
                .with_size(UVec2::ZERO)
                .to_extracted(0, UVec2::ONE)
                .is_none()
        );
    }

    #[test]
    fn ui_source_pixel_matches_integer_scale() {
        let target = UiTarget {
            logical_size: UVec2::new(10, 5),
            scale: 3,
        };
        assert_eq!(
            ui_source_pixel(&target, IVec2::new(0, 0)),
            Some(IVec2::ZERO)
        );
        assert_eq!(
            ui_source_pixel(&target, IVec2::new(29, 14)),
            Some(IVec2::new(9, 4))
        );
        assert_eq!(ui_source_pixel(&target, IVec2::new(30, 0)), None);
        assert_eq!(ui_source_pixel(&target, IVec2::new(-1, 0)), None);
    }
}
