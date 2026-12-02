//! Lightweight CPU/GPU performance telemetry, per-frame counters (`FrameStats`),
//! counting allocator (`CountingAllocator`), `perf.jsonl` streaming, and Tracy-compatible
//! Chrome Trace JSON export (merging CPU spans and GPU pass timestamps onto one timeline).
//!
//! Runtime overhead when disabled (`is_enabled() == false`, the default):
//! every [`span`] call performs a single `Relaxed` atomic bool load and returns immediately
//! without reading clocks, touching TLS, or allocating memory.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::time::Instant;

static ENABLED: AtomicBool = AtomicBool::new(false);
static TRACE_ENABLED: AtomicBool = AtomicBool::new(false);
static EPOCH: OnceLock<Instant> = OnceLock::new();

#[inline]
fn epoch() -> Instant {
    *EPOCH.get_or_init(Instant::now)
}

/// Enable or disable runtime performance span & counter collection. Default is `false`.
pub fn set_enabled(on: bool) {
    if on {
        let _ = epoch();
    }
    ENABLED.store(on, Ordering::Relaxed);
}

/// Returns `true` if runtime performance telemetry is enabled.
#[inline(always)]
pub fn is_enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Enable or disable chronological CPU+GPU timeline trace capture (Tracy-importable Chrome Trace JSON).
/// Default is `false`.
pub fn set_trace_enabled(on: bool) {
    if on {
        set_enabled(true);
    }
    TRACE_ENABLED.store(on, Ordering::Relaxed);
}

#[inline(always)]
pub fn is_trace_enabled() -> bool {
    TRACE_ENABLED.load(Ordering::Relaxed)
}

/// Seconds since telemetry epoch (monotonic).
#[inline]
pub fn now_us() -> f64 {
    epoch().elapsed().as_secs_f64() * 1_000_000.0
}

// ---------------------------------------------------------------------------
// Counting Global Allocator (opt-in via `bench-alloc` feature in `agf-cli`)
// ---------------------------------------------------------------------------

static ALLOC_ACTIVE: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicU64 = AtomicU64::new(0);
static ALLOC_BYTES: AtomicU64 = AtomicU64::new(0);
static DEALLOC_COUNT: AtomicU64 = AtomicU64::new(0);
static DEALLOC_BYTES: AtomicU64 = AtomicU64::new(0);
static LIVE_BYTES: AtomicI64 = AtomicI64::new(0);

/// Lock-free counting wrapper around [`std::alloc::System`].
/// Installed as `#[global_allocator]` only when the `bench-alloc` Cargo feature is enabled.
pub struct CountingAllocator;

// SAFETY: Delegates directly to `std::alloc::System` and only updates lock-free atomics.
unsafe impl GlobalAlloc for CountingAllocator {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            ALLOC_ACTIVE.store(true, Ordering::Relaxed);
            let bytes = layout.size() as u64;
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(bytes, Ordering::Relaxed);
            LIVE_BYTES.fetch_add(bytes as i64, Ordering::Relaxed);
        }
        ptr
    }

    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let bytes = layout.size() as u64;
        DEALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        DEALLOC_BYTES.fetch_add(bytes, Ordering::Relaxed);
        LIVE_BYTES.fetch_sub(bytes as i64, Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            ALLOC_ACTIVE.store(true, Ordering::Relaxed);
            let bytes = layout.size() as u64;
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(bytes, Ordering::Relaxed);
            LIVE_BYTES.fetch_add(bytes as i64, Ordering::Relaxed);
        }
        ptr
    }

    #[inline]
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new_ptr = unsafe { System.realloc(ptr, layout, new_size) };
        if !new_ptr.is_null() {
            ALLOC_ACTIVE.store(true, Ordering::Relaxed);
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(new_size as u64, Ordering::Relaxed);
            let diff = new_size as i64 - layout.size() as i64;
            LIVE_BYTES.fetch_add(diff, Ordering::Relaxed);
        }
        new_ptr
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct AllocSnapshot {
    pub active: bool,
    pub alloc_count: u64,
    pub alloc_bytes: u64,
    pub dealloc_count: u64,
    pub dealloc_bytes: u64,
    pub live_bytes: i64,
}

