//! `agf play [<world.json | play.json>]`: the playable flagship demo (ADR-028). The player drives
//! the hero with a local demo authority (client-side controller through the same input path as
//! replays and tests); the dragon loops its routine in world time on its own.
//!
//! ```text
//! agf play [PLAY_OR_WORLD] [--quality NAME] [--render-scale S] [--size WxH] [--no-vsync]
//!          [--record FILE] [--bench NAME|FILE] [--soak MINUTES] [--out FILE]
//!          [--capture-dir DIR] [--capture-every N] [--profile-every N] [--inspect]
//!          [--ticks N] [--script FILE.luau]... [--script-seed SEED]
//!          [--master-volume V]
//! ```
//! In `--inspect` mode, `--capture-dir DIR` writes one offscreen `final.jpg`; without
//! that option inspect is CPU-only. `--capture-every` applies only to window benchmarks.
pub mod app;
pub mod audio_hook;
pub mod bench;
pub mod camera_baseline;
#[cfg(feature = "script")]
mod camera_director;
pub mod collision_build;
pub mod config;
pub mod headless;
pub mod session_log;
#[cfg(feature = "script")]
pub mod script_bridge;
pub mod session;

use anyhow::{Context, Result, bail};
use config::PlayConfig;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Options {
    pub cfg: PlayConfig,
    pub play_dir: PathBuf,
    /// World file overriding the play file's.
    pub world: Option<PathBuf>,
    pub quality: Option<String>,
    pub render_scale: Option<f32>,
    pub size: Option<[u32; 2]>,
    pub vsync: Option<bool>,
    pub record: Option<PathBuf>,
    pub bench_mode: Option<bench::BenchMode>,
    pub out: Option<PathBuf>,
    pub capture_dir: Option<PathBuf>,
    pub capture_every: u64,
    pub profile_every: u64,
    pub inspect: bool,
    /// Headless simulation ticks to step in `--inspect` mode (0 = initial frame only).
    pub inspect_ticks: u64,
    /// Luau script files loaded into `rge-script::ScriptHost` (`--features script`).
    pub scripts: Vec<PathBuf>,
    /// Deterministic RNG seed for `ScriptHost` (default 42).
    pub script_seed: u64,
    /// Master volume 0..1 handed to the audio hook (A-1 plugs the runtime in).
    pub master_volume: f32,
    /// Per-frame CSV written on exit (default: temp dir).
    pub frame_log: Option<PathBuf>,
    /// Show a replay in the window (attract mode, any input takes over) instead of offscreen.
    pub window_replay: bool,
    /// Raw command line, for the session log.
    pub args: Vec<String>,
    /// `--spawn X,Z` overrides the play file's spawn; `--probe-spawns "X,Z;X,Z"` (inspect)
    /// reports walkability and tree cover at candidate points.
    pub spawn: Option<[f32; 2]>,
    pub probe_spawns: Vec<[f32; 2]>,
}
impl Options {
    pub fn quality_name(&self) -> String {
        self.quality.clone().unwrap_or_else(|| self.cfg.quality.default.clone())
    }
}

/// The default play file (castle demo), from the source checkout.
pub fn default_play_file() -> PathBuf {
    agf_assets::tools_root().join("examples/play/castle-demo.play.json")
}

