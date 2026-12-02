//! Benchmark and soak modes: replay a recorded input path at a fixed simulation step per frame
//! (so the content is identical run to run), log frame times and GPU timings, sample CPU/GPU
//! utilisation, optionally capture a frame strip.
use super::Options;
use super::session::Session;
use agf_core::play::input::{InputRecording, RawInput};
use anyhow::Result;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Clone, Debug)]
pub enum BenchMode {
    /// Play the recording once.
    Replay { name: String, rec: InputRecording },
    /// Loop the recording for `seconds` of wall time.
    Soak { name: String, rec: InputRecording, seconds: f32 },
}

pub struct Bench {
    mode: BenchMode,
    out: PathBuf,
    /// Ticks per rendered frame (fixed: content does not depend on the frame rate).
    ticks_per_frame: u32,
    rec_start: u64,
    loops: u32,
    started: Option<Instant>,
    last_frame: Option<Instant>,
    frame_ms: Vec<f64>,
    encode_ms: Vec<f64>,
    /// Frames right after a blocking readback (excluded from the frame-time stats).
    skipped: usize,
    passes: BTreeMap<String, Vec<f64>>,
    gpu_frame_ms: Vec<f64>,
    profile_every: u64,
    capture_every: u64,
    capture_dir: Option<PathBuf>,
    captures: Vec<String>,
    /// Camera of each capture (mode, eye, target, vertical fov), to re-render it offline.
    capture_cameras: Vec<Value>,
    frame: u64,
    util: Arc<Mutex<Vec<Value>>>,
    stop: Arc<AtomicBool>,
    loaded: Value,
    states: Vec<Value>,
    sim_ms: Vec<f64>,
    acc: Acceptance,
}

/// Acceptance measurements over the replay (ADR-028 play checks).
#[derive(Default)]
struct Acceptance {
    travelled_m: f64,
    last_pos: Option<glam::Vec3>,
    /// Ticks with movement input but (almost) no motion while grounded.
    stuck_run: u32,
    stuck_max_ticks: u32,
    stuck_events: u32,
    camera_inside_frames: u32,
    hidden_frames: u32,
    min_eye_to_body_m: f32,
    max_yaw_turn_rad: f32,
    yaw_start: Option<f32>,
    jumped_m: f32,
    ground_y: Option<f32>,
}

fn pct(v: &[f64], p: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    s[((s.len() - 1) as f64 * p).round() as usize]
}
fn stats(v: &[f64]) -> Value {
    if v.is_empty() {
        return Value::Null;
    }
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    json!({"n": v.len(), "mean": mean, "p50": pct(v, 0.5), "p95": pct(v, 0.95), "p99": pct(v, 0.99), "max": pct(v, 1.0)})
}

/// Process CPU % and machine GPU utilisation (ioreg) every 2 s on a helper thread.
fn sample_util(out: Arc<Mutex<Vec<Value>>>, stop: Arc<AtomicBool>) {
    let pid = std::process::id().to_string();
    std::thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            let run = |cmd: &str, args: &[&str]| std::process::Command::new(cmd).args(args).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).to_string());
            let cpu = run("ps", &["-o", "%cpu=", "-p", &pid]).and_then(|s| s.trim().parse::<f64>().ok());
            let gpu = run("ioreg", &["-r", "-d", "1", "-c", "IOAccelerator"]).and_then(|s| {
                s.lines().find_map(|l| l.split("\"Device Utilization %\"=").nth(1).map(|r| r.chars().take_while(|c| c.is_ascii_digit()).collect::<String>())).and_then(|d| d.parse::<f64>().ok())
            });
            let load = run("sysctl", &["-n", "vm.loadavg"]).map(|s| s.trim().to_string());
            out.lock().unwrap_or_else(|e| e.into_inner()).push(json!({"process_cpu_pct": cpu, "gpu_device_util_pct": gpu, "loadavg": load}));
            for _ in 0..20 {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    });
}

