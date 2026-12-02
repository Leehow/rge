//! `agf capture`: render a world file's keyframed camera path (`camera_paths[]`) to numbered
//! frames at a fixed frame rate, then encode an MP4 with a locally installed `ffmpeg` when one
//! is on `PATH` (nothing is installed or downloaded). Same renderer, world build and post chain
//! as `agf scene-gate`; the temporal stage and cloud accumulation carry history from frame to
//! frame (no reset inside a path), so the sequence shows the real temporal behaviour.
use crate::scene_gate::{GateCamera, apply_world, save_jpeg};
use agf_core::Mode;
use agf_render::{Grade, Graphics, Lut3d, Renderer, Temporal, TemporalBackend};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};

struct Args {
    world: PathBuf,
    path: String,
    /// Shoot from a world camera (fixed, or following an actor with its `rig`) instead of a path.
    camera: Option<String>,
    out: PathBuf,
    size: [u32; 2],
    frames: Option<usize>,
    fps: f32,
    warmup: usize,
    time_s: f32,
    samples: u32,
    temporal: Option<String>,
    mp4: bool,
    /// Optional season override (`spring` | `summer` | `autumn` | `winter`) for real-time capture.
    season: Option<agf_core::season::Season>,
    /// Optional full 4-season time-lapse cycle length in seconds (overrides `season_fx.cycle_length_s`).
    season_cycle_s: Option<f32>,
    /// Several segments from one process (`--segment NAME=CAMERA@START_S`, repeatable): the
    /// world is built and the renderer created once; each segment writes to `<out>/<NAME>/`.
    segments: Vec<(String, String, f32)>,
}

fn parse(args: &[String]) -> Result<Args> {
    let mut a = Args {
        world: PathBuf::new(),
        path: String::new(),
        camera: None,
        out: PathBuf::from("docs/research/renders/latest-capture"),
        size: [1920, 1080],
        frames: None,
        fps: 30.0,
        warmup: 32,
        time_s: 4.0,
        samples: 4,
        temporal: None,
        mp4: true,
        season: None,
        season_cycle_s: None,
        segments: Vec::new(),
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut next = || {
            it.next()
                .cloned()
                .with_context(|| format!("{arg} needs a value"))
        };
        match arg.as_str() {
            "--world" => a.world = PathBuf::from(next()?),
            "--path" => a.path = next()?,
            "--camera" => a.camera = Some(next()?),
            "--out" => a.out = PathBuf::from(next()?),
            "--size" => {
                let v = next()?;
                let (w, h) = v.split_once('x').context("--size WxH")?;
                a.size = [w.parse()?, h.parse()?];
            }
            "--frames" => a.frames = Some(next()?.parse()?),
            "--fps" => a.fps = next()?.parse()?,
            "--warmup" => a.warmup = next()?.parse()?,
            "--time-s" => a.time_s = next()?.parse()?,
            "--samples" => a.samples = next()?.parse()?,
            "--temporal" => a.temporal = Some(next()?),
            "--season" => {
                let raw = next()?;
                a.season = Some(
                    agf_core::season::Season::parse(&raw)
                        .with_context(|| format!("--season spring|summer|autumn|winter, got `{raw}`"))?,
                );
            }
            "--season-cycle" => {
                let raw = next()?;
                let secs: f32 = raw
                    .parse()
                    .with_context(|| format!("--season-cycle requires finite seconds >= 0, got `{raw}`"))?;
                if !secs.is_finite() || secs < 0.0 {
                    bail!("--season-cycle must be finite and >= 0");
                }
                a.season_cycle_s = Some(secs);
            }
            "--mp4" => {
                a.mp4 = match next()?.as_str() {
                    "on" => true,
                    "off" => false,
                    o => bail!("--mp4 on|off, got `{o}`"),
                }
            }
            "--segment" => {
                let v = next()?;
                let (name, rest) = v.split_once('=').context("--segment NAME=CAMERA@START_S")?;
                let (cam, t) = rest.split_once('@').context("--segment NAME=CAMERA@START_S")?;
                if name.trim().is_empty() || cam.trim().is_empty() {
                    bail!("--segment NAME=CAMERA@START_S: empty name or camera in `{v}`");
                }
                let start_s: f32 = t
                    .parse()
                    .with_context(|| format!("--segment NAME=CAMERA@START_S: invalid start time `{t}` in `{v}`"))?;
                if !start_s.is_finite() {
                    bail!("--segment NAME=CAMERA@START_S: start time must be finite in `{v}`");
                }
                a.segments.push((name.to_string(), cam.to_string(), start_s));
            }
            other => bail!("unknown capture argument `{other}`"),
        }
    }
    if a.world.as_os_str().is_empty() || (a.segments.is_empty() && a.path.is_empty() == a.camera.is_none()) {
        bail!(
            "usage: agf capture --world FILE (--path NAME | --camera NAME | --segment NAME=CAMERA@START_S ...) [--frames N] [--fps 30] [--out DIR] [--size WxH] [--warmup N] [--mp4 on|off]"
        );
    }
    if !(a.fps > 0.0 && a.fps.is_finite()) {
        bail!("--fps must be positive");
    }
    if a.size[0] == 0 || a.size[1] == 0 {
        bail!("--size dimensions must be non-zero");
    }
    Ok(a)
}

