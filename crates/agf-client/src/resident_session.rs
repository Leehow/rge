//! Resident headless engine session (`agf session`, `agf mcp`, `agf agent stdio`, `agf scene-gate --session`).
//!
//! Keeps a loaded [`HotWorld`] (terrain hash cache, incremental scatter cache, material overrides)
//! and an offscreen [`Renderer`] warm across sequential `load_world` / `set` / `reload` /
//! `capture` / `scene_gate` commands, keyed by `(prebuilt_id, world_path)`, while obeying the
//! shared-GPU ticket rules:
//! - **Per-command release mode (default for standalone / MCP / ARCH-M1 tests)**: every GPU
//!   operation runs inside [`GpuTicketGuard`], releasing `AGF_GPU_TICKET_CMD` immediately after
//!   readback.
//! - **Warm-hold resident daemon mode (`hold_gpu_ticket: true` / `--hold-gpu-ticket`)**: keeps
//!   the GPU ticket and warm [`Renderer`] alive across consecutive data-lane requests for up to
//!   `idle_release_gpu` (default **10 min = 600 s**), **AND yields IMMEDIATELY while idle if any
//!   other job is waiting in `gpu_queue_dir` (e.g. `E:\rge\locks\gpu.lock.queue`), if
//!   `yield_signal_file` exists, or if `gpu_token_file` indicates an external GPU user**.
//! - **Automatic recovery after yield or watchdog reclaim**: after yielding or after the lane
//!   watchdog terminates the ticket helper, the next request transparently reacquires a GPU ticket
//!   and rebuilds the [`Renderer`] without caller intervention.
use crate::{
    outdoor_world::TimeOfDay,
    scene_gate::{self, LoadedSceneInput, SceneGateArgs, apply_world},
    world_digest::world_digest,
    world_hot::{HotEditReport, HotWorld, MaterialEdit, RebuildTier},
};
use agf_core::Mode;
use agf_render::{
    Graphics, Renderer, Temporal, TemporalBackend, gpu_ticket,
    shader_hot::{self, ShaderReloadReport, ShaderSourceStore},
};
use anyhow::{Context, Result, bail, ensure};
use glam::Vec3;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader, ErrorKind, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// Default idle duration before a warm resident session releases its GPU ticket & renderer (10 min).
pub const DEFAULT_IDLE_RELEASE_GPU_SECS: u64 = 600;
/// Default idle poll interval for checking GPU queue waiters & timeouts (500 ms -> yields < 1 s).
pub const DEFAULT_GPU_POLL_MS: u64 = 500;

/// RAII GPU ticket guard: acquires the lane GPU ticket on entry and unconditionally releases it
/// on drop so standalone/per-command sessions never hold a GPU ticket while idle.
pub struct GpuTicketGuard {
    release_on_drop: bool,
}

impl GpuTicketGuard {
    pub fn acquire() -> Result<Self> {
        gpu_ticket::acquire().context("acquire GPU ticket")?;
        Ok(Self {
            release_on_drop: true,
        })
    }

    fn acquire_with_policy(backend: &str, hold_after: bool) -> Result<Self> {
        gpu_ticket::acquire_for_backend(backend).context("acquire GPU ticket")?;
        Ok(Self {
            release_on_drop: !hold_after,
        })
    }

    pub fn acquire_for_backend(backend: &str) -> Result<Self> {
        Self::acquire_with_policy(backend, false)
    }
}

impl Drop for GpuTicketGuard {
    fn drop(&mut self) {
        if self.release_on_drop {
            gpu_ticket::release();
        }
    }
}

/// Configuration for a resident engine session daemon (ARCH-M1b).
#[derive(Clone, Debug)]
pub struct ResidentConfig {
    /// Identity key paired with `world_path` (`<commit>:<features>` by default).
    pub prebuilt_id: String,
    /// When `true`, keep GPU ticket + warm `Renderer` across requests until `idle_release_gpu`
    /// or until another job waits in the GPU queue. When `false`, release the GPU ticket after
    /// every single GPU command (ARCH-M1 default).
    pub hold_gpu_ticket: bool,
    /// Maximum idle duration before releasing the GPU ticket & dropping `Renderer` VRAM.
    pub idle_release_gpu: Option<Duration>,
    /// Directory watched for waiting GPU jobs (e.g. `E:\rge\locks\gpu.lock.queue`).
    pub gpu_queue_dir: Option<PathBuf>,
    /// Our own lane job ID so our own ticket filename in `gpu_queue_dir` is ignored.
    pub gpu_job_id: Option<String>,
    /// Optional external signal file whose presence triggers immediate GPU yield while idle.
    pub yield_signal_file: Option<PathBuf>,
    /// Optional external GPU token file (e.g. `gpu-lane.token`): non-empty and != `"none"` yields.
    pub gpu_token_file: Option<PathBuf>,
    /// Poll cadence while idle (also used as TCP client read timeout so idle keep-alive clients
    /// never delay GPU yielding).
    pub poll_interval: Duration,
    /// Optional process idle exit timeout.
    pub idle_exit: Option<Duration>,
    /// Optional path to write `AGF_SESSION_READY` JSON atomically once TCP listener binds.
    pub ready_file: Option<PathBuf>,
}

impl Default for ResidentConfig {
    fn default() -> Self {
        let feat = if Renderer::shader_hot_enabled() {
            "shader-hot"
        } else {
            "default"
        };
        let stamp = agf_core::build_stamp::json();
        let commit = stamp["commit"].as_str().unwrap_or("unstamped");
        let short = if commit.len() > 12 {
            &commit[..12]
        } else {
            commit
        };
        Self {
            prebuilt_id: format!("{short}:{feat}"),
            hold_gpu_ticket: false,
            idle_release_gpu: None,
            gpu_queue_dir: None,
            gpu_job_id: None,
            yield_signal_file: None,
            gpu_token_file: None,
            poll_interval: Duration::from_millis(DEFAULT_GPU_POLL_MS),
            idle_exit: None,
            ready_file: None,
        }
    }
}

impl ResidentConfig {
    /// Build configuration honoring standard lane environment variables:
    /// `AGF_PREBUILT_ID`, `AGF_SESSION_HOLD_GPU_TICKET`, `AGF_IDLE_RELEASE_GPU_S`,
    /// `AGF_GPU_QUEUE_DIR`, `AGF_GPU_JOB_ID`, `AGF_GPU_YIELD_FILE`, `AGF_GPU_TOKEN_FILE`.
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Ok(v) = std::env::var("AGF_PREBUILT_ID")
            && !v.trim().is_empty()
        {
            cfg.prebuilt_id = v.trim().to_owned();
        }
        if std::env::var("AGF_SESSION_HOLD_GPU_TICKET")
            .is_ok_and(|v| matches!(v.trim(), "1" | "true" | "yes"))
        {
            cfg.hold_gpu_ticket = true;
            cfg.idle_release_gpu = Some(Duration::from_secs(DEFAULT_IDLE_RELEASE_GPU_SECS));
        }
        if let Ok(v) = std::env::var("AGF_IDLE_RELEASE_GPU_S")
            && let Ok(secs) = v.trim().parse::<u64>()
        {
            cfg.hold_gpu_ticket = true;
            cfg.idle_release_gpu = Some(Duration::from_secs(secs));
        }
        if let Ok(v) = std::env::var("AGF_GPU_QUEUE_DIR")
            && !v.trim().is_empty()
        {
            cfg.gpu_queue_dir = Some(PathBuf::from(v.trim()));
        }
        if let Ok(v) = std::env::var("AGF_GPU_JOB_ID")
            && !v.trim().is_empty()
        {
            cfg.gpu_job_id = Some(v.trim().to_owned());
        }
        if let Ok(v) = std::env::var("AGF_GPU_YIELD_FILE")
            && !v.trim().is_empty()
        {
            cfg.yield_signal_file = Some(PathBuf::from(v.trim()));
        }
        if let Ok(v) = std::env::var("AGF_GPU_TOKEN_FILE")
            && !v.trim().is_empty()
        {
            cfg.gpu_token_file = Some(PathBuf::from(v.trim()));
        }
        cfg
    }
}

/// Record of an idle GPU yield / release event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct YieldEvent {
    pub reason: String,
    pub waiters: Vec<String>,
    pub had_renderer: bool,
    pub had_ticket: bool,
}

/// Detect whether any other job is waiting in `gpu_queue_dir` (ignoring dotfiles, `.tmp` files,
/// and filenames containing `own_job_id`).
pub fn list_foreign_gpu_waiters(queue_dir: &Path, own_job_id: Option<&str>) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(queue_dir) else {
        return Vec::new();
    };
    let mut waiters = Vec::new();
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name.ends_with(".tmp") {
            continue;
        }
        if let Some(own) = own_job_id
            && !own.is_empty()
            && name.contains(own)
        {
            continue;
        }
        waiters.push(name);
    }
    waiters.sort();
    waiters
}

fn canonical_path_key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn json_sha256(val: &Value) -> Result<String> {
    let bytes = serde_json::to_vec(val)?;
    Ok(format!("{:x}", Sha256::digest(&bytes)))
}

/// Persistent in-process engine session for rapid world/material/camera/shader iteration and
/// data-lane `scene_gate` reuse.
pub struct ResidentSession {
    backend: String,
    config: ResidentConfig,
    world: Option<HotWorld>,
    world_canonical_path: Option<PathBuf>,
    world_disk_sha256: Option<String>,
    renderer: Option<Renderer>,
    renderer_samples: u32,
    luts: crate::shot_look::Luts,
    shader_dir: Option<PathBuf>,
    captures_done: u64,
    requests_served: u64,
    world_reloads: u64,
    last_gpu_use: Option<Instant>,
    last_request: Instant,
    /// Duration (ms) of the most recent per-request quick pack fingerprint check.
    last_pack_check_ms: f64,
    /// Total number of per-request quick pack fingerprint checks executed in this session.
    pack_checks_done: u64,
    /// Total number of automatic pack-change rebuilds triggered by this session.
    pack_reloads_done: u64,
    /// Telemetry for GPU yielding / reclaim & automatic rebuilds.
    yield_count: u64,
    rebuilds_after_yield: u64,
    last_yield_reason: Option<String>,
    last_yield_waiters: Vec<String>,
    needs_rebuild_after_yield: bool,
}

impl Default for ResidentSession {
    fn default() -> Self {
        Self::new()
    }
}

impl ResidentSession {
    pub fn new() -> Self {
        Self::with_config(ResidentConfig::default())
    }

    pub fn with_config(config: ResidentConfig) -> Self {
        Self {
            backend: agf_render::planned_backend_tag(),
            config,
            world: None,
            world_canonical_path: None,
            world_disk_sha256: None,
            renderer: None,
            renderer_samples: 4,
            luts: crate::shot_look::Luts::default(),
            shader_dir: None,
            captures_done: 0,
            requests_served: 0,
            world_reloads: 0,
            last_gpu_use: None,
            last_request: Instant::now(),
            last_pack_check_ms: 0.0,
            pack_checks_done: 0,
            pack_reloads_done: 0,
            yield_count: 0,
            rebuilds_after_yield: 0,
            last_yield_reason: None,
            last_yield_waiters: Vec::new(),
            needs_rebuild_after_yield: false,
        }
    }

    /// Bind this resident session to an explicit backend tag (`dx12`, `vulkan`, ...).
    /// Requests naming a different backend are rejected so `dx12` and `vulkan` sessions never mix.
    pub fn with_backend(mut self, backend: Option<String>) -> Self {
        if let Some(b) = backend {
            let norm = agf_render::normalize_backend_name(&b);
            if !norm.is_empty() {
                self.backend = norm;
            }
        }
        self
    }

    /// Active backend tag for this resident session (`dx12`, `vulkan`, `metal`, ...).
    pub fn backend_tag(&self) -> &str {
        self.renderer
            .as_ref()
            .map(|r| r.gpu.backend_tag())
            .unwrap_or(self.backend.as_str())
    }