impl Bench {
    pub fn new(mode: BenchMode, opts: &Options) -> Result<Self> {
        let out = opts.out.clone().unwrap_or_else(|| PathBuf::from("play-bench.json"));
        Ok(Self {
            mode,
            out,
            ticks_per_frame: 2,
            rec_start: 0,
            loops: 0,
            started: None,
            last_frame: None,
            frame_ms: Vec::new(),
            encode_ms: Vec::new(),
            skipped: 0,
            passes: BTreeMap::new(),
            gpu_frame_ms: Vec::new(),
            profile_every: opts.profile_every,
            capture_every: opts.capture_every,
            capture_dir: opts.capture_dir.clone(),
            captures: Vec::new(),
            capture_cameras: Vec::new(),
            frame: 0,
            util: Arc::new(Mutex::new(Vec::new())),
            stop: Arc::new(AtomicBool::new(false)),
            loaded: Value::Null,
            states: Vec::new(),
            sim_ms: Vec::new(),
            acc: Acceptance { min_eye_to_body_m: f32::INFINITY, ..Default::default() },
        })
    }
    fn rec(&self) -> &InputRecording {
        match &self.mode {
            BenchMode::Replay { rec, .. } | BenchMode::Soak { rec, .. } => rec,
        }
    }
    pub fn label(&self) -> String {
        match &self.mode {
            BenchMode::Replay { name, .. } => format!("基准回放 {name}  帧 {}", self.frame),
            BenchMode::Soak { name, seconds, .. } => {
                format!("浸泡测试 {name}  {:.0}/{seconds:.0} s  循环 {}", self.started.map_or(0.0, |s| s.elapsed().as_secs_f32()), self.loops)
            }
        }
    }
    pub fn loaded(&mut self, s: &Session, warm_ms: f64, r: &mut agf_render::Renderer) {
        let profiler = r.enable_pass_profiler();
        let timer = r.enable_world_timing();
        let tick_hz = s.sim.controller.params.tick_hz;
        self.ticks_per_frame = (tick_hz / 60.0).round().max(1.0) as u32;
        if (self.rec().tick_hz - tick_hz).abs() > 1e-3 {
            eprintln!("agf play: bench recording tick_hz {} differs from controller {tick_hz}", self.rec().tick_hz);
        }
        self.loaded = json!({"warmup_ms": warm_ms, "pass_profiler": profiler, "gpu_frame_timer": timer, "collision": s.collision_report});
        self.rec_start = s.sim.tick;
        sample_util(Arc::clone(&self.util), Arc::clone(&self.stop));
    }
    /// Advance the session by one frame's worth of recorded input.
    pub fn step(&mut self, s: &mut Session) {
        self.step_with_director(s, None);
    }