/// `--check-args` for `agf capture`: parse every option with the same parser as `run`, load the
/// world JSON only (no GPU device, no world build), and verify that `--path`, `--camera`, every
/// repeatable `--segment NAME=CAMERA@START_S`, and any temporal/render options are valid.
pub fn check_args(args: &[String]) -> Result<Value> {
    let a = parse(args)?;
    let desc = agf_assets::world::load_world(&a.world)
        .with_context(|| format!("world file {}", a.world.display()))?;
    let backend = a
        .temporal
        .clone()
        .or_else(|| {
            desc.render
                .as_ref()
                .and_then(|r| r.temporal.as_ref())
                .and_then(|t| t.backend.clone())
        })
        .unwrap_or_else(|| "off".into());
    if backend != "off" {
        TemporalBackend::parse(&backend)
            .with_context(|| format!("unknown temporal backend `{backend}`"))?;
    }
    let _ = crate::shot_look::smaa_preset(desc.render.as_ref().and_then(|r| r.smaa.as_deref()))?;
    let _ = crate::shot_look::upscale_config(desc.render.as_ref().and_then(|r| r.upscale.as_ref()))?;

    let cam_names: Vec<&str> = desc.cameras.iter().map(|c| c.name.as_str()).collect();
    if a.segments.is_empty() {
        if let Some(cam) = &a.camera {
            if !cam_names.contains(&cam.as_str()) {
                bail!("world has no camera `{cam}`; available: {}", cam_names.join(", "));
            }
        } else {
            let p = desc
                .camera_paths
                .iter()
                .find(|p| p.name == a.path)
                .with_context(|| format!("world has no camera path `{}`", a.path))?;
            if !cam_names.contains(&p.camera.as_str()) {
                bail!("camera path `{}` references unknown camera `{}`", p.name, p.camera);
            }
        }
    } else {
        for (name, cam, _start_s) in &a.segments {
            if !cam_names.contains(&cam.as_str()) {
                bail!(
                    "segment `{name}` references unknown camera `{cam}`; available: {}",
                    cam_names.join(", ")
                );
            }
        }
    }

    Ok(json!({
        "ok": true,
        "command": "capture",
        "world": a.world.display().to_string(),
        "path": (!a.path.is_empty()).then_some(&a.path),
        "camera": a.camera,
        "segments": a.segments.iter().map(|(n, c, t)| json!({"name": n, "camera": c, "start_s": t})).collect::<Vec<_>>(),
        "size": a.size,
        "fps": a.fps,
    }))
}

