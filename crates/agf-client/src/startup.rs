//! Start-up cost of an offline job (docs/09 tooling): process time to the first frame, the
//! recorded timing spans grouped into stages, and the steady frame cost.
use serde_json::{Value, json};

fn r3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// Stage of a top-level span name (`world: ...`, `renderer: ...`, ...).
fn stage(name: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    if n.starts_with("world") {
        "world build"
    } else if n.starts_with("gpu") {
        "gpu device"
    } else if n.starts_with("renderer") {
        "renderer + pipelines"
    } else if n.starts_with("frame 0") {
        "first frame (uploads, bakes, lazy pipelines)"
    } else if n.starts_with("frame") {
        "later frames"
    } else {
        "other"
    }
}

/// Serialize a [`agf_render::pipeline_cache::PipelineCacheStatus`] without leaking machine-local paths.
pub fn pipeline_cache_status_json(s: &agf_render::pipeline_cache::PipelineCacheStatus) -> Value {
    json!({
        "enabled": s.enabled,
        "state": s.state,
        "backend": s.backend,
        "key": s.key,
        "filename": s.filename,
        "cold_source_hash": s.cold_source_hash,
        "loaded_bytes": s.loaded_bytes,
        "saved_bytes": s.saved_bytes,
        "load_ms": s.load_ms,
        "save_ms": s.save_ms,
        "saves": s.saves,
    })
}

/// `to_first_frame_s`: process time when frame 0 was on the CPU side (the start-up figure);
/// `first_frame_s`: wall time of frame 0 itself (apply + warm-up + draw + wait); `later_draw_s`:
/// draw + wait of each later frame. Stage seconds are summed spans; stages may overlap (the
/// renderer is built on its own thread while the world builds).
pub fn report(to_first_frame_s: f64, first_frame_s: f64, later_draw_s: &[f64]) -> Value {
    let spans = agf_core::timing::records();
    let mut stages: Vec<(&'static str, f64)> = Vec::new();
    for s in spans.iter().filter(|s| s.depth == 0) {
        let k = stage(&s.name);
        match stages.iter_mut().find(|(n, _)| *n == k) {
            Some(e) => e.1 += s.seconds,
            None => stages.push((k, s.seconds)),
        }
    }
    let mut sorted = later_draw_s.to_vec();
    sorted.sort_by(f64::total_cmp);
    let median = sorted.get(sorted.len() / 2).copied();
    let pcache = agf_render::pipeline_cache::last_status();
    let backend = pcache
        .as_ref()
        .map(|s| s.backend.clone())
        .unwrap_or_else(agf_render::planned_backend_tag);
    json!({
        "backend": backend,
        "dx12_shader_compiler": agf_render::dx12_shader_compiler(),
        "pipeline_cache": pcache.as_ref().map(pipeline_cache_status_json),
        "to_first_frame_s": r3(to_first_frame_s),
        "first_frame_s": r3(first_frame_s),
        "frame_median_s": median.map(r3),
        "stages": stages.iter().map(|(n, v)| json!({"stage": n, "seconds": r3(*v)})).collect::<Vec<_>>(),
        "timing": agf_core::timing::report(),
    })
}

/// Offline renderer started on its own thread ([`spawn_renderer`]).
pub type RendererJob = std::thread::JoinHandle<anyhow::Result<(wgpu::AdapterInfo, agf_render::Renderer)>>;

/// Create the GPU device and the renderer (pipeline compilation) on a thread named `renderer`,
/// so the caller can build the world meanwhile: neither depends on the other.
pub fn spawn_renderer(size: [u32; 2], samples: u32) -> RendererJob {
    spawn_renderer_with_foliage(size, samples, agf_render::FoliageOptions::default())
}

pub(crate) fn spawn_renderer_with_foliage(
    size: [u32; 2],
    samples: u32,
    foliage: agf_render::FoliageOptions,
) -> RendererJob {
    std::thread::Builder::new()
        .name("renderer".into())
        .spawn(move || {
            use anyhow::Context;
            let gpu_span = agf_core::timing::span("gpu: instance + device");
            let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
            let gpu = agf_render::Graphics::connect_for_timing(&instance, None).context("GPU_UNAVAILABLE")?;
            drop(gpu_span);
            let adapter = gpu.adapter.get_info();
            let _span = agf_core::timing::span("renderer: create");
            Ok((adapter, agf_render::Renderer::with_foliage_coverage(gpu, size, None, samples, foliage)?))
        })
        .expect("spawn renderer thread")
}

/// Wait for [`spawn_renderer`] (the wait itself is a span: time the world build did not cover).
pub fn join_renderer(job: RendererJob) -> anyhow::Result<(wgpu::AdapterInfo, agf_render::Renderer)> {
    let _span = agf_core::timing::span("wait for renderer");
    job.join().unwrap_or_else(|_| Err(anyhow::anyhow!("renderer thread panicked")))
}

/// The DX12 shader compiler a renderer created now would use (`agf --build-info`).
pub fn dx12_shader_compiler_planned() -> String {
    agf_render::dx12_shader_compiler_planned()
}
