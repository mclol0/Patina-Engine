//! Blocking texture readback (native only): GPU tests, screenshots and debugging.

use std::sync::mpsc;

use crate::gpu::GpuContext;

/// Copies a 4-byte-per-texel 2D texture (`Rgba8*` / `Bgra8*`) to the CPU and returns tightly
/// packed rows in the texture's own channel order. The texture needs `COPY_SRC` usage.
/// Blocks until the GPU has finished.
pub fn read_texture_rgba8(gpu: &GpuContext, texture: &wgpu::Texture) -> Result<Vec<u8>, String> {
    let format = texture.format();
    if format.block_copy_size(None) != Some(4) {
        return Err(format!("unsupported readback format {format:?}"));
    }
    read_texture_bytes(gpu, texture, 4)
}

/// Copies an `R8Unorm` texture (the shadow mask) to the CPU, one byte per texel, tight rows.
pub fn read_texture_r8(gpu: &GpuContext, texture: &wgpu::Texture) -> Result<Vec<u8>, String> {
    if texture.format() != wgpu::TextureFormat::R8Unorm {
        return Err(format!("not R8Unorm: {:?}", texture.format()));
    }
    read_texture_bytes(gpu, texture, 1)
}

fn read_texture_bytes(
    gpu: &GpuContext,
    texture: &wgpu::Texture,
    bytes_per_texel: u32,
) -> Result<Vec<u8>, String> {
    let width = texture.width();
    let height = texture.height();
    let unpadded = width * bytes_per_texel;
    let padded =
        unpadded.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("engine_render_readback"),
        size: u64::from(padded) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("engine_render_readback"),
        });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit(std::iter::once(encoder.finish()));

    let (tx, rx) = mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, .., move |result| {
        let _ = tx.send(result);
    });
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| format!("device poll failed: {e}"))?;
    rx.recv()
        .map_err(|e| format!("map callback dropped: {e}"))?
        .map_err(|e| format!("buffer map failed: {e}"))?;

    let mut out = Vec::with_capacity((unpadded * height) as usize);
    {
        let mapped = buffer
            .get_mapped_range(..)
            .map_err(|e| format!("mapped range unavailable: {e:?}"))?;
        for row in mapped.chunks(padded as usize).take(height as usize) {
            out.extend_from_slice(&row[..unpadded as usize]);
        }
    }
    buffer.unmap();
    Ok(out)
}