/// `ffmpeg` on `PATH`, if any.
fn ffmpeg() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .flat_map(|d| [d.join("ffmpeg"), d.join("ffmpeg.exe")])
        .find(|p| p.is_file())
}

/// Entry point for `agf capture --world FILE --path NAME [--frames N] [--fps F] [--out DIR]
/// [--size WxH] [--warmup N] [--time-s S] [--samples 1|4] [--temporal off|wgsl] [--mp4 on|off]`.
pub fn run(args: &[String]) -> Result<Value> {
    let a = parse(args)?;
    let t_load = std::time::Instant::now();
    let bundle = crate::world_builder::build_world_file(&a.world, None)?;
    for d in &bundle.diagnostics {
        eprintln!("capture: world: {d}");
    }
    let world_load_s = t_load.elapsed().as_secs_f64();
    let t_gpu = std::time::Instant::now();
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect_for_timing(&instance, None).context("GPU_UNAVAILABLE")?;
    let adapter = gpu.adapter.get_info();
    let mut renderer = Renderer::with_samples(gpu, a.size, None, a.samples)?;
    let renderer_s = t_gpu.elapsed().as_secs_f64();
    let clip = crate::world_builder::clip_planes(&bundle);
    let cams = crate::world_builder::world_cameras(&bundle);
    let desc = bundle.desc.clone();
    let mut world = bundle.world;
    let segs: Vec<(PathBuf, Option<String>, String, f32)> = if a.segments.is_empty() {
        vec![(a.out.clone(), a.camera.clone(), a.path.clone(), a.time_s)]
    } else {
        a.segments.iter().map(|(n, c, t)| (a.out.join(n), Some(c.clone()), String::new(), *t)).collect()
    };
    let mut reports = Vec::new();
    for (out, camera, path_name, time_s) in segs {
        let r = capture_one(&a, &desc, &cams, clip, &mut world, &mut renderer, &adapter, &out, camera.as_ref(), &path_name, time_s)?;
        reports.push(r);
    }
    let timing = json!({"world_load_s": (world_load_s * 10.0).round() / 10.0, "renderer_create_s": (renderer_s * 10.0).round() / 10.0});
    if a.segments.is_empty() {
        let mut r = reports.pop().unwrap();
        r["timing"] = timing;
        std::fs::write(a.out.join("capture.json"), serde_json::to_vec_pretty(&r)?)?;
        return Ok(r);
    }
    let all = json!({"tool": "agf capture", "segments": reports, "timing": timing});
    std::fs::create_dir_all(&a.out)?;
    std::fs::write(a.out.join("capture.json"), serde_json::to_vec_pretty(&all)?)?;
    Ok(all)
}