impl AllocSnapshot {
    /// Returns `(alloc_count_delta, alloc_bytes_delta)` since `before`.
    pub fn delta_since(self, before: Self) -> (u64, u64) {
        (
            self.alloc_count.saturating_sub(before.alloc_count),
            self.alloc_bytes.saturating_sub(before.alloc_bytes),
        )
    }
}

/// Snapshot process-wide heap allocation counters (`active == false` unless `bench-alloc` is enabled).
#[inline]
pub fn alloc_snapshot() -> AllocSnapshot {
    let active = ALLOC_ACTIVE.load(Ordering::Relaxed);
    if !active {
        return AllocSnapshot::default();
    }
    AllocSnapshot {
        active: true,
        alloc_count: ALLOC_COUNT.load(Ordering::Relaxed),
        alloc_bytes: ALLOC_BYTES.load(Ordering::Relaxed),
        dealloc_count: DEALLOC_COUNT.load(Ordering::Relaxed),
        dealloc_bytes: DEALLOC_BYTES.load(Ordering::Relaxed),
        live_bytes: LIVE_BYTES.load(Ordering::Relaxed),
    }
}

// ---------------------------------------------------------------------------
// Per-frame telemetry counters (PERF_DESIGN_v2 §4.1)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FrameStats {
    // Geometry & draw submission
    pub draw_calls: u32,
    pub world_draw_calls: u32,
    pub shadow_draw_calls: u32,
    pub prepass_draw_calls: u32,
    pub triangles: u64,
    pub world_triangles: u64,
    pub shadow_triangles: u64,
    pub instances_submitted: u32,
    pub instances_culled: u32,
    pub instances_per_lod: [u32; 4],

    // GPU uploads & per-frame object creations
    pub upload_buffer_bytes: u64,
    pub upload_texture_bytes: u64,
    pub created_buffers: u32,
    pub created_bind_groups: u32,
    pub created_pipelines: u32,

    // UI (rge-ui + GPU UI pass)
    pub ui_nodes_total: u32,
    pub ui_nodes_layout: u32,
    pub ui_paint_area_px: f64,
    pub ui_draw_calls: u32,
    pub ui_primitives: u32,
    pub text_cache_hits: u64,
    pub text_cache_misses: u64,
    pub text_cache_hit_rate: f64,
    pub glyph_atlas_occupancy: f64,
    pub glyph_atlas_glyphs: u32,
    pub glyph_atlas_clears: u32,

    // Protocol & state sync
    pub protocol_msgs: u64,
    pub protocol_bytes: u64,
    pub protocol_patch_ops: u64,
    pub view_delta_merges: u64,

    // CPU heap allocations (non-zero when `bench-alloc` feature is active)
    pub heap_alloc_count: u64,
    pub heap_alloc_bytes: u64,
    pub heap_alloc_tracked: bool,
}

impl FrameStats {
    /// Merge CPU-side `rge-ui` frame counters into this `FrameStats`.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_ui_cpu(
        &mut self,
        nodes_total: u32,
        nodes_layout: u32,
        paint_area_px: f64,
        primitives: u32,
        text_hits: u64,
        text_misses: u64,
    ) {
        self.ui_nodes_total = nodes_total;
        self.ui_nodes_layout = nodes_layout;
        self.ui_paint_area_px = paint_area_px;
        self.ui_primitives = primitives;
        self.text_cache_hits = text_hits;
        self.text_cache_misses = text_misses;
        let total = text_hits + text_misses;
        self.text_cache_hit_rate = if total > 0 {
            text_hits as f64 / total as f64
        } else {
            1.0
        };
    }

    /// Apply protocol / ViewDelta counters drained from thread-local or process counters.
    pub fn apply_protocol(&mut self, msgs: u64, bytes: u64, ops: u64, merges: u64) {
        self.protocol_msgs = self.protocol_msgs.saturating_add(msgs);
        self.protocol_bytes = self.protocol_bytes.saturating_add(bytes);
        self.protocol_patch_ops = self.protocol_patch_ops.saturating_add(ops);
        self.view_delta_merges = self.view_delta_merges.saturating_add(merges);
    }

    /// Apply heap allocation delta recorded across a frame.
    pub fn apply_alloc_delta(&mut self, before: AllocSnapshot, after: AllocSnapshot) {
        self.heap_alloc_tracked = before.active || after.active;
        if self.heap_alloc_tracked {
            let (c, b) = after.delta_since(before);
            self.heap_alloc_count = c;
            self.heap_alloc_bytes = b;
        }
    }

    /// Concise 2-line human-readable telemetry summary for F3 live debug HUDs.
    pub fn hud_summary(&self) -> String {
        let up_kb = (self.upload_buffer_bytes + self.upload_texture_bytes) as f64 / 1024.0;
        let alloc = if self.heap_alloc_tracked {
            format!(
                " · alloc {} ({:.1}KB)",
                self.heap_alloc_count,
                self.heap_alloc_bytes as f64 / 1024.0
            )
        } else {
            String::new()
        };
        format!(
            "draws {} (W:{} S:{} U:{}) · tris {:.1}k · inst {} (cull {})\nup {:.1}KB · new B:{} BG:{} P:{} · txt {:.0}% · atlas {:.0}%{alloc}",
            self.draw_calls,
            self.world_draw_calls,
            self.shadow_draw_calls,
            self.ui_draw_calls,
            self.triangles as f64 / 1000.0,
            self.instances_submitted,
            self.instances_culled,
            up_kb,
            self.created_buffers,
            self.created_bind_groups,
            self.created_pipelines,
            self.text_cache_hit_rate * 100.0,
            self.glyph_atlas_occupancy * 100.0,
        )
    }
}

