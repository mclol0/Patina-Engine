//! ProxyMask geometry and instance stream. The GPU evaluates one analytic
//! light ray per covered art texel. Sprite and palette uploads belong to SpriteBatcher.

use super::cpu::{
    contact::{ContactGeometry, contact_from_footprint, footprint_x},
    occlusion::part_cutoff,
    shapes::part_aabb,
};
use super::{
    ExtractedLighting, GableAxis, LightProxy, LightingSettings, PartShape, ProxyPart,
    shadow_offset_per_height,
};
use crate::components::{ShadowCaster, SpriteRect};
use crate::extract::ExtractedSprite;
use crate::gpu::GpuContext;
use crate::instance::SpriteInstance;
use crate::look::ShadowSettings;
use crate::shadow::{OpaqueBounds, ShadowStats, mask_pipeline, pillow_ellipse_rows};
use crate::sprite_batch::{SpriteBatch, SpriteBatcher, overlaps};
use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3};

pub(crate) const SHADER: &str = concat!(
    include_str!("../shaders/sprite.wgsl"),
    "\n",
    include_str!("../shaders/shadow.wgsl"),
    "\n",
    include_str!("shape_interval.wgsl"),
    "\n",
    include_str!("proxy_mask.wgsl")
);

/// Up to two eligible lights in descending luminance, breaking ties by entity id.
pub(crate) type ShadowLights = [Option<(u64, Vec2)>; 2];

fn shadow_lights(rig: &ExtractedLighting, settings: &LightingSettings) -> ShadowLights {
    let mut ranked = [None, None];
    let mut scores = [f32::NEG_INFINITY; 2];
    for light in &rig.directionals {
        let Some(mut d) = shadow_offset_per_height(light.direction).filter(|_| light.shadows)
        else {
            continue;
        };
        let energy = light.color.dot(Vec3::new(0.2126, 0.7152, 0.0722)) * light.intensity;
        if !energy.is_finite() || energy <= scores[1] {
            continue;
        }
        let elevation = settings.min_shadow_elevation_deg.clamp(0.01, 90.0);
        let limit = if elevation == 90.0 {
            0.0
        } else {
            elevation.to_radians().tan().recip()
        };
        if d != Vec2::ZERO {
            let step = settings.shadow_step_deg.to_radians();
            if step.is_finite() && step > 0.0 {
                d = Vec2::from_angle((d.to_angle() / step).round() * step) * d.length().min(limit);
            } else if d.length() > limit {
                d = d.normalize() * limit;
            }
        }
        let index = if energy > scores[0] {
            ranked[1] = ranked[0];
            scores[1] = scores[0];
            0
        } else {
            1
        };
        scores[index] = energy;
        ranked[index] = Some((light.stable_id, d));
    }
    ranked
}

/// During reduced motion retain the projected direction of each selected sun for
/// this period. The live intensities still determine which sun or moon wins and
/// per-pixel irradiance still follows the live rig.
#[derive(Debug, Default)]
pub(crate) struct ShadowDirections {
    period: Option<i64>,
    frozen: std::collections::HashMap<u64, Vec2>,
}
impl ShadowDirections {
    pub fn select(
        &mut self,
        rig: Option<&ExtractedLighting>,
        settings: &LightingSettings,
        period: Option<i64>,
    ) -> ShadowLights {
        if self.period != period || rig.is_none() {
            self.frozen.clear();
            self.period = period;
        }
        let Some(rig) = rig else { return [None; 2] };
        let mut lights = shadow_lights(rig, settings);
        if period.is_some() {
            self.frozen.retain(|id, _| {
                rig.directionals
                    .binary_search_by_key(id, |l| l.stable_id)
                    .is_ok()
            });
            for (id, direction) in lights.iter_mut().flatten() {
                *direction = *self.frozen.entry(*id).or_insert(*direction);
            }
        }
        lights
    }
}