/// One segment: a camera (or path) from `time_s`, frames into `out/frames`, report into
/// `out/capture.json` (segments) or returned (single run).
#[allow(clippy::too_many_arguments)]
fn capture_one(
    a: &Args,
    desc: &agf_assets::world::WorldDesc,
    cams: &[GateCamera],
    clip: (f32, f32),
    world: &mut crate::outdoor_world::RivervaleWorld,
    renderer: &mut Renderer,
    adapter: &wgpu::AdapterInfo,
    out: &std::path::Path,
    camera: Option<&String>,
    path_name: &str,
    time_s: f32,
) -> Result<Value> {
    std::fs::create_dir_all(out.join("frames"))?;
    let path = match camera {
        // A single world camera held for the whole capture (a rig still follows its actor).
        Some(name) => {
            let c = desc
                .cameras
                .iter()
                .find(|c| &c.name == name)
                .with_context(|| format!("world has no camera `{name}`"))?;
            let eye = [
                c.eye[0].unwrap_or(0.0),
                c.eye[1].unwrap_or(0.0),
                c.eye[2].unwrap_or(0.0),
            ];
            let secs = a.frames.map_or(10.0, |f| f as f64 / a.fps as f64);
            let key = |t| agf_assets::world_cinematic::CameraKey {
                t,
                eye,
                target: c.target,
                focal_length_mm: None,
                focus_distance_m: None,
            };
            agf_assets::world_cinematic::CameraPathDesc {
                name: name.clone(),
                camera: name.clone(),
                keys: vec![key(0.0), key(secs)],
            }
        }
        None => desc
            .camera_paths
            .iter()
            .find(|p| p.name == path_name)
            .with_context(|| format!("world has no camera path `{path_name}`"))?
            .clone(),
    };
    let fixed = camera.is_some();
    let base: GateCamera = cams
        .iter()
        .find(|c| c.name == path.camera)
        .cloned()
        .with_context(|| format!("camera `{}` not found", path.camera))?;
    let base_desc = desc
        .cameras
        .iter()
        .find(|c| c.name == path.camera)
        .cloned()
        .context("camera desc")?;
    base.apply_time_to(world);
    if world.day_cycle.enabled && world.day_cycle.day_length_s > 0.0 && time_s > 0.0 {
        world.advance_day_cycle(time_s);
    }
    let backend = a
        .temporal
        .clone()
        .or_else(|| {
            desc
                .render
                .as_ref()
                .and_then(|r| r.temporal.as_ref())
                .and_then(|t| t.backend.clone())
        })
        .unwrap_or_else(|| "off".into());
    let mut temporal = Temporal::default();
    if backend != "off" {
        temporal.enabled = true;
        temporal.backend = TemporalBackend::parse(&backend)
            .with_context(|| format!("unknown temporal backend `{backend}`"))?;
        if let Some(s) = desc
            .render
            .as_ref()
            .and_then(|r| r.temporal.as_ref())
            .and_then(|t| t.render_scale)
        {
            temporal.render_scale = s as f32;
        }
    }
    renderer.set_temporal(temporal);
    renderer.set_auto_exposure(crate::shot_look::auto_exposure(
        desc.render.as_ref().and_then(|r| r.auto_exposure.as_ref()),
    ));
    renderer.set_smaa(crate::shot_look::smaa_preset(
        desc.render.as_ref().and_then(|r| r.smaa.as_deref()),
    )?);
    renderer.set_upscale(crate::shot_look::upscale_config(
        desc.render.as_ref().and_then(|r| r.upscale.as_ref()),
    )?);
    let shadow_desc = desc.render.as_ref().and_then(|r| r.shadows.as_ref());
    renderer.set_soft_shadows(crate::world_builder::soft_shadows_from_desc(shadow_desc));
    crate::world_builder::apply_shadow_realism_overrides(
        shadow_desc,
        &mut world.lighting_ext.atmosphere.realism,
    );
    let lut = match &base.lut {
        Some(p) => Some(Arc::new(Lut3d::load(p)?)),
        None => None,
    };
    renderer.set_grade(Grade {
        exposure_bias_ev: base.exposure_bias_ev,
        lut,
        lut_strength: base.lut_strength,
    });

    let frames = a
        .frames
        .unwrap_or_else(|| (path.duration() as f32 * a.fps).round().max(1.0) as usize);
    let full = [0, 0, a.size[0], a.size[1]];
    let sensor = base_desc
        .sensor_height_mm
        .unwrap_or(agf_assets::world::DEFAULT_SENSOR_HEIGHT_MM);
    let camera_at = |t: f32| {
        let (eye, target, focal, focus) = path.sample(t as f64);
        let mut cam = base.clone();
        if fixed {
            return cam;
        }
        cam.eye = eye.map(|v| v as f32);
        cam.target = target.map(|v| v as f32);
        if let Some(f) = focal {
            cam.fov_y_rad = agf_assets::world::fov_for_focal(f, sensor) as f32;
        }
        if let Some(d) = cam.dof.as_mut() {
            if let Some(f) = focal {
                d.focal_length_mm = f as f32;
            }
            d.focus_distance_m = match focus {
                Some(f) => f as f32,
                None => base_desc.focus_distance_m.map_or_else(
                    || glam::Vec3::from(cam.eye).distance(glam::Vec3::from(cam.target)),
                    |f| f as f32,
                ),
            };
        }
        cam
    };
    if let Some(s) = a.season {
        world.set_season(s);
    }
    if let Some(cycle) = a.season_cycle_s {
        world.season_cycle_length_s = cycle;
        if cycle > 0.0 && !world.season.active {
            world.set_season(agf_core::season::Season::Spring);
        }
    }
    let base_season = world.season;
    let mut written = Vec::new();
    let mut visible: Vec<f32> = Vec::new();
    let start = std::time::Instant::now();
    for i in 0..frames {
        let t = i as f32 / a.fps;
        if i > 0 {
            world.advance_day_cycle(1.0 / a.fps);
        }
        if world.season_cycle_length_s > 0.0 {
            let phase = base_season.season_phase + 4.0 * t / world.season_cycle_length_s;
            world.set_season_phase(phase);
        }
        world.animate(time_s + t);
        let cam = camera_at(t).at_time(world, time_s + t, a.size[0] as f32 / a.size[1] as f32);
        if let Some(rig) = &base.rig
            && let Some(actor) = world.actors.iter().find(|x| x.id == rig.actor)
        {
            visible.push(crate::scene_gate::subject_visible(world, actor, glam::Vec3::from(cam.eye), time_s + t));
        }
        world.update_lod(glam::Vec3::from(cam.eye));
        apply_world(renderer, world);
        renderer.set_depth_of_field(cam.dof.unwrap_or_default());
        renderer.camera = Some(cam.pose_range(clip.0, clip.1).camera(Mode::Diorama, a.size));
        renderer.time_seconds = time_s + t;
        if i == 0 {
            // Converge the temporal / cloud history on the first frame only; afterwards the
            // history flows through the sequence like a live camera.
            renderer.reset_temporal_history();
            for _ in 0..a.warmup {
                renderer.draw(&world.scene, Mode::Diorama, full, false, None, None)?;
            }
        }
        let ticket = renderer.draw(&world.scene, Mode::Diorama, full, false, None, None)?;
        renderer.gpu.wait(ticket)?;
        let p = out.join("frames").join(format!("{:05}.jpg", i));
        save_jpeg(renderer, &p)?;
        written.push(p);
    }
    let render_s = start.elapsed().as_secs_f64();
    let mut mp4 = Value::Null;
    if a.mp4 {
        match ffmpeg() {
            Some(ff) => {
                let mp4_out = out.join(format!("{}.mp4", path.name));
                let status = std::process::Command::new(&ff)
                    .args(["-y", "-loglevel", "error", "-framerate"])
                    .arg(format!("{}", a.fps))
                    .arg("-i")
                    .arg(out.join("frames").join("%05d.jpg"))
                    .args([
                        "-c:v",
                        "libx264",
                        "-pix_fmt",
                        "yuv420p",
                        "-crf",
                        "18",
                        "-movflags",
                        "+faststart",
                    ])
                    .arg(&mp4_out)
                    .status()
                    .context("run ffmpeg")?;
                mp4 = if status.success() {
                    json!({"file": mp4_out.file_name().map(|f| f.to_string_lossy().into_owned()), "encoder": ff.display().to_string()})
                } else {
                    json!({"error": format!("ffmpeg exited with {status}")})
                };
            }
            None => mp4 = json!({"skipped": "ffmpeg not on PATH; frames only"}),
        }
    }
    let report = json!({
        "tool": "agf capture",
        "world_file": a.world.display().to_string(),
        "path": path.name,
        "camera": path.camera,
        "frames": frames,
        "fps": a.fps,
        "size": a.size,
        "msaa_samples": a.samples,
        "temporal": {"enabled": temporal.enabled, "backend": temporal.backend.name(), "render_scale": temporal.scale()},
        "clouds": world.clouds.active(),
        "warmup_frames_first": a.warmup,
        "start_s": time_s,
        "subject_visible": if visible.is_empty() { Value::Null } else {
            let low = visible.iter().filter(|v| **v < 0.6).count();
            json!({"min": visible.iter().cloned().fold(1.0f32, f32::min), "frames_below_0_6": low, "pass": low == 0, "per_frame": visible})
        },
        "render_seconds": (render_s * 10.0).round() / 10.0,
        "adapter": adapter.name,
        "mp4": mp4,
        "frames_dir": a.out.join("frames").display().to_string(),
        "mp4_target": a.out.join(format!("{}.mp4", path.name)).display().to_string(),
        "note": "offline capture: wall time includes readback and JPEG encoding, not a frame-time measurement",
    });
    if !a.segments.is_empty() {
        std::fs::write(out.join("capture.json"), serde_json::to_vec_pretty(&report)?)?;
    }
    Ok(report)
}

