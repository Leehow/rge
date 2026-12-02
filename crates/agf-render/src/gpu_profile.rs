//! Process-wide pipeline creation counts and thread-local per-frame GPU/draw counters (`FrameStats`).
use agf_core::perf::FrameStats;
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicU64, Ordering};
use wgpu as w;

static RENDER: AtomicU64 = AtomicU64::new(0);
static COMPUTE: AtomicU64 = AtomicU64::new(0);

/// Cumulative wgpu API calls, not live objects, driver PSOs, or pipeline binds.
/// This excludes pipeline creation inside dependencies (such as egui-wgpu).
#[derive(Clone, Copy, Debug)]
pub struct PipelineCreations {
    pub render: u64,
    pub compute: u64,
}

/// Snapshot the process-wide AGF counters. Use a fresh process for per-run attribution.
pub fn pipeline_creations() -> PipelineCreations {
    PipelineCreations {
        render: RENDER.load(Ordering::Relaxed),
        compute: COMPUTE.load(Ordering::Relaxed),
    }
}

pub(crate) trait PipelineDeviceExt {
    fn create_counted_render_pipeline(
        &self,
        desc: &w::RenderPipelineDescriptor<'_>,
    ) -> w::RenderPipeline;

    fn create_counted_compute_pipeline(
        &self,
        desc: &w::ComputePipelineDescriptor<'_>,
    ) -> w::ComputePipeline;
}

impl PipelineDeviceExt for w::Device {
    fn create_counted_render_pipeline(
        &self,
        desc: &w::RenderPipelineDescriptor<'_>,
    ) -> w::RenderPipeline {
        let pipeline = self.create_render_pipeline(desc);
        RENDER.fetch_add(1, Ordering::Relaxed);
        pipeline
    }

    fn create_counted_compute_pipeline(
        &self,
        desc: &w::ComputePipelineDescriptor<'_>,
    ) -> w::ComputePipeline {
        let pipeline = self.create_compute_pipeline(desc);
        COMPUTE.fetch_add(1, Ordering::Relaxed);
        pipeline
    }
}

// ---------------------------------------------------------------------------
// Thread-local per-frame render counters (zero atomics, zero cost when off)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DrawKind {
    World,
    Shadow,
    Prepass,
    Ui,
    Post,
}

struct TlsFrame {
    stats: FrameStats,
    pipelines_start: u64,
}

thread_local! {
    static COUNTERS_ACTIVE: Cell<bool> = const { Cell::new(false) };
    static TLS_FRAME: RefCell<TlsFrame> = RefCell::new(TlsFrame {
        stats: FrameStats::default(),
        pipelines_start: 0,
    });
}

/// Begin collecting per-frame render counters on the current thread.
#[inline]
pub(crate) fn begin_frame(enabled: bool) {
    COUNTERS_ACTIVE.with(|a| a.set(enabled));
    if !enabled {
        return;
    }
    let p = pipeline_creations();
    TLS_FRAME.with(|f| {
        let mut guard = f.borrow_mut();
        guard.stats = FrameStats::default();
        guard.pipelines_start = p.render + p.compute;
    });
}

/// Finish the current frame and return the collected [`FrameStats`].
#[inline]
pub(crate) fn finish_frame() -> FrameStats {
    let was_active = COUNTERS_ACTIVE.with(|a| a.replace(false));
    if !was_active {
        return FrameStats::default();
    }
    let p = pipeline_creations();
    let total_p = p.render + p.compute;
    TLS_FRAME.with(|f| {
        let mut guard = f.borrow_mut();
        guard.stats.created_pipelines = total_p.saturating_sub(guard.pipelines_start) as u32;
        std::mem::take(&mut guard.stats)
    })
}

#[inline(always)]
pub(crate) fn is_active() -> bool {
    COUNTERS_ACTIVE.with(Cell::get)
}

#[inline(always)]
pub(crate) fn record_draw(kind: DrawKind, tris_per_instance: u64, instances: u32) {
    if !is_active() || instances == 0 {
        return;
    }
    let total_tris = tris_per_instance.saturating_mul(u64::from(instances));
    TLS_FRAME.with(|f| {
        let s = &mut f.borrow_mut().stats;
        s.draw_calls = s.draw_calls.saturating_add(1);
        s.triangles = s.triangles.saturating_add(total_tris);
        match kind {
            DrawKind::World => {
                s.world_draw_calls = s.world_draw_calls.saturating_add(1);
                s.world_triangles = s.world_triangles.saturating_add(total_tris);
            }
            DrawKind::Shadow => {
                s.shadow_draw_calls = s.shadow_draw_calls.saturating_add(1);
                s.shadow_triangles = s.shadow_triangles.saturating_add(total_tris);
            }
            DrawKind::Prepass => {
                s.prepass_draw_calls = s.prepass_draw_calls.saturating_add(1);
            }
            DrawKind::Ui => {
                s.ui_draw_calls = s.ui_draw_calls.saturating_add(1);
            }
            DrawKind::Post => {}
        }
    });
}

#[inline(always)]
pub(crate) fn record_world_instances(lod: usize, count: u32) {
    if !is_active() || count == 0 {
        return;
    }
    TLS_FRAME.with(|f| {
        let s = &mut f.borrow_mut().stats;
        s.instances_submitted = s.instances_submitted.saturating_add(count);
        let slot = lod.min(3);
        s.instances_per_lod[slot] = s.instances_per_lod[slot].saturating_add(count);
    });
}

#[inline(always)]
pub(crate) fn record_culled(count: u32) {
    if !is_active() {
        return;
    }
    TLS_FRAME.with(|f| {
        f.borrow_mut().stats.instances_culled = count;
    });
}

#[inline(always)]
pub(crate) fn record_buffer_upload(bytes: u64) {
    if !is_active() || bytes == 0 {
        return;
    }
    TLS_FRAME.with(|f| {
        let s = &mut f.borrow_mut().stats;
        s.upload_buffer_bytes = s.upload_buffer_bytes.saturating_add(bytes);
    });
}

#[inline(always)]
pub(crate) fn record_texture_upload(bytes: u64) {
    if !is_active() || bytes == 0 {
        return;
    }
    TLS_FRAME.with(|f| {
        let s = &mut f.borrow_mut().stats;
        s.upload_texture_bytes = s.upload_texture_bytes.saturating_add(bytes);
    });
}

#[inline(always)]
pub(crate) fn record_buffer_create(init_bytes: u64) {
    if !is_active() {
        return;
    }
    TLS_FRAME.with(|f| {
        let s = &mut f.borrow_mut().stats;
        s.created_buffers = s.created_buffers.saturating_add(1);
        s.upload_buffer_bytes = s.upload_buffer_bytes.saturating_add(init_bytes);
    });
}

#[inline(always)]
pub(crate) fn record_bind_group_create() {
    if !is_active() {
        return;
    }
    TLS_FRAME.with(|f| {
        let s = &mut f.borrow_mut().stats;
        s.created_bind_groups = s.created_bind_groups.saturating_add(1);
    });
}

#[inline(always)]
pub(crate) fn record_ui_atlas(occupancy: f64, glyphs: u32, clears: u32) {
    if !is_active() {
        return;
    }
    TLS_FRAME.with(|f| {
        let s = &mut f.borrow_mut().stats;
        s.glyph_atlas_occupancy = occupancy;
        s.glyph_atlas_glyphs = glyphs;
        s.glyph_atlas_clears = s.glyph_atlas_clears.saturating_add(clears);
    });
}