    fn ensure_backend_match(&self, params: &Value) -> Result<()> {
        if let Some(requested) = params["backend"].as_str() {
            let norm = agf_render::normalize_backend_name(requested);
            ensure!(
                norm == self.backend_tag(),
                "backend mismatch: resident session is bound to `{}`, request asked for `{norm}` (dx12 and vulkan sessions are stored separately and never mixed)",
                self.backend_tag()
            );
        }
        Ok(())
    }

    pub fn config(&self) -> &ResidentConfig {
        &self.config
    }

    pub fn with_idle_drop_renderer(mut self, idle: Option<Duration>) -> Self {
        self.config.idle_release_gpu = idle;
        self
    }

    pub fn with_shader_dir(mut self, dir: Option<PathBuf>) -> Self {
        self.shader_dir = dir;
        self
    }

    /// Inspect whether an external GPU waiter or yield trigger is currently active.
    pub fn detect_gpu_waiter(&self) -> Option<(String, Vec<String>)> {
        if let Some(sig) = &self.config.yield_signal_file
            && sig.exists()
        {
            return Some((
                "yield_signal".to_owned(),
                vec![sig.file_name().map_or_else(
                    || sig.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                )],
            ));
        }
        if let Some(tok) = &self.config.gpu_token_file
            && let Ok(text) = std::fs::read_to_string(tok)
        {
            let trimmed = text.trim();
            if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("none") {
                return Some(("gpu_token".to_owned(), vec![trimmed.to_owned()]));
            }
        }
        if let Some(qdir) = &self.config.gpu_queue_dir {
            let waiters = list_foreign_gpu_waiters(qdir, self.config.gpu_job_id.as_deref());
            if !waiters.is_empty() {
                return Some(("gpu_queue_waiter".to_owned(), waiters));
            }
        }
        None
    }

    /// Check while idle whether the session must release its GPU ticket & warm renderer:
    /// 1. External watchdog reclaim (ticket helper exited while renderer still allocated);
    /// 2. Immediate yield if ANY other job is waiting in `gpu_queue_dir` (or signal/token set);
    /// 3. Idle timeout (`idle_release_gpu`, default 10 min in warm-hold mode).
    pub fn poll_idle_and_queue(&mut self) -> Option<YieldEvent> {
        let had_renderer = self.renderer.is_some();
        let had_ticket = gpu_ticket::held();

        // 1. Detect external watchdog reclaim of our ticket helper while renderer stayed resident.
        if self.config.hold_gpu_ticket && had_renderer && !had_ticket {
            self.release_gpu_internal();
            self.yield_count += 1;
            self.last_yield_reason = Some("external_reclaim".to_owned());
            self.last_yield_waiters.clear();
            self.needs_rebuild_after_yield = true;
            eprintln!(
                "[agf-session] detected external GPU ticket reclaim; dropped resident renderer (will rebuild on next request)"
            );
            return Some(YieldEvent {
                reason: "external_reclaim".to_owned(),
                waiters: Vec::new(),
                had_renderer,
                had_ticket,
            });
        }

        if !had_renderer && !had_ticket {
            return None;
        }

        // 2. Immediate yield if any other job waits in the GPU queue / signal / token.
        if let Some((reason, waiters)) = self.detect_gpu_waiter() {
            self.release_gpu_internal();
            self.yield_count += 1;
            self.last_yield_reason = Some(reason.clone());
            self.last_yield_waiters = waiters.clone();
            self.needs_rebuild_after_yield = true;
            eprintln!(
                "[agf-session] yielded GPU immediately while idle (reason={reason}, had_ticket={had_ticket}, had_renderer={had_renderer}, waiters={waiters:?})"
            );
            return Some(YieldEvent {
                reason,
                waiters,
                had_renderer,
                had_ticket,
            });
        }

        // 3. Idle release after `idle_release_gpu` (default 10 min in warm-hold mode).
        if let (Some(limit), Some(last)) = (self.config.idle_release_gpu, self.last_gpu_use)
            && last.elapsed() >= limit
        {
            self.release_gpu_internal();
            self.yield_count += 1;
            self.last_yield_reason = Some("idle_timeout".to_owned());
            self.last_yield_waiters.clear();
            self.needs_rebuild_after_yield = true;
            eprintln!(
                "[agf-session] released GPU after {}s idle (had_ticket={had_ticket}, had_renderer={had_renderer})",
                limit.as_secs()
            );
            return Some(YieldEvent {
                reason: "idle_timeout".to_owned(),
                waiters: Vec::new(),
                had_renderer,
                had_ticket,
            });
        }

        None
    }

    /// Drop the resident renderer / GPU ticket if idle timeout or a GPU queue waiter fired.
    pub fn poll_idle_vram_release(&mut self) -> bool {
        self.poll_idle_and_queue().is_some()
    }

    fn release_gpu_internal(&mut self) {
        self.renderer = None;
        self.last_gpu_use = None;
        gpu_ticket::release();
    }

    fn begin_gpu_work(&mut self) -> Result<(GpuTicketGuard, bool)> {
        let planned = agf_render::planned_backend_tag();
        ensure!(
            planned == self.backend_tag(),
            "backend mismatch: resident session is bound to `{}`, process would use `{planned}`",
            self.backend_tag()
        );
        // If hold_gpu_ticket was active and the helper died externally (watchdog reclaim),
        // drop the stale renderer before acquiring a fresh ticket.
        if self.config.hold_gpu_ticket && self.renderer.is_some() && !gpu_ticket::held() {
            self.renderer = None;
            self.needs_rebuild_after_yield = true;
        }
        let guard = GpuTicketGuard::acquire_with_policy(self.backend_tag(), self.config.hold_gpu_ticket)?;
        let rebuilt = self.needs_rebuild_after_yield && self.renderer.is_none();
        Ok((guard, rebuilt))
    }

    fn finish_gpu_work(&mut self, rebuilt: bool) {
        if rebuilt {
            self.rebuilds_after_yield += 1;
            self.needs_rebuild_after_yield = false;
        }
        self.last_gpu_use = Some(Instant::now());
    }

    fn ensure_renderer(
        &mut self,
        size: [u32; 2],
        samples: u32,
        foliage: agf_render::FoliageOptions,
    ) -> Result<&mut Renderer> {
        let need_new = self
            .renderer
            .as_ref()
            .is_none_or(|r| r.sample_count() != samples || r.foliage_options() != foliage);
        if need_new {
            self.renderer = None;
            let instance =
                agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
            let gpu = Graphics::connect_for_timing(&instance, None).context("GPU_UNAVAILABLE")?;
            let actual = gpu.backend_tag();
            ensure!(
                actual == self.backend,
                "backend mismatch: resident session expects `{}`, adapter resolved `{actual}` (set WGPU_BACKEND={} or start a separate session)",
                self.backend,
                self.backend
            );
            let mut renderer = Renderer::with_foliage_coverage(gpu, size, None, samples, foliage)?;
            if let Some(dir) = &self.shader_dir {
                renderer.set_shader_dir(dir.clone());
            }
            self.renderer_samples = samples;
            self.renderer = Some(renderer);
        } else if let Some(r) = self.renderer.as_mut()
            && r.size != size
        {
            r.resize(size)?;
        }
        Ok(self.renderer.as_mut().unwrap())
    }

    /// Quick per-request pack fingerprint check (`size + mtime` only unless changed).
    /// Automatically rebuilds the loaded world (`TerrainCached`, invalidating stale caches) if
    /// any watched pack changed on disk so the resident session never serves stale resources.
    fn sync_packs_for_request(&mut self) -> Result<Option<HotEditReport>> {
        let Some(hot) = self.world.as_mut() else {
            return Ok(None);
        };
        let report = hot.check_and_reload_packs()?;
        self.last_pack_check_ms = report.quick_check_ms;
        self.pack_checks_done += 1;
        if report.reload.is_some() {
            self.pack_reloads_done += 1;
        }
        Ok(report.reload)
    }

    fn record_disk_world_reload(&mut self, report: &HotEditReport, pack_check_ms: f64) -> bool {
        self.last_pack_check_ms = pack_check_ms;
        self.pack_checks_done += 1;
        self.world_reloads += 1;
        let packs_changed = report.changed_fields.iter().any(|f| f.starts_with("packs:"));
        if packs_changed {
            self.pack_reloads_done += 1;
        }
        packs_changed
    }

    /// Dispatch a resident session command (`load_world`, `set`, `reload`, `capture`,
    /// `scene_gate`, `status`, `poll_idle`, `pipeline_cache_probe`, `release_gpu`, `ping`).
    pub fn dispatch(&mut self, command: &str, params: &Value) -> Result<Value> {
        self.last_request = Instant::now();
        match command {
            "ping" | "session.ping" => {
                let pack_reload = self.sync_packs_for_request()?;
                let mut resp = json!({
                    "ok": true,
                    "pong": true,
                    "backend": self.backend_tag(),
                    "protocol_version": 2,
                    "prebuilt_id": self.config.prebuilt_id,
                    "shader_hot_enabled": Renderer::shader_hot_enabled(),
                    "pack_check_ms": self.last_pack_check_ms,
                    "hold_gpu_ticket": self.config.hold_gpu_ticket,
                    "gpu_ticket_held": gpu_ticket::held(),
                    "gpu_ticket_backend": gpu_ticket::held_backend(),
                });
                if let Some(r) = pack_reload {
                    resp["pack_reload"] = serde_json::to_value(r)?;
                }
                Ok(resp)
            }
            "status" | "world.status" => {
                let pack_reload = self.sync_packs_for_request()?;
                let mut resp = self.status();
                if let Some(r) = pack_reload {
                    resp["pack_reload"] = serde_json::to_value(r)?;
                }
                Ok(resp)
            }
            "poll_idle" | "session.poll_idle" => Ok(self.poll_idle_json()),
            "pipeline_cache_probe" | "session.pipeline_cache_probe" => {
                self.ensure_backend_match(params)?;
                self.pipeline_cache_probe()
            }
            "load_world" | "world.load" => self.load_world(params),
            "set" | "world.set" => self.set(params),
            "reload" | "world.reload" => self.reload(params),
            "capture" | "world.capture" => self.capture(params),
            "scene_gate" | "world.scene_gate" => self.scene_gate(params),
            "release_gpu" | "world.release_gpu" => Ok(self.release_gpu()),
            other => bail!("unknown resident session command `{other}`"),
        }
    }

    pub fn poll_idle_json(&mut self) -> Value {
        let ev = self.poll_idle_and_queue();
        let waiters = self.detect_gpu_waiter().map(|(_, w)| w).unwrap_or_default();
        json!({
            "ok": true,
            "yielded": ev.is_some(),
            "reason": ev.as_ref().map(|e| e.reason.as_str()),
            "waiters": waiters,
            "yield_count": self.yield_count,
            "renderer_active": self.renderer.is_some(),
            "gpu_ticket_held": gpu_ticket::held(),
        })
    }

    pub fn pipeline_cache_probe(&mut self) -> Result<Value> {
        let (guard, _) = self.begin_gpu_work()?;
        let res = agf_render::probe_default_pipeline_cache().map(|p| {
            json!({
                "ok": true,
                "adapter_name": p.adapter_name,
                "backend": p.backend,
                "driver": p.driver,
                "driver_info": p.driver_info,
                "feature_supported": p.feature_supported,
                "device_request_ok": p.device_request_ok,
                "note": p.note,
            })
        });
        // A probe does not rebuild a resident renderer.
        self.finish_gpu_work(false);
        drop(guard);
        if self.config.hold_gpu_ticket {
            self.poll_idle_and_queue();
        }
        let mut reply = res?;
        reply["gpu_ticket_held"] = json!(gpu_ticket::held());
        reply["gpu_ticket_backend"] = json!(gpu_ticket::held_backend());
        Ok(reply)
    }

