//! Nonblocking world-pass timing and full-pass GPU timestamp profiling (`PassProfiler`).
//! Only benchmark/profiling renderers allocate these objects.
use super::{Graphics, w};
use agf_core::perf::GpuPassSample;
use anyhow::{Context, Result};
use std::sync::mpsc;

struct Slot {
    staging: w::Buffer,
    pending: Option<(u64, mpsc::Receiver<Result<(), w::BufferAsyncError>>)>,
}
pub(super) struct WorldTimer {
    pub queries: w::QuerySet,
    resolve: w::Buffer,
    slots: [Slot; 4],
}
impl WorldTimer {
    pub fn new(device: &w::Device) -> Option<Self> {
        if !device.features().contains(w::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let buffer = |label, usage| {
            device.create_buffer(&w::BufferDescriptor {
                label: Some(label),
                size: 16,
                usage,
                mapped_at_creation: false,
            })
        };
        Some(Self {
            queries: device.create_query_set(&w::QuerySetDescriptor {
                label: Some("world pass timestamps"),
                ty: w::QueryType::Timestamp,
                count: 2,
            }),
            resolve: buffer(
                "world timestamp resolve",
                w::BufferUsages::QUERY_RESOLVE | w::BufferUsages::COPY_SRC,
            ),
            slots: std::array::from_fn(|_| Slot {
                staging: buffer(
                    "world timestamp readback",
                    w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
                ),
                pending: None,
            }),
        })
    }
    pub fn available(&self) -> Option<usize> {
        self.slots.iter().position(|s| s.pending.is_none())
    }
    pub fn encode(&self, index: usize, encoder: &mut w::CommandEncoder) {
        encoder.resolve_query_set(&self.queries, 0..2, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.slots[index].staging, 0, 16);
    }
    pub fn submitted(&mut self, index: usize, frame: u64) {
        let slot = &mut self.slots[index];
        let (tx, rx) = mpsc::channel();
        slot.staging
            .slice(..)
            .map_async(w::MapMode::Read, move |result| {
                let _ = tx.send(result);
            });
        slot.pending = Some((frame, rx));
    }
    pub fn drain(&mut self, gpu: &Graphics) -> Result<Vec<(u64, f64)>> {
        if self.slots.iter().all(|s| s.pending.is_none()) {
            return Ok(Vec::new());
        }
        gpu.device.poll(w::PollType::Poll)?;
        let period = f64::from(gpu.queue.get_timestamp_period());
        let mut result = Vec::new();
        for slot in &mut self.slots {
            let Some((frame, rx)) = &slot.pending else {
                continue;
            };
            match rx.try_recv() {
                Ok(status) => status?,
                Err(mpsc::TryRecvError::Empty) => continue,
                Err(e) => return Err(e.into()),
            }
            let data = slot.staging.slice(..).get_mapped_range()?;
            let times: &[u64] = bytemuck::cast_slice(&data);
            let ticks = times[1]
                .checked_sub(times[0])
                .context("non-monotonic GPU timestamps")?;
            result.push((*frame, ticks as f64 * period / 1_000_000.));
            drop(data);
            slot.staging.unmap();
            slot.pending = None;
        }
        Ok(result)
    }
}

/// Full-pass GPU profiler for offline scene gates and benchmarks. Each named scope owns a
/// begin/end timestamp pair written at render-pass / compute-pass boundaries (portable across
/// Vulkan, DX12, and Metal). On tile-based GPUs consecutive passes overlap, so per-scope
/// durations are not strictly additive; `frame_span` (first begin to last end) is the total.
pub(super) struct PassProfiler {
    pub queries: w::QuerySet,
    resolve: w::Buffer,
    readback: w::Buffer,
    labels: Vec<String>,
    /// When `false`, `scope()` returns `None` and `encode()` is a no-op so callers can sample
    /// every Nth frame without reallocating the query set or buffers.
    pub active: bool,
}
const PROFILE_CAPACITY: u32 = 256;
impl PassProfiler {
    pub fn new(device: &w::Device) -> Option<Self> {
        if !device.features().contains(w::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let bytes = u64::from(PROFILE_CAPACITY) * 8;
        Some(Self {
            queries: device.create_query_set(&w::QuerySetDescriptor {
                label: Some("pass profiler"),
                ty: w::QueryType::Timestamp,
                count: PROFILE_CAPACITY,
            }),
            resolve: device.create_buffer(&w::BufferDescriptor {
                label: Some("pass profiler resolve"),
                size: bytes,
                usage: w::BufferUsages::QUERY_RESOLVE | w::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            readback: device.create_buffer(&w::BufferDescriptor {
                label: Some("pass profiler readback"),
                size: bytes,
                usage: w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
            labels: Vec::new(),
            active: true,
        })
    }
    pub fn reset(&mut self) {
        self.labels.clear();
    }
    /// Reserve a begin/end timestamp pair for one render or compute pass.
    pub fn scope(&mut self, label: &str) -> Option<(u32, u32)> {
        if !self.active {
            return None;
        }
        let index = self.labels.len() as u32 * 2;
        if index + 2 > PROFILE_CAPACITY {
            return None;
        }
        self.labels.push(label.to_owned());
        Some((index, index + 1))
    }
    pub fn writes(&self, pair: Option<(u32, u32)>) -> Option<w::RenderPassTimestampWrites<'_>> {
        pair.map(|(b, e)| w::RenderPassTimestampWrites {
            query_set: &self.queries,
            beginning_of_pass_write_index: Some(b),
            end_of_pass_write_index: Some(e),
        })
    }
    pub fn compute_writes(&self, pair: Option<(u32, u32)>) -> Option<w::ComputePassTimestampWrites<'_>> {
        pair.map(|(b, e)| w::ComputePassTimestampWrites {
            query_set: &self.queries,
            beginning_of_pass_write_index: Some(b),
            end_of_pass_write_index: Some(e),
        })
    }
    pub fn encode(&self, encoder: &mut w::CommandEncoder) {
        if !self.active {
            return;
        }
        let used = self.labels.len() as u32 * 2;
        if used == 0 {
            return;
        }
        encoder.resolve_query_set(&self.queries, 0..used, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.readback, 0, u64::from(used) * 8);
    }
    /// Map the readback buffer (blocking) and return `(label, milliseconds)` per scope, plus the
    /// first-begin to last-end span as `frame_span`.
    pub fn read(&mut self, gpu: &Graphics) -> Result<Vec<(String, f64)>> {
        Ok(self
            .read_samples(gpu)?
            .into_iter()
            .map(|s| (s.label, s.dur_ms))
            .collect())
    }

    /// Map the readback buffer (blocking) and return structured GPU pass samples with both
    /// duration and start offset relative to the earliest pass begin timestamp (for timeline
    /// injection alongside CPU spans), plus `frame_span`.
    pub fn read_samples(&mut self, gpu: &Graphics) -> Result<Vec<GpuPassSample>> {
        let used = self.labels.len() * 2;
        if used == 0 {
            return Ok(Vec::new());
        }
        let slice = self.readback.slice(..(used as u64 * 8));
        let (tx, rx) = mpsc::channel();
        slice.map_async(w::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        gpu.device.poll(w::PollType::Wait {
            submission_index: None,
            timeout: Some(std::time::Duration::from_secs(10)),
        })?;
        rx.recv_timeout(std::time::Duration::from_secs(10))??;
        let period = f64::from(gpu.queue.get_timestamp_period());
        let data = slice.get_mapped_range()?;
        let times: &[u64] = bytemuck::cast_slice(&data);
        let first = times.iter().step_by(2).copied().min().unwrap_or(0);
        let last = times.iter().skip(1).step_by(2).copied().max().unwrap_or(0);
        let mut out = Vec::with_capacity(self.labels.len() + 1);
        for (i, label) in self.labels.iter().enumerate() {
            let b = times[i * 2];
            let e = times[i * 2 + 1];
            let ticks = e.saturating_sub(b);
            let offset_ticks = b.saturating_sub(first);
            out.push(GpuPassSample {
                label: label.clone(),
                dur_ms: ticks as f64 * period / 1_000_000.,
                start_offset_ms: offset_ticks as f64 * period / 1_000_000.,
            });
        }
        out.push(GpuPassSample {
            label: "frame_span".into(),
            dur_ms: last.saturating_sub(first) as f64 * period / 1_000_000.,
            start_offset_ms: 0.0,
        });
        drop(data);
        self.readback.unmap();
        Ok(out)
    }
}