#[cfg(test)]
mod check_args_tests {
    use super::*;
    use std::path::Path;

    fn to_s(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| (*s).to_string()).collect()
    }

    fn write_tiny_world(dir: &Path) -> PathBuf {
        let p = dir.join("tiny-capture.world.json");
        let body = json!({
            "schema": "agf-world/0.1",
            "id": "tiny-capture-check-args",
            "terrain": {
                "size_m": 256,
                "resolution": 65,
                "seed": 7,
                "base_height_m": 10,
                "noise": [],
                "water_level_m": 2
            },
            "cameras": [
                {"name": "cam1", "eye": [0, 12, 20], "target": [0, 10, 0], "fov_deg": 50},
                {"name": "cam2", "eye": [20, 14, 20], "target": [0, 10, 0], "fov_deg": 45}
            ]
        });
        std::fs::write(&p, serde_json::to_vec(&body).unwrap()).unwrap();
        p
    }

    #[test]
    fn check_args_accepts_repeatable_segments_and_camera() {
        let dir = tempfile::tempdir().unwrap();
        let w = write_tiny_world(dir.path()).display().to_string();

        let seg_ok = check_args(&to_s(&[
            "--world", &w,
            "--segment", "a=cam1@0",
            "--segment", "b=cam2@8",
            "--frames", "48",
            "--fps", "24",
            "--size", "3840x2160",
            "--samples", "1",
            "--mp4", "off",
        ]))
        .expect("repeatable --segment must succeed");
        let segs = seg_ok["segments"].as_array().unwrap();
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0]["name"], "a");
        assert_eq!(segs[0]["camera"], "cam1");
        assert_eq!(segs[1]["name"], "b");
        assert_eq!(segs[1]["camera"], "cam2");

        let cam_ok = check_args(&to_s(&["--world", &w, "--camera", "cam1"]))
            .expect("single --camera must succeed");
        assert_eq!(cam_ok["camera"], "cam1");
    }

    #[test]
    fn check_args_rejects_malformed_segments_and_unknown_targets() {
        let dir = tempfile::tempdir().unwrap();
        let w = write_tiny_world(dir.path()).display().to_string();

        for bad in ["missing_eq", "a=missing_at", "=cam1@0", "a=@0", "a=cam1@notnum", "a=cam1@NaN"] {
            let err = check_args(&to_s(&["--world", &w, "--segment", bad]));
            assert!(err.is_err(), "malformed --segment `{bad}` must fail");
        }

        assert!(check_args(&to_s(&["--world", &w, "--segment", "a=missing_cam@0"])).is_err());
        assert!(check_args(&to_s(&["--world", &w, "--camera", "missing_cam"])).is_err());
        assert!(check_args(&to_s(&["--world", &w, "--path", "missing_path"])).is_err());
        assert!(check_args(&to_s(&["--world", &w, "--camera", "cam1", "--temporal", "bogus"])).is_err());
        assert!(check_args(&to_s(&["--world", &w])).is_err());
    }
}