    pub fn status(&self) -> Value {
        let watched_packs: Vec<&str> = self
            .world
            .as_ref()
            .map(|w| w.pack_fingerprints.entries.keys().map(String::as_str).collect())
            .unwrap_or_default();
        let watched_pack_files = self
            .world
            .as_ref()
            .map_or(0, |w| w.pack_fingerprints.tracked_file_count());
        let world_path = self
            .world
            .as_ref()
            .and_then(|w| w.path.as_ref())
            .map(|p| p.display().to_string());
        let pcache = self
            .renderer
            .as_ref()
            .map(|r| crate::startup::pipeline_cache_status_json(&r.gpu.pipeline_cache_status()));
        json!({
            "ok": true,
            "backend": self.backend_tag(),
            "protocol_version": 2,
            "session_key": {
                "prebuilt_id": self.config.prebuilt_id,
                "world_path": world_path,
            },
            "prebuilt_id": self.config.prebuilt_id,
            "shader_hot_enabled": Renderer::shader_hot_enabled(),
            "shader_dir": self.shader_dir.as_ref().map(|p| p.display().to_string()),
            "world_loaded": self.world.is_some(),
            "world_id": self.world.as_ref().map(|w| w.bundle.desc.id.as_str()),
            "world_path": world_path,
            "world_digest": self.world.as_ref().map(|w| world_digest(&w.bundle.world)["all"].clone()),
            "cameras": self.world.as_ref().map(|w| w.cameras.iter().map(|c| c.name).collect::<Vec<_>>()).unwrap_or_default(),
            "renderer_active": self.renderer.is_some(),
            "renderer_samples": self.renderer_samples,
            "pipeline_generation": self.renderer.as_ref().map_or(0, |r| r.pipeline_generation),
            "pipeline_cache": pcache,
            "captures_done": self.captures_done,
            "requests_served": self.requests_served,
            "world_reloads": self.world_reloads,
            "material_overrides": self.world.as_ref().map_or(0, |w| w.materials.reported_parts()),
            "hold_gpu_ticket": self.config.hold_gpu_ticket,
            "idle_release_gpu_s": self.config.idle_release_gpu.map(|d| d.as_secs()),
            "gpu_queue_dir": self.config.gpu_queue_dir.as_ref().map(|p| p.display().to_string()),
            "watched_packs": watched_packs,
            "watched_pack_files": watched_pack_files,
            "pack_checks_done": self.pack_checks_done,
            "pack_reloads_done": self.pack_reloads_done,
            "last_pack_check_ms": self.last_pack_check_ms,
            "gpu_ticket_held": gpu_ticket::held(),
            "gpu_ticket_backend": gpu_ticket::held_backend(),
            "gpu_ticket_helper_pid": gpu_ticket::helper_pid(),
            "idle_s": self.last_gpu_use.map(|t| (t.elapsed().as_secs_f64() * 100.0).round() / 100.0),
            "yield_count": self.yield_count,
            "rebuilds_after_yield": self.rebuilds_after_yield,
            "last_yield_reason": self.last_yield_reason,
            "last_yield_waiters": self.last_yield_waiters,
        })
    }

    pub fn release_gpu(&mut self) -> Value {
        let had = self.renderer.is_some() || gpu_ticket::held();
        self.release_gpu_internal();
        if had {
            self.yield_count += 1;
            self.last_yield_reason = Some("explicit".to_owned());
            self.last_yield_waiters.clear();
            self.needs_rebuild_after_yield = true;
        }
        json!({
            "ok": true,
            "backend": self.backend_tag(),
            "renderer_active": false,
            "gpu_ticket_held": gpu_ticket::held(),
            "gpu_ticket_backend": gpu_ticket::held_backend(),
            "yield_count": self.yield_count,
        })
    }

    /// `load_world`: CPU-only load of an `agf-world/0.1` file into the resident session.
    /// Does NOT acquire a GPU ticket.
    pub fn load_world(&mut self, params: &Value) -> Result<Value> {
        self.ensure_backend_match(params)?;
        let start = Instant::now();
        if let Some(dir) = params["shader_dir"].as_str() {
            let p = PathBuf::from(dir);
            if let Some(r) = self.renderer.as_mut() {
                r.set_shader_dir(p.clone());
            }
            self.shader_dir = Some(p);
        }
        if let Some(s) = params["samples"].as_u64() {
            let s = s as u32;
            ensure!(matches!(s, 1 | 4), "samples must be 1 or 4, got {s}");
            self.renderer_samples = s;
        }
        let path_str = params["path"]
            .as_str()
            .or_else(|| params["world"].as_str())
            .context("load_world requires `path` (or `world`)")?;
        let tod = params["tod"]
            .as_str()
            .or_else(|| params["time_of_day"].as_str())
            .map(TimeOfDay::parse);
        let path = Path::new(path_str);
        let mut hot = HotWorld::load_file(path, tod)?;
        if let Some(h) = params["hour"].as_f64().or_else(|| params["time_of_day"].as_f64()) {
            hot.bundle.world.set_hour(h as f32);
        }
        let disk_sha = json_sha256(&hot.desc_json)?;
        let digest = world_digest(&hot.bundle.world);
        let cameras: Vec<&str> = hot.cameras.iter().map(|c| c.name).collect();
        let resp = json!({
            "ok": true,
            "backend": self.backend_tag(),
            "world_id": hot.bundle.desc.id,
            "path": path_str,
            "cameras": cameras,
            "terrain_cache_hit": hot.bundle.terrain_cache_hit,
            "diagnostics": hot.bundle.diagnostics,
            "world_digest": digest["all"],
            "shape_count": digest["shape_count"],
            "instance_count": digest["instance_count"],
            "load_ms": (start.elapsed().as_secs_f64() * 10000.0).round() / 10.0,
            "gpu_ticket_held": gpu_ticket::held(),
        });
        self.world_canonical_path = Some(canonical_path_key(path));
        self.world_disk_sha256 = Some(disk_sha);
        self.world = Some(hot);
        Ok(resp)
    }

    /// `set`: Apply tiered world JSON, camera, or material uniform hot-edits.
    /// CPU-only by default (never holds a GPU ticket); GPU material uniforms flush on next
    /// `capture` / `scene_gate` (or immediately when `flush_gpu: true` and a renderer is resident).
    pub fn set(&mut self, params: &Value) -> Result<Value> {
        self.ensure_backend_match(params)?;
        if let Some(dir) = params["shader_dir"].as_str() {
            let p = PathBuf::from(dir);
            if let Some(r) = self.renderer.as_mut() {
                r.set_shader_dir(p.clone());
            }
            self.shader_dir = Some(p);
            if params.get("path").is_none()
                && params.get("patch").is_none()
                && params.get("material").is_none()
                && params.get("camera").is_none()
                && params.get("edits").is_none()
            {
                return Ok(json!({
                    "ok": true,
                    "shader_dir": dir,
                    "gpu_ticket_held": gpu_ticket::held(),
                }));
            }
        }

        let pack_reload = self.sync_packs_for_request()?;
        let hot = self
            .world
            .as_mut()
            .context("no world loaded; call `load_world` first")?;

        let mut reports = Vec::new();
        if let Some(edits) = params["edits"].as_array() {
            for item in edits {
                reports.push(Self::apply_one_set(hot, item)?);
            }
        } else {
            reports.push(Self::apply_one_set(hot, params)?);
        }
        // Keep disk hash synchronized with in-memory JSON after explicit `set`.
        if let Some(hot) = self.world.as_ref() {
            self.world_disk_sha256 = json_sha256(&hot.desc_json).ok();
        }

        let mut gpu_materials_flushed = 0usize;
        if params["flush_gpu"].as_bool().unwrap_or(false) && self.renderer.is_some() {
            let (_guard, _) = self.begin_gpu_work()?;
            // A watchdog reclaim can invalidate the renderer between the check and acquisition.
            if let Some(renderer) = self.renderer.as_mut() {
                let hot = self.world.as_mut().unwrap();
                gpu_materials_flushed = hot.materials.flush(renderer, &hot.bundle.world.scene, false)?;
            }
            self.finish_gpu_work(false);
            if self.config.hold_gpu_ticket {
                self.poll_idle_and_queue();
            }
        }

        if reports.len() == 1 {
            let mut val = serde_json::to_value(&reports[0])?;
            val["ok"] = json!(true);
            val["backend"] = json!(self.backend_tag());
            val["gpu_materials_flushed"] = json!(gpu_materials_flushed);
            val["pack_check_ms"] = json!(self.last_pack_check_ms);
            if let Some(r) = pack_reload {
                val["pack_reload"] = serde_json::to_value(r)?;
            }
            val["gpu_ticket_held"] = json!(gpu_ticket::held());
            Ok(val)
        } else {
            let max_tier = reports
                .iter()
                .map(|r| r.tier)
                .max()
                .unwrap_or(RebuildTier::None);
            let mut val = json!({
                "ok": true,
                "backend": self.backend_tag(),
                "tier": max_tier,
                "reports": reports,
                "gpu_materials_flushed": gpu_materials_flushed,
                "pack_check_ms": self.last_pack_check_ms,
                "gpu_ticket_held": gpu_ticket::held(),
            });
            if let Some(r) = pack_reload {
                val["pack_reload"] = serde_json::to_value(r)?;
            }
            Ok(val)
        }
    }

    fn apply_one_set(hot: &mut HotWorld, params: &Value) -> Result<crate::world_hot::HotEditReport> {
        if let Some(mat_val) = params.get("material") {
            let edit: MaterialEdit =
                serde_json::from_value(mat_val.clone()).context("parse `material` edit")?;
            return hot.apply_material_edit(edit);
        }
        if let Some(cam_val) = params.get("camera") {
            let obj = cam_val
                .as_object()
                .context("`camera` edit must be a JSON object")?;
            let name = obj
                .get("name")
                .and_then(Value::as_str)
                .context("`camera` edit requires `name`")?;
            let mut candidate = hot.desc_json.clone();
            let cams = candidate["cameras"]
                .as_array_mut()
                .context("world has no `cameras` array")?;
            let cam = cams
                .iter_mut()
                .find(|c| c.get("name").and_then(Value::as_str) == Some(name))
                .with_context(|| format!("world has no camera `{name}`"))?;
            let cam_obj = cam.as_object_mut().context("camera entry is not an object")?;
            for (k, v) in obj {
                if k != "name" {
                    cam_obj.insert(k.clone(), v.clone());
                }
            }
            return hot.apply_world_json(candidate);
        }
        if let Some(path) = params["path"].as_str() {
            let value = params
                .get("value")
                .cloned()
                .context("`set` with `path` requires `value`")?;
            return hot.set_path(path, value);
        }
        if let Some(patch) = params.get("patch") {
            return hot.apply_merge_patch(patch.clone());
        }
        bail!("`set` requires one of `path`+`value`, `patch`, `material`, `camera`, or `edits`")
    }