// ---------------------------------------------------------------------------
// Protocol / sync atomic accumulators (zero-cost when telemetry is disabled)
// ---------------------------------------------------------------------------

static PROTO_MSGS: AtomicU64 = AtomicU64::new(0);
static PROTO_BYTES: AtomicU64 = AtomicU64::new(0);
static PROTO_OPS: AtomicU64 = AtomicU64::new(0);
static VIEW_DELTA_MERGES: AtomicU64 = AtomicU64::new(0);

#[inline(always)]
pub fn record_protocol_message(bytes: u64) {
    if is_enabled() {
        PROTO_MSGS.fetch_add(1, Ordering::Relaxed);
        PROTO_BYTES.fetch_add(bytes, Ordering::Relaxed);
    }
}

#[inline(always)]
pub fn record_protocol_ops(ops: u64) {
    if is_enabled() && ops > 0 {
        PROTO_OPS.fetch_add(ops, Ordering::Relaxed);
    }
}

#[inline(always)]
pub fn record_view_delta_merge(merges: u64) {
    if is_enabled() && merges > 0 {
        VIEW_DELTA_MERGES.fetch_add(merges, Ordering::Relaxed);
    }
}

/// Drain protocol counters accumulated since the last call: `(msgs, bytes, ops, merges)`.
pub fn take_protocol_counters() -> (u64, u64, u64, u64) {
    (
        PROTO_MSGS.swap(0, Ordering::Relaxed),
        PROTO_BYTES.swap(0, Ordering::Relaxed),
        PROTO_OPS.swap(0, Ordering::Relaxed),
        VIEW_DELTA_MERGES.swap(0, Ordering::Relaxed),
    )
}

// ---------------------------------------------------------------------------
// Zero-dep hierarchical CPU span recorder (TLS ring per frame)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CpuSpanSample {
    pub name: &'static str,
    pub start_us: f64,
    pub dur_us: f64,
    pub depth: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GpuPassSample {
    pub label: String,
    pub dur_ms: f64,
    /// Pass start offset relative to the earliest pass begin timestamp in the frame (ms).
    pub start_offset_ms: f64,
}

struct TlsSpanBuf {
    depth: u32,
    samples: Vec<CpuSpanSample>,
}

thread_local! {
    static TLS_SPANS: RefCell<TlsSpanBuf> = const {
        RefCell::new(TlsSpanBuf {
            depth: 0,
            samples: Vec::new(),
        })
    };
}

/// RAII CPU timing span guard. Compiles to a single relaxed atomic check when telemetry is off.
pub struct SpanGuard {
    name: &'static str,
    start: Option<Instant>,
    depth: u32,
}

/// Start a named CPU performance span (no-op when [`is_enabled`] is `false`).
#[inline(always)]
pub fn span(name: &'static str) -> SpanGuard {
    if !is_enabled() {
        return SpanGuard {
            name,
            start: None,
            depth: 0,
        };
    }
    let depth = TLS_SPANS.with(|buf| {
        let mut b = buf.borrow_mut();
        let d = b.depth;
        b.depth = d.saturating_add(1);
        d
    });
    SpanGuard {
        name,
        start: Some(Instant::now()),
        depth,
    }
}