    pub(super) fn step_with_director(
        &mut self,
        s: &mut Session,
        director: super::session::CameraDirector<'_>,
    ) {
        let len = self.rec().length_ticks();
        if let BenchMode::Soak { .. } = self.mode
            && s.sim.tick - self.rec_start >= len
        {
            // Next loop: release everything and start the path again from the spawn.
            s.push(RawInput::Focus { focused: false });
            self.rec_start = s.sim.tick;
            self.loops += 1;
        }
        // Shift the recording to start at `rec_start`.
        let shifted = InputRecording {
            events: self.rec().events.iter().map(|(t, e)| (t + self.rec_start, e.clone())).collect(),
            ..self.rec().clone()
        };
        s.advance_fixed_with_director(self.ticks_per_frame, Some(&shifted), director);
        if self.frame % 60 == 0 {
            self.states.push(s.status());
        }
        // Acceptance: travel, stuck, camera vs body capsule, camera orbit, jump height.
        let a = &mut self.acc;
        let st = &s.sim.state;
        if let Some(p) = a.last_pos {
            let d = glam::Vec2::new(st.pos.x - p.x, st.pos.z - p.z).length();
            a.travelled_m += d as f64;
            let mv = s.sim.last.move_xy;
            let wants = mv[0].hypot(mv[1]) > 0.5;
            let expected = s.sim.controller.params.walk_speed_m_s * self.ticks_per_frame as f32 * s.tick_s();
            if wants && st.grounded && d < expected * 0.1 {
                a.stuck_run += self.ticks_per_frame;
                if a.stuck_run == self.ticks_per_frame * 15 {
                    a.stuck_events += 1;
                }
                a.stuck_max_ticks = a.stuck_max_ticks.max(a.stuck_run);
            } else {
                a.stuck_run = 0;
            }
        }
        a.last_pos = Some(st.pos);
        if st.grounded {
            a.ground_y = Some(st.pos.y);
        } else if let Some(g) = a.ground_y {
            a.jumped_m = a.jumped_m.max(st.pos.y - g);
        }
        let (eye, _, _) = s.camera();
        let r = s.sim.controller.params.radius_m;
        let h = s.sim.controller.params.height_m;
        let dy = (eye.y - st.pos.y).clamp(0.0, h);
        let closest = glam::Vec3::new(st.pos.x, st.pos.y + dy, st.pos.z);
        let gap = eye.distance(closest) - r;
        if s.mode == super::session::CamMode::Player {
            a.min_eye_to_body_m = a.min_eye_to_body_m.min(gap);
            if gap < 0.0 && !s.hero_hidden {
                a.camera_inside_frames += 1;
            }
            if s.hero_hidden {
                a.hidden_frames += 1;
            }
            let y0 = *a.yaw_start.get_or_insert(s.sim.camera.yaw);
            a.max_yaw_turn_rad = a.max_yaw_turn_rad.max((s.sim.camera.yaw - y0).abs());
        }
    }
    pub fn done(&self) -> bool {
        match &self.mode {
            BenchMode::Replay { rec, .. } => self.frame > 0 && self.frame * self.ticks_per_frame as u64 >= rec.length_ticks(),
            BenchMode::Soak { seconds, .. } => self.started.is_some_and(|t| t.elapsed().as_secs_f32() >= *seconds),
        }
    }
    pub fn frame(&mut self, s: &Session, r: &mut agf_render::Renderer, ticket: wgpu::SubmissionIndex, encode_ms: f64, sim_ms: f64) -> Result<()> {
        let now = Instant::now();
        if self.started.is_none() {
            self.started = Some(now);
        }
        let mut blocked = false;
        if let Some(prev) = self.last_frame {
            let ms = (now - prev).as_secs_f64() * 1000.0;
            if self.skipped > 0 {
                self.skipped -= 1;
            } else {
                self.frame_ms.push(ms);
                self.encode_ms.push(encode_ms);
                self.sim_ms.push(sim_ms);
            }
        }
        self.frame += 1;
        if self.profile_every > 0 && self.frame % self.profile_every == 0 {
            r.gpu.wait(ticket.clone())?;
            for (label, ms) in r.take_pass_profile()? {
                self.passes.entry(label).or_default().push(ms);
            }
            blocked = true;
        }
        if let Ok(t) = r.take_world_timings() {
            self.gpu_frame_ms.extend(t.into_iter().map(|x| x.1));
        }
        if let Some(dir) = &self.capture_dir
            && self.capture_every > 0
            && self.frame % self.capture_every == 0
        {
            std::fs::create_dir_all(dir)?;
            r.gpu.wait(ticket)?;
            let name = format!("frame_{:05}.jpg", self.frame);
            crate::scene_gate::save_jpeg(r, &dir.join(&name))?;
            let (eye, target, fov) = s.camera();
            self.capture_cameras.push(json!({"image": name, "camera": s.mode_label(), "world_t": s.world_t(), "eye": eye.to_array(), "target": target.to_array(), "fov_deg": fov.to_degrees()}));
            self.captures.push(name);
            blocked = true;
        }
        if blocked {
            self.skipped = 1;
        }
        // After a blocking readback restart the interval clock so the stall is not counted.
        self.last_frame = Some(if blocked { Instant::now() } else { now });
        Ok(())
    }
    pub fn report(self, s: &Session, r: &agf_render::Renderer) -> Result<Value> {
        self.stop.store(true, Ordering::Relaxed);
        let info = r.gpu.adapter.get_info();
        let fps = |ms: f64| if ms > 0.0 { 1000.0 / ms } else { 0.0 };
        let p50 = pct(&self.frame_ms, 0.5);
        let p99 = pct(&self.frame_ms, 0.99);
        let (name, kind) = match &self.mode {
            BenchMode::Replay { name, .. } => (name.clone(), "replay"),
            BenchMode::Soak { name, .. } => (name.clone(), "soak"),
        };
        let a = &self.acc;
        let acceptance = json!({
            "travelled_m": a.travelled_m,
            "stuck_events_over_0_25s": a.stuck_events,
            "longest_stuck_ticks": a.stuck_max_ticks,
            "camera_inside_character_frames": a.camera_inside_frames,
            "character_hidden_frames": a.hidden_frames,
            "min_eye_to_body_m": a.min_eye_to_body_m,
            "camera_orbit_turned_deg": a.max_yaw_turn_rad.to_degrees(),
            "max_jump_height_m": a.jumped_m,
            "pass": {"moved": a.travelled_m > 10.0, "no_stuck": a.stuck_events == 0, "camera_never_inside": a.camera_inside_frames == 0},
            "not_run": ["gatehouse stairs: the castle-demo world has no reachable gatehouse until P-9 lands"],
        });
        let hist = |v: &[f64]| {
            let edges = [8.3, 11.1, 16.7, 20.0, 25.0, 33.3, 50.0, 66.7, 100.0, f64::INFINITY];
            let mut counts = vec![0u32; edges.len()];
            for x in v {
                counts[edges.iter().position(|e| x <= e).unwrap()] += 1;
            }
            json!({"le_ms": [8.3, 11.1, 16.7, 20.0, 25.0, 33.3, 50.0, 66.7, 100.0, "inf"], "counts": counts})
        };
        let passes: serde_json::Map<String, Value> = self.passes.iter().map(|(k, v)| (k.clone(), stats(v))).collect();
        let report = json!({
            "schema": "agf-play-bench/0.1",
            "kind": kind,
            "path": name,
            "frames": self.frame,
            "loops": self.loops,
            "wall_s": self.started.map(|t| t.elapsed().as_secs_f64()),
            "size": r.size,
            "samples": r.samples,
            "quality": s.quality_name(),
            "adapter": {"name": info.name, "backend": format!("{:?}", info.backend), "driver": info.driver_info},
            "frame_ms": stats(&self.frame_ms),
            "cpu_encode_ms": stats(&self.encode_ms),
            "cpu_sim_present_ms": stats(&self.sim_ms),
            "frame_ms_histogram": hist(&self.frame_ms),
            "acceptance": acceptance,
            "release_build": !cfg!(debug_assertions),
            "fps_at_p50": fps(p50),
            "fps_at_p99": fps(p99),
            "gate": {"target_fps": 60, "floor_fps": 30, "p50_meets_target": p50 <= 1000.0 / 60.0 + 0.5, "p99_under_33ms": p99 < 33.3},
            "gpu_frame_ms_world_timer": stats(&self.gpu_frame_ms.iter().copied().filter(|v| *v > 0.0).collect::<Vec<_>>()),
            "gpu_frame_note": "gpu_passes_ms.frame_span is the GPU span of every --profile-every-th frame (blocking read, excluded from frame_ms); Apple tile GPUs overlap passes, so per-pass numbers are not additive (docs/08).",
            "gpu_passes_ms": passes,
            "utilisation_samples": *self.util.lock().unwrap_or_else(|e| e.into_inner()),
            "load": self.loaded,
            "final_state": s.status(),
            "state_trace": self.states,
            "captures": self.captures,
            "capture_cameras": self.capture_cameras,
            "limitations": ["machine shared with other jobs unless a quiet window was arranged; see utilisation_samples.loadavg", "vsync on unless --no-vsync"],
        });
        if let Some(dir) = self.out.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&self.out, serde_json::to_vec_pretty(&report)?)?;
        eprintln!("agf play: bench report {}", self.out.display());
        Ok(report)
    }
}