    /// `reload`: Reload modified `.world.json` from disk (tiered) and/or hot-reload changed WGSL
    /// shaders (validated with naga; old pipelines preserved on failure).
    pub fn reload(&mut self, params: &Value) -> Result<Value> {
        self.ensure_backend_match(params)?;
        let start = Instant::now();
        let want_world = params["world"]
            .as_bool()
            .unwrap_or_else(|| params.get("shaders").and_then(Value::as_bool) != Some(true));
        let want_shaders = params["shaders"].as_bool().unwrap_or(true);
        let force_shaders = params["force_shaders"].as_bool().unwrap_or(false);

        // The disk reload already checks packs; the other paths need a standalone check.
        let (world_reload, pack_reload) = match (want_world, self.world.as_mut()) {
            (true, Some(hot)) if hot.path.is_some() => {
                let rep = hot.reload_from_disk()?;
                let pack_check_ms = hot.last_pack_check_ms;
                self.world_disk_sha256 = json_sha256(&hot.desc_json).ok();
                self.record_disk_world_reload(&rep, pack_check_ms);
                (Some(serde_json::to_value(rep)?), None)
            }
            (true, Some(_)) => (
                Some(json!({"skipped": "world loaded in memory (no file path)"})),
                self.sync_packs_for_request()?,
            ),
            _ => (None, self.sync_packs_for_request()?),
        };

        let shader_reload = if want_shaders {
            let mut gpu_report = None;
            if self.renderer.is_some() && Renderer::shader_hot_enabled() {
                {
                    let (_guard, _) = self.begin_gpu_work()?;
                    gpu_report = self.renderer.as_mut().map(|r| r.reload_shaders(force_shaders));
                    self.finish_gpu_work(false);
                }
                if self.config.hold_gpu_ticket {
                    self.poll_idle_and_queue();
                }
            }
            if let Some(report) = gpu_report {
                Some(shader_report_json(&report))
            } else {
                // CPU-only validation check (zero GPU ticket taken!) when renderer isn't active yet
                // or binary was built without `--features shader-hot`.
                let dir = self
                    .shader_dir
                    .clone()
                    .unwrap_or_else(shader_hot::default_shader_dir);
                let store = ShaderSourceStore::new(&dir);
                let mut errors = Vec::new();
                if force_shaders {
                    for unit in shader_hot::ShaderUnit::ALL {
                        if let Err(msg) = store.compose_and_validate(unit) {
                            errors.push(json!({"unit": unit.name(), "message": msg}));
                        }
                    }
                }
                Some(json!({
                    "shader_hot_enabled": Renderer::shader_hot_enabled(),
                    "renderer_active": self.renderer.is_some(),
                    "shader_dir": dir.display().to_string(),
                    "cpu_validated_all": force_shaders,
                    "failed_units": errors,
                    "ok": errors.is_empty(),
                }))
            }
        } else {
            None
        };

        let shader_ok = shader_reload
            .as_ref()
            .and_then(|v| v["ok"].as_bool())
            .unwrap_or(true);
        Ok(json!({
            "ok": shader_ok,
            "backend": self.backend_tag(),
            "shader_hot_enabled": Renderer::shader_hot_enabled(),
            "world_reload": world_reload,
            "pack_reload": pack_reload,
            "pack_check_ms": self.last_pack_check_ms,
            "shader_reload": shader_reload,
            "elapsed_ms": (start.elapsed().as_secs_f64() * 10000.0).round() / 10.0,
            "gpu_ticket_held": gpu_ticket::held(),
        }))
    }

    /// `scene_gate`: Execute an `agf scene-gate` request inside the resident session using the
    /// exact same rendering core as fresh `agf scene-gate` (0 px parity), reusing the loaded
    /// [`HotWorld`] and warm [`Renderer`] per `(prebuilt_id, world_path)`.
    pub fn scene_gate(&mut self, params: &Value) -> Result<Value> {
        self.ensure_backend_match(params)?;
        let total_start = Instant::now();
        if let Some(req_prebuilt) = params["prebuilt_id"].as_str()
            && !req_prebuilt.is_empty()
            && req_prebuilt != self.config.prebuilt_id
        {
            bail!(
                "prebuilt_id mismatch: resident session has `{}`, request asked for `{req_prebuilt}`",
                self.config.prebuilt_id
            );
        }

        let sg_args = build_scene_gate_args(params)?;
        ensure!(
            !sg_args.probe_foliage_coverage && !request_flag(params, "probe_foliage_coverage")?,
            "--probe-foliage-coverage is offline-only"
        );
        let world_path = sg_args
            .world
            .clone()
            .or_else(|| self.world.as_ref().and_then(|w| w.path.clone()))
            .context("scene_gate in resident session requires `--world` (or an already-loaded world)")?;
        let save_png = params["png"]
            .as_bool()
            .unwrap_or_else(|| std::env::var("AGF_CAPTURE_PNG").is_ok_and(|v| v == "1"));
        let check_shaders = params["check_shaders"].as_bool().unwrap_or(true);
        let reload_world = params["reload_world"].as_bool().unwrap_or(true);

        // Reuse or hot-reload the world for `(prebuilt_id, world_path)`.
        let world_start = Instant::now();
        let canonical = canonical_path_key(&world_path);
        let (world_reused, world_reload_tier, pack_reload) =
            if self.world.is_some() && self.world_canonical_path.as_ref() == Some(&canonical) {
                let changed_world = if reload_world {
                    let (next_json, chain) =
                        agf_assets::world::resolve_extends_with_chain(&world_path, 0)?;
                    let next_sha = json_sha256(&next_json)?;
                    (self.world_disk_sha256.as_deref() != Some(next_sha.as_str())
                        || self.world.as_ref().unwrap().bundle.desc.extends_chain != chain)
                        .then_some((next_json, next_sha, chain))
                } else {
                    None
                };
                if let Some((next_json, next_sha, chain)) = changed_world {
                    let hot = self.world.as_mut().unwrap();
                    let rep = hot.apply_world_json_with_pack_check(next_json, chain)?;
                    let pack_check_ms = hot.last_pack_check_ms;
                    self.world_disk_sha256 = Some(next_sha);
                    let packs_changed = self.record_disk_world_reload(&rep, pack_check_ms);
                    (true, rep.tier.as_str(), packs_changed.then_some(rep))
                } else {
                    // A matching JSON digest (or reload_world=false) does not imply that the
                    // resolved pack files are unchanged. Refresh packs before using the warm world.
                    let pack_reload = self.sync_packs_for_request()?;
                    let tier = pack_reload.as_ref().map_or(RebuildTier::None, |r| r.tier);
                    (true, tier.as_str(), pack_reload)
                }
            } else {
                let hot = HotWorld::load_file(&world_path, None)?;
                let disk_sha = json_sha256(&hot.desc_json)?;
                self.world_canonical_path = Some(canonical);
                self.world_disk_sha256 = Some(disk_sha);
                self.world = Some(hot);
                (false, "cold_load", None)
            };
        let world_build_ms = if world_reused && world_reload_tier == "none" {
            0.0
        } else {
            world_start.elapsed().as_secs_f64() * 1000.0
        };

        let diagnostics = self.world.as_ref().unwrap().bundle.diagnostics.clone();
        for d in &diagnostics {
            eprintln!("scene-gate: world: {d}");
        }

        let cameras = match &sg_args.cameras {
            Some(p) => scene_gate::load_cameras(p)?,
            None => self.world.as_ref().unwrap().cameras.clone(),
        };

        // --- GPU critical section ---
        let render_start = Instant::now();
        let (report, shader_reload_val, rebuilt_after_yield) = {
            let (_gpu_guard, rebuilt) = self.begin_gpu_work()?;
            self.ensure_renderer(sg_args.size, sg_args.samples, sg_args.foliage)?;
            let renderer = self.renderer.as_mut().unwrap();
            let adapter = renderer.gpu.adapter.get_info();
            let shader_reload_val = if check_shaders && Renderer::shader_hot_enabled() {
                let rep = renderer.poll_shader_hot_reload();
                if !rep.changed_files.is_empty() || !rep.failed_units.is_empty() {
                    Some(shader_report_json(&rep))
                } else {
                    None
                }
            } else {
                None
            };

            let hot = self.world.as_mut().unwrap();
            // Start every resident scene_gate request from the exact same temporal/cloud jitter
            // phase as a freshly constructed Renderer (0-px parity with fresh `agf scene-gate`).
            renderer.reset_resident_request_state();

            let scene_id = hot.bundle.desc.id.clone();
            let world_stats = hot.bundle.stats.clone();
            let clip = hot.clip;
            let render_desc = hot.bundle.desc.render.clone();
            let gi_settings = hot.bundle.gi.clone();
            let world_kf = hot
                .bundle
                .desc
                .sky
                .as_ref()
                .and_then(|s| s.light_rig.as_ref())
                .and_then(|r| r.rig.key_to_fill);
            let default_massing = crate::world_builder::resolve_massing(
                &hot.bundle.desc,
                crate::world_builder::BuildOptions::default(),
            );
            let req_massing = crate::world_builder::resolve_massing(
                &hot.bundle.desc,
                crate::world_builder::BuildOptions {
                    massing: sg_args.massing,
                    massing_grey: sg_args.massing_grey,
                    massing_roughness: None,
                },
            );
            ensure!(
                req_massing == default_massing,
                "resident scene_gate does not support CLI --massing/--mode override on a cached world"
            );

            let report = scene_gate::render_loaded_world(LoadedSceneInput {
                args: &sg_args,
                renderer,
                adapter: &adapter,
                world: &mut hot.bundle.world,
                materials: Some(&mut hot.materials),
                cameras,
                scene_id,
                world_stats,
                clip,
                render_desc: render_desc.as_ref(),
                gi_settings,
                world_kf,
                luts: &mut self.luts,
                build_ms: world_build_ms,
                save_png,
                release_ticket_after: false,
                effective_massing: default_massing,
            })?;

            self.finish_gpu_work(rebuilt);
            (report, shader_reload_val, rebuilt)
        };
        // In per-command mode, `_gpu_guard` dropped above and released the ticket.
        // In warm-hold mode, immediately check if another GPU job queued while we were rendering!
        let yielded_immediately = if self.config.hold_gpu_ticket {
            self.poll_idle_and_queue().is_some()
        } else {
            false
        };

        let shots_n = report["shots"].as_array().map_or(0, Vec::len) as u64;
        self.captures_done += shots_n;
        self.requests_served += 1;

        Ok(json!({
            "ok": true,
            "resident": true,
            "backend": self.backend_tag(),
            "gpu_ticket_backend": gpu_ticket::held_backend(),
            "prebuilt_id": self.config.prebuilt_id,
            "world_path": world_path.display().to_string(),
            "world_reused": world_reused,
            "world_reload_tier": world_reload_tier,
            "pack_reload": pack_reload,
            "pack_check_ms": if world_reused { self.last_pack_check_ms } else { 0.0 },
            "rebuilt_after_yield": rebuilt_after_yield,
            "yielded_immediately": yielded_immediately,
            "diagnostics": diagnostics,
            "shader_reload": shader_reload_val,
            "render_ms": (render_start.elapsed().as_secs_f64() * 10000.0).round() / 10.0,
            "elapsed_ms": (total_start.elapsed().as_secs_f64() * 10000.0).round() / 10.0,
            "captures_done": self.captures_done,
            "requests_served": self.requests_served,
            "renderer_active": self.renderer.is_some(),
            "gpu_ticket_held": gpu_ticket::held(),
            "yield_count": self.yield_count,
            "report": report,
        }))
    }