#[repr(C)]
#[derive(Debug, Copy, Clone, Pod, Zeroable)]
pub(super) struct Instance {
    bounds: [f32; 4],
    foot_scale: [f32; 4],
    ray_bias: [f32; 4],
    a: [f32; 4],
    b: [f32; 4],
    roof: [f32; 4],
    source: [f32; 4],
    art: [f32; 4],
}
impl Instance {
    pub(super) fn layout() -> wgpu::VertexBufferLayout<'static> {
        const ATTRS: [wgpu::VertexAttribute; 8] = wgpu::vertex_attr_array![
            0=>Float32x4, 1=>Float32x4, 2=>Float32x4, 3=>Float32x4, 4=>Float32x4, 5=>Float32x4, 6=>Float32x4, 7=>Float32x4
        ];
        wgpu::VertexBufferLayout {
            array_stride: size_of::<Self>() as _,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &ATTRS,
        }
    }
    pub(super) fn shape_words(shape: PartShape) -> [[f32; 4]; 3] {
        let mut instance = Self::zeroed();
        instance.set_shape(shape);
        [instance.a, instance.b, instance.roof]
    }
    fn set_shape(&mut self, shape: PartShape) {
        match shape {
            PartShape::Box { min, max } => {
                self.a = min.extend(0.0).to_array();
                self.b = max.extend(0.0).to_array();
            }
            PartShape::Silhouette {
                plane_y,
                thickness,
                x,
                h,
                ..
            } => {
                self.a = [x[0], plane_y - thickness, h[0], 0.0];
                self.b = [x[1], plane_y, h[1], 0.0];
            }
            PartShape::Gable {
                min,
                max,
                eave,
                ridge,
                axis,
            } => {
                self.a = [min.x, min.y, 0.0, 1.0];
                self.b = [max.x, max.y, ridge, 0.0];
                let i = usize::from(axis == GableAxis::X);
                let (lo, hi) = (f64::from(min[i]), f64::from(max[i]));
                let center = (hi + lo) * 0.5;
                let k = (f64::from(ridge) - f64::from(eave)) / ((hi - lo) * 0.5);
                self.roof = [
                    k as f32,
                    (f64::from(ridge) + k * center) as f32,
                    (f64::from(ridge) - k * center) as f32,
                    i as f32,
                ];
            }
            PartShape::Cylinder { center, radii, h } => {
                self.a = [center.x, center.y, h[0], 2.0];
                self.b = [radii.x, radii.y, h[1], 0.0];
            }
            PartShape::Ellipsoid { center, radii } => {
                self.a = center.extend(3.0).to_array();
                self.b = radii.extend(0.0).to_array();
            }
            PartShape::Capsule { center, radius, h } => {
                self.a = [center.x, center.y, h[0], 4.0];
                self.b = [radius, radius, h[1], 0.0];
            }
        }
    }
}

/// The fallback slab follows opaque frame bounds and is always alpha carved.
/// The small ellipsoid at the foot anchors the projected silhouette.
pub(crate) fn implicit_parts(
    bounds: OpaqueBounds,
    pivot: Vec2,
    caster: ShadowCaster,
) -> [ProxyPart; 2] {
    let x0 = bounds.min.x as f32 - pivot.x;
    let x1 = bounds.max.x as f32 - pivot.x;
    let sole = (pivot.y - bounds.max.y as f32).max(0.0);
    let top = (pivot.y - bounds.min.y as f32).max(sole + 1.0);
    let radius = ((x1 - x0) * 0.25).max(0.5);
    [
        ProxyPart::new(PartShape::Silhouette {
            plane_y: 0.0,
            thickness: 1.0,
            x: [x0, x1],
            h: [sole, top],
            alpha_cutoff: caster.alpha_cutoff,
        }),
        ProxyPart::new(PartShape::Ellipsoid {
            center: Vec3::new((x0 + x1) * 0.5, -0.5, sole + 0.5),
            radii: Vec3::new(radius, 0.5, 0.5),
        }),
    ]
}

pub(crate) struct ProxyFrame<'a> {
    pub direction: Option<Vec2>,
    pub lit: &'a [super::ExtractedLitSprite],
    pub settings: &'a LightingSettings,
}
pub(crate) struct Projection<'a> {
    pub sprite: &'a ExtractedSprite,
    pub rect: SpriteRect,
    pub proxy: Option<&'a LightProxy>,
    pub parts: &'a [ProxyPart],
    pub contact: bool,
    pub group: u16,
}
#[derive(Debug)]
pub(crate) struct ProxyMaskPass {
    rgba: wgpu::RenderPipeline,
    palette: wgpu::RenderPipeline,
    pub stream: ProxyStream,
}