impl Drop for SpanGuard {
    #[inline(always)]
    fn drop(&mut self) {
        let Some(start) = self.start else {
            return;
        };
        let dur_us = start.elapsed().as_secs_f64() * 1_000_000.0;
        let start_us = start.saturating_duration_since(epoch()).as_secs_f64() * 1_000_000.0;
        let name = self.name;
        let depth = self.depth;
        TLS_SPANS.with(|buf| {
            let mut b = buf.borrow_mut();
            b.depth = b.depth.saturating_sub(1);
            b.samples.push(CpuSpanSample {
                name,
                start_us,
                dur_us,
                depth,
            });
        });
    }
}

/// Record a pre-measured CPU span duration (in milliseconds) from a crate that does not depend on `agf-core`
/// (e.g. `rge-ui`'s `ui.layout` and `ui.paint`). No-op when [`is_enabled`] is `false`.
#[inline]
pub fn record_span_ms(name: &'static str, ms: f64) {
    if !is_enabled() || !ms.is_finite() || ms < 0.0 {
        return;
    }
    let dur_us = ms * 1000.0;
    let end_us = now_us();
    let start_us = (end_us - dur_us).max(0.0);
    TLS_SPANS.with(|buf| {
        let mut b = buf.borrow_mut();
        let depth = b.depth;
        b.samples.push(CpuSpanSample {
            name,
            start_us,
            dur_us,
            depth,
        });
    });
}

/// Drain all CPU span samples recorded on the current thread since the previous drain.
pub fn take_thread_spans() -> Vec<CpuSpanSample> {
    TLS_SPANS.with(|buf| {
        let mut b = buf.borrow_mut();
        std::mem::take(&mut b.samples)
    })
}

/// Clear any pending CPU span samples on the current thread (e.g. after warmup).
pub fn clear_thread_spans() {
    TLS_SPANS.with(|buf| {
        let mut b = buf.borrow_mut();
        b.samples.clear();
        b.depth = 0;
    });
}

/// Convenience macro for scoped CPU profiling spans.
#[macro_export]
macro_rules! perf_span {
    ($name:expr) => {
        let _agf_perf_span_guard = $crate::perf::span($name);
    };
}

// ---------------------------------------------------------------------------
// Distribution stats, perf.jsonl streaming, & Tracy-compatible Chrome Trace export
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DistStats {
    pub n: usize,
    pub mean: f64,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub min: f64,
    pub max: f64,
}

pub fn percentile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = (((sorted.len() - 1) as f64) * q.clamp(0.0, 1.0)).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