    /// `capture`: Render one deterministic frame of the resident world using the exact same path
    /// as `agf scene-gate`, acquiring the GPU ticket according to session policy.
    pub fn capture(&mut self, params: &Value) -> Result<Value> {
        self.ensure_backend_match(params)?;
        let total_start = Instant::now();
        ensure!(self.world.is_some(), "no world loaded; call `load_world` first");
        let pack_reload = self.sync_packs_for_request()?;

        let size: [u32; 2] = if let Some(arr) = params["size"].as_array() {
            ensure!(arr.len() == 2, "size must be [width, height]");
            [
                arr[0].as_u64().context("size[0]")? as u32,
                arr[1].as_u64().context("size[1]")? as u32,
            ]
        } else if let Some(s) = params["size"].as_str() {
            let (w, h) = s.split_once('x').context("size string must be WxH")?;
            [w.parse()?, h.parse()?]
        } else {
            [1920, 1080]
        };
        let samples = params["samples"]
            .as_u64()
            .map(|v| v as u32)
            .unwrap_or(self.renderer_samples);
        ensure!(matches!(samples, 1 | 4), "samples must be 1 or 4");
        let foliage = agf_render::FoliageOptions {
            stable_foliage: request_flag(params, "stable_foliage")?,
            coverage_mips: request_flag(params, "foliage_coverage_mips")?,
        };
        ensure!(!request_flag(params, "probe_foliage_coverage")?, "--probe-foliage-coverage is offline-only");
        let time_s = params["time_s"].as_f64().unwrap_or(4.0) as f32;
        let grade_on = params["grade"].as_bool().unwrap_or(true);
        let check_shaders = params["check_shaders"].as_bool().unwrap_or(true);
        let out_path = params["out"]
            .as_str()
            .map(PathBuf::from)
            .context("capture requires `out` file path (.png or .jpg)")?;

        // Resolve camera before acquiring the GPU ticket.
        let cam_name = params["camera"].as_str();
        let (base_cam, clip, render_desc, world_kf, gi_override, temporal_override, auto_exp_override, warmup_override) = {
            let hot = self.world.as_ref().unwrap();
            let cam = match cam_name {
                Some(name) => hot
                    .cameras
                    .iter()
                    .find(|c| c.name == name)
                    .cloned()
                    .with_context(|| format!("world has no camera `{name}`"))?,
                None => hot
                    .cameras
                    .first()
                    .cloned()
                    .context("world defines no cameras")?,
            };
            let world_kf = hot
                .bundle
                .desc
                .sky
                .as_ref()
                .and_then(|s| s.light_rig.as_ref())
                .and_then(|r| r.rig.key_to_fill);
            (
                cam,
                hot.clip,
                hot.bundle.desc.render.clone(),
                world_kf,
                params["gi"].as_bool(),
                params["temporal"].as_str().map(str::to_owned),
                params["auto_exposure"].as_bool(),
                params["warmup"].as_u64().map(|v| v as usize),
            )
        };

        // Compute temporal / auto-exposure settings identically to `scene_gate::render_settings`.
        let td = render_desc.as_ref().and_then(|r| r.temporal.as_ref());
        let backend = temporal_override
            .or_else(|| td.and_then(|t| t.backend.clone()))
            .unwrap_or_else(|| "off".into());
        let mut temporal = Temporal::default();
        if backend != "off" {
            temporal.enabled = true;
            temporal.backend = TemporalBackend::parse(&backend)
                .with_context(|| format!("unknown temporal backend `{backend}`"))?;
        }
        if let Some(t) = td {
            if let Some(v) = t.render_scale {
                temporal.render_scale = v as f32;
            }
            if let Some(v) = t.sharpness {
                temporal.sharpness = v as f32;
            }
            if let Some(v) = t.history_blend {
                temporal.history_blend = v as f32;
            }
        }
        let clouds_active = self.world.as_ref().unwrap().bundle.world.clouds.active();
        let warmup = warmup_override
            .or_else(|| td.and_then(|t| t.warmup_frames.map(|v| v as usize)))
            .unwrap_or(if temporal.enabled || clouds_active { 32 } else { 0 });
        let exposure_desc = render_desc.as_ref().and_then(|r| r.auto_exposure.clone());
        let mut auto_exposure = crate::shot_look::auto_exposure(exposure_desc.as_ref());
        if let Some(on) = auto_exp_override {
            auto_exposure.enabled = on;
        }
        auto_exposure.instant = true;
        let lint_cfg = crate::lighting_lint::daylight();
        let grade = crate::shot_look::grade_for(Some(&base_cam), grade_on, &mut self.luts)?;

        // Prepare CPU world state for this shot before acquiring the GPU ticket.
        let (cam, saved_look, saved_clouds, shot_rig, gi_settings) = {
            let hot = self.world.as_mut().unwrap();
            let world = &mut hot.bundle.world;
            base_cam.apply_time_to(world);
            world.animate(time_s);
            let cam = base_cam.at_time(world, time_s, size[0] as f32 / size[1] as f32);
            let saved_look = world.look.clone();
            let saved_clouds = world.clouds;
            let shot_rig = match (&cam.light_rig, &world.look) {
                (Some(rig), Some(look)) => {
                    let sun = agf_assets::light_rig::solve(
                        [cam.eye[0] as f64, cam.eye[2] as f64],
                        [cam.target[0] as f64, cam.target[2] as f64],
                        rig,
                    )
                    .with_context(|| {
                        format!("camera {}: light_rig needs a horizontal view", cam.name)
                    })?;
                    let mut look = look.clone();
                    look.set_rig(sun, rig);
                    look.sun_preset = None;
                    world.look = Some(look);
                    world.set_time_of_day(cam.time);
                    if rig.subject_in_sun {
                        let toward = Vec3::from(sun.toward().map(|v| v as f32));
                        let r = rig.subject_radius_m.unwrap_or(25.0) as f32;
                        if let Some((_, off, _)) = crate::world_builder::cloud_gap_offset(
                            &world.clouds,
                            Vec3::from(cam.target),
                            r,
                            toward,
                            time_s,
                        ) {
                            world.clouds.field_offset_m = off;
                        }
                    }
                    true
                }
                _ => false,
            };
            world.scatter_eye_reset();
            world.update_lod(Vec3::from(cam.eye));
            let mut gi = hot.bundle.gi.clone();
            if let Some(on) = gi_override {
                gi.enabled = on;
            }
            (cam, saved_look, saved_clouds, shot_rig, gi)
        };

        // --- GPU critical section ---
        let render_start = Instant::now();
        let (cap_pixels, cap_size, pipeline_generation, adapter_name, adapter_backend, pcache_json, shader_reload_val, rebuilt_after_yield) = {
            let (_gpu_guard, rebuilt) = self.begin_gpu_work()?;
            self.ensure_renderer(size, samples, foliage)?;
            let renderer = self.renderer.as_mut().unwrap();
            let shader_reload_val = if check_shaders && Renderer::shader_hot_enabled() {
                let rep = renderer.poll_shader_hot_reload();
                if !rep.changed_files.is_empty() || !rep.failed_units.is_empty() {
                    Some(shader_report_json(&rep))
                } else {
                    None
                }
            } else {
                None
            };

            let hot = self.world.as_mut().unwrap();
            renderer.set_temporal(temporal);
            renderer.set_smaa(crate::shot_look::smaa_preset(
                render_desc.as_ref().and_then(|r| r.smaa.as_deref()),
            )?);
            renderer.set_upscale(crate::shot_look::upscale_config(
                render_desc.as_ref().and_then(|r| r.upscale.as_ref()),
            )?);
            renderer.set_gi(gi_settings);
            apply_world(renderer, &hot.bundle.world);
            let l = grade.lut.as_deref().map(|l| (l, grade.lut_strength));
            let kf = cam
                .light_rig
                .as_ref()
                .and_then(|r| r.key_to_fill)
                .or(world_kf)
                .map_or(lint_cfg.key_to_fill, |b| [b[0] as f32, b[1] as f32]);
            let grey = crate::shot_look::incident_grey(
                hot.bundle.world.environment.illuminance,
                0.5 * (kf[0] + kf[1]),
                &hot.bundle.world.post_fx,
            );
            renderer.set_auto_exposure(crate::shot_look::exposure_for_view(
                auto_exposure,
                exposure_desc.as_ref(),
                &hot.bundle.world.post_fx,
                l,
                Some((grey, lint_cfg.grey_target)),
            ));
            renderer.set_grade(grade);
            renderer.set_depth_of_field(cam.dof.unwrap_or_default());
            renderer.time_seconds = time_s;
            renderer.camera = Some(cam.pose_range(clip.0, clip.1).camera(Mode::Diorama, size));
            renderer.profile_skip = 0;
            renderer.surface_profile_skip = 0;

            // Flush any hot material uniform updates before drawing.
            hot.materials.flush(renderer, &hot.bundle.world.scene, true)?;

            let full = [0, 0, size[0], size[1]];
            renderer.reset_resident_request_state();
            let _ = renderer.gi_converge(&hot.bundle.world.scene, Mode::Diorama, full, 400)?;
            renderer.reset_temporal_history();
            for _ in 0..warmup {
                renderer.draw(&hot.bundle.world.scene, Mode::Diorama, full, false, None, None)?;
            }
            let ticket =
                renderer.draw(&hot.bundle.world.scene, Mode::Diorama, full, false, None, None)?;
            renderer.gpu.wait(ticket)?;
            let cap = renderer.capture()?;
            let pg = renderer.pipeline_generation;
            let adapter = renderer.gpu.adapter.get_info().name;
            let adapter_backend = renderer.gpu.backend_tag().to_owned();
            renderer.gpu.save_pipeline_cache();
            let pcache_json =
                crate::startup::pipeline_cache_status_json(&renderer.gpu.pipeline_cache_status());
            self.finish_gpu_work(rebuilt);
            (
                cap.pixels,
                cap.size,
                pg,
                adapter,
                adapter_backend,
                pcache_json,
                shader_reload_val,
                rebuilt,
            )
        };
        if self.config.hold_gpu_ticket {
            self.poll_idle_and_queue();
        }
        let render_ms = (render_start.elapsed().as_secs_f64() * 10000.0).round() / 10.0;

        // Restore per-shot light rig on the resident world.
        if shot_rig && let Some(hot) = self.world.as_mut() {
            hot.bundle.world.clouds = saved_clouds;
            hot.bundle.world.look = saved_look;
            cam.apply_time_to(&mut hot.bundle.world);
        }

        // Hash raw RGBA pixels and encode PNG/JPEG off the GPU ticket.
        let save_start = Instant::now();
        let pixel_sha256 = format!("{:x}", Sha256::digest(&cap_pixels));
        if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let rgba = image::RgbaImage::from_raw(cap_size[0], cap_size[1], cap_pixels)
            .context("capture size mismatch")?;
        let ext = out_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("png")
            .to_ascii_lowercase();
        if ext == "jpg" || ext == "jpeg" {
            let rgb = image::DynamicImage::ImageRgba8(rgba).to_rgb8();
            let mut f = std::io::BufWriter::new(std::fs::File::create(&out_path)?);
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut f, 92).encode_image(&rgb)?;
        } else {
            rgba.save_with_format(&out_path, image::ImageFormat::Png)?;
        }
        let save_ms = (save_start.elapsed().as_secs_f64() * 10000.0).round() / 10.0;
        self.captures_done += 1;
        self.requests_served += 1;

        Ok(json!({
            "ok": true,
            "backend": adapter_backend,
            "camera": cam.name,
            "out": out_path.display().to_string(),
            "size": cap_size,
            "samples": samples,
            "stable_foliage": foliage.stable_foliage,
            "foliage_coverage_mips": foliage.coverage_mips,
            "pixel_sha256": pixel_sha256,
            "pipeline_generation": pipeline_generation,
            "pipeline_cache": pcache_json,
            "captures_done": self.captures_done,
            "rebuilt_after_yield": rebuilt_after_yield,
            "adapter": adapter_name,
            "dx12_shader_compiler": agf_render::dx12_shader_compiler(),
            "render_ms": render_ms,
            "save_ms": save_ms,
            "total_ms": (total_start.elapsed().as_secs_f64() * 10000.0).round() / 10.0,
            "pack_check_ms": self.last_pack_check_ms,
            "pack_reload": pack_reload,
            "shader_reload": shader_reload_val,
            "gpu_ticket_held": gpu_ticket::held(),
            "gpu_ticket_backend": gpu_ticket::held_backend(),
        }))
    }
}

fn request_flag(params: &Value, key: &str) -> Result<bool> {
    params.get(key).map_or(Ok(false), |v| {
        v.as_bool().with_context(|| format!("{key} must be boolean"))
    })
}