pub fn parse(args: &[String]) -> Result<Options> {
    let mut target: Option<PathBuf> = None;
    let mut o = Options {
        cfg: serde_json::from_value(serde_json::json!({"schema": config::PLAY_SCHEMA, "world": "", "input_map": "", "hero": {"actor": "", "spawn": [0, 0]}}))?,
        play_dir: PathBuf::new(),
        world: None,
        quality: None,
        render_scale: None,
        size: None,
        vsync: None,
        record: None,
        bench_mode: None,
        out: None,
        capture_dir: None,
        capture_every: 0,
        profile_every: 120,
        inspect: false,
        inspect_ticks: 0,
        scripts: Vec::new(),
        script_seed: 42,
        master_volume: 1.0,
        frame_log: None,
        window_replay: false,
        args: args.to_vec(),
        spawn: None,
        probe_spawns: Vec::new(),
    };
    let (mut bench, mut soak_min) = (None::<String>, None::<f32>);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut next = || it.next().cloned().with_context(|| format!("{a} needs a value"));
        match a.as_str() {
            "--quality" => o.quality = Some(next()?),
            "--render-scale" => {
                let v: f32 = next()?.parse()?;
                o.render_scale = Some(if v > 1.0 { v / 100.0 } else { v });
            }
            "--size" => {
                let v = next()?;
                let (w, h) = v.split_once('x').context("--size WxH")?;
                o.size = Some([w.parse()?, h.parse()?]);
            }
            "--no-vsync" => o.vsync = Some(false),
            "--vsync" => o.vsync = Some(true),
            "--record" => o.record = Some(PathBuf::from(next()?)),
            "--bench" | "--replay" => bench = Some(next()?),
            "--window-replay" => {
                o.window_replay = true;
                bench = Some(next()?);
            }
            "--frame-log" => o.frame_log = Some(PathBuf::from(next()?)),
            "--soak" => soak_min = Some(next()?.parse()?),
            "--out" => o.out = Some(PathBuf::from(next()?)),
            "--capture-dir" => o.capture_dir = Some(PathBuf::from(next()?)),
            "--capture-every" => o.capture_every = next()?.parse()?,
            "--profile-every" => o.profile_every = next()?.parse()?,
            "--inspect" => o.inspect = true,
            "--spawn" => {
                let v = next()?;
                let (x, z) = v.split_once(',').context("--spawn X,Z")?;
                o.spawn = Some([x.trim().parse()?, z.trim().parse()?]);
            }
            "--probe-spawns" => {
                for p in next()?.split(';').filter(|p| !p.trim().is_empty()) {
                    let (x, z) = p.split_once(',').context("--probe-spawns X,Z;X,Z")?;
                    o.probe_spawns.push([x.trim().parse()?, z.trim().parse()?]);
                }
            }
            "--ticks" => o.inspect_ticks = next()?.parse()?,
            "--script" => o.scripts.push(PathBuf::from(next()?)),
            "--script-seed" => o.script_seed = next()?.parse()?,
            "--master-volume" => o.master_volume = next()?.parse::<f32>()?.clamp(0.0, 1.0),
            s if !s.starts_with("--") && target.is_none() => target = Some(PathBuf::from(s)),
            other => bail!("unknown play argument `{other}`"),
        }
    }
    #[cfg(not(feature = "script"))]
    if !o.scripts.is_empty() {
        bail!("--script requires building with `--features script` (rge-script)");
    }
    // A play file, or a world file played with the default play file's settings.
    let target = target.unwrap_or_else(default_play_file);
    let is_play = std::fs::read(&target)
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .is_some_and(|v| v["schema"] == config::PLAY_SCHEMA);
    let play_file = if is_play {
        target.clone()
    } else {
        o.world = Some(target.clone());
        default_play_file()
    };
    let (cfg, dir) = PlayConfig::load(&play_file)?;
    o.cfg = cfg;
    o.play_dir = dir;
    if let Some(sp) = o.spawn {
        o.cfg.hero.spawn = sp;
    }
    if let Some(b) = bench.or_else(|| soak_min.map(|_| "walk".to_string())) {
        let path = match o.cfg.bench_paths.get(&b) {
            Some(rel) => o.play_dir.join(rel),
            None => PathBuf::from(&b),
        };
        let rec: agf_core::play::input::InputRecording =
            serde_json::from_slice(&std::fs::read(&path).with_context(|| format!("bench path {}", path.display()))?)?;
        rec.validate()?;
        let name = path.file_stem().map_or(b.clone(), |s| s.to_string_lossy().into_owned());
        o.bench_mode = Some(match soak_min {
            Some(m) => bench::BenchMode::Soak { name, rec, seconds: m * 60.0 },
            None => bench::BenchMode::Replay { name, rec },
        });
    }
    Ok(o)
}