pub fn dist_stats(samples: &[f64]) -> Option<DistStats> {
    if samples.is_empty() {
        return None;
    }
    let mut s = samples.to_vec();
    s.sort_by(f64::total_cmp);
    let mean = s.iter().sum::<f64>() / s.len() as f64;
    Some(DistStats {
        n: s.len(),
        mean,
        p50: percentile(&s, 0.50),
        p95: percentile(&s, 0.95),
        p99: percentile(&s, 0.99),
        min: s[0],
        max: s[s.len() - 1],
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RankedTiming {
    pub name: String,
    pub n: usize,
    pub mean_ms: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
    pub calls_per_frame: f64,
}

#[derive(Clone, Debug)]
struct TraceEvent {
    name: String,
    cat: &'static str,
    pid: u32,
    tid: u32,
    ts_us: f64,
    dur_us: f64,
}

/// Aggregates per-frame timings, CPU spans, GPU passes, and [`FrameStats`] across a benchmark run,
/// with optional `perf.jsonl` line streaming and Tracy-compatible Chrome Trace JSON export.
pub struct PerfAggregator {
    frame_ms: Vec<f64>,
    gpu_frame_span_ms: Vec<f64>,
    cpu_spans_per_frame: BTreeMap<String, Vec<f64>>,
    cpu_span_calls: BTreeMap<String, u64>,
    gpu_passes_per_frame: BTreeMap<String, Vec<f64>>,
    frames_stats: Vec<FrameStats>,
    trace_events: Vec<TraceEvent>,
    record_trace: bool,
    jsonl: Option<std::io::BufWriter<std::fs::File>>,
}

impl PerfAggregator {
    pub fn new(record_trace: bool, jsonl_path: Option<&Path>) -> anyhow::Result<Self> {
        let jsonl = match jsonl_path {
            Some(p) => {
                if let Some(parent) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
                    std::fs::create_dir_all(parent)?;
                }
                Some(std::io::BufWriter::new(std::fs::File::create(p)?))
            }
            None => None,
        };
        Ok(Self {
            frame_ms: Vec::new(),
            gpu_frame_span_ms: Vec::new(),
            cpu_spans_per_frame: BTreeMap::new(),
            cpu_span_calls: BTreeMap::new(),
            gpu_passes_per_frame: BTreeMap::new(),
            frames_stats: Vec::new(),
            trace_events: Vec::new(),
            record_trace,
            jsonl,
        })
    }

    /// Record one measured frame's wall time, counters, CPU spans, and optional GPU pass samples.
    pub fn push_frame(
        &mut self,
        frame_index: u64,
        frame_ms: f64,
        stats: FrameStats,
        cpu_spans: Vec<CpuSpanSample>,
        gpu_passes: Option<&[GpuPassSample]>,
    ) -> anyhow::Result<()> {
        self.frame_ms.push(frame_ms);

        // Sum CPU span durations per name within this frame.
        let mut frame_cpu_ms: BTreeMap<String, f64> = BTreeMap::new();
        let mut submit_ts_us: Option<f64> = None;
        for sp in &cpu_spans {
            *frame_cpu_ms.entry(sp.name.to_owned()).or_insert(0.0) += sp.dur_us / 1000.0;
            *self.cpu_span_calls.entry(sp.name.to_owned()).or_insert(0) += 1;
            if sp.name == "submit" {
                submit_ts_us = Some(sp.start_us);
            }
            if self.record_trace {
                self.trace_events.push(TraceEvent {
                    name: sp.name.to_owned(),
                    cat: "cpu",
                    pid: 1,
                    tid: 1,
                    ts_us: sp.start_us,
                    dur_us: sp.dur_us,
                });
            }
        }
        for (name, ms) in &frame_cpu_ms {
            self.cpu_spans_per_frame
                .entry(name.clone())
                .or_default()
                .push(*ms);
        }

        // Sum same-named GPU passes within this frame (e.g. 4 shadow cascades -> total `shadow`).
        let mut frame_gpu_ms: BTreeMap<String, f64> = BTreeMap::new();
        if let Some(passes) = gpu_passes {
            let gpu_anchor_us = submit_ts_us.unwrap_or_else(now_us);
            for gp in passes {
                if gp.label == "frame_span" {
                    self.gpu_frame_span_ms.push(gp.dur_ms);
                    continue;
                }
                *frame_gpu_ms.entry(gp.label.clone()).or_insert(0.0) += gp.dur_ms;
                if self.record_trace {
                    self.trace_events.push(TraceEvent {
                        name: gp.label.clone(),
                        cat: "gpu",
                        pid: 2,
                        tid: 1,
                        ts_us: gpu_anchor_us + gp.start_offset_ms * 1000.0,
                        dur_us: gp.dur_ms * 1000.0,
                    });
                }
            }
            for (label, ms) in &frame_gpu_ms {
                self.gpu_passes_per_frame
                    .entry(label.clone())
                    .or_default()
                    .push(*ms);
            }
        }

        if let Some(writer) = &mut self.jsonl {
            let row = json!({
                "frame": frame_index,
                "frame_ms": round3(frame_ms),
                "stats": &stats,
                "cpu_spans_ms": frame_cpu_ms,
                "gpu_passes_ms": frame_gpu_ms,
            });
            serde_json::to_writer(&mut *writer, &row)?;
            writeln!(writer)?;
        }

        self.frames_stats.push(stats);
        Ok(())
    }

    pub fn flush_jsonl(&mut self) -> anyhow::Result<()> {
        if let Some(w) = &mut self.jsonl {
            w.flush()?;
        }
        Ok(())
    }

    /// Write a Tracy-importable (`import-chrome`) / Perfetto Chrome Trace JSON file containing
    /// both CPU hierarchical spans (`pid=1`) and GPU pass timestamps (`pid=2`) on one timeline.
    pub fn write_chrome_trace(&self, path: &Path) -> anyhow::Result<usize> {
        if let Some(parent) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let mut events: Vec<Value> = Vec::with_capacity(self.trace_events.len() + 4);
        events.push(json!({"name":"process_name","ph":"M","pid":1,"tid":0,"args":{"name":"CPU"}}));
        events.push(json!({"name":"thread_name","ph":"M","pid":1,"tid":1,"args":{"name":"Main"}}));
        events.push(json!({"name":"process_name","ph":"M","pid":2,"tid":0,"args":{"name":"GPU"}}));
        events.push(json!({"name":"thread_name","ph":"M","pid":2,"tid":1,"args":{"name":"GPU Queue (PassProfiler)"}}));
        for e in &self.trace_events {
            events.push(json!({
                "name": e.name,
                "cat": e.cat,
                "ph": "X",
                "pid": e.pid,
                "tid": e.tid,
                "ts": round3(e.ts_us),
                "dur": round3(e.dur_us),
            }));
        }
        let doc = json!({
            "displayTimeUnit": "ms",
            "metadata": {
                "format": "chrome-trace-tracy-compatible",
                "note": "Import into Tracy via tracy-import-chrome or open in Perfetto / chrome://tracing"
            },
            "traceEvents": events,
        });
        std::fs::write(path, serde_json::to_vec(&doc)?)?;
        Ok(self.trace_events.len())
    }

    pub fn frame_count(&self) -> usize {
        self.frame_ms.len()
    }

    /// Build the structured `perf.json` body (frame timing distribution, hitches, top-10 CPU spans,
    /// top-5 GPU passes, all spans/passes, and mean/max `FrameStats` counters).
    pub fn summary_json(&self) -> Value {
        let frames_n = self.frame_ms.len().max(1) as f64;
        let frame_dist = dist_stats(&self.frame_ms);
        let gpu_span_dist = dist_stats(&self.gpu_frame_span_ms);
        let hitches_33 = self.frame_ms.iter().filter(|&&ms| ms > 33.333).count() as u64;
        let hitches_16 = self.frame_ms.iter().filter(|&&ms| ms > 16.667).count() as u64;

        let mut cpu_ranked: Vec<RankedTiming> = self
            .cpu_spans_per_frame
            .iter()
            .filter_map(|(name, vals)| {
                let d = dist_stats(vals)?;
                let calls = *self.cpu_span_calls.get(name).unwrap_or(&0) as f64 / frames_n;
                Some(RankedTiming {
                    name: name.clone(),
                    n: d.n,
                    mean_ms: round4(d.mean),
                    p50_ms: round4(d.p50),
                    p95_ms: round4(d.p95),
                    p99_ms: round4(d.p99),
                    max_ms: round4(d.max),
                    calls_per_frame: round3(calls),
                })
            })
            .collect();
        cpu_ranked.sort_by(|a, b| b.mean_ms.total_cmp(&a.mean_ms));
        let top10_cpu: Vec<RankedTiming> = cpu_ranked.iter().take(10).cloned().collect();

        let mut gpu_ranked: Vec<RankedTiming> = self
            .gpu_passes_per_frame
            .iter()
            .filter_map(|(name, vals)| {
                let d = dist_stats(vals)?;
                Some(RankedTiming {
                    name: name.clone(),
                    n: d.n,
                    mean_ms: round4(d.mean),
                    p50_ms: round4(d.p50),
                    p95_ms: round4(d.p95),
                    p99_ms: round4(d.p99),
                    max_ms: round4(d.max),
                    calls_per_frame: 1.0,
                })
            })
            .collect();
        gpu_ranked.sort_by(|a, b| b.mean_ms.total_cmp(&a.mean_ms));
        let top5_gpu: Vec<RankedTiming> = gpu_ranked.iter().take(5).cloned().collect();

        let counters = summarize_frame_stats(&self.frames_stats);
        let p50 = frame_dist.as_ref().map_or(0.0, |d| d.p50);
        let p95 = frame_dist.as_ref().map_or(0.0, |d| d.p95);
        let p99 = frame_dist.as_ref().map_or(0.0, |d| d.p99);

        json!({
            "frames": self.frame_ms.len(),
            "frame_ms": frame_dist,
            "fps_at_p50": if p50 > 0.0 { round2(1000.0 / p50) } else { 0.0 },
            "fps_at_p95": if p95 > 0.0 { round2(1000.0 / p95) } else { 0.0 },
            "fps_at_p99": if p99 > 0.0 { round2(1000.0 / p99) } else { 0.0 },
            "hitches_over_33ms": hitches_33,
            "hitches_over_16ms": hitches_16,
            "gpu_frame_span_ms": gpu_span_dist,
            "top_10_cpu_spans": top10_cpu,
            "top_5_gpu_passes": top5_gpu,
            "all_cpu_spans": cpu_ranked,
            "all_gpu_passes": gpu_ranked,
            "counters": counters,
        })
    }
}

fn summarize_frame_stats(frames: &[FrameStats]) -> Value {
    if frames.is_empty() {
        return Value::Null;
    }
    let avg = |f: fn(&FrameStats) -> f64| -> f64 {
        round3(frames.iter().map(f).sum::<f64>() / frames.len() as f64)
    };
    let max_u64 = |f: fn(&FrameStats) -> u64| -> u64 { frames.iter().map(f).max().unwrap_or(0) };
    let last = frames.last().unwrap();
    let alloc_tracked = frames.iter().any(|s| s.heap_alloc_tracked);

    json!({
        "draw_calls_mean": avg(|s| s.draw_calls as f64),
        "draw_calls_max": max_u64(|s| s.draw_calls as u64),
        "world_draw_calls_mean": avg(|s| s.world_draw_calls as f64),
        "shadow_draw_calls_mean": avg(|s| s.shadow_draw_calls as f64),
        "prepass_draw_calls_mean": avg(|s| s.prepass_draw_calls as f64),
        "triangles_mean": avg(|s| s.triangles as f64),
        "triangles_max": max_u64(|s| s.triangles),
        "world_triangles_mean": avg(|s| s.world_triangles as f64),
        "shadow_triangles_mean": avg(|s| s.shadow_triangles as f64),
        "instances_submitted_mean": avg(|s| s.instances_submitted as f64),
        "instances_culled_mean": avg(|s| s.instances_culled as f64),
        "instances_per_lod_mean": [
            avg(|s| s.instances_per_lod[0] as f64),
            avg(|s| s.instances_per_lod[1] as f64),
            avg(|s| s.instances_per_lod[2] as f64),
            avg(|s| s.instances_per_lod[3] as f64),
        ],
        "upload_buffer_bytes_mean": avg(|s| s.upload_buffer_bytes as f64),
        "upload_buffer_bytes_max": max_u64(|s| s.upload_buffer_bytes),
        "upload_texture_bytes_mean": avg(|s| s.upload_texture_bytes as f64),
        "created_buffers_mean": avg(|s| s.created_buffers as f64),
        "created_buffers_max": max_u64(|s| s.created_buffers as u64),
        "created_bind_groups_mean": avg(|s| s.created_bind_groups as f64),
        "created_bind_groups_max": max_u64(|s| s.created_bind_groups as u64),
        "created_pipelines_total": frames.iter().map(|s| s.created_pipelines as u64).sum::<u64>(),
        "ui_nodes_total_mean": avg(|s| s.ui_nodes_total as f64),
        "ui_nodes_layout_mean": avg(|s| s.ui_nodes_layout as f64),
        "ui_paint_area_px_mean": avg(|s| s.ui_paint_area_px),
        "ui_draw_calls_mean": avg(|s| s.ui_draw_calls as f64),
        "ui_primitives_mean": avg(|s| s.ui_primitives as f64),
        "text_cache_hits_total": frames.iter().map(|s| s.text_cache_hits).sum::<u64>(),
        "text_cache_misses_total": frames.iter().map(|s| s.text_cache_misses).sum::<u64>(),
        "text_cache_hit_rate_mean": avg(|s| s.text_cache_hit_rate),
        "glyph_atlas_occupancy_last": round4(last.glyph_atlas_occupancy),
        "glyph_atlas_glyphs_last": last.glyph_atlas_glyphs,
        "glyph_atlas_clears_total": frames.iter().map(|s| s.glyph_atlas_clears as u64).sum::<u64>(),
        "protocol_msgs_total": frames.iter().map(|s| s.protocol_msgs).sum::<u64>(),
        "protocol_bytes_total": frames.iter().map(|s| s.protocol_bytes).sum::<u64>(),
        "protocol_patch_ops_total": frames.iter().map(|s| s.protocol_patch_ops).sum::<u64>(),
        "view_delta_merges_total": frames.iter().map(|s| s.view_delta_merges).sum::<u64>(),
        "heap_alloc_tracked": alloc_tracked,
        "heap_alloc_count_mean": avg(|s| s.heap_alloc_count as f64),
        "heap_alloc_count_max": max_u64(|s| s.heap_alloc_count),
        "heap_alloc_bytes_mean": avg(|s| s.heap_alloc_bytes as f64),
        "heap_alloc_bytes_max": max_u64(|s| s.heap_alloc_bytes),
    })
}

#[inline]
fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[inline]
fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

#[inline]
fn round4(v: f64) -> f64 {
    (v * 10000.0).round() / 10000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_spans_record_nothing_and_enabled_spans_nest() {
        // Test disabled path
        set_enabled(false);
        clear_thread_spans();
        {
            let _g = span("disabled.outer");
        }
        assert!(take_thread_spans().is_empty());

        // Test enabled nested spans
        set_enabled(true);
        clear_thread_spans();
        {
            let _outer = span("outer");
            {
                let _inner = span("inner");
            }
        }
        let spans = take_thread_spans();
        set_enabled(false);
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].name, "inner");
        assert_eq!(spans[0].depth, 1);
        assert_eq!(spans[1].name, "outer");
        assert_eq!(spans[1].depth, 0);
    }

    #[test]
    fn aggregator_ranks_top_cpu_and_gpu_and_writes_tracy_chrome_trace() {
        let mut agg = PerfAggregator::new(true, None).unwrap();
        for f in 0..5u64 {
            let mut st = FrameStats::default();
            st.draw_calls = 120 + f as u32;
            st.triangles = 50_000;
            st.ui_nodes_total = 200;
            st.ui_nodes_layout = 200;
            let cpu = vec![
                CpuSpanSample { name: "encode.world", start_us: f as f64 * 10_000.0, dur_us: 2500.0, depth: 0 },
                CpuSpanSample { name: "cull", start_us: f as f64 * 10_000.0 + 100.0, dur_us: 400.0, depth: 1 },
                CpuSpanSample { name: "submit", start_us: f as f64 * 10_000.0 + 3000.0, dur_us: 150.0, depth: 0 },
            ];
            let gpu = vec![
                GpuPassSample { label: "shadow".into(), dur_ms: 0.4, start_offset_ms: 0.0 },
                GpuPassSample { label: "shadow".into(), dur_ms: 0.5, start_offset_ms: 0.4 },
                GpuPassSample { label: "world".into(), dur_ms: 2.2, start_offset_ms: 0.9 },
                GpuPassSample { label: "frame_span".into(), dur_ms: 3.1, start_offset_ms: 0.0 },
            ];
            agg.push_frame(f, if f == 4 { 36.0 } else { 10.0 }, st, cpu, Some(&gpu))
                .unwrap();
        }
        let summary = agg.summary_json();
        assert_eq!(summary["frames"], 5);
        assert_eq!(summary["hitches_over_33ms"], 1);
        assert_eq!(summary["top_10_cpu_spans"][0]["name"], "encode.world");
        assert_eq!(summary["top_5_gpu_passes"][0]["name"], "world");
        // Shadow cascades (0.4 + 0.5) should sum per frame to 0.9 ms.
        assert_eq!(summary["top_5_gpu_passes"][1]["name"], "shadow");
        assert!((summary["top_5_gpu_passes"][1]["mean_ms"].as_f64().unwrap() - 0.9).abs() < 1e-3);

        let tmp = std::env::temp_dir().join(format!(
            "agf-perf-trace-test-{}.json",
            std::process::id()
        ));
        let n = agg.write_chrome_trace(&tmp).unwrap();
        assert_eq!(n, 5 * (3 + 3)); // 3 CPU + 3 non-frame_span GPU per frame
        let parsed: Value = serde_json::from_slice(&std::fs::read(&tmp).unwrap()).unwrap();
        let _ = std::fs::remove_file(&tmp);
        assert!(parsed["traceEvents"].as_array().unwrap().len() >= n + 4);
    }
}