fn build_scene_gate_args(params: &Value) -> Result<SceneGateArgs> {
    if let Some(arr) = params["args"].as_array() {
        let mut raw = Vec::with_capacity(arr.len());
        for v in arr {
            raw.push(
                v.as_str()
                    .context("scene_gate `args` items must be strings")?
                    .to_owned(),
            );
        }
        return scene_gate::parse_args(&raw);
    }
    let mut raw: Vec<String> = Vec::new();
    let push_opt = |raw: &mut Vec<String>, flag: &str, key: &str| {
        if let Some(s) = params[key].as_str() {
            raw.push(flag.into());
            raw.push(s.to_owned());
        }
    };
    for (key, flag) in [
        ("stable_foliage", "--stable-foliage"),
        ("foliage_coverage_mips", "--foliage-coverage-mips"),
    ] {
        if request_flag(params, key)? {
            raw.push(flag.into());
        }
    }
    push_opt(&mut raw, "--world", "world");
    push_opt(&mut raw, "--out", "out");
    push_opt(&mut raw, "--cameras", "cameras_file");
    if params.get("cameras_file").is_none()
        && let Some(s) = params["cameras"].as_str()
    {
        raw.push("--cameras".into());
        raw.push(s.to_owned());
    }
    if let Some(arr) = params["only"].as_array() {
        let names: Vec<&str> = arr.iter().filter_map(Value::as_str).collect();
        if !names.is_empty() {
            raw.push("--only".into());
            raw.push(names.join(","));
        }
    } else if let Some(s) = params["only"].as_str() {
        raw.push("--only".into());
        raw.push(s.to_owned());
    } else if let Some(arr) = params["cameras"].as_array() {
        let names: Vec<&str> = arr.iter().filter_map(Value::as_str).collect();
        if !names.is_empty() {
            raw.push("--only".into());
            raw.push(names.join(","));
        }
    }
    if let Some(s) = params["size"].as_str() {
        raw.push("--size".into());
        raw.push(s.to_owned());
    } else if let Some(arr) = params["size"].as_array()
        && arr.len() == 2
        && let (Some(w), Some(h)) = (arr[0].as_u64(), arr[1].as_u64())
    {
        raw.push("--size".into());
        raw.push(format!("{w}x{h}"));
    }
    if let Some(n) = params["samples"].as_u64() {
        raw.push("--samples".into());
        raw.push(n.to_string());
    }
    if let Some(n) = params["skip"].as_u64() {
        raw.push("--skip".into());
        raw.push(n.to_string());
    }
    if let Some(n) = params["surface_skip"].as_u64() {
        raw.push("--surface-skip".into());
        raw.push(n.to_string());
    }
    if let Some(t) = params["time_s"].as_f64() {
        raw.push("--time-s".into());
        raw.push(t.to_string());
    }
    if let Some(n) = params["warmup"].as_u64() {
        raw.push("--warmup".into());
        raw.push(n.to_string());
    }
    if let Some(n) = params["profile_frames"].as_u64() {
        raw.push("--profile-frames".into());
        raw.push(n.to_string());
    } else {
        // Data-lane resident render/smoke requests default to no timing loop unless explicitly asked.
        raw.push("--profile-frames".into());
        raw.push("0".into());
    }
    if params["no_ablation"].as_bool().unwrap_or(true) {
        raw.push("--no-ablation".into());
    }
    push_opt(&mut raw, "--temporal", "temporal");
    if let Some(on) = params["auto_exposure"].as_bool() {
        raw.push("--auto-exposure".into());
        raw.push(if on { "on" } else { "off" }.into());
    }
    if let Some(on) = params["grade"].as_bool() {
        raw.push("--grade".into());
        raw.push(if on { "on" } else { "off" }.into());
    }
    if let Some(on) = params["gi"].as_bool() {
        raw.push("--gi".into());
        raw.push(if on { "on" } else { "off" }.into());
    }
    if let Some(on) = params["composition"].as_bool() {
        raw.push("--composition".into());
        raw.push(if on { "on" } else { "off" }.into());
    }
    push_opt(&mut raw, "--clouds", "clouds");
    scene_gate::parse_args(&raw)
}

fn shader_report_json(r: &ShaderReloadReport) -> Value {
    json!({
        "ok": r.ok(),
        "shader_dir": r.shader_dir,
        "changed_files": r.changed_files,
        "affected_units": r.affected_units.iter().map(|u| u.name()).collect::<Vec<_>>(),
        "rebuilt_units": r.rebuilt_units.iter().map(|u| u.name()).collect::<Vec<_>>(),
        "failed_units": r.failed_units.iter().map(|e| json!({"unit": e.unit.name(), "message": e.message})).collect::<Vec<_>>(),
        "pipeline_generation": r.pipeline_generation,
        "elapsed_ms": r.elapsed_ms,
    })
}

/// Handle one JSON-line request against `session`. Returns `(reply, should_shutdown)`.
pub fn handle_json_line(session: &mut ResidentSession, line: &str) -> (Value, bool) {
    let parsed: Result<Value> = serde_json::from_str(line).context("invalid JSON request");
    let req = match parsed {
        Ok(v) => v,
        Err(e) => {
            return (
                json!({"ok": false, "error": format!("{e:#}"), "gpu_ticket_held": gpu_ticket::held()}),
                false,
            );
        }
    };
    let cmd = req["command"]
        .as_str()
        .or_else(|| req["op"].as_str())
        .unwrap_or("");
    if matches!(cmd, "shutdown" | "quit" | "exit" | "session.shutdown") {
        let _ = session.release_gpu();
        return (
            json!({"ok": true, "shutdown": true, "gpu_ticket_held": gpu_ticket::held()}),
            true,
        );
    }
    let params = req.get("params").unwrap_or(&req);
    match session.dispatch(cmd, params) {
        Ok(v) => (v, false),
        Err(e) => (
            json!({"ok": false, "command": cmd, "error": format!("{e:#}"), "gpu_ticket_held": gpu_ticket::held()}),
            false,
        ),
    }
}

/// Run a resident session reading JSON-line commands on stdin and writing JSON-line replies on stdout.
pub fn serve_stdio(mut session: ResidentSession) -> Result<()> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (reply, stop) = handle_json_line(&mut session, trimmed);
        serde_json::to_writer(&mut stdout, &reply)?;
        writeln!(stdout)?;
        stdout.flush()?;
        if stop {
            break;
        }
    }
    session.release_gpu();
    Ok(())
}

fn write_ready_file_atomic(path: &Path, ready: &Value) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(ready)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Run a resident session listening on a local TCP address (e.g. `127.0.0.1:0` or `127.0.0.1:47201`).
/// Prints `AGF_SESSION_READY {...}` once bound (and writes `ready_file` atomically if configured).
/// While idle — both between connections and during idle keep-alive sockets — continuously polls
/// `poll_idle_and_queue()` so GPU tickets are released after `idle_release_gpu` (default 10 min)
/// and IMMEDIATELY whenever another job enters `gpu_queue_dir`.
pub fn serve_tcp(bind_addr: &str, mut session: ResidentSession) -> Result<()> {
    let listener =
        TcpListener::bind(bind_addr).with_context(|| format!("bind resident session on {bind_addr}"))?;
    let local = listener.local_addr()?;
    listener.set_nonblocking(true)?;
    let ready = json!({
        "addr": local.to_string(),
        "pid": std::process::id(),
        "protocol_version": 2,
        "backend": session.backend_tag(),
        "prebuilt_id": session.config.prebuilt_id,
        "world_path": session.world.as_ref().and_then(|w| w.path.as_ref()).map(|p| p.display().to_string()),
        "shader_hot_enabled": Renderer::shader_hot_enabled(),
        "hold_gpu_ticket": session.config.hold_gpu_ticket,
        "idle_release_gpu_s": session.config.idle_release_gpu.map(|d| d.as_secs()),
        "gpu_queue_dir": session.config.gpu_queue_dir.as_ref().map(|p| p.display().to_string()),
    });
    if let Some(path) = session.config.ready_file.clone() {
        write_ready_file_atomic(&path, &ready)?;
    }
    println!("AGF_SESSION_READY {ready}");
    let _ = std::io::stdout().flush();

    let poll_step = session.config.poll_interval.min(Duration::from_millis(500));
    let mut shutdown = false;
    while !shutdown {
        match listener.accept() {
            Ok((stream, _peer)) => {
                stream.set_nonblocking(false)?;
                stream.set_read_timeout(Some(poll_step))?;
                let mut reader = BufReader::new(stream.try_clone()?);
                let mut writer = stream;
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) => break,
                        Ok(_) => {
                            let trimmed = line.trim();
                            if trimmed.is_empty() {
                                continue;
                            }
                            let (reply, stop) = handle_json_line(&mut session, trimmed);
                            let mut buf = serde_json::to_vec(&reply)?;
                            buf.push(b'\n');
                            writer.write_all(&buf)?;
                            writer.flush()?;
                            if stop {
                                shutdown = true;
                                break;
                            }
                        }
                        Err(e)
                            if matches!(
                                e.kind(),
                                ErrorKind::WouldBlock | ErrorKind::TimedOut
                            ) =>
                        {
                            session.poll_idle_and_queue();
                            if let Some(exit_after) = session.config.idle_exit
                                && session.last_request.elapsed() >= exit_after
                            {
                                shutdown = true;
                                break;
                            }
                        }
                        Err(e) => return Err(e.into()),
                    }
                }
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                session.poll_idle_and_queue();
                if let Some(exit_after) = session.config.idle_exit
                    && session.last_request.elapsed() >= exit_after
                {
                    break;
                }
                std::thread::sleep(poll_step.min(Duration::from_millis(100)));
            }
            Err(e) => return Err(e.into()),
        }
    }
    session.release_gpu();
    if let Some(path) = &session.config.ready_file {
        let _ = std::fs::remove_file(path);
    }
    Ok(())
}

