//! Optional asynchronous GPU frame timer. One pending readback bounds memory and never stalls a frame.
use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};
const BYTES: u64 = 16;
pub(crate) struct FrameTimer {
    queries: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    read: wgpu::Buffer,
    completion: Arc<AtomicU8>,
    pending: bool,
    samples: std::collections::VecDeque<u64>,
}
impl FrameTimer {
    pub(crate) fn new(device: &wgpu::Device) -> Option<Self> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let queries = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("World2d frame timestamps"),
            ty: wgpu::QueryType::Timestamp,
            count: 2,
        });
        let buffer = |label, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: BYTES,
                usage,
                mapped_at_creation: false,
            })
        };
        Some(Self {
            queries,
            resolve: buffer(
                "timestamp resolve",
                wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            ),
            read: buffer(
                "timestamp readback",
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            ),
            completion: Default::default(),
            pending: false,
            samples: Default::default(),
        })
    }
    pub(crate) fn latest_ns(&self) -> Option<u64> {
        self.samples.back().copied()
    }
    pub(crate) fn p95_ns(&self) -> Option<(usize, u64)> {
        let mut samples: Vec<u64> = self.samples.iter().copied().collect();
        samples.sort_unstable();
        let rank = (samples.len() * 95).div_ceil(100).checked_sub(1)?;
        Some((samples.len(), samples[rank]))
    }
    pub(crate) fn begin(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
    ) -> bool {
        if self.pending {
            #[cfg(not(target_family = "wasm"))]
            let _ = device.poll(wgpu::PollType::Poll);
            #[cfg(target_family = "wasm")]
            let _ = device;
            match self.completion.swap(0, Ordering::AcqRel) {
                0 => return false,
                1 => {
                    if let Ok(bytes) = self.read.get_mapped_range(..) {
                        let start = u64::from_ne_bytes(bytes[0..8].try_into().unwrap());
                        let end = u64::from_ne_bytes(bytes[8..16].try_into().unwrap());
                        if let Some(delta) = end.checked_sub(start) {
                            let ns = (delta as f64 * f64::from(queue.get_timestamp_period()))
                                .round() as u64;
                            if self.samples.len() == 60 {
                                self.samples.pop_front();
                            }
                            self.samples.push_back(ns);
                        }
                    }
                    self.read.unmap();
                }
                _ => {
                    self.samples.clear();
                }
            }
            self.pending = false;
        }
        self.mark(encoder, 0);
        true
    }
    fn mark(&self, encoder: &mut wgpu::CommandEncoder, index: u32) {
        // Pass timestamp writes are the portable WebGPU API. The markers surround all work
        // encoded into the main World2d command buffer, including composition and UI.
        let _marker = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("World2d timestamp marker"),
            timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                query_set: &self.queries,
                beginning_of_pass_write_index: Some(index),
                end_of_pass_write_index: None,
            }),
        });
    }
    pub(crate) fn end(&self, encoder: &mut wgpu::CommandEncoder) {
        self.mark(encoder, 1);
        encoder.resolve_query_set(&self.queries, 0..2, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.read, 0, BYTES);
    }
    pub(crate) fn submitted(&mut self) {
        self.pending = true;
        let flag = self.completion.clone();
        self.read.map_async(wgpu::MapMode::Read, .., move |r| {
            flag.store(if r.is_ok() { 1 } else { 2 }, Ordering::Release)
        });
    }
}