#[derive(Debug)]
pub(crate) struct ProxyStream {
    buffer: wgpu::Buffer,
    instances: Vec<Instance>,
    batches: Vec<SpriteBatch>,
}
impl ProxyMaskPass {
    pub(crate) fn new(
        gpu: &GpuContext,
        batcher: &SpriteBatcher,
        grid: &wgpu::BindGroupLayout,
    ) -> Self {
        let shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("proxy_mask"),
                source: wgpu::ShaderSource::Wgsl(SHADER.into()),
            });
        let pipeline = |image, entry| {
            mask_pipeline(
                &gpu.device,
                &shader,
                &[Some(batcher.camera_layout()), Some(image), Some(grid)],
                "vs_proxy",
                entry,
                entry,
                Instance::layout(),
            )
        };
        Self {
            rgba: pipeline(batcher.texture_layout(), "fs_proxy_mask"),
            palette: pipeline(batcher.palette_layout(), "fs_proxy_palette"),
            stream: ProxyStream::new(gpu),
        }
    }
    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        batcher: &SpriteBatcher,
        grid: &wgpu::BindGroup,
    ) -> u32 {
        self.stream.draw(
            pass,
            batcher,
            batcher.camera_bind_group(),
            grid,
            &self.rgba,
            &self.palette,
        )
    }
}
impl ProxyStream {
    pub(crate) fn new(gpu: &GpuContext) -> Self {
        Self {
            buffer: Self::buffer(gpu, 16),
            instances: Vec::new(),
            batches: Vec::new(),
        }
    }
    fn buffer(gpu: &GpuContext, capacity: usize) -> wgpu::Buffer {
        gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("proxy_parts"),
            size: (capacity * size_of::<Instance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }
    pub(crate) fn clear(&mut self) {
        self.instances.clear();
        self.batches.clear();
    }
    pub(crate) fn len(&self) -> usize {
        self.instances.len()
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn append(
        &mut self,
        p: Projection<'_>,
        offset: Option<Vec2>,
        bias: f32,
        settings: &ShadowSettings,
        view: (Vec2, Vec2),
        zoom: u32,
        contacts: &mut Vec<SpriteInstance>,
        stats: &mut ShadowStats,
    ) {
        let sprite = p.sprite;
        if sprite.flip_y || sprite.linear.x_axis.y != 0.0 || sprite.tint.a <= 0.0 {
            return;
        }
        let texel = Vec2::new(sprite.linear.x_axis.x, sprite.linear.y_axis.y);
        if !texel.is_finite() || texel.min_element() <= 0.0 {
            return;
        }
        let density = p.proxy.map_or(1.0, |p| p.texel_scale);
        let scale = texel / density * Vec2::new(if sprite.flip_x { -1.0 } else { 1.0 }, 1.0);
        let mut pivot = sprite.pivot;
        if sprite.flip_x {
            pivot.x = p.rect.width as f32 - pivot.x;
        }
        let zoom = zoom as f32;
        let pivot_offset = sprite.linear * pivot;
        let origin = ((sprite.translation.truncate() - pivot_offset) * zoom + Vec2::splat(0.5))
            .floor()
            / zoom;
        let foot = origin + pivot_offset;
        if !foot.is_finite() || !scale.is_finite() {
            return;
        }
        stats.casters += 1;
        if p.contact
            && let Some(g) = ContactGeometry::from_shadow_settings(settings)
            && let Some((lo, hi)) = footprint_x(p.parts)
        {
            let (x0, x1) = (lo * f64::from(scale.x), hi * f64::from(scale.x));
            // Place the contact on the same world-texel grid as the light rays.
            // The Pillow row builder uses integer ellipse axes. Cull and bound
            // the float inputs before converting to i32, even for off-map props.
            let width = (x1 - x0).abs().round_ties_even() + f64::from(g.pad);
            let left = f64::from(foot.x) + x0.min(x1);
            if (1.0..=16_384.0).contains(&width)
                && g.height <= 16_384
                && left.abs() < 2_146_000_000.0
                && foot.y.abs() < 2_146_000_000.0
            {
                let spec = contact_from_footprint(
                    (x0.min(x1), x0.max(x1)),
                    (foot + Vec2::splat(0.5)).floor().as_ivec2().to_array(),
                    &g,
                );
                let origin = Vec2::new(spec.left as f32, spec.top as f32);
                if overlaps(
                    origin,
                    origin + Vec2::new(spec.width as f32, spec.height as f32),
                    view.0,
                    view.1,
                ) {
                    for (i, (l, r)) in pillow_ellipse_rows(spec.width, spec.height)
                        .into_iter()
                        .enumerate()
                    {
                        contacts.push(SpriteInstance {
                            origin: [origin.x + l as f32, origin.y + i as f32],
                            axis_x: [(r - l + 1) as f32, 0.0],
                            axis_y: [0.0, 1.0],
                            depth: [0.0; 2],
                            uv_rect: [0.0; 4],
                            tint: [1.0; 4],
                        });
                    }
                }
            }
        }
        let Some(offset) = offset else { return };
        let image = sprite.image.id().raw();
        let palette = sprite.palette.as_ref().map(|p| p.palette.id().raw());
        let row = sprite.palette.as_ref().map_or(0.0, |p| p.row as f32);
        for part in p.parts.iter().filter(|p| p.casts) {
            let (a, b) = part_aabb(&part.shape);
            let local_min = Vec2::new(a[0] as f32, a[1] as f32) * scale;
            let local_max = Vec2::new(b[0] as f32, b[1] as f32) * scale;
            let shift0 = offset * (a[2] as f32 * scale.y);
            let shift1 = offset * (b[2] as f32 * scale.y);
            let min = foot + local_min.min(local_max) + shift0.min(shift1) - Vec2::ONE;
            let max = foot + local_min.max(local_max) + shift0.max(shift1) + Vec2::ONE;
            if !overlaps(min, max, view.0, view.1) {
                stats.culled += 1;
                continue;
            }
            let mut inst = Instance {
                bounds: [min.x, min.y, max.x, max.y],
                foot_scale: [foot.x, foot.y, scale.x, scale.y],
                ray_bias: [
                    -offset.x * scale.y / scale.x,
                    -offset.y,
                    bias,
                    if part.is_carved() {
                        part_cutoff(part, p.proxy.map_or(0.0, |p| p.alpha_cutoff))
                    } else {
                        -1.0
                    },
                ],
                source: [
                    p.rect.x as f32,
                    p.rect.y as f32,
                    p.rect.width as f32,
                    p.rect.height as f32,
                ],
                art: [sprite.pivot.x, sprite.pivot.y, density, row],
                ..Instance::zeroed()
            };
            inst.set_shape(part.shape);
            inst.b[3] = f32::from(p.group);
            let i = self.instances.len() as u32;
            self.instances.push(inst);
            match self.batches.last_mut() {
                Some(b) if b.image == image && b.palette == palette => b.instances.end = i + 1,
                _ => self.batches.push(SpriteBatch {
                    image,
                    palette,
                    mask: engine_core::SpriteMaskInteraction::NONE,
                    instances: i..i + 1,
                }),
            }
        }
    }
    pub(crate) fn upload(&mut self, gpu: &GpuContext) {
        let bytes = bytemuck::cast_slice(&self.instances);
        if bytes.len() as u64 > self.buffer.size() {
            self.buffer = Self::buffer(gpu, self.instances.len().next_power_of_two());
        }
        if !bytes.is_empty() {
            gpu.queue.write_buffer(&self.buffer, 0, bytes);
        }
    }
    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        batcher: &SpriteBatcher,
        camera: &wgpu::BindGroup,
        grid: &wgpu::BindGroup,
        rgba: &wgpu::RenderPipeline,
        palette: &wgpu::RenderPipeline,
    ) -> u32 {
        let mut count = 0;
        for b in &self.batches {
            let Some(image) = batcher.bind_group(b.image, b.palette) else {
                continue;
            };
            let stride = size_of::<Instance>() as u64;
            pass.set_pipeline(if b.palette.is_some() { palette } else { rgba });
            pass.set_bind_group(0, camera, &[]);
            pass.set_bind_group(1, image, &[]);
            pass.set_bind_group(2, grid, &[]);
            pass.set_vertex_buffer(
                0,
                self.buffer.slice(
                    u64::from(b.instances.start) * stride..u64::from(b.instances.end) * stride,
                ),
            );
            pass.draw(0..4, 0..b.instances.len() as u32);
            count += 1;
        }
        count
    }
}