/// Send one JSON command to a running TCP resident session and return its parsed JSON response.
pub fn send_tcp_request(addr: &str, request_json: &str) -> Result<Value> {
    let mut stream = TcpStream::connect(addr)
        .with_context(|| format!("connect to resident session at {addr}"))?;
    let payload = format!("{}\n", request_json.trim());
    stream.write_all(payload.as_bytes())?;
    stream.flush()?;
    let mut reader = BufReader::new(stream);
    let mut reply = String::new();
    reader.read_line(&mut reply)?;
    serde_json::from_str(reply.trim()).context("parse resident session reply")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static GPU_TICKET_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn river_stones_stats_do_not_change_resident_world_digest() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("stone-count.world.json");
        let world = json!({
            "schema": "agf-world/0.1", "id": "stone-count",
            "terrain": {"size_m": 128, "resolution": 65, "seed": 42},
        });
        std::fs::write(&path, serde_json::to_vec(&world)?)?;
        let mut session = ResidentSession::new();
        let loaded = session.dispatch("load_world", &json!({"path": path}))?;
        let before = &loaded["world_digest"];
        assert!(before.as_str().is_some_and(|digest| digest.len() == 64));
        assert_eq!(session.status()["world_digest"], *before);

        // Modify only the report counter, not the scatter geometry hashed by the session.
        session.world.as_mut().unwrap().bundle.stats["scatter"]["river_stones"] = json!(17);
        assert_eq!(session.status()["world_digest"], *before);
        session.world.as_mut().unwrap().bundle.stats["scatter"]["river_stones"] = json!(29);
        assert_eq!(session.status()["world_digest"], *before);
        Ok(())
    }

    #[cfg(unix)]
    fn mock_ticket_cmd(log_path: &Path) -> String {
        format!(
            "echo acquire >> '{l}'; echo ACQUIRED; cat > /dev/null; echo release >> '{l}'",
            l = log_path.display()
        )
    }

    #[cfg(windows)]
    fn mock_ticket_cmd(log_path: &Path) -> String {
        format!(
            "(echo acquire>>\"{l}\") & echo ACQUIRED & more > nul & (echo release>>\"{l}\")",
            l = log_path.display()
        )
    }

    #[test]
    fn resident_reload_keeps_material_edit_for_replacement_mesh() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let world_path = dir.path().join("material-replay.world.json");
        let mut world_json = json!({
            "schema": "agf-world/0.1",
            "id": "resident-material-replay",
            "terrain": {"size_m": 256, "resolution": 65, "seed": 11},
        });
        std::fs::write(&world_path, serde_json::to_vec(&world_json)?)?;

        let mut sess = ResidentSession::new();
        sess.dispatch("load_world", &json!({"path": world_path}))?;
        // Inject a transient mesh; a structural rebuild drops it, but not its material command.
        let fixture = || agf_core::Shape {
            placement: agf_core::Placement {
                mesh: Some(std::sync::Arc::new(agf_core::mesh::Mesh {
                    rig: None,
                    bounds: [[0.0; 3], [1.0; 3]],
                    parts: vec![agf_core::mesh::Part {
                        weather_masks: None,
                        vertices: Vec::new(),
                        indices: Vec::new(),
                        material: agf_core::mesh::Material::default(),
                    }],
                    ..Default::default()
                })),
                ..Default::default()
            },
            min: [0.0; 3],
            max: [1.0; 3],
            color: [1.0; 4],
            object: Some("replay-fixture".into()),
            cell: None,
        };
        let hot = sess.world.as_mut().unwrap();
        let mut shapes = hot.bundle.world.scene.shapes.to_vec();
        let original = fixture();
        let original_mesh = original.placement.mesh.as_ref().unwrap().clone();
        shapes.push(original);
        hot.bundle.world.scene.shapes = shapes.into();
        let edit = sess.dispatch(
            "set",
            &json!({"material": {"object": "replay-fixture", "part": 0, "roughness": 0.25}}),
        )?;
        assert_eq!(edit["materials_updated"], 1);

        world_json["clearings"] = json!([[0.0, 0.0, 5.0]]);
        std::fs::write(&world_path, serde_json::to_vec(&world_json)?)?;
        let rel = sess.dispatch("reload", &json!({"world": true, "shaders": false}))?;
        assert_eq!(rel["ok"], true);
        assert_eq!(rel["world_reload"]["tier"], "terrain_cached");
        let hot = sess.world.as_mut().unwrap();
        assert!(hot.effective_material("replay-fixture", 0).is_none());

        // When the logical target reappears, resolve the retained command against its new mesh.
        let replacement = fixture();
        assert!(!std::sync::Arc::ptr_eq(
            &original_mesh,
            replacement.placement.mesh.as_ref().unwrap(),
        ));
        let mut shapes = hot.bundle.world.scene.shapes.to_vec();
        shapes.push(replacement);
        hot.bundle.world.scene.shapes = shapes.into();
        assert_eq!(
            hot.effective_material("replay-fixture", 0)
                .context("retained material edit on the replacement mesh")?
                .roughness,
            0.25
        );
        Ok(())
    }

    #[test]
    fn resident_session_cpu_lifecycle_and_ticket_release_on_idle() -> Result<()> {
        let _lock = GPU_TICKET_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        gpu_ticket::release();
        let dir = tempfile::tempdir()?;
        let world_path = dir.path().join("tiny.world.json");
        let world_json = json!({
            "schema": "agf-world/0.1",
            "id": "resident-tiny",
            "terrain": {
                "size_m": 256,
                "resolution": 65,
                "seed": 11,
                "base_height_m": 10,
                "noise": [{"kind": "fbm", "frequency_per_km": 3, "amplitude_m": 8, "octaves": 2}],
                "water_level_m": 2
            },
            "scatter": [
                {
                    "id": "pines-a",
                    "source": {"generator": "tree", "params": {"species": "pine"}},
                    "density_per_ha": 15,
                    "region_m": [-90, -90, -10, 90]
                },
                {
                    "id": "pines-b",
                    "source": {"generator": "tree", "params": {"species": "pine"}},
                    "density_per_ha": 15,
                    "region_m": [10, -90, 90, 90]
                }
            ],
            "sky": {"preset": "day", "sun_elevation_deg": 40},
            "cameras": [
                {"name": "cam0", "eye": [0, null, 30], "target": [0, 12, 0], "fov_deg": 50}
            ]
        });
        std::fs::write(&world_path, serde_json::to_vec_pretty(&world_json)?)?;

        let mut sess = ResidentSession::new();
        assert!(!gpu_ticket::held());

        // 1. load_world (CPU-only, never acquires GPU ticket)
        let loaded = sess.dispatch(
            "load_world",
            &json!({"path": world_path.to_str().unwrap()}),
        )?;
        assert_eq!(loaded["ok"], true);
        assert_eq!(loaded["world_id"], "resident-tiny");
        assert_eq!(loaded["gpu_ticket_held"], false);
        assert!(!gpu_ticket::held());

        // 2. set camera -> CameraOnly
        let cam_edit = sess.dispatch(
            "set",
            &json!({"camera": {"name": "cam0", "fov_deg": 42.0}}),
        )?;
        assert_eq!(cam_edit["ok"], true);
        assert_eq!(cam_edit["tier"], "camera_only");
        assert_eq!(cam_edit["gpu_ticket_held"], false);

        // 3. set sky -> UniformOnly
        let sky_edit = sess.dispatch(
            "set",
            &json!({"path": "sky.sun_elevation_deg", "value": 24.0}),
        )?;
        assert_eq!(sky_edit["ok"], true);
        assert_eq!(sky_edit["tier"], "uniform_only");

        // 4. set single scatter rule -> ScatterLayer, reuses unchanged rule
        let sc_edit = sess.dispatch(
            "set",
            &json!({"path": "scatter.pines-b.density_per_ha", "value": 30.0}),
        )?;
        assert_eq!(sc_edit["ok"], true);
        assert_eq!(sc_edit["tier"], "scatter_layer");
        assert_eq!(sc_edit["reused_scatter_rules"], json!(["pines-a"]));
        assert_eq!(sc_edit["rebuilt_scatter_rules"], json!(["pines-b"]));

        // 5. Modify world JSON on disk and call reload -> detects only the changed uniform field
        let mut updated = world_json.clone();
        updated["sky"]["sun_elevation_deg"] = json!(15.0);
        std::fs::write(&world_path, serde_json::to_vec_pretty(&updated)?)?;
        let rel = sess.dispatch("reload", &json!({"world": true, "shaders": true, "force_shaders": true}))?;
        assert_eq!(rel["ok"], true);
        assert_eq!(rel["shader_reload"]["ok"], true);
        assert_eq!(rel["gpu_ticket_held"], false);
        assert!(!gpu_ticket::held());

        // 6. Status & release_gpu
        let st = sess.dispatch("status", &json!({}))?;
        assert_eq!(st["world_loaded"], true);
        assert_eq!(st["gpu_ticket_held"], false);
        assert_eq!(st["protocol_version"], 2);

        // 7. JSON-line handler over TCP loopback (no GPU needed)
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?.to_string();
        drop(listener);
        let addr_srv = addr.clone();
        let server = std::thread::spawn(move || serve_tcp(&addr_srv, ResidentSession::new()));
        // Wait briefly for bind.
        let mut pong = None;
        for _ in 0..40 {
            if let Ok(r) = send_tcp_request(&addr, r#"{"command":"ping"}"#) {
                pong = Some(r);
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(pong.unwrap()["pong"], true);
        let bye = send_tcp_request(&addr, r#"{"command":"shutdown"}"#)?;
        assert_eq!(bye["shutdown"], true);
        server.join().unwrap()?;
        Ok(())
    }

    #[test]
    fn resident_session_carries_backend_tag_and_rejects_cross_backend_requests() -> Result<()> {
        let mut dx12 = ResidentSession::new().with_backend(Some("dx12".into()));
        let mut vk = ResidentSession::new().with_backend(Some("vulkan".into()));

        assert_eq!(dx12.dispatch("ping", &json!({}))?["backend"], "dx12");
        assert_eq!(dx12.dispatch("status", &json!({}))?["backend"], "dx12");
        assert_eq!(vk.dispatch("ping", &json!({}))?["backend"], "vulkan");
        let status = vk.dispatch("status", &json!({}))?;
        assert_eq!(status["backend"], "vulkan");
        assert_eq!(status["protocol_version"], 2);
        assert_eq!(status["session_key"]["prebuilt_id"], status["prebuilt_id"]);

        let err = dx12
            .dispatch("load_world", &json!({"path": "missing.world.json", "backend": "vulkan"}))
            .unwrap_err()
            .to_string();
        assert!(err.contains("backend mismatch"), "{err}");

        let err = vk
            .dispatch("scene_gate", &json!({"backend": "dx12"}))
            .unwrap_err()
            .to_string();
        assert!(err.contains("backend mismatch"), "{err}");

        let err = vk
            .dispatch("capture", &json!({"out": "x.png", "backend": "dx12"}))
            .unwrap_err()
            .to_string();
        assert!(err.contains("backend mismatch"), "{err}");
        Ok(())
    }

    #[test]
    fn foliage_coverage_resident_rejects_probe_before_loading_world() {
        let mut session = ResidentSession::new();
        for params in [
            json!({"args": ["--probe-foliage-coverage", "--profile-frames", "0"]}),
            json!({"probe_foliage_coverage": true}),
        ] {
            let err = session.scene_gate(&params).unwrap_err();
            assert!(err.to_string().contains("offline-only"), "{err:#}");
        }
    }

    #[test]
    #[ignore = "requires a real GPU"]
    fn foliage_coverage_resident_rebuilds_a_b_a() -> Result<()> {
        let opts = |enabled: bool| -> Result<_> {
            Ok(build_scene_gate_args(&json!({"stable_foliage": enabled}))?.foliage)
        };
        let mut session = ResidentSession::new();
        let (_guard, _) = session.begin_gpu_work()?;
        let mut epochs = Vec::new();
        for enabled in [false, true, false] {
            let options = opts(enabled)?;
            let renderer = session.ensure_renderer([64, 64], 4, options)?;
            assert_eq!(renderer.foliage_options(), options);
            renderer.gpu.check()?;
            let epoch = renderer.device_epoch;
            assert_eq!(session.ensure_renderer([64, 64], 4, options)?.device_epoch, epoch);
            epochs.push(epoch);
        }
        assert!(epochs.windows(2).all(|pair| pair[0] < pair[1]), "{epochs:?}");
        Ok(())
    }

    #[test]
    #[ignore = "requires real GPU capture at 1x and 4x MSAA"]
    fn foliage_coverage_resident_roundtrip_matches_cold_off() -> Result<()> {
        foliage_coverage_resident_roundtrip(true)
    }

    #[test]
    #[ignore = "requires real GPU capture at 1x and 4x MSAA"]
    fn foliage_coverage_resident_roundtrip_mips_only_reuploads_atlas() -> Result<()> {
        foliage_coverage_resident_roundtrip(false)
    }

    fn foliage_coverage_resident_roundtrip(stable: bool) -> Result<()> {
        use agf_assets::{
            impostor::{ImpostorSettings, bake, impostor_mesh},
            tree_gen::leaf_card,
            tree_growth::{GrowthMaterials, TreeParams, build},
        };
        use std::sync::Arc;

        let _lock = GPU_TICKET_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir()?;
        let mats = GrowthMaterials {
            bark: agf_core::mesh::Material::default(),
            bark_tile_m: 1.0,
            card: Arc::new(leaf_card(None, 64, 14, 3, [70, 120, 40])),
            card_normal: None,
        };
        let tree = Arc::new(build(&TreeParams::preset("oak").unwrap(), 7, 0, &mats).mesh);
        let atlas = bake(
            &tree,
            &ImpostorSettings {
                frames: 4,
                frame_px: 32,
            },
        );
        let impostor = Arc::new(impostor_mesh(&atlas, tree.bounds)?);
        let albedo = &impostor.parts[0].material;
        let [min, max] = tree.bounds;
        let h = max[1] - min[1];
        let distance = h * 2.5;
        let center = (min[1] + max[1]) * 0.5 + 40.0;
        let world_path = dir.path().join("foliage.world.json");
        std::fs::write(
            &world_path,
            serde_json::to_vec(&json!({
                "schema": "agf-world/0.1",
                "id": "resident-foliage-roundtrip",
                "terrain": {"size_m": 256, "resolution": 65, "seed": 11},
                "cameras": [{
                    "name": "foliage", "fov_deg": 30,
                    "eye": [distance * 0.3, center + distance * 0.15, distance],
                    "target": [0.0, center, 0.0],
                }],
            }))?,
        )?;
        let shape = |mesh| agf_core::Shape {
            placement: agf_core::Placement {
                mesh: Some(mesh),
                model: glam::Mat4::from_translation(Vec3::new(0.0, 40.0, 0.0)),
                ..Default::default()
            },
            min,
            max,
            color: [1.0, 1.0, 1.0, 0.5],
            object: None,
            cell: None,
        };
        let new_session = || -> Result<ResidentSession> {
            let mut session = ResidentSession::new();
            session.dispatch("load_world", &json!({"path": world_path}))?;
            session.world.as_mut().unwrap().bundle.world.scene.shapes =
                vec![shape(Arc::clone(&tree)), shape(Arc::clone(&impostor))].into();
            Ok(session)
        };

        for samples in [1, 4] {
            let capture =
                |session: &mut ResidentSession, tag: &str, enabled: bool| -> Result<Vec<u8>> {
                    let path = dir.path().join(format!("{samples}x-{tag}.png"));
                    let reply = session.dispatch("capture", &json!({
                    "out": path, "camera": "foliage", "size": [128, 128], "samples": samples,
                    "time_s": 4.0, "temporal": "off", "gi": false, "auto_exposure": false,
                    "warmup": 0, "grade": false, "check_shaders": false,
                    "stable_foliage": enabled && stable, "foliage_coverage_mips": enabled,
                })).with_context(|| format!("{samples}x {tag}"))?;
                    let renderer = session
                        .renderer
                        .as_ref()
                        .context("capture lost its renderer")?;
                    assert_eq!(renderer.sample_count(), samples);
                    assert_eq!(
                        renderer.foliage_options(),
                        agf_render::FoliageOptions {
                            stable_foliage: enabled && stable,
                            coverage_mips: enabled,
                        }
                    );
                    eprintln!("{samples}x {tag} RGBA SHA-256 {}", reply["pixel_sha256"]);
                    let rgba = image::open(path)?.into_rgba8();
                    assert_eq!(rgba.dimensions(), (128, 128));
                    Ok(rgba.into_raw())
                };
            let texture = |session: &ResidentSession| -> Result<(u64, wgpu::Texture)> {
                let r = session.renderer.as_ref().context("no resident renderer")?;
                let texture = r
                    .resident_albedo_texture(albedo)
                    .cloned()
                    .context("impostor albedo must have been uploaded by capture")?;
                // wgpu-core texture IDs are local to an instance; include the device epoch.
                Ok((r.device_epoch, texture))
            };
            let mut resident = new_session()?;
            let first = capture(&mut resident, "first-off", false)?;
            // Keep old handles alive so comparisons cannot confuse a new allocation with reuse.
            let legacy = (!stable).then(|| texture(&resident)).transpose()?;
            capture(&mut resident, "on", true)?;
            let coverage = if let Some(old) = &legacy {
                let new = texture(&resident)?;
                assert_ne!(
                    old, &new,
                    "{samples}x reused legacy atlas after enabling coverage mips"
                );
                // 4 x 32 px tiles: legacy goes to 1x1; coverage stops at one texel per tile.
                assert_eq!(
                    (old.1.mip_level_count(), new.1.mip_level_count()),
                    (8, 6),
                    "{samples}x"
                );
                capture(&mut resident, "still-on", true)?;
                assert_eq!(
                    texture(&resident)?,
                    new,
                    "{samples}x unchanged options re-uploaded the atlas"
                );
                Some(new)
            } else {
                None
            };
            let last = capture(&mut resident, "last-off", false)?;
            if let (Some(old), Some(coverage)) = (legacy, coverage) {
                let restored = texture(&resident)?;
                assert_ne!(
                    restored, coverage,
                    "{samples}x reused coverage atlas after disabling coverage mips"
                );
                assert_ne!(
                    restored, old,
                    "{samples}x reused the pre-toggle GPU allocation"
                );
                assert_eq!(restored.1.mip_level_count(), 8, "{samples}x");
                eprintln!(
                    "{samples}x atlas levels: 8 -> 6 (same handle on repeat) -> 8; new allocations on both switches"
                );
            }
            drop(resident);

            // This session loads the fixture independently and starts without a Renderer.
            let mut cold = new_session()?;
            assert!(cold.renderer.is_none());
            let cold_off = capture(&mut cold, "cold-off", false)?;
            assert!(
                last == cold_off,
                "{samples}x final resident OFF did not match cold OFF byte for byte"
            );
            assert!(
                first == cold_off,
                "{samples}x initial resident OFF did not match cold OFF"
            );
            cold.world.as_mut().unwrap().bundle.world.scene.shapes = Vec::new().into();
            let background = capture(&mut cold, "no-foliage", false)?;
            assert!(
                cold_off != background,
                "{samples}x foliage fixture was not visible"
            );
        }
        Ok(())
    }

    #[test]
    fn resident_session_yields_immediately_on_gpu_queue_waiter_and_idle_timeout() -> Result<()> {
        let _lock = GPU_TICKET_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir()?;
        let qdir = dir.path().join("gpu.lock.queue");
        std::fs::create_dir_all(&qdir)?;
        let sig_file = dir.path().join("yield.signal");
        let tok_file = dir.path().join("gpu-lane.token");
        let ticket_log = dir.path().join("ticket.log");
        let ticket_cmd = mock_ticket_cmd(&ticket_log);

        let cfg = ResidentConfig {
            prebuilt_id: "test-prebuilt:default".into(),
            hold_gpu_ticket: true,
            idle_release_gpu: Some(Duration::from_secs(600)),
            gpu_queue_dir: Some(qdir.clone()),
            gpu_job_id: Some("job-self-001".into()),
            yield_signal_file: Some(sig_file.clone()),
            gpu_token_file: Some(tok_file.clone()),
            poll_interval: Duration::from_millis(100),
            idle_exit: None,
            ready_file: None,
        };
        let mut sess = ResidentSession::with_config(cfg);

        // Clean start.
        gpu_ticket::release();
        assert!(!gpu_ticket::held());

        // Acquire mock GPU ticket as if warm-hold session finished a capture.
        gpu_ticket::acquire_with(&ticket_cmd)?;
        sess.last_gpu_use = Some(Instant::now());
        assert!(gpu_ticket::held());

        // Own job file in gpu_queue_dir and dotfiles/.tmp must NOT trigger a yield.
        std::fs::write(qdir.join("p0-20261126000000000-job-self-001"), b"self")?;
        std::fs::write(qdir.join(".hidden"), b"ignore")?;
        std::fs::write(qdir.join("other.tmp"), b"ignore")?;
        std::fs::write(&tok_file, "none\n")?;
        assert!(sess.poll_idle_and_queue().is_none());
        assert!(gpu_ticket::held());

        // Another job enters gpu_queue_dir -> MUST yield immediately (do NOT wait 10 min)!
        let t_wait = Instant::now();
        let foreign = qdir.join("p0-20261126000001000-job-other-999~E5000");
        std::fs::write(&foreign, b"waiter")?;
        let ev = sess
            .poll_idle_and_queue()
            .expect("foreign waiter must trigger immediate yield");
        assert!(t_wait.elapsed() < Duration::from_secs(5));
        assert_eq!(ev.reason, "gpu_queue_waiter");
        assert_eq!(ev.waiters, vec!["p0-20261126000001000-job-other-999~E5000"]);
        assert!(ev.had_ticket);
        assert!(!gpu_ticket::held(), "GPU ticket must be released immediately");
        assert_eq!(sess.yield_count, 1);
        std::fs::remove_file(&foreign)?;

        // Reacquire ticket -> test yield_signal_file immediate yield.
        gpu_ticket::acquire_with(&ticket_cmd)?;
        sess.last_gpu_use = Some(Instant::now());
        std::fs::write(&sig_file, b"yield")?;
        let ev2 = sess.poll_idle_and_queue().expect("yield signal must fire");
        assert_eq!(ev2.reason, "yield_signal");
        assert!(!gpu_ticket::held());
        std::fs::remove_file(&sig_file)?;

        // Reacquire ticket -> test external gpu_token_file immediate yield.
        gpu_ticket::acquire_with(&ticket_cmd)?;
        sess.last_gpu_use = Some(Instant::now());
        std::fs::write(&tok_file, "socialsim-train\n")?;
        let ev3 = sess.poll_idle_and_queue().expect("gpu token must fire");
        assert_eq!(ev3.reason, "gpu_token");
        assert!(!gpu_ticket::held());
        std::fs::write(&tok_file, "none\n")?;

        // Reacquire ticket -> test idle_release_gpu timeout (short 120 ms window).
        sess.config.idle_release_gpu = Some(Duration::from_millis(120));
        gpu_ticket::acquire_with(&ticket_cmd)?;
        sess.last_gpu_use = Some(Instant::now());
        assert!(sess.poll_idle_and_queue().is_none());
        std::thread::sleep(Duration::from_millis(180));
        let ev4 = sess
            .poll_idle_and_queue()
            .expect("idle timeout must release ticket");
        assert_eq!(ev4.reason, "idle_timeout");
        assert!(!gpu_ticket::held());

        // Verify prebuilt_id mismatch is rejected on scene_gate.
        let err = sess
            .dispatch(
                "scene_gate",
                &json!({"prebuilt_id": "wrong-prebuilt:default", "args": []}),
            )
            .unwrap_err();
        assert!(err.to_string().contains("prebuilt_id mismatch"), "{err:#}");

        Ok(())
    }

    #[test]
    fn tcp_server_yields_gpu_even_with_open_idle_client_connection() -> Result<()> {
        let _lock = GPU_TICKET_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir()?;
        let qdir = dir.path().join("gpu.lock.queue");
        std::fs::create_dir_all(&qdir)?;
        let ready_file = dir.path().join("ready.json");
        let ticket_log = dir.path().join("tcp_ticket.log");
        let ticket_cmd = mock_ticket_cmd(&ticket_log);

        gpu_ticket::release();
        gpu_ticket::acquire_with(&ticket_cmd)?;
        assert!(gpu_ticket::held());

        let cfg = ResidentConfig {
            prebuilt_id: "tcp-test:default".into(),
            hold_gpu_ticket: true,
            idle_release_gpu: Some(Duration::from_secs(600)),
            gpu_queue_dir: Some(qdir.clone()),
            gpu_job_id: Some("job-tcp-self".into()),
            yield_signal_file: None,
            gpu_token_file: None,
            poll_interval: Duration::from_millis(80),
            idle_exit: None,
            ready_file: Some(ready_file.clone()),
        };
        let mut sess = ResidentSession::with_config(cfg);
        sess.last_gpu_use = Some(Instant::now());

        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?.to_string();
        drop(listener);
        let addr_srv = addr.clone();
        let server = std::thread::spawn(move || serve_tcp(&addr_srv, sess));

        // Wait for ready_file to appear.
        for _ in 0..50 {
            if ready_file.is_file() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(ready_file.is_file(), "ready_file must be written on bind");
        let ready: Value = serde_json::from_slice(&std::fs::read(&ready_file)?)?;
        assert_eq!(ready["backend"], agf_render::planned_backend_tag());
        assert_eq!(ready["protocol_version"], 2);

        // Open a persistent keep-alive client socket and keep it idle.
        let mut stream = TcpStream::connect(&addr)?;
        stream.write_all(b"{\"command\":\"status\"}\n")?;
        stream.flush()?;
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let st1: Value = serde_json::from_str(line.trim())?;
        assert_eq!(st1["gpu_ticket_held"], true);

        // While the keep-alive socket stays open and silent, another job queues for the GPU.
        let t0 = Instant::now();
        let waiter = qdir.join("p0-20261126000002000-other-gpu-job~E6000");
        std::fs::write(&waiter, b"waiting")?;

        // Wait up to 3 s for the server to yield automatically without any client command.
        let mut yielded_in = None;
        for _ in 0..60 {
            if !gpu_ticket::held() {
                yielded_in = Some(t0.elapsed());
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let elapsed = yielded_in.expect("server must yield GPU ticket while keep-alive client is idle");
        assert!(
            elapsed < Duration::from_secs(3),
            "yield took {elapsed:?} (budget <30 s, expected <1 s)"
        );

        // Confirm status over the same persistent socket reflects the yield.
        stream.write_all(b"{\"command\":\"status\"}\n")?;
        stream.flush()?;
        line.clear();
        reader.read_line(&mut line)?;
        let st2: Value = serde_json::from_str(line.trim())?;
        assert_eq!(st2["gpu_ticket_held"], false);
        assert_eq!(st2["yield_count"], 1);
        assert_eq!(st2["last_yield_reason"], "gpu_queue_waiter");

        // Shutdown cleanly.
        stream.write_all(b"{\"command\":\"shutdown\"}\n")?;
        stream.flush()?;
        line.clear();
        reader.read_line(&mut line)?;
        let bye: Value = serde_json::from_str(line.trim())?;
        assert_eq!(bye["shutdown"], true);
        server.join().unwrap()?;
        assert!(!ready_file.exists(), "ready_file must be removed on clean shutdown");
        Ok(())
    }
}