/// Headless: build the session and report what the demo would run with. No GPU is used
/// unless `--capture-dir DIR` explicitly requests a single offscreen final frame.
/// When `--ticks N`, `--bench`/`--replay`, or `--script` is given, steps the deterministic CPU
/// simulation (and Luau script bridge when `--features script` is enabled) and includes a full
/// `cpu_summary`.
pub fn inspect(o: &Options) -> Result<serde_json::Value> {
    let mut s = session::Session::load(o.cfg.clone(), &o.play_dir, o.world.as_deref(), &|m| eprintln!("agf play: {m}"))?;
    let viewport = o.size.unwrap_or(o.cfg.window.size);
    s.aspect = viewport[0] as f32 / viewport[1].max(1) as f32;

    #[cfg(feature = "script")]
    let mut bridge = if !o.scripts.is_empty() {
        Some(script_bridge::ScriptBridge::new(&mut s, &o.scripts, o.script_seed)?)
    } else {
        None
    };

    let step_chunk = (s.sim.controller.params.tick_hz / 30.0).round().max(1.0) as u32;
    let rec_opt = o.bench_mode.as_ref().map(|m| match m {
        bench::BenchMode::Replay { rec, .. } | bench::BenchMode::Soak { rec, .. } => rec,
    });
    let total_ticks = if o.inspect_ticks > 0 {
        o.inspect_ticks
    } else if let Some(rec) = rec_opt {
        rec.length_ticks()
    } else {
        0
    };
    let mut remaining = total_ticks;
    while remaining > 0 {
        let n = remaining.min(u64::from(step_chunk)) as u32;
        #[cfg(feature = "script")]
        if let Some(sb) = &mut bridge {
            sb.advance_fixed(&mut s, n, rec_opt);
            let dt = n as f32 * s.tick_s();
            sb.step(&mut s, dt, [0.0, 0.0], viewport, false)?;
            remaining -= u64::from(n);
            continue;
        }
        if let Some(rec) = rec_opt {
            s.advance_replay(n, rec);
        } else {
            s.advance_ticks(n);
        }
        remaining -= u64::from(n);
    }

    let actors: Vec<_> = s.world().actors.iter().map(|a| {
        serde_json::json!({
            "id": a.id,
            "routine": a.routine.is_some(),
            "script": a.script_override().is_some(),
            "motion": a.motion().is_some(),
        })
    }).collect();
    #[cfg(feature = "script")]
    let cpu_summary = script_bridge::cpu_frame_summary(&s, bridge.as_ref());
    #[cfg(not(feature = "script"))]
    let cpu_summary = s.cpu_summary();

    #[allow(unused_mut)]
    let mut report = serde_json::json!({
        "world": s.bundle.desc.id,
        "status": s.status(),
        "diagnostics": s.diagnostics,
        "collision": s.collision_report,
        "actors": actors,
        "cameras": s.cameras.iter().map(|c| c.name).collect::<Vec<_>>(),
        "quality": s.cfg.quality_order(),
        "cpu_summary": cpu_summary,
        // Terrain around the collision region centre every 4 m (rows = z, columns = x), for
        // choosing spawn points and checking water: "~" is under water, "^" steeper than the
        // controller's slope limit, otherwise the height in metres.
        "terrain_grid": terrain_grid(&s),
        "spawn_candidates": o.probe_spawns.iter().map(|p| s.probe_spawn(*p)).collect::<Vec<_>>(),
        "spawn_free_walk_m": s.probe_walk(30.0).iter().map(|(a, d, why)| serde_json::json!([a, d, why])).collect::<Vec<_>>(),
    });
    #[cfg(feature = "script")]
    if let Some(sb) = &bridge {
        report["scripts"] = sb.modules_summary();
    }
    if let Some(dir) = &o.capture_dir {
        report["capture"] = app::capture_final(&mut s, o, viewport, dir)?;
    }
    if let Some(out) = &o.out {
        if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(out, serde_json::to_vec_pretty(&report)?)?;
    }
    Ok(report)
}

fn terrain_grid(s: &session::Session) -> serde_json::Value {
    let [x0, z0, x1, z1] = s.cfg.collision.region;
    let limit = s.cfg.controller.slope_limit_deg;
    let b = &s.bundle;
    let mut rows = serde_json::Map::new();
    let mut z = z0;
    while z <= z1 {
        let mut row = Vec::new();
        let mut x = x0;
        while x <= x1 {
            let h = b.terrain(x, z);
            let dx = (b.terrain(x + 0.5, z) - b.terrain(x - 0.5, z)).abs();
            let dz = (b.terrain(x, z + 0.5) - b.terrain(x, z - 0.5)).abs();
            let slope = dx.hypot(dz).atan().to_degrees();
            row.push(if h < b.water_level - 0.2 { "~".to_string() } else if slope > limit { "^".to_string() } else { format!("{h:.0}") });
            x += 4.0;
        }
        rows.insert(format!("z={z:.0}"), serde_json::Value::String(row.join(" ")));
        z += 4.0;
    }
    serde_json::json!({"x_from": x0, "step_m": 4, "rows": rows})
}

pub fn run(args: &[String]) -> Result<serde_json::Value> {
    let o = parse(args)?;
    if o.inspect {
        return inspect(&o);
    }
    // Scripted playback keeps the window loop unless --inspect selected headless script stepping.
    if o.bench_mode.is_some() && !o.window_replay && o.scripts.is_empty() {
        return headless::run(o);
    }
    let report = app::run(o)?;
    Ok(report.unwrap_or_else(|| serde_json::json!({"kind": "exited", "command": "play", "ok": true})))
}

#[allow(dead_code)]
fn _assert_paths(_: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_script_and_ticks_options() {
        let play = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/play/castle-demo.play.json");
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/scripts/castle_dragon_routine.luau");
        let args = vec![
            play.to_string_lossy().into_owned(),
            "--inspect".into(),
            "--ticks".into(),
            "120".into(),
            "--script".into(),
            script.to_string_lossy().into_owned(),
            "--script-seed".into(),
            "7".into(),
        ];
        let parsed = parse(&args);
        #[cfg(feature = "script")]
        {
            let opts = parsed.expect("parse with script feature");
            assert!(opts.inspect);
            assert_eq!(opts.inspect_ticks, 120);
            assert_eq!(opts.script_seed, 7);
            assert_eq!(opts.scripts.len(), 1);
            assert_eq!(opts.scripts[0], script);
        }
        #[cfg(not(feature = "script"))]
        {
            let err = parsed.expect_err("must reject --script when script feature is disabled");
            assert!(
                err.to_string().contains("--features script"),
                "unexpected error: {err:#}"
            );
        }
    }
}
