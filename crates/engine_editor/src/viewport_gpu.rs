//! Offscreen `wgpu` Render-to-Texture Viewport (`EDITOR_DESIGN.md` `S5`).
//!
//! Exposes `ViewportRenderTarget` (`Rgba8UnormSrgb` `render_view` for scene rendering +
//! gamma-space `Rgba8Unorm` `egui_view` registered with `egui_wgpu::Renderer` for zero double-gamma)
//! and `WgpuViewportRenderer` (procedural pixel-art tile/character atlas + instanced quad WGSL pass).

use bytemuck::{Pod, Zeroable};
use engine_core::{Entity, Transform};
use engine_ecs::Name;
use glam::{IVec2, Vec2};
use serde_json::Value;
use wgpu::util::DeviceExt;

use crate::sample::{PlayerSpawn, STUDIO_TILE_PALETTE, SampleNpc, SampleProp};
use crate::state::{GridProjection, StudioState, StudioTool, extract_xy};

/// External viewport render target (`S5`) shared between `egui_wgpu` and the engine renderer.
pub struct ViewportRenderTarget {
    /// Underlying GPU texture (`Rgba8Unorm` with `Rgba8UnormSrgb` view capability).
    pub texture: wgpu::Texture,
    /// Linear-to-sRGB hardware encoding view (`Rgba8UnormSrgb`) passed to scene render passes
    /// (matches `engine_render::RenderTarget::External { view, size, format: Rgba8UnormSrgb }`).
    pub render_view: wgpu::TextureView,
    /// Gamma-space view (`Rgba8Unorm`) sampled by `egui_wgpu` without double-gamma washout.
    pub egui_view: wgpu::TextureView,
    /// Registered `egui::TextureId` displayed inside the Viewport panel.
    pub egui_texture_id: egui::TextureId,
    /// Current target width in physical pixels.
    pub width: u32,
    /// Current target height in physical pixels.
    pub height: u32,
}

impl ViewportRenderTarget {
    /// Format used by scene render pipelines targeting `self.render_view`.
    pub const RENDER_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

    /// Allocates and registers a new offscreen viewport render target.
    pub fn new(
        device: &wgpu::Device,
        egui_renderer: &mut egui_wgpu::Renderer,
        width: u32,
        height: u32,
    ) -> Self {
        let width = width.clamp(64, 4096);
        let height = height.clamp(64, 4096);
        let (texture, render_view, egui_view) =
            create_viewport_texture_and_views(device, width, height);
        let egui_texture_id =
            egui_renderer.register_native_texture(device, &egui_view, wgpu::FilterMode::Nearest);
        Self {
            texture,
            render_view,
            egui_view,
            egui_texture_id,
            width,
            height,
        }
    }

    /// Resizes the offscreen texture if `(width, height)` changed and rebinds `self.egui_texture_id`.
    pub fn ensure_size(
        &mut self,
        device: &wgpu::Device,
        egui_renderer: &mut egui_wgpu::Renderer,
        width: u32,
        height: u32,
    ) {
        let width = width.clamp(64, 4096);
        let height = height.clamp(64, 4096);
        if self.width == width && self.height == height {
            return;
        }
        let (texture, render_view, egui_view) =
            create_viewport_texture_and_views(device, width, height);
        egui_renderer.update_egui_texture_from_wgpu_texture(
            device,
            &egui_view,
            wgpu::FilterMode::Nearest,
            self.egui_texture_id,
        );
        self.texture = texture;
        self.render_view = render_view;
        self.egui_view = egui_view;
        self.width = width;
        self.height = height;
    }
}

