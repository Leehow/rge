//! Deterministic headless performance benchmark suite (`agf bench --scene ...`, PERF-001).
//!
//! Covers all 7 stress scenes from `docs/handoff/perf/PERF_DESIGN_v2.md` §4.2:
//! `B-WORLD`, `B-CROWD`, `B-UI`, `B-SCRIPT-1K`, `B-SIM-1K`, `B-SIM-10K`, `B-NIGHT`.
pub mod mock_sim;
mod scenes;

use agf_core::perf::{self, FrameStats, GpuPassSample, PerfAggregator, dist_stats};
use agf_render::{
    Graphics, Renderer, SmaaPreset, Temporal, UpscaleConfig, UpscaleMode, UpscaleQuality,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BenchScene {
    BWorld,
    BCrowd,
    BUi,
    BScript1k,
    BSim1k,
    BSim10k,
    BNight,
}

impl BenchScene {
    pub const ALL: &'static [Self] = &[
        Self::BWorld,
        Self::BCrowd,
        Self::BUi,
        Self::BScript1k,
        Self::BSim1k,
        Self::BSim10k,
        Self::BNight,
    ];

    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_uppercase().as_str() {
            "B-WORLD" | "WORLD" => Ok(Self::BWorld),
            "B-CROWD" | "CROWD" => Ok(Self::BCrowd),
            "B-UI" | "UI" => Ok(Self::BUi),
            "B-SCRIPT-1K" | "SCRIPT-1K" | "SCRIPT" => Ok(Self::BScript1k),
            "B-SIM-1K" | "SIM-1K" => Ok(Self::BSim1k),
            "B-SIM-10K" | "SIM-10K" => Ok(Self::BSim10k),
            "B-NIGHT" | "NIGHT" => Ok(Self::BNight),
            other => bail!(
                "unknown --scene `{other}`; expected one of B-WORLD, B-CROWD, B-UI, B-SCRIPT-1K, B-SIM-1K, B-SIM-10K, B-NIGHT"
            ),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::BWorld => "B-WORLD",
            Self::BCrowd => "B-CROWD",
            Self::BUi => "B-UI",
            Self::BScript1k => "B-SCRIPT-1K",
            Self::BSim1k => "B-SIM-1K",
            Self::BSim10k => "B-SIM-10K",
            Self::BNight => "B-NIGHT",
        }
    }

    fn is_world_scene(self) -> bool {
        matches!(self, Self::BWorld | Self::BCrowd | Self::BNight)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BenchTier {
    T0,
    T1,
    T2,
    T3,
    T4,
}

impl BenchTier {
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_uppercase().as_str() {
            "T0" => Ok(Self::T0),
            "T1" => Ok(Self::T1),
            "T2" => Ok(Self::T2),
            "T3" => Ok(Self::T3),
            "T4" => Ok(Self::T4),
            other => bail!("unknown --tier `{other}`; expected T0, T1, T2, T3, or T4"),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::T0 => "T0",
            Self::T1 => "T1",
            Self::T2 => "T2",
            Self::T3 => "T3",
            Self::T4 => "T4",
        }
    }

    pub fn default_size(self, scene: BenchScene) -> [u32; 2] {
        if !scene.is_world_scene() {
            return [1920, 1080];
        }
        match self {
            Self::T0 | Self::T1 => [1920, 1080],
            Self::T2 | Self::T3 | Self::T4 => [1920, 1080],
        }
    }

    pub fn samples(self) -> u32 {
        match self {
            Self::T0 | Self::T1 | Self::T2 => 1,
            Self::T3 | Self::T4 => 4,
        }
    }

    pub fn apply_to_renderer(self, r: &mut Renderer, world_clouds: &mut agf_render::CloudLayer) -> Value {
        match self {
            Self::T0 => {
                r.set_temporal(Temporal::default());
                r.set_upscale(UpscaleConfig {
                    mode: UpscaleMode::Fsr2,
                    quality: UpscaleQuality::Performance, // 50%
                    ..UpscaleConfig::default()
                });
                r.set_smaa(SmaaPreset::Off);
                r.set_gi(agf_render::GiSettings::default());
                world_clouds.enabled = false;
                json!({
                    "tier": "T0",
                    "samples": 1,
                    "upscale": "fsr2_taau_50pct",
                    "gi": false,
                    "clouds": false,
                    "smaa": "off",
                    "target_fps": 30,
                })
            }
            Self::T1 => {
                r.set_temporal(Temporal::default());
                r.set_upscale(UpscaleConfig {
                    mode: UpscaleMode::Fsr2,
                    quality: UpscaleQuality::Quality, // 67%
                    ..UpscaleConfig::default()
                });
                r.set_smaa(SmaaPreset::Off);
                r.set_gi(agf_render::GiSettings::default());
                if world_clouds.enabled {
                    world_clouds.march_steps = world_clouds.march_steps.min(40);
                    world_clouds.light_steps = world_clouds.light_steps.min(4);
                }
                json!({
                    "tier": "T1",
                    "samples": 1,
                    "upscale": "fsr2_taau_67pct",
                    "gi": false,
                    "clouds_max_steps": world_clouds.march_steps,
                    "smaa": "off",
                    "target_fps": 60,
                })
            }
            Self::T2 => {
                r.set_temporal(Temporal::default());
                r.set_upscale(UpscaleConfig {
                    mode: UpscaleMode::Fsr2,
                    quality: UpscaleQuality::Quality, // 67%
                    ..UpscaleConfig::default()
                });
                r.set_smaa(SmaaPreset::Off);
                json!({
                    "tier": "T2",
                    "samples": 1,
                    "upscale": "fsr2_taau_67pct",
                    "gi": "world_default",
                    "smaa": "off",
                    "target_fps": 60,
                })
            }
            Self::T3 => {
                r.set_upscale(UpscaleConfig::default());
                r.set_temporal(Temporal::default());
                r.set_smaa(SmaaPreset::Off);
                json!({
                    "tier": "T3",
                    "samples": 4,
                    "upscale": "off_native",
                    "gi": "world_default",
                    "smaa": "off",
                    "target_fps": 60,
                })
            }
            Self::T4 => {
                r.set_upscale(UpscaleConfig::default());
                r.set_temporal(Temporal::default());
                r.set_smaa(SmaaPreset::Off);
                json!({
                    "tier": "T4",
                    "samples": 4,
                    "upscale": "off_native",
                    "gi": "world_default",
                    "smaa": "off",
                    "target_fps": 60,
                })
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct BenchOptions {
    pub scene: BenchScene,
    pub tier: BenchTier,
    pub frames: usize,
    pub warmup: usize,
    pub repeat: usize,
    pub ab_overhead: usize,
    pub size: Option<[u32; 2]>,
    pub out: Option<PathBuf>,
    pub perf_log: Option<PathBuf>,
    pub trace: Option<PathBuf>,
    pub profile_every: usize,
    pub crowd_n: usize,
    pub sim_hz: f32,
    pub sim_move_pct: f32,
    pub night_lights: usize,
    pub seed: u64,
    pub telemetry: bool,
}

impl Default for BenchOptions {
    fn default() -> Self {
        Self {
            scene: BenchScene::BWorld,
            tier: BenchTier::T4,
            frames: 60,
            warmup: 12,
            repeat: 1,
            ab_overhead: 0,
            size: None,
            out: None,
            perf_log: None,
            trace: None,
            profile_every: 6,
            crowd_n: 200,
            sim_hz: 10.0,
            sim_move_pct: 5.0,
            night_lights: 200,
            seed: 42,
            telemetry: true,
        }
    }
}

fn parse_size(spec: &str) -> Result<[u32; 2]> {
    let (w, h) = spec
        .split_once('x')
        .or_else(|| spec.split_once('X'))
        .with_context(|| format!("--size expects WxH (got `{spec}`)"))?;
    let w: u32 = w.parse().with_context(|| format!("invalid width in `{spec}`"))?;
    let h: u32 = h.parse().with_context(|| format!("invalid height in `{spec}`"))?;
    ensure!(w > 0 && h > 0, "--size dimensions must be positive");
    Ok([w, h])
}

pub fn parse_args(args: &[String]) -> Result<BenchOptions> {
    let mut opts = BenchOptions::default();
    let mut seen_scene = false;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut next = || {
            it.next()
                .cloned()
                .with_context(|| format!("agf bench: `{arg}` requires a value"))
        };
        match arg.as_str() {
            "--scene" => {
                opts.scene = BenchScene::parse(&next()?)?;
                seen_scene = true;
            }
            "--tier" => opts.tier = BenchTier::parse(&next()?)?,
            "--frames" => {
                opts.frames = next()?.parse().context("--frames expects a positive integer")?;
                ensure!(opts.frames > 0, "--frames must be > 0");
            }
            "--warmup" => {
                opts.warmup = next()?.parse().context("--warmup expects a non-negative integer")?;
            }
            "--repeat" => {
                opts.repeat = next()?.parse().context("--repeat expects a positive integer")?;
                ensure!(opts.repeat > 0, "--repeat must be > 0");
            }
            "--ab-overhead" => {
                opts.ab_overhead = next()?
                    .parse()
                    .context("--ab-overhead expects a non-negative integer")?;
            }
            "--size" => opts.size = Some(parse_size(&next()?)?),
            "--out" => opts.out = Some(PathBuf::from(next()?)),
            "--perf-log" => opts.perf_log = Some(PathBuf::from(next()?)),
            "--trace" => opts.trace = Some(PathBuf::from(next()?)),
            "--profile-every" => {
                opts.profile_every = next()?
                    .parse()
                    .context("--profile-every expects a non-negative integer")?;
            }
            "--crowd-n" => {
                opts.crowd_n = next()?.parse().context("--crowd-n expects a positive integer")?;
                ensure!(opts.crowd_n > 0, "--crowd-n must be > 0");
            }
            "--sim-hz" => {
                opts.sim_hz = next()?.parse().context("--sim-hz expects a number")?;
                ensure!(opts.sim_hz > 0.0, "--sim-hz must be > 0");
            }
            "--sim-move-pct" => {
                opts.sim_move_pct = next()?.parse().context("--sim-move-pct expects 0..=100")?;
                ensure!(
                    (0.0..=100.0).contains(&opts.sim_move_pct),
                    "--sim-move-pct must be within 0..=100"
                );
            }
            "--night-lights" => {
                opts.night_lights = next()?.parse().context("--night-lights expects an integer")?;
            }
            "--seed" => {
                opts.seed = next()?.parse().context("--seed expects an integer")?;
            }
            "--no-telemetry" => opts.telemetry = false,
            other => bail!("agf bench: unknown option `{other}`"),
        }
    }
    ensure!(
        seen_scene,
        "agf bench: missing --scene <B-WORLD|B-CROWD|B-UI|B-SCRIPT-1K|B-SIM-1K|B-SIM-10K|B-NIGHT>"
    );
    Ok(opts)
}

pub fn check_args(args: &[String]) -> Result<Value> {
    let opts = parse_args(args)?;
    let size = opts.size.unwrap_or_else(|| opts.tier.default_size(opts.scene));
    Ok(json!({
        "ok": true,
        "command": "bench",
        "scene": opts.scene.as_str(),
        "tier": opts.tier.as_str(),
        "frames": opts.frames,
        "warmup": opts.warmup,
        "repeat": opts.repeat,
        "ab_overhead": opts.ab_overhead,
        "size": size,
        "telemetry": opts.telemetry,
    }))
}

fn median_f64(vals: &[f64]) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    let mut s = vals.to_vec();
    s.sort_by(f64::total_cmp);
    let mid = s.len() / 2;
    if s.len() % 2 == 1 {
        s[mid]
    } else {
        (s[mid - 1] + s[mid]) * 0.5
    }
}

/// Shared headless frame runner that guarantees consistent warmup, timing, GPU pass profiling,
/// heap allocation delta capture, and `perf.json` / `perf.jsonl` / Chrome-Tracy trace output.
pub(crate) struct BenchHarness {
    pub opts: BenchOptions,
    pub size: [u32; 2],
    pub renderer: Renderer,
    pub gpu_timestamps: bool,
    agg: PerfAggregator,
    cpu_frame_ms: Vec<f64>,
    tier_config: Value,
    repeats: Vec<Value>,
    reproducibility: Value,
    ab_overhead: Value,
}

impl BenchHarness {
    pub fn new(opts: BenchOptions) -> Result<Self> {
        let size = opts.size.unwrap_or_else(|| opts.tier.default_size(opts.scene));
        let samples = opts.tier.samples();
        let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
        let gpu = if opts.telemetry && opts.profile_every > 0 {
            Graphics::connect_for_timing(&instance, None)
                .or_else(|_| Graphics::connect(&instance, None))?
        } else {
            Graphics::connect(&instance, None)?
        };
        let mut renderer = Renderer::with_samples(gpu, size, None, samples)?;
        let gpu_timestamps = if opts.telemetry && opts.profile_every > 0 {
            let ok = renderer.enable_pass_profiler();
            renderer.set_pass_profiler_active(false);
            ok
        } else {
            false
        };
        renderer.set_stats_enabled(opts.telemetry);
        let record_trace = opts.telemetry && opts.trace.is_some();
        let agg = PerfAggregator::new(record_trace, opts.perf_log.as_deref())?;
        Ok(Self {
            opts,
            size,
            renderer,
            gpu_timestamps,
            agg,
            cpu_frame_ms: Vec::new(),
            tier_config: Value::Null,
            repeats: Vec::new(),
            reproducibility: Value::Null,
            ab_overhead: Value::Null,
        })
    }

    pub fn set_tier_config(&mut self, cfg: Value) {
        self.tier_config = cfg;
    }

    /// Execute one warmup + measured pass. When `agg_opt` is `Some`, feeds full frame records into it;
    /// always returns `(frame_ms_samples, cpu_ms_samples)`.
    fn run_single_pass<F>(
        &mut self,
        step_fn: &mut F,
        telemetry: bool,
        profile_every: usize,
        record_trace: bool,
        mut agg_opt: Option<&mut PerfAggregator>,
    ) -> Result<(Vec<f64>, Vec<f64>)>
    where
        F: FnMut(&mut Renderer, usize, bool, bool) -> Result<(wgpu::SubmissionIndex, FrameStats)>,
    {
        // Warmup frames (always with telemetry disabled so caches/pipelines/clocks settle).
        perf::set_enabled(false);
        perf::set_trace_enabled(false);
        self.renderer.set_stats_enabled(false);
        self.renderer.set_pass_profiler_active(false);
        for w in 0..self.opts.warmup {
            let (ticket, _) = step_fn(&mut self.renderer, w, true, false)?;
            self.renderer.gpu.wait(ticket)?;
        }
        perf::clear_thread_spans();
        let _ = perf::take_protocol_counters();

        // Measured frames.
        perf::set_enabled(telemetry);
        perf::set_trace_enabled(record_trace);
        self.renderer.set_stats_enabled(telemetry);

        let mut frame_ms_out = Vec::with_capacity(self.opts.frames);
        let mut cpu_ms_out = Vec::with_capacity(self.opts.frames);
        for i in 0..self.opts.frames {
            let profile_this = telemetry
                && self.gpu_timestamps
                && profile_every > 0
                && (i % profile_every == 0);
            self.renderer.set_pass_profiler_active(profile_this);
            if telemetry {
                perf::clear_thread_spans();
                let _ = perf::take_protocol_counters();
            }
            let alloc_before = if telemetry {
                perf::alloc_snapshot()
            } else {
                perf::AllocSnapshot::default()
            };

            let t0 = Instant::now();
            let (ticket, mut stats) = step_fn(&mut self.renderer, i, false, telemetry)?;
            let cpu_ms = t0.elapsed().as_secs_f64() * 1000.0;
            {
                let _wait_span = perf::span("present_wait");
                self.renderer.gpu.wait(ticket)?;
            }
            let total_ms = t0.elapsed().as_secs_f64() * 1000.0;
            frame_ms_out.push(total_ms);
            cpu_ms_out.push(cpu_ms);

            // Readback GPU pass timestamps AFTER total_ms so blocking map_async does not skew frame_ms.
            let gpu_samples: Option<Vec<GpuPassSample>> = if profile_this {
                Some(self.renderer.take_pass_profile_samples()?)
            } else {
                None
            };

            if let Some(agg) = agg_opt.as_deref_mut() {
                if telemetry {
                    let alloc_after = perf::alloc_snapshot();
                    let (msgs, bytes, ops, merges) = perf::take_protocol_counters();
                    stats.apply_protocol(msgs, bytes, ops, merges);
                    stats.apply_alloc_delta(alloc_before, alloc_after);
                    let spans = perf::take_thread_spans();
                    agg.push_frame(
                        i as u64,
                        total_ms,
                        stats,
                        spans,
                        gpu_samples.as_deref(),
                    )?;
                } else {
                    agg.push_frame(i as u64, total_ms, FrameStats::default(), Vec::new(), None)?;
                }
            }
        }

        // Always restore global telemetry state to OFF before returning.
        perf::set_enabled(false);
        perf::set_trace_enabled(false);
        self.renderer.set_stats_enabled(false);
        self.renderer.set_pass_profiler_active(false);
        Ok((frame_ms_out, cpu_ms_out))
    }

    /// Execute `repeat` independent passes (and optional interleaved `--ab-overhead` pairs).
    /// `step_fn(renderer, frame_idx, is_warmup, collect_telemetry)` submits GPU work and returns
    /// `(submission_index, frame_stats)`.
    pub fn run_loop<F>(&mut self, mut step_fn: F) -> Result<()>
    where
        F: FnMut(&mut Renderer, usize, bool, bool) -> Result<(wgpu::SubmissionIndex, FrameStats)>,
    {
        let telemetry = self.opts.telemetry;
        let profile_every = self.opts.profile_every;
        let record_trace = telemetry && self.opts.trace.is_some();

        // Pass 1 populates the primary aggregator (spans, GPU passes, counters, jsonl, trace).
        let mut agg = std::mem::replace(&mut self.agg, PerfAggregator::new(false, None)?);
        let (f0, c0) = self.run_single_pass(
            &mut step_fn,
            telemetry,
            profile_every,
            record_trace,
            Some(&mut agg),
        )?;
        self.agg = agg;
        self.cpu_frame_ms = c0.clone();

        let d0 = dist_stats(&f0);
        let d0_p50 = d0.as_ref().map_or(0.0, |d| d.p50);
        let mut p50s = vec![d0_p50];
        if self.opts.repeat > 1 {
            self.repeats.push(json!({
                "run": 1,
                "frame_ms": d0,
                "cpu_frame_ms": dist_stats(&c0),
                "fps_at_p50": if d0_p50 > 0.0 { 1000.0 / d0_p50 } else { 0.0 },
            }));
            for r in 2..=self.opts.repeat {
                let (fr, cr) = self.run_single_pass(
                    &mut step_fn,
                    telemetry,
                    profile_every,
                    false,
                    None,
                )?;
                let dr = dist_stats(&fr);
                let dr_p50 = dr.as_ref().map_or(0.0, |d| d.p50);
                p50s.push(dr_p50);
                self.repeats.push(json!({
                    "run": r,
                    "frame_ms": dr,
                    "cpu_frame_ms": dist_stats(&cr),
                    "fps_at_p50": if dr_p50 > 0.0 { 1000.0 / dr_p50 } else { 0.0 },
                }));
            }
            let min_p50 = p50s.iter().copied().fold(f64::INFINITY, f64::min);
            let max_p50 = p50s.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let mean_p50 = p50s.iter().sum::<f64>() / p50s.len() as f64;
            let var_pct = if mean_p50 > 0.0 {
                (max_p50 - min_p50) / mean_p50 * 100.0
            } else {
                0.0
            };
            self.reproducibility = json!({
                "runs": self.opts.repeat,
                "p50_ms": p50s,
                "p50_min_ms": min_p50,
                "p50_max_ms": max_p50,
                "p50_mean_ms": mean_p50,
                "p50_spread_pct": var_pct,
                "pass_under_5pct": var_pct < 5.0,
            });
        }

        // Optional interleaved A/B overhead measurement (telemetry OFF vs ON with GPU timestamps off).
        if self.opts.ab_overhead > 0 {
            let mut off_p50s = Vec::with_capacity(self.opts.ab_overhead);
            let mut on_p50s = Vec::with_capacity(self.opts.ab_overhead);
            let mut pair_deltas = Vec::with_capacity(self.opts.ab_overhead);
            let mut pairs = Vec::with_capacity(self.opts.ab_overhead);
            for p in 1..=self.opts.ab_overhead {
                // Alternate order on even pairs to cancel monotonic thermal drift.
                let (off_f, on_f) = if p % 2 == 1 {
                    let (a, _) = self.run_single_pass(&mut step_fn, false, 0, false, None)?;
                    let (b, _) = self.run_single_pass(&mut step_fn, true, 0, false, None)?;
                    (a, b)
                } else {
                    let (b, _) = self.run_single_pass(&mut step_fn, true, 0, false, None)?;
                    let (a, _) = self.run_single_pass(&mut step_fn, false, 0, false, None)?;
                    (a, b)
                };
                let off_p50 = dist_stats(&off_f).map_or(0.0, |d| d.p50);
                let on_p50 = dist_stats(&on_f).map_or(0.0, |d| d.p50);
                let delta_pct = if off_p50 > 0.0 {
                    (on_p50 - off_p50) / off_p50 * 100.0
                } else {
                    0.0
                };
                off_p50s.push(off_p50);
                on_p50s.push(on_p50);
                pair_deltas.push(delta_pct);
                pairs.push(json!({
                    "pair": p,
                    "off_p50_ms": off_p50,
                    "on_p50_ms": on_p50,
                    "delta_pct": delta_pct,
                }));
            }
            let off_med = median_f64(&off_p50s);
            let on_med = median_f64(&on_p50s);
            let unpaired_pct = if off_med > 0.0 {
                (on_med - off_med) / off_med * 100.0
            } else {
                0.0
            };
            let paired_med_pct = median_f64(&pair_deltas);
            self.ab_overhead = json!({
                "pairs": pairs,
                "off_p50_median_ms": off_med,
                "on_p50_median_ms": on_med,
                "overhead_pct": paired_med_pct,
                "unpaired_median_pct": unpaired_pct,
                "pass_under_1pct": paired_med_pct.abs() < 1.0,
            });
        }

        Ok(())
    }

    pub fn finalize(mut self, scene_params: Value) -> Result<Value> {
        self.agg.flush_jsonl()?;
        let mut artifacts = Vec::new();
        if let Some(p) = &self.opts.perf_log {
            artifacts.push(p.display().to_string());
        }
        let mut trace_events_written = 0usize;
        if let Some(p) = &self.opts.trace {
            trace_events_written = self.agg.write_chrome_trace(p)?;
            artifacts.push(p.display().to_string());
        }
        let info = self.renderer.gpu.adapter.get_info();
        let hostname = std::env::var("HOSTNAME")
            .or_else(|_| std::env::var("COMPUTERNAME"))
            .unwrap_or_else(|_| {
                std::fs::read_to_string("/etc/hostname")
                    .map(|s| s.trim().to_owned())
                    .unwrap_or_else(|_| "unknown".to_owned())
            });
        let mut summary = self.agg.summary_json();
        let report = json!({
            "schema": "agf-perf-bench/0.1",
            "scene": self.opts.scene.as_str(),
            "tier": self.opts.tier.as_str(),
            "tier_config": self.tier_config,
            "size": self.size,
            "render_size": self.renderer.render_size(),
            "samples": self.renderer.samples,
            "warmup": self.opts.warmup,
            "repeat": self.opts.repeat,
            "seed": self.opts.seed,
            "profile_every": self.opts.profile_every,
            "telemetry_enabled": self.opts.telemetry,
            "trace_enabled": self.opts.trace.is_some(),
            "trace_events": trace_events_written,
            "gpu_timestamp_supported": self.gpu_timestamps,
            "build": {
                "release_build": !cfg!(debug_assertions),
                "host": format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
                "hostname": hostname,
                "stamp": agf_core::build_stamp::json(),
            },
            "adapter": {
                "name": info.name,
                "backend": format!("{:?}", info.backend),
                "device_type": format!("{:?}", info.device_type),
                "driver": info.driver,
                "driver_info": info.driver_info,
                "vendor": info.vendor,
                "device": info.device,
            },
            "scene_params": scene_params,
            "cpu_frame_ms": dist_stats(&self.cpu_frame_ms),
            "frames": summary["frames"].take(),
            "frame_ms": summary["frame_ms"].take(),
            "fps_at_p50": summary["fps_at_p50"].take(),
            "fps_at_p95": summary["fps_at_p95"].take(),
            "fps_at_p99": summary["fps_at_p99"].take(),
            "hitches_over_33ms": summary["hitches_over_33ms"].take(),
            "hitches_over_16ms": summary["hitches_over_16ms"].take(),
            "gpu_frame_span_ms": summary["gpu_frame_span_ms"].take(),
            "top_10_cpu_spans": summary["top_10_cpu_spans"].take(),
            "top_5_gpu_passes": summary["top_5_gpu_passes"].take(),
            "all_cpu_spans": summary["all_cpu_spans"].take(),
            "all_gpu_passes": summary["all_gpu_passes"].take(),
            "counters": summary["counters"].take(),
            "repeats": self.repeats,
            "reproducibility": self.reproducibility,
            "ab_overhead": self.ab_overhead,
            "artifacts": artifacts,
        });

        // Release shared-machine GPU ticket after rendering completes.
        drop(self.renderer);
        agf_render::gpu_ticket::release();

        if let Some(out) = &self.opts.out {
            if let Some(parent) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(out, serde_json::to_vec_pretty(&report)?)?;
            eprintln!(
                "agf bench: {} ({}) wrote {}",
                self.opts.scene.as_str(),
                self.opts.tier.as_str(),
                out.display()
            );
        }
        Ok(report)
    }
}

pub fn run(args: &[String]) -> Result<Value> {
    if args.iter().any(|a| a == "--list-scenes") {
        return Ok(json!({
            "scenes": BenchScene::ALL.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
            "tiers": ["T0", "T1", "T2", "T3", "T4"],
        }));
    }
    let opts = parse_args(args)?;
    match opts.scene {
        BenchScene::BWorld => scenes::run_b_world(opts),
        BenchScene::BCrowd => scenes::run_b_crowd(opts),
        BenchScene::BUi => scenes::run_b_ui(opts),
        BenchScene::BScript1k => scenes::run_b_script_1k(opts),
        BenchScene::BSim1k => scenes::run_b_sim(opts, 1_000),
        BenchScene::BSim10k => scenes::run_b_sim(opts, 10_000),
        BenchScene::BNight => scenes::run_b_night(opts),
    }
}
