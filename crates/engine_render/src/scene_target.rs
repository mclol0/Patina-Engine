//! The low-resolution offscreen scene (`(W+2)×(H+2)` `Rgba8Unorm` + `Depth24PlusStencil8`).

use glam::UVec2;

use crate::post::next_generation;

/// Offscreen render target for the world (ADR-0002 §2–§3).
///
/// `W × H` is the logical view size; the extra texel on every edge lets the composite shift
/// the image by up to one texel for sub-pixel camera motion without sampling outside the scene.
#[derive(Debug)]
pub struct SceneTarget {
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
    depth: wgpu::Texture,
    depth_view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    logical_size: UVec2,
    generation: u64,
}

impl SceneTarget {
    /// Colour format: raw bytes, so artist hex colours and palette indices stay bit-exact.
    pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
    /// Depth + 8-bit hardware stencil format (shared by Phase 2 3D depth and 2D sprite masks;
    /// universally required on WebGPU, WebGL2, Vulkan, and OpenGL/Mesa GL).
    pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;
    /// Margin in texels on each edge.
    pub const MARGIN: u32 = 1;

    /// Allocates a target for a `logical_size` view.
    pub fn new(device: &wgpu::Device, logical_size: UVec2) -> Self {
        let logical_size = logical_size.max(UVec2::ONE);
        let (color, color_view, depth, depth_view) = create_textures(device, logical_size);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("scene_target_nearest_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        Self {
            color,
            color_view,
            depth,
            depth_view,
            sampler,
            logical_size,
            generation: next_generation(),
        }
    }

    /// Reallocates when `logical_size` changed (e.g. `Expand` mode after a resize).
    /// Returns `true` when the textures were recreated.
    pub fn ensure_size(&mut self, device: &wgpu::Device, logical_size: UVec2) -> bool {
        let logical_size = logical_size.max(UVec2::ONE);
        if logical_size == self.logical_size {
            return false;
        }
        let (color, color_view, depth, depth_view) = create_textures(device, logical_size);
        self.color = color;
        self.color_view = color_view;
        self.depth = depth;
        self.depth_view = depth_view;
        self.logical_size = logical_size;
        self.generation = next_generation();
        true
    }

    /// Logical view size `W × H`.
    pub fn logical_size(&self) -> UVec2 {
        self.logical_size
    }

    /// Texture size `(W + 2) × (H + 2)`.
    pub fn size(&self) -> UVec2 {
        self.logical_size + UVec2::splat(2 * Self::MARGIN)
    }

    /// Colour texture.
    pub fn color_texture(&self) -> &wgpu::Texture {
        &self.color
    }

    /// Colour view (render attachment and shader binding).
    pub fn color_view(&self) -> &wgpu::TextureView {
        &self.color_view
    }

    /// Depth texture.
    pub fn depth_texture(&self) -> &wgpu::Texture {
        &self.depth
    }

    /// Depth view.
    pub fn depth_view(&self) -> &wgpu::TextureView {
        &self.depth_view
    }

    /// Nearest-neighbour clamp sampler for passes that sample the scene.
    pub fn sampler(&self) -> &wgpu::Sampler {
        &self.sampler
    }

    /// Changes whenever the textures are reallocated (invalidates cached bind groups). Taken
    /// from a process-wide counter, so no two targets (the renderer keeps one per cached scene
    /// size) ever share a value and a bind group keyed on it never samples another target.
    pub fn generation(&self) -> u64 {
        self.generation
    }
}

fn create_textures(
    device: &wgpu::Device,
    logical_size: UVec2,
) -> (
    wgpu::Texture,
    wgpu::TextureView,
    wgpu::Texture,
    wgpu::TextureView,
) {
    let size = wgpu::Extent3d {
        width: logical_size.x + 2 * SceneTarget::MARGIN,
        height: logical_size.y + 2 * SceneTarget::MARGIN,
        depth_or_array_layers: 1,
    };
    let color = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("scene_target_color"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: SceneTarget::COLOR_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let depth = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("scene_target_depth"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: SceneTarget::DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let color_view = color.create_view(&wgpu::TextureViewDescriptor::default());
    let depth_view = depth.create_view(&wgpu::TextureViewDescriptor::default());
    (color, color_view, depth, depth_view)
}