fn create_viewport_texture_and_views(
    device: &wgpu::Device,
    width: u32,
    height: u32,
) -> (wgpu::Texture, wgpu::TextureView, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("patina_studio_viewport_texture"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureFormat::Rgba8UnormSrgb,
        ],
    });
    let render_view = texture.create_view(&wgpu::TextureViewDescriptor {
        label: Some("patina_studio_viewport_srgb_render_view"),
        format: Some(wgpu::TextureFormat::Rgba8UnormSrgb),
        ..Default::default()
    });
    let egui_view = texture.create_view(&wgpu::TextureViewDescriptor {
        label: Some("patina_studio_viewport_gamma_egui_view"),
        format: Some(wgpu::TextureFormat::Rgba8Unorm),
        ..Default::default()
    });
    (texture, render_view, egui_view)
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ViewportUniforms {
    camera_center: [f32; 2],
    viewport_size: [f32; 2],
    zoom_scale: f32,
    _pad: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct QuadInstance {
    world_min: [f32; 2],
    world_size: [f32; 2],
    uv_min: [f32; 2],
    uv_max: [f32; 2],
    tint: [f32; 4],
    shape_flags: [f32; 4], // [0] = 1.0 for 2:1 isometric diamond clip, 2.0 for diamond outline
}

const ATLAS_W: u32 = 256;
const ATLAS_H: u32 = 64;
const CELL_PX: u32 = 16;

const VIEWPORT_WGSL: &str = r#"
struct Uniforms {
    camera_center: vec2<f32>,
    viewport_size: vec2<f32>,
    zoom_scale: f32,
    _pad0: f32,
    _pad1: f32,
    _pad2: f32,
};

@group(0) @binding(0) var<uniform> u_view: Uniforms;
@group(0) @binding(1) var t_atlas: texture_2d<f32>;
@group(0) @binding(2) var s_atlas: sampler;

struct InstanceIn {
    @location(0) world_min: vec2<f32>,
    @location(1) world_size: vec2<f32>,
    @location(2) uv_min: vec2<f32>,
    @location(3) uv_max: vec2<f32>,
    @location(4) tint: vec4<f32>,
    @location(5) shape_flags: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) tint: vec4<f32>,
    @location(2) local_uv: vec2<f32>,
    @location(3) shape_mode: f32,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, inst: InstanceIn) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );
    let c = corners[vid];
    let world_pos = inst.world_min + c * inst.world_size;
    let screen_px = (world_pos - u_view.camera_center) * u_view.zoom_scale + u_view.viewport_size * 0.5;
    let ndc = vec2<f32>(
        (screen_px.x / u_view.viewport_size.x) * 2.0 - 1.0,
        1.0 - (screen_px.y / u_view.viewport_size.y) * 2.0,
    );

    var out: VsOut;
    out.clip_pos = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = mix(inst.uv_min, inst.uv_max, c);
    out.tint = inst.tint;
    out.local_uv = c;
    out.shape_mode = inst.shape_flags.x;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let manhattan = abs(in.local_uv.x - 0.5) + abs(in.local_uv.y - 0.5);
    if (in.shape_mode > 0.5 && manhattan > 0.5) {
        discard;
    }
    if (in.shape_mode > 1.5 && manhattan < 0.455) {
        discard;
    }
    let texel = textureSample(t_atlas, s_atlas, in.uv);
    var out_col = texel * in.tint;
    if (in.shape_mode > 0.5 && in.shape_mode < 1.5 && manhattan > 0.468) {
        out_col = vec4<f32>(out_col.rgb * 0.78, out_col.a);
    }
    if (out_col.a <= 0.005) {
        discard;
    }
    return out_col;
}
"#;

/// Built-in pixel-crisp `wgpu` scene & gizmo renderer targeting `ViewportRenderTarget`.
pub struct WgpuViewportRenderer {
    pipeline: wgpu::RenderPipeline,
    uniform_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    instance_buffer: wgpu::Buffer,
    instance_capacity: usize,
    instances: Vec<QuadInstance>,
}

