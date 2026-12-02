//! Offscreen replay / benchmark: no window, nothing on the desktop (automated runs must never
//! open a window the owner could mistake for the game). Same session, same renderer path, same
//! bench metrics; each frame is waited on, so the frame time here is CPU submit + GPU time
//! (no vsync pacing, no compositor).
use super::Options;
use super::bench::Bench;
use super::session::Session;
use anyhow::{Context, Result};
use std::time::Instant;

pub fn run(opts: Options) -> Result<serde_json::Value> {
    let mode = opts.bench_mode.clone().context("headless run needs --replay/--bench/--soak")?;
    let mut bench = Bench::new(mode, &opts)?;
    let mut s = Session::load(opts.cfg.clone(), &opts.play_dir, opts.world.as_deref(), &|m| eprintln!("agf play: {m}"))?;
    s.show_help = false;
    let size = opts.size.unwrap_or(opts.cfg.window.size);
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = agf_render::Graphics::connect_for_timing(&instance, None).context("GPU_UNAVAILABLE")?;
    let samples = opts.cfg.quality.presets.get(&opts.quality_name()).map_or(4, |q| q.samples);
    let mut r = agf_render::Renderer::with_samples(gpu, size, None, samples)?;
    let (_clouds, warm_ms) = super::app::prepare_renderer(&mut r, &mut s, &opts)?;
    bench.loaded(&s, warm_ms, &mut r);
    while !bench.done() {
        let t = Instant::now();
        bench.step(&mut s);
        let sim_ms = t.elapsed().as_secs_f64() * 1000.0;
        let t = Instant::now();
        let ticket = super::app::draw_session(&mut r, &mut s, None, None)?;
        let encode_ms = t.elapsed().as_secs_f64() * 1000.0;
        r.gpu.wait(ticket.clone())?;
        bench.frame(&s, &mut r, ticket, encode_ms, sim_ms)?;
    }
    let mut report = bench.report(&s, &r)?;
    report["headless"] = serde_json::json!(true);
    report["frame_ms_note"] = serde_json::json!("offscreen: each frame waited on (CPU submit + GPU), no vsync/compositor; the window adds present pacing");
    Ok(report)
}