impl WgpuViewportRenderer {
    /// Compiles the WGSL instanced sprite/tile pipeline and uploads the procedural starter atlas.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("patina_studio_viewport_shader"),
            source: wgpu::ShaderSource::Wgsl(VIEWPORT_WGSL.into()),
        });

        let atlas_rgba = build_procedural_atlas_rgba();
        let atlas_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("patina_studio_starter_atlas"),
            size: wgpu::Extent3d {
                width: ATLAS_W,
                height: ATLAS_H,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &atlas_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &atlas_rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(ATLAS_W * 4),
                rows_per_image: Some(ATLAS_H),
            },
            wgpu::Extent3d {
                width: ATLAS_W,
                height: ATLAS_H,
                depth_or_array_layers: 1,
            },
        );
        let atlas_view = atlas_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let atlas_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("patina_studio_nearest_sampler"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let uniform_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("patina_studio_viewport_uniforms"),
            contents: bytemuck::bytes_of(&ViewportUniforms::zeroed()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("patina_studio_viewport_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("patina_studio_viewport_bg"),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&atlas_sampler),
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("patina_studio_viewport_pl"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("patina_studio_viewport_pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<QuadInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x2,
                        1 => Float32x2,
                        2 => Float32x2,
                        3 => Float32x2,
                        4 => Float32x4,
                        5 => Float32x4,
                    ],
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: ViewportRenderTarget::RENDER_FORMAT,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });

        let instance_capacity = 8192;
        let instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("patina_studio_viewport_instances"),
            size: (instance_capacity * std::mem::size_of::<QuadInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            pipeline,
            uniform_buffer,
            bind_group,
            instance_buffer,
            instance_capacity,
            instances: Vec::with_capacity(2048),
        }
    }

    /// Renders `studio` (authoring scene OR live `PreviewSession` world) into `target.render_view`.
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &ViewportRenderTarget,
        studio: &StudioState,
        hovered_world: Option<Vec2>,
    ) {
        self.instances.clear();

        let vp_size = Vec2::new(target.width as f32, target.height as f32);
        let zoom = studio.camera.scale().max(0.1);
        let ts = studio.doc.tile_size.max(1) as f32;
        let is_iso = studio.camera.projection == GridProjection::Isometric2to1;

        let (min_tx, max_tx, min_ty, max_ty) = if is_iso {
            let corners = [
                studio.camera.screen_to_world(Vec2::ZERO, vp_size, ts),
                studio
                    .camera
                    .screen_to_world(Vec2::new(vp_size.x, 0.0), vp_size, ts),
                studio
                    .camera
                    .screen_to_world(Vec2::new(0.0, vp_size.y), vp_size, ts),
                studio.camera.screen_to_world(vp_size, vp_size, ts),
            ];
            let mut min_l = corners[0];
            let mut max_l = corners[0];
            for c in &corners[1..] {
                min_l = min_l.min(*c);
                max_l = max_l.max(*c);
            }
            (
                ((min_l.x / ts).floor() as i32 - 2).max(-64),
                ((max_l.x / ts).ceil() as i32 + 2).min(64),
                ((min_l.y / ts).floor() as i32 - 2).max(-64),
                ((max_l.y / ts).ceil() as i32 + 2).min(64),
            )
        } else {
            let half_world = (vp_size * 0.5) / zoom + Vec2::splat(ts * 2.0);
            let world_min = studio.camera.center_world - half_world;
            let world_max = studio.camera.center_world + half_world;
            (
                (world_min.x / ts).floor() as i32,
                (world_max.x / ts).ceil() as i32,
                (world_min.y / ts).floor() as i32,
                (world_max.y / ts).ceil() as i32,
            )
        };

        let tile_box = |tx: i32, ty: i32| -> (Vec2, Vec2, f32) {
            if is_iso {
                let top_center = studio
                    .camera
                    .logical_to_view(Vec2::new(tx as f32 * ts, ty as f32 * ts), ts);
                // Diamond spans [top_center.x - ts/2 .. top_center.x + ts/2] horizontally, [top_center.y .. top_center.y + ts/2] vertically!
                (
                    Vec2::new(top_center.x - ts * 0.5, top_center.y),
                    Vec2::new(ts, ts * 0.5),
                    1.0,
                )
            } else {
                (
                    Vec2::new(tx as f32 * ts, ty as f32 * ts),
                    Vec2::splat(ts),
                    0.0,
                )
            }
        };

        // 1. Subtle studio canvas checkerboard on unpainted tiles (Edit mode only).
        if studio.pie.is_none() {
            for ty in min_ty..=max_ty {
                for tx in min_tx..=max_tx {
                    let odd = (tx + ty).rem_euclid(2) == 1;
                    let c = if odd {
                        srgb_u8_to_linear([24, 30, 40, 255])
                    } else {
                        srgb_u8_to_linear([20, 25, 34, 255])
                    };
                    let (bmin, bsize, mode) = tile_box(tx, ty);
                    self.push_solid_rect_shaped(bmin, bsize, c, mode);
                }
            }
        }

        // 2. Render visible Ground and Decor tile layers.
        for layer in &studio.doc.tile_layers {
            if layer.name == "Collision" {
                continue;
            }
            let visible = studio
                .layer_visibility
                .get(&layer.name)
                .copied()
                .unwrap_or(true);
            if !visible {
                continue;
            }
            for ty in min_ty..=max_ty {
                for tx in min_tx..=max_tx {
                    let tid = layer.get_tile(IVec2::new(tx, ty));
                    if tid > 0 {
                        let col_idx = ((tid - 1).clamp(0, 7)) as u32;
                        let (bmin, bsize, mode) = tile_box(tx, ty);
                        self.push_atlas_cell_shaped(
                            bmin,
                            bsize,
                            col_idx,
                            0,
                            [1.0, 1.0, 1.0, 1.0],
                            mode,
                        );
                    }
                }
            }
        }

        // 3. Optional Collision overlay (when toggled or actively painting Collision).
        let draw_collision = studio.pie.is_none()
            && (studio.camera.show_collision || studio.active_layer == "Collision");
        if draw_collision && let Some(col_layer) = studio.doc.layer("Collision") {
            for ty in min_ty..=max_ty {
                for tx in min_tx..=max_tx {
                    if col_layer.get_tile(IVec2::new(tx, ty)) != 0 {
                        let (bmin, bsize, mode) = tile_box(tx, ty);
                        self.push_atlas_cell_shaped(bmin, bsize, 7, 1, [1.0, 1.0, 1.0, 0.72], mode);
                    }
                }
            }
        }

        // 4. Optional crisp tile grid lines (Edit mode).
        if studio.camera.show_grid && studio.pie.is_none() && !is_iso {
            let line_w = (1.0 / zoom).max(0.75);
            let grid_col = srgb_u8_to_linear([74, 92, 118, 90]);
            let axis_col = srgb_u8_to_linear([46, 196, 166, 165]);
            for tx in min_tx..=max_tx {
                let x = tx as f32 * ts;
                let c = if tx == 0 { axis_col } else { grid_col };
                self.push_solid_rect(
                    Vec2::new(x, min_ty as f32 * ts),
                    Vec2::new(line_w, (max_ty - min_ty + 1) as f32 * ts),
                    c,
                );
            }
            for ty in min_ty..=max_ty {
                let y = ty as f32 * ts;
                let c = if ty == 0 { axis_col } else { grid_col };
                self.push_solid_rect(
                    Vec2::new(min_tx as f32 * ts, y),
                    Vec2::new((max_tx - min_tx + 1) as f32 * ts, line_w),
                    c,
                );
            }
        } else if studio.camera.show_grid && studio.pie.is_none() && is_iso {
            let grid_col = srgb_u8_to_linear([74, 98, 128, 105]);
            for ty in min_ty..=max_ty {
                for tx in min_tx..=max_tx {
                    let (bmin, bsize, _) = tile_box(tx, ty);
                    self.push_solid_rect_shaped(bmin, bsize, grid_col, 2.0);
                }
            }
        }

        // 5. Collect and Y-sort entities (from isolated PreviewSession during Play, or SceneDocument during Edit!).
        struct DrawableEntity {
            scene_id: Option<engine_scene::SceneEntityId>,
            pos: Vec2,
            atlas_col: u32,
            scale: Vec2,
            tint: [f32; 4],
        }
        let mut drawables = Vec::new();

        if let Some(pie) = &studio.pie {
            let w = pie.session.world();
            for (e, tf) in w.query::<(Entity, &Transform)>().iter() {
                let pos = tf.position.truncate();
                let (atlas_col, scale, tint) = if let Ok(sp) = w.get::<&PlayerSpawn>(e) {
                    (0, Vec2::ONE, sp.tint)
                } else if w.get::<&SampleNpc>(e).is_ok() {
                    let is_ranger = w
                        .get::<&Name>(e)
                        .map(|n| n.0.contains("Ranger") || n.0.contains("Rowan"))
                        .unwrap_or(false);
                    (
                        if is_ranger { 2 } else { 1 },
                        Vec2::ONE,
                        [1.0, 1.0, 1.0, 1.0],
                    )
                } else if let Ok(prop) = w.get::<&SampleProp>(e) {
                    prop_visual(&prop.sprite_kind)
                } else {
                    (5, Vec2::ONE, [1.0, 1.0, 1.0, 1.0])
                };
                drawables.push(DrawableEntity {
                    scene_id: pie.session.map.ecs_to_scene.get(&e).copied(),
                    pos,
                    atlas_col,
                    scale,
                    tint,
                });
            }
        } else {
            for (&id, rec) in &studio.doc.entities {
                let Ok(resolved) = rec.resolve_components(&studio.registry, &studio.prefabs) else {
                    continue;
                };
                let visible = resolved
                    .get("engine.visibility")
                    .and_then(|v| v.get("visible"))
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                if !visible {
                    continue;
                }
                let pos = extract_xy(&resolved);
                let (atlas_col, scale, tint) = if let Some(sp) = resolved.get("sample.player_spawn")
                {
                    let t = sp
                        .get("tint")
                        .and_then(Value::as_array)
                        .map(|a| {
                            [
                                a.first().and_then(Value::as_f64).unwrap_or(0.22) as f32,
                                a.get(1).and_then(Value::as_f64).unwrap_or(0.82) as f32,
                                a.get(2).and_then(Value::as_f64).unwrap_or(0.72) as f32,
                                a.get(3).and_then(Value::as_f64).unwrap_or(1.0) as f32,
                            ]
                        })
                        .unwrap_or([0.22, 0.82, 0.72, 1.0]);
                    (0, Vec2::ONE, t)
                } else if resolved.contains_key("sample.npc") {
                    let is_ranger = rec.prefab.as_deref() == Some("npc.ranger");
                    (
                        if is_ranger { 2 } else { 1 },
                        Vec2::ONE,
                        [1.0, 1.0, 1.0, 1.0],
                    )
                } else if let Some(prop) = resolved.get("sample.prop") {
                    let kind = prop
                        .get("sprite_kind")
                        .and_then(Value::as_str)
                        .unwrap_or("oak_tree");
                    prop_visual(kind)
                } else {
                    (5, Vec2::ONE, [1.0, 1.0, 1.0, 1.0])
                };
                drawables.push(DrawableEntity {
                    scene_id: Some(id),
                    pos,
                    atlas_col,
                    scale,
                    tint,
                });
            }
        }

        drawables.sort_by(|a, b| {
            let ay = studio.camera.logical_to_view(a.pos, ts).y;
            let by = studio.camera.logical_to_view(b.pos, ts).y;
            ay.total_cmp(&by)
        });

        for d in &drawables {
            let size = Vec2::splat(ts) * d.scale;
            let view_anchor = if is_iso {
                // Center upright sprite on the center of its isometric diamond `(d.pos + ts/2, ts/2)`!
                let diamond_center = studio
                    .camera
                    .logical_to_view(d.pos + Vec2::splat(ts * 0.5), ts);
                Vec2::new(diamond_center.x - ts * 0.5, diamond_center.y - ts * 0.72)
            } else {
                d.pos
            };
            let draw_min = if d.scale.y > 1.05 {
                Vec2::new(
                    view_anchor.x - (size.x - ts) * 0.5,
                    view_anchor.y - (size.y - ts),
                )
            } else {
                view_anchor
            };
            // Contact shadow oval/bar beneath entity
            self.push_solid_rect(
                Vec2::new(view_anchor.x + ts * 0.16, view_anchor.y + ts * 0.78),
                Vec2::new(ts * 0.68, ts * 0.16),
                [0.0, 0.0, 0.0, 0.34],
            );
            self.push_atlas_cell(draw_min, size, d.atlas_col, 1, d.tint);

            if studio.pie.is_none() && studio.camera.show_bounds {
                let is_sel = d.scene_id.is_some() && d.scene_id == studio.selected_entity;
                if !is_sel {
                    self.push_outline_rect(
                        view_anchor,
                        Vec2::splat(ts),
                        (1.0 / zoom).max(1.0),
                        srgb_u8_to_linear([140, 198, 255, 85]),
                    );
                }
            }

            // Selected entity highlight & Move (W) X/Y gizmo handles
            if studio.pie.is_none() && d.scene_id.is_some() && d.scene_id == studio.selected_entity
            {
                let thick = (2.5 / zoom).max(1.5);
                self.push_outline_rect(
                    view_anchor - Vec2::splat(2.0),
                    Vec2::splat(ts + 4.0),
                    thick,
                    srgb_u8_to_linear([251, 191, 36, 255]),
                );
                if studio.active_tool == StudioTool::Move {
                    let center = view_anchor + Vec2::splat(ts * 0.5);
                    let bar = (3.5 / zoom).max(2.0);
                    // X arrow (red)
                    self.push_solid_rect(
                        Vec2::new(center.x, center.y - bar * 0.5),
                        Vec2::new(ts * 0.85, bar),
                        srgb_u8_to_linear([248, 113, 113, 255]),
                    );
                    // Y arrow (green)
                    self.push_solid_rect(
                        Vec2::new(center.x - bar * 0.5, center.y),
                        Vec2::new(bar, ts * 0.85),
                        srgb_u8_to_linear([52, 211, 153, 255]),
                    );
                }
            }
        }

        // 6. Hovered tile brush / placement preview ghost in Edit mode.
        if studio.pie.is_none()
            && let Some(hw) = hovered_world
        {
            let tc = studio.world_to_tile(hw);
            let (cell_min, cell_size, mode) = tile_box(tc.x, tc.y);
            match studio.active_tool {
                StudioTool::Brush | StudioTool::Fill => {
                    let col_idx = ((studio.selected_tile_id - 1).clamp(0, 7)) as u32;
                    self.push_atlas_cell_shaped(
                        cell_min,
                        cell_size,
                        col_idx,
                        0,
                        [1.0, 1.0, 1.0, 0.55],
                        mode,
                    );
                    if is_iso {
                        self.push_solid_rect_shaped(
                            cell_min,
                            cell_size,
                            srgb_u8_to_linear([46, 196, 166, 240]),
                            2.0,
                        );
                    } else {
                        self.push_outline_rect(
                            cell_min,
                            cell_size,
                            (2.0 / zoom).max(1.0),
                            srgb_u8_to_linear([46, 196, 166, 235]),
                        );
                    }
                }
                StudioTool::Eraser => {
                    if is_iso {
                        self.push_solid_rect_shaped(
                            cell_min,
                            cell_size,
                            srgb_u8_to_linear([248, 113, 113, 240]),
                            2.0,
                        );
                    } else {
                        self.push_outline_rect(
                            cell_min,
                            cell_size,
                            (2.0 / zoom).max(1.0),
                            srgb_u8_to_linear([248, 113, 113, 235]),
                        );
                    }
                }
                StudioTool::Select | StudioTool::Move => {
                    if is_iso {
                        self.push_solid_rect_shaped(
                            cell_min,
                            cell_size,
                            srgb_u8_to_linear([226, 232, 240, 150]),
                            2.0,
                        );
                    } else {
                        self.push_outline_rect(
                            cell_min,
                            cell_size,
                            (1.2 / zoom).max(1.0),
                            srgb_u8_to_linear([226, 232, 240, 110]),
                        );
                    }
                }
            }
        }

        // 7. 640×360 HD-2D game camera reference frame (`art-2p5d-4k` v2).
        if studio.camera.show_camera_frame && studio.pie.is_none() {
            let cam_size = Vec2::new(640.0, 360.0);
            self.push_outline_rect(
                studio.camera.center_world - cam_size * 0.5,
                cam_size,
                (2.0 / zoom).max(1.2),
                srgb_u8_to_linear([217, 155, 82, 185]),
            );
        }

        // Upload uniforms & instances and record the offscreen RenderPass!
        let uniforms = ViewportUniforms {
            camera_center: studio.camera.center_world.to_array(),
            viewport_size: vp_size.to_array(),
            zoom_scale: zoom,
            _pad: [0.0; 3],
        };
        queue.write_buffer(&self.uniform_buffer, 0, bytemuck::bytes_of(&uniforms));

        if self.instances.len() > self.instance_capacity {
            self.instance_capacity = self.instances.len().next_power_of_two();
            self.instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("patina_studio_viewport_instances_resized"),
                size: (self.instance_capacity * std::mem::size_of::<QuadInstance>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !self.instances.is_empty() {
            queue.write_buffer(
                &self.instance_buffer,
                0,
                bytemuck::cast_slice(&self.instances),
            );
        }

        let clear = if studio.pie.is_some() {
            wgpu::Color {
                r: 0.018,
                g: 0.032,
                b: 0.048,
                a: 1.0,
            }
        } else {
            wgpu::Color {
                r: 0.012,
                g: 0.016,
                b: 0.025,
                a: 1.0,
            }
        };

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("patina_studio_viewport_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.render_view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        if !self.instances.is_empty() {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.set_vertex_buffer(0, self.instance_buffer.slice(..));
            pass.draw(0..6, 0..self.instances.len() as u32);
        }
    }

    fn push_atlas_cell(
        &mut self,
        world_min: Vec2,
        world_size: Vec2,
        col: u32,
        row: u32,
        tint: [f32; 4],
    ) {
        self.push_atlas_cell_shaped(world_min, world_size, col, row, tint, 0.0);
    }

    fn push_atlas_cell_shaped(
        &mut self,
        world_min: Vec2,
        world_size: Vec2,
        col: u32,
        row: u32,
        tint: [f32; 4],
        shape_mode: f32,
    ) {
        let u0 = (col * CELL_PX) as f32 / ATLAS_W as f32;
        let v0 = (row * CELL_PX) as f32 / ATLAS_H as f32;
        let u1 = ((col + 1) * CELL_PX) as f32 / ATLAS_W as f32;
        let v1 = ((row + 1) * CELL_PX) as f32 / ATLAS_H as f32;
        self.instances.push(QuadInstance {
            world_min: world_min.to_array(),
            world_size: world_size.to_array(),
            uv_min: [u0, v0],
            uv_max: [u1, v1],
            tint,
            shape_flags: [shape_mode, 0.0, 0.0, 0.0],
        });
    }

    fn push_solid_rect(&mut self, world_min: Vec2, world_size: Vec2, tint: [f32; 4]) {
        self.push_solid_rect_shaped(world_min, world_size, tint, 0.0);
    }

    fn push_solid_rect_shaped(
        &mut self,
        world_min: Vec2,
        world_size: Vec2,
        tint: [f32; 4],
        shape_mode: f32,
    ) {
        // Cell (8, 1) center texel is pure opaque white [255, 255, 255, 255].
        let u = (8 * CELL_PX + 8) as f32 / ATLAS_W as f32;
        let v = (CELL_PX + 8) as f32 / ATLAS_H as f32;
        self.instances.push(QuadInstance {
            world_min: world_min.to_array(),
            world_size: world_size.to_array(),
            uv_min: [u, v],
            uv_max: [u, v],
            tint,
            shape_flags: [shape_mode, 0.0, 0.0, 0.0],
        });
    }

    fn push_outline_rect(&mut self, min: Vec2, size: Vec2, thickness: f32, tint: [f32; 4]) {
        let t = thickness.max(0.5);
        self.push_solid_rect(min, Vec2::new(size.x, t), tint);
        self.push_solid_rect(
            Vec2::new(min.x, min.y + size.y - t),
            Vec2::new(size.x, t),
            tint,
        );
        self.push_solid_rect(min, Vec2::new(t, size.y), tint);
        self.push_solid_rect(
            Vec2::new(min.x + size.x - t, min.y),
            Vec2::new(t, size.y),
            tint,
        );
    }
}

fn prop_visual(kind: &str) -> (u32, Vec2, [f32; 4]) {
    match kind {
        "oak_tree" => (3, Vec2::new(1.35, 1.5), [1.0, 1.0, 1.0, 1.0]),
        "signpost" => (4, Vec2::ONE, [1.0, 1.0, 1.0, 1.0]),
        "portal_pad" => (6, Vec2::ONE, [1.0, 1.0, 1.0, 1.0]),
        "waystone" => (5, Vec2::ONE, [0.55, 0.95, 0.88, 1.0]),
        _ => (5, Vec2::ONE, [1.0, 1.0, 1.0, 1.0]),
    }
}

fn srgb_channel_to_linear(c: u8) -> f32 {
    let s = f32::from(c) / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

fn srgb_u8_to_linear(rgba: [u8; 4]) -> [f32; 4] {
    [
        srgb_channel_to_linear(rgba[0]),
        srgb_channel_to_linear(rgba[1]),
        srgb_channel_to_linear(rgba[2]),
        f32::from(rgba[3]) / 255.0,
    ]
}

/// Builds a crisp `256×64` RGBA8 pixel-art starter atlas (`16×16` cells) in memory.
fn build_procedural_atlas_rgba() -> Vec<u8> {
    let mut buf = vec![0u8; (ATLAS_W * ATLAS_H * 4) as usize];
    let mut put = |x: u32, y: u32, rgba: [u8; 4]| {
        if x < ATLAS_W && y < ATLAS_H {
            let idx = ((y * ATLAS_W + x) * 4) as usize;
            buf[idx..idx + 4].copy_from_slice(&rgba);
        }
    };

    // Row 0: 8 Tile Palette swatches with distinct pixel-art micro-detail.
    for (col, entry) in STUDIO_TILE_PALETTE.iter().enumerate() {
        let ox = col as u32 * CELL_PX;
        for py in 0..CELL_PX {
            for px in 0..CELL_PX {
                let hash = ((px.wrapping_mul(37)) ^ (py.wrapping_mul(17)) ^ (col as u32 * 13)) % 11;
                let mut c = entry.primary_rgba;
                match entry.id {
                    1 => {
                        // Lush grass blades
                        if (px + py * 3) % 7 == 0 && py > 1 && py < 14 {
                            c = entry.accent_rgba;
                        } else if hash == 0 {
                            c = [60, 136, 72, 255];
                        }
                    }
                    2 => {
                        // Tall grass swaying tufts
                        c = [34, 92, 54, 235];
                        if px % 4 == 1 && (3..14).contains(&py) {
                            c = entry.accent_rgba;
                        } else if px % 4 == 2 && (5..15).contains(&py) {
                            c = entry.primary_rgba;
                        }
                    }
                    3 => {
                        // Cobble path stones & mortar
                        if py % 8 == 0 || (px + (py / 8) * 4) % 8 == 0 {
                            c = entry.accent_rgba;
                        } else if hash < 2 {
                            c = [202, 176, 136, 255];
                        }
                    }
                    4 => {
                        // Sandy shore ripples
                        if (px + py) % 9 == 0 {
                            c = entry.accent_rgba;
                        }
                    }
                    5 => {
                        // Clear water wave crests
                        if (py == 4 && (3..12).contains(&px))
                            || (py == 11 && ((1..7).contains(&px) || (10..14).contains(&px)))
                        {
                            c = entry.accent_rgba;
                        } else if hash == 0 {
                            c = [42, 112, 178, 255];
                        }
                    }
                    6 => {
                        // Wildflowers
                        if (px, py) == (4, 5) || (px, py) == (11, 10) || (px, py) == (10, 4) {
                            c = entry.accent_rgba;
                        } else if (px, py) == (5, 11) {
                            c = [244, 114, 140, 255];
                        }
                    }
                    7 => {
                        // Timber planks
                        if py % 4 == 0 {
                            c = entry.accent_rgba;
                        } else if (px == 2 || px == 13) && py % 4 == 2 {
                            c = [92, 60, 36, 255];
                        }
                    }
                    _ => {
                        // Stone cliff bevel
                        if px == 0 || py == 0 {
                            c = entry.accent_rgba;
                        } else if px == 15 || py == 15 || py == 9 {
                            c = [64, 70, 82, 255];
                        }
                    }
                }
                put(ox + px, py, c);
            }
        }
    }

    // Row 1: Character, Prop, Collision & Solid-White cells.
    // Helper for character sprites (cols 0, 1, 2):
    let mut draw_character = |col: u32, hood: [u8; 4], tunic: [u8; 4]| {
        let ox = col * CELL_PX;
        let oy = CELL_PX;
        for py in 2..15 {
            for px in 4..12 {
                let c = if py < 5 {
                    hood
                } else if py < 8 && (5..11).contains(&px) {
                    if (px == 6 || px == 9) && py == 6 {
                        [28, 32, 42, 255] // eyes
                    } else {
                        [246, 214, 184, 255] // face
                    }
                } else if py < 13 {
                    tunic
                } else if px == 5 || px == 6 || px == 9 || px == 10 {
                    [68, 52, 44, 255] // boots
                } else {
                    continue;
                };
                put(ox + px, oy + py, c);
            }
        }
    };
    draw_character(0, [245, 248, 252, 255], [220, 240, 236, 255]); // Player (tinted by PlayerSpawn.tint)
    draw_character(1, [126, 78, 52, 255], [218, 136, 68, 255]); // Town Villager
    draw_character(2, [44, 116, 82, 255], [64, 156, 112, 255]); // Trail Ranger

    // Col 3: Oak Tree
    {
        let ox = 3 * CELL_PX;
        let oy = CELL_PX;
        for py in 9..15 {
            for px in 6..10 {
                put(ox + px, oy + py, [118, 78, 48, 255]);
            }
        }
        for py in 1..11 {
            for px in 2..14 {
                let dx = px as i32 - 8;
                let dy = py as i32 - 6;
                if dx * dx + dy * dy <= 34 {
                    let shade = if dy < -1 && dx < 1 {
                        [98, 186, 104, 255]
                    } else if dy > 2 {
                        [42, 108, 58, 255]
                    } else {
                        [64, 148, 76, 255]
                    };
                    put(ox + px, oy + py, shade);
                }
            }
        }
    }

    // Col 4: Wooden Signpost
    {
        let ox = 4 * CELL_PX;
        let oy = CELL_PX;
        for py in 8..15 {
            for px in 7..9 {
                put(ox + px, oy + py, [112, 74, 44, 255]);
            }
        }
        for py in 3..9 {
            for px in 3..13 {
                let c = if py == 3 || py == 8 || px == 3 || px == 12 {
                    [104, 68, 40, 255]
                } else if py == 5 || py == 6 {
                    [228, 206, 168, 255]
                } else {
                    [168, 122, 76, 255]
                };
                put(ox + px, oy + py, c);
            }
        }
    }

    // Col 5: Boulder / Waystone
    {
        let ox = 5 * CELL_PX;
        let oy = CELL_PX;
        for py in 3..15 {
            for px in 3..13 {
                let dx = px as i32 - 8;
                let dy = py as i32 - 9;
                if dx * dx + dy * dy <= 26 {
                    let c = if (px == 7 || px == 8) && (6..11).contains(&py) {
                        [96, 236, 212, 255]
                    } else {
                        [126, 136, 152, 255]
                    };
                    put(ox + px, oy + py, c);
                }
            }
        }
    }

    // Col 6: Portal Pad
    {
        let ox = 6 * CELL_PX;
        let oy = CELL_PX;
        for py in 2..14 {
            for px in 2..14 {
                let dx = px as i32 - 8;
                let dy = py as i32 - 8;
                let r2 = dx * dx + dy * dy;
                if (16..=34).contains(&r2) {
                    put(ox + px, oy + py, [56, 216, 196, 240]);
                } else if r2 < 16 {
                    put(ox + px, oy + py, [28, 86, 112, 210]);
                }
            }
        }
    }

    // Col 7: Collision diagonal crosshatch
    {
        let ox = 7 * CELL_PX;
        let oy = CELL_PX;
        for py in 0..CELL_PX {
            for px in 0..CELL_PX {
                let border = px == 0 || py == 0 || px == 15 || py == 15;
                let stripe = (px + py) % 5 == 0;
                if border || stripe {
                    put(ox + px, oy + py, [248, 96, 96, 220]);
                } else {
                    put(ox + px, oy + py, [180, 42, 42, 70]);
                }
            }
        }
    }

    // Col 8: Pure white cell for crisp lines, grid, and selection frames.
    {
        let ox = 8 * CELL_PX;
        let oy = CELL_PX;
        for py in 0..CELL_PX {
            for px in 0..CELL_PX {
                put(ox + px, oy + py, [255, 255, 255, 255]);
            }
        }
    }

    buf
}
