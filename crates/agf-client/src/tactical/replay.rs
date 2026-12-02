//! `agf tactical replay` (offscreen scripted input replay with labelled captures and a contact
//! sheet) and `agf tactical lint` (CPU: navmesh bake, reachability, path validity, pick
//! accuracy, camera visibility with occluder fade, input latency).
use super::{BundleGround, TacticalSession, default_tactical_file, draw};
use agf_core::play::controller::{Controller, World};
use agf_core::play::input::RawInput;
use agf_core::tactical::camera::CameraInput;
use agf_core::tactical::nav::lint::lint_path;
use agf_core::tactical::nav::smooth;
use agf_core::tactical::pick::PickHit;
use agf_core::tactical::sim::{TacticalInput, TacticalRecording};
use agf_core::tactical::TacticalEvent;
use anyhow::{Context, Result};
use glam::{Vec2, Vec3};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

struct Args {
    file: PathBuf,
    replay: Option<PathBuf>,
    out: PathBuf,
    size: [u32; 2],
    quality: Option<String>,
    ticks_per_frame: u64,
    pairs: usize,
    threaded: bool,
    script_action_menu: bool,
    list_shapes: Option<String>,
}

fn parse(args: &[String]) -> Result<Args> {
    let mut a = Args { file: default_tactical_file(), replay: None, out: PathBuf::from("tactical-out"), size: [1920, 1080], quality: None, ticks_per_frame: 2, pairs: 200, threaded: false, script_action_menu: false, list_shapes: None };
    let mut it = args.iter();
    while let Some(x) = it.next() {
        let mut next = || it.next().cloned().with_context(|| format!("{x} needs a value"));
        match x.as_str() {
            "--replay" => a.replay = Some(PathBuf::from(next()?)),
            "--out" => a.out = PathBuf::from(next()?),
            "--size" => {
                let v = next()?;
                let (w, h) = v.split_once('x').context("--size WxH")?;
                a.size = [w.parse()?, h.parse()?];
            }
            "--quality" => a.quality = Some(next()?),
            "--ticks-per-frame" => a.ticks_per_frame = next()?.parse()?,
            "--pairs" => a.pairs = next()?.parse()?,
            "--threaded-hover" => a.threaded = true,
            "--script-action-menu" => a.script_action_menu = true,
            "--list-shapes" => a.list_shapes = Some(next()?),
            f if !f.starts_with("--") => a.file = PathBuf::from(f),
            f => anyhow::bail!("unknown option {f}"),
        }
    }
    Ok(a)
}

fn events_json(s: &TacticalSession) -> Vec<Value> {
    s.sim.bus.log.iter().map(|(t, e)| json!({"tick": t, "event": e})).collect()
}

/// Record the same world-space paths the tactical overlay consumes, not newly computed routes.
fn capture_paths(s: &TacticalSession, label: &str, frame: &str) -> Value {
    let orders: Vec<_> = s.sim.members.iter().filter_map(|m| {
        let order = m.order.as_ref()?;
        Some(json!({
            "actor": m.id,
            "feet": m.feet().to_array(),
            "command_id": order.command_id,
            "awaiting": order.awaiting,
            "run": order.run,
            "path": order.path,
        }))
    }).collect();
    json!({
        "label": label,
        "tick": s.sim.tick,
        "frame": frame,
        "preview": s.sim.preview.path.as_ref().map(|path| json!({
            "path": path,
            "reachable_m": s.sim.preview.reachable_m,
            "run": s.sim.preview.run,
        })),
        "orders": orders,
    })
}

/// Offscreen replay: feed the recording tick by tick through the one input path, render and
/// save a frame at every capture point, tile them into a contact sheet.
pub fn run(args: &[String]) -> Result<Value> {
    let a = parse(args)?;
    let rec_path = a.replay.clone().context("--replay REC.json")?;
    let rec: TacticalRecording = serde_json::from_slice(&std::fs::read(&rec_path).with_context(|| format!("{}", rec_path.display()))?)?;
    rec.validate()?;
    std::fs::create_dir_all(a.out.join("frames"))?;
    let mut s = TacticalSession::load(&a.file, a.threaded, &|m| eprintln!("agf tactical: {m}"))?;
    if a.script_action_menu {
        #[cfg(feature = "script")]
        {
            use crate::ui::tactical::action_menu_policy::ActionMenuPolicy;

            match ActionMenuPolicy::bundled() {
                Ok(policy) => s.sim.set_action_policy(Box::new(policy)),
                Err(err) => eprintln!("action menu policy: {err:#}; using Rust"),
            }
        }
        #[cfg(not(feature = "script"))]
        anyhow::bail!("--script-action-menu requires the script feature");
    }
    for d in &s.diagnostics {
        eprintln!("agf tactical: {d}");
    }
    let play_file = a.file.parent().unwrap_or(Path::new(".")).join(&s.desc.play);
    let mut popts = vec![play_file.display().to_string()];
    if let Some(q) = &a.quality {
        popts.extend(["--quality".into(), q.clone()]);
    }
    let opts = crate::play::parse(&popts)?;
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = agf_render::Graphics::connect_for_timing(&instance, None).context("GPU_UNAVAILABLE")?;
    let samples = opts.cfg.quality.presets.get(&opts.quality_name()).map_or(4, |q| q.samples);
    let mut r = agf_render::Renderer::with_samples(gpu, a.size, None, samples)?;
    let _ = crate::play::app::prepare_renderer(&mut r, &mut s.play, &opts)?;
    // The renderer warm-up posed the third-person view; pose the tactical scene again and force
    // the scatter/forest LOD tail + occluder list to sync to the tactical camera eye.
    s.sim.push(TacticalInput::Viewport { width: a.size[0] as f32, height: a.size[1] as f32 });
    s.play.bundle.world.scatter_eye_reset();
    s.present(0.0);
    let h = s.sim.tick_s();
    let mut captures = Vec::new();
    let mut paths = Vec::new();
    let mut ci = 0;
    let n = rec.length_ticks();
    let t0 = std::time::Instant::now();
    while s.sim.tick < n {
        s.sim.feed(&rec);
        s.step();
        s.present(h);
        while ci < rec.captures.len() && rec.captures[ci].0 < s.sim.tick {
            let label = rec.captures[ci].1.clone();
            // Two frames so the exposure and any temporal history settle on this pose.
            for _ in 0..2 {
                let t = draw(&mut r, &s)?;
                r.gpu.wait(t)?;
            }
            let name = format!("{:02}-{}.png", ci, label);
            r.capture()?.save(&a.out.join("frames").join(&name))?;
            let frame = format!("frames/{name}");
            paths.push(capture_paths(&s, &label, &frame));
            captures.push(json!({"label": label, "tick": s.sim.tick, "file": frame, "state": s.status(), "ui": s.sim.ui_state()}));
            eprintln!("agf tactical: capture {name}");
            ci += 1;
        }
    }
    // All readbacks are done. Do not hold a GPU slot while resizing or encoding the sheet.
    drop(r);
    agf_render::gpu_ticket::release();
    let sheet = contact_sheet(&a.out, &captures)?;
    let build = agf_core::build_stamp::json();
    let path_file = "paths.json";
    std::fs::write(a.out.join(path_file), serde_json::to_vec_pretty(&json!({
        "kind": "tactical-replay-paths",
        "build": build,
        "captures": paths,
    }))?)?;
    let lat: Vec<u64> = s.sim.latencies.clone();
    let report = json!({
        "kind": "tactical-replay",
        "recording": rec_path.display().to_string(),
        "ticks": n,
        "tick_hz": s.sim.cfg.tick_hz,
        "wall_s": t0.elapsed().as_secs_f64(),
        "load": s.load_report,
        "diagnostics": s.diagnostics,
        "latency_ticks": lat,
        "latency_frames_at_60hz": lat.iter().map(|l| (l / a.ticks_per_frame.max(1)) + 1).collect::<Vec<_>>(),
        "captures": captures,
        "contact_sheet": sheet,
        "path_file": path_file,
        "commands_resent": s.sim.tracker.resends,
        "events": events_json(&s),
        "final": s.status(),
        "build": build,
    });
    std::fs::write(a.out.join("report.json"), serde_json::to_vec_pretty(&report)?)?;
    Ok(json!({"kind": "tactical-replay", "ok": true, "out": a.out.display().to_string(), "captures": captures.len(), "latency_ticks": report["latency_ticks"], "contact_sheet": sheet, "path_file": path_file}))
}

/// Tile the captures (3 columns, 960 px wide each) into `contact_sheet.png`; labels are in
/// `contact_sheet.json` in tile order.
fn contact_sheet(out: &Path, caps: &[Value]) -> Result<Value> {
    if caps.is_empty() {
        return Ok(Value::Null);
    }
    let tiles: Vec<image::RgbaImage> = caps.iter().map(|c| image::open(out.join(c["file"].as_str().unwrap())).map(|i| i.to_rgba8())).collect::<Result<_, _>>()?;
    let tw = 960u32;
    let th = tiles[0].height() * tw / tiles[0].width().max(1);
    let cols = 3u32.min(tiles.len() as u32);
    let rows = (tiles.len() as u32).div_ceil(cols);
    let mut sheet = image::RgbaImage::from_pixel(cols * tw + (cols + 1) * 8, rows * th + (rows + 1) * 8, image::Rgba([18, 18, 22, 255]));
    for (k, t) in tiles.iter().enumerate() {
        let small = image::imageops::resize(t, tw, th, image::imageops::FilterType::Triangle);
        let (c, r) = (k as u32 % cols, k as u32 / cols);
        image::imageops::overlay(&mut sheet, &small, (8 + c * (tw + 8)) as i64, (8 + r * (th + 8)) as i64);
    }
    sheet.save(out.join("contact_sheet.png"))?;
    let legend: Vec<Value> = caps.iter().enumerate().map(|(k, c)| json!({"tile": k, "row": k / 3, "col": k % 3, "label": c["label"], "tick": c["tick"]})).collect();
    std::fs::write(out.join("contact_sheet.json"), serde_json::to_vec_pretty(&legend)?)?;
    Ok(json!({"file": "contact_sheet.png", "tiles": caps.len(), "legend": "contact_sheet.json"}))
}

/// Small deterministic generator for sample points.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32) / (1u64 << 24) as f32
    }
}

/// CPU lints on the real world (no GPU).
pub fn lint(args: &[String]) -> Result<Value> {
    let a = parse(args)?;
    std::fs::create_dir_all(&a.out)?;
    let mut s = TacticalSession::load(&a.file, true, &|m| eprintln!("agf tactical: {m}"))?;
    let mut report = json!({"kind": "tactical-lint", "load": s.load_report, "diagnostics": s.diagnostics, "build": agf_core::build_stamp::json()});
    if let Some(pat) = &a.list_shapes {
        let shapes: Vec<Value> = s
            .play
            .bundle
            .world
            .scene
            .shapes
            .iter()
            .enumerate()
            .filter(|(_, sh)| sh.object.as_deref().is_some_and(|o| o.contains(pat.as_str())))
            .map(|(i, sh)| {
                let (lo, hi) = agf_core::play::collision::world_aabb(sh.placement.model, sh.min, sh.max);
                json!({"shape": i, "object": sh.object, "lo": lo.to_array(), "hi": hi.to_array()})
            })
            .collect();
        report["shapes"] = json!(shapes);
    }
    let nav = std::sync::Arc::clone(&s.nav);
    let ctlp = s.play.cfg.controller.clone();
    let region = s.play.cfg.collision.region;
    let leader = s.sim.members[0].feet();
    // 1. Walkable sample points and reachability from the leader's spawn.
    let mut rng = Lcg(0x5eed);
    let mut pts = Vec::new();
    for _ in 0..4000 {
        if pts.len() >= a.pairs * 2 + 200 {
            break;
        }
        let x = region[0] + (region[2] - region[0]) * rng.next();
        let z = region[1] + (region[3] - region[1]) * rng.next();
        let y = s.play.bundle.terrain(x, z);
        if let Some(p) = nav.sample(Vec3::new(x, y + 0.5, z), 0.3) {
            pts.push(p);
        }
    }
    let reach = pts.iter().take(200).filter(|p| nav.find_path(leader, **p, 0.0).is_ok_and(|q| q.reached)).count();
    report["reachability"] = json!({"from": leader.to_array(), "samples": pts.len().min(200), "reached": reach, "fraction": reach as f64 / pts.len().clamp(1, 200) as f64});
    // 2. Path validity over random pairs (smoothed paths, as walked).
    let cw = &s.play.collision;
    let (mut ok, mut bad, mut nopath, mut lengths) = (0, Vec::new(), 0, Vec::new());
    let (mut max_slope, mut max_step) = (0.0f32, 0.0f32);
    let mut timing_us = Vec::new();
    for k in 0..a.pairs.min(pts.len() / 2) {
        let (from, to) = (pts[2 * k], pts[2 * k + 1]);
        let t = std::time::Instant::now();
        let Ok(p) = nav.find_path(from, to, 0.0) else {
            nopath += 1;
            continue;
        };
        let p = smooth(&nav, &p, s.sim.cfg.locomotion.smooth_radius_m);
        timing_us.push(t.elapsed().as_micros() as u64);
        if !p.reached {
            nopath += 1;
            continue;
        }
        let l = lint_path(&p, to, cw, &ctlp);
        max_slope = max_slope.max(l.max_slope_deg);
        max_step = max_step.max(l.max_step_m);
        lengths.push(p.length_m);
        if l.ok() {
            ok += 1;
        } else if bad.len() < 20 {
            bad.push(json!({"from": from.to_array(), "to": to.to_array(), "violations": l.violations.iter().take(4).collect::<Vec<_>>()}));
        } else {
            bad.push(Value::Null);
        }
    }
    let nbad = bad.len();
    bad.retain(|v| !v.is_null());
    timing_us.sort();
    report["path_lint"] = json!({"paths": ok + nbad, "valid": ok, "invalid": nbad, "unreachable_pairs": nopath, "max_slope_deg": max_slope, "max_step_m": max_step,
        "examples": bad, "query_us_p50": timing_us.get(timing_us.len() / 2), "query_us_p99": timing_us.get(timing_us.len() * 99 / 100), "pass": nbad == 0});
    // 3. Pick accuracy through the one ray path: actor centres and visible ground points at
    // several zooms and yaws, with occluder fade on.
    let mut actor_total = 0;
    let mut actor_ok = 0;
    let mut ground_total = 0;
    let mut ground_ok = 0;
    let mut misses = Vec::new();
    let vp = Vec2::new(a.size[0] as f32, a.size[1] as f32);
    s.sim.viewport = vp;
    let subjects: Vec<(String, Vec3)> = s.sim.members.iter().map(|m| (m.id.clone(), m.feet())).collect();
    let probe_targets: Vec<Vec3> = subjects.iter().map(|x| x.1).chain(pts.iter().skip(2 * a.pairs).take(6).copied()).collect();
    for focus in &probe_targets {
        for zoom in [4.0f32, 10.0, 20.0, 32.0, 40.0] {
            for yaw in 0..6 {
                let yaw = yaw as f32 * std::f32::consts::TAU / 6.0 + 0.3;
                place_camera(&mut s, *focus, zoom, yaw);
                let cw = &s.play.collision;
                let g = BundleGround(&s.play.bundle);
                let w = World { ground: &g, collision: cw, bounds: None };
                for (id, feet) in &subjects {
                    let c = *feet + Vec3::Y * 0.95;
                    let Some(px) = s.sim.view().project(c) else { continue };
                    if px.x < 2.0 || px.y < 2.0 || px.x > vp.x - 2.0 || px.y > vp.y - 2.0 {
                        continue;
                    }
                    let (o, d) = s.sim.view().ray(px);
                    let dist = (c - o).dot(d);
                    let other = subjects.iter().filter(|(oid, _)| oid != id).any(|(_, f)| agf_core::tactical::pick::ray_capsule(o, d, *f, 0.4, ctlp.height_m).is_some_and(|t| t < dist));
                    let wall = cw.ray_hits(o, d, dist - 0.4, 24).into_iter().any(|h| h.owner.is_none_or(|sh| !s.sim.faded.contains(&sh)));
                    if other || wall {
                        continue; // hidden: a player cannot click it either
                    }
                    actor_total += 1;
                    match s.sim.pick_at(px, &w) {
                        Some(PickHit::Actor { id: got, .. }) if &got == id => actor_ok += 1,
                        other => misses.push(json!({"want": id, "zoom": zoom, "yaw": yaw, "px": px.to_array(), "got": other})),
                    }
                }
                // Ground points around the focus that are visible (first non-faded hit).
                for k in 0..8 {
                    let ang = k as f32 * std::f32::consts::TAU / 8.0;
                    let want = *focus + Vec3::new(ang.cos(), 0.0, ang.sin()) * (1.5 + zoom * 0.15);
                    let Some(want) = nav.sample(want, 0.3) else { continue };
                    if subjects.iter().any(|(_, f)| f.distance(want) < 1.0) {
                        continue;
                    }
                    let Some(px) = s.sim.view().project(want) else { continue };
                    if px.x < 2.0 || px.y < 2.0 || px.x > vp.x - 2.0 || px.y > vp.y - 2.0 {
                        continue;
                    }
                    let (o, d) = s.sim.view().ray(px);
                    let dist = o.distance(want);
                    let first = cw.ray_hits(o, d, dist + 1.0, 24).into_iter().find(|h| h.owner.is_none_or(|sh| !s.sim.faded.contains(&sh)));
                    if first.is_none_or(|h| (h.distance - dist).abs() > 0.3) {
                        continue; // hidden by unfaded geometry or a nearer surface: not a valid click
                    }
                    if subjects.iter().any(|(_, f)| agf_core::tactical::pick::ray_capsule(o, d, *f, 0.4, ctlp.height_m).is_some_and(|t| t < dist)) {
                        continue; // a character stands in front of it (the character is the right pick)
                    }
                    ground_total += 1;
                    match s.sim.pick_at(px, &w) {
                        Some(PickHit::Ground { nav: n, .. }) if Vec3::from(n).distance(want) < 0.35 => ground_ok += 1,
                        other => misses.push(json!({"want": "ground", "at": want.to_array(), "zoom": zoom, "yaw": yaw, "px": px.to_array(), "got": other})),
                    }
                }
            }
        }
    }
    let total = actor_total + ground_total;
    let acc = (actor_ok + ground_ok) as f64 / total.max(1) as f64;
    misses.truncate(30);
    report["pick_accuracy"] = json!({"clicks": total, "actor_clicks": actor_total, "actor_correct": actor_ok, "ground_clicks": ground_total, "ground_correct": ground_ok, "accuracy": acc, "pass": acc >= 0.99 && total >= 100, "misses": misses});
    // 4. Camera lint: subject visibility with occluder fade on, at every zoom.
    let mut worst = 1.0f32;
    let mut cam_rows = Vec::new();
    let mut cam_fail = 0;
    let stand: Vec<Vec3> = std::iter::once(leader).chain(pts.iter().skip(2 * a.pairs + 6).take(10).copied()).collect();
    for p in &stand {
        for zoom in [3.0f32, 6.0, 12.0, 20.0, 30.0, 40.0] {
            for yaw in 0..4 {
                let yaw = yaw as f32 * std::f32::consts::FRAC_PI_2 + 0.6;
                s.sim.members[0].state.pos = *p;
                place_camera(&mut s, *p, zoom, yaw);
                let (v, why) = subject_visible_why(&s, *p, &ctlp);
                worst = worst.min(v);
                if v < 0.6 {
                    cam_fail += 1;
                    if cam_rows.len() < 20 {
                        cam_rows.push(json!({"at": p.to_array(), "zoom": zoom, "yaw": yaw, "visible": v, "faded": s.sim.faded.len(), "eye": s.sim.camera.eye.to_array(), "pitch_deg": s.sim.camera.pitch().to_degrees(), "blocked_by": why}));
                    }
                }
            }
        }
    }
    s.sim.members[0].state.pos = leader;
    report["camera_lint"] = json!({"views": stand.len() * 24, "min_subject_visible": worst, "below_0_6": cam_fail, "examples": cam_rows, "pass": cam_fail == 0});
    // 5. Input latency: click on ground, ticks until the leader first moves.
    let lat = input_latency(&mut s, &pts)?;
    report["input_latency"] = lat;
    // 6. Navmesh from the road (architecture kit hints), when the play file names them.
    if let Some(h) = &s.desc.nav_hints {
        let base = a.file.parent().unwrap_or(Path::new("."));
        let doc = agf_core::tactical::nav::hints::ArchNav::from_json(&std::fs::read(base.join(h))?)?;
        let bundle = &s.play.bundle;
        let (rows, ok) = agf_core::tactical::nav::hints::reachable_from_road(&nav, &doc, &|x, z| bundle.terrain(x, z));
        report["navmesh_reachable_from_road"] = json!({"pass": ok, "surfaces": rows});
    } else {
        report["navmesh_reachable_from_road"] = json!({"status": "not_run", "reason": "the castle in this world is not built from an rge-arch-plan yet (no rge-arch-nav/0.1 document)"});
    }
    // Hover queries ran on the worker thread during the lint? (threaded = true at load)
    report["hover_threaded"] = json!(true);
    let ctl = Controller::new(ctlp);
    let _ = ctl;
    std::fs::write(a.out.join("lint.json"), serde_json::to_vec_pretty(&report)?)?;
    let pass = report["path_lint"]["pass"].as_bool() == Some(true) && report["pick_accuracy"]["pass"].as_bool() == Some(true) && report["camera_lint"]["pass"].as_bool() == Some(true);
    Ok(json!({"kind": "tactical-lint", "pass": pass, "out": a.out.display().to_string(), "path_lint": report["path_lint"]["pass"], "pick_accuracy": report["pick_accuracy"]["accuracy"], "camera_min_visible": worst, "input_latency": report["input_latency"], "navmesh": report["load"]["navmesh"]}))
}

/// Put the tactical camera at `focus` with a zoom and yaw, let the fades settle.
fn place_camera(s: &mut TacticalSession, focus: Vec3, zoom: f32, yaw: f32) {
    let g = BundleGround(&s.play.bundle);
    let cam = &mut s.sim.camera;
    cam.yaw = yaw;
    cam.zoom = zoom;
    cam.current = zoom;
    cam.attached = true;
    cam.target = focus;
    cam.fades.clear();
    cam.pitch_boost = 0.0;
    let terrain_hit = |a: Vec3, b: Vec3| {
        let n = 32;
        (1..=n).map(|k| k as f32 / n as f32).find(|t| {
            let p = a.lerp(b, *t);
            p.y < agf_core::play::collision::Ground::height(&g, p.x, p.z) + 0.3
        })
    };
    let input = CameraInput { viewport: s.sim.viewport, ..Default::default() };
    cam.update(&input, Some(focus), 1.0 / 120.0, &|x, z| agf_core::play::collision::Ground::height(&g, x, z), &terrain_hit);
    let subjects = vec![focus];
    for _ in 0..40 {
        s.sim.faded = s.sim.camera.update_fades(&subjects, &s.sim.occluders, 1.0 / 60.0);
    }
}

/// Visible fraction of 15 points on the subject's capsule from the eye (faded occluders being
/// see-through, contract §8 camera lint) and what blocked the hidden samples (collider labels).
fn subject_visible_why(s: &TacticalSession, feet: Vec3, c: &agf_core::play::controller::ControllerParams) -> (f32, Vec<String>) {
    let mut why = Vec::new();
    let eye = s.sim.camera.eye;
    let cw = &s.play.collision;
    let mut vis = 0;
    let mut n = 0;
    for k in 0..5 {
        let y = c.height_m * (0.1 + 0.2 * k as f32);
        for off in [-0.6f32, 0.0, 0.6] {
            let to_eye = Vec2::new(eye.x - feet.x, eye.z - feet.z).normalize_or(Vec2::X);
            let side = Vec2::new(-to_eye.y, to_eye.x) * (c.radius_m * off);
            let p = feet + Vec3::new(side.x, y, side.y);
            n += 1;
            let d = p - eye;
            let dist = d.length();
            let blocker = cw.ray_hits(eye, d / dist, dist - 0.05, 24).into_iter().find(|h| h.owner.is_none_or(|sh| !s.sim.faded.contains(&sh)));
            match blocker {
                None => vis += 1,
                Some(h) => {
                    let l = format!("{}:{}{}", h.kind.name(), h.label, h.owner.map_or(String::new(), |o| format!("#{o}")));
                    if !why.contains(&l) {
                        why.push(l);
                    }
                }
            }
        }
    }
    (vis as f32 / n as f32, why)
}

/// Click a ground point through the input path and count ticks until the leader moves.
fn input_latency(s: &mut TacticalSession, pts: &[Vec3]) -> Result<Value> {
    let mut out = Vec::new();
    let home = s.sim.members[0].feet();
    let nav = std::sync::Arc::clone(&s.nav);
    let targets: Vec<Vec3> = pts.iter().copied().filter(|p| p.distance(home) > 4.0 && p.distance(home) < 25.0 && nav.find_path(home, *p, 0.0).is_ok_and(|q| q.reached)).take(5).collect();
    for target in &targets {
        let feet = s.sim.members[0].feet();
        place_camera(s, feet, 18.0, 0.8);
        let Some(px) = s.sim.view().project(*target) else { continue };
        s.sim.push(TacticalInput::Cursor { x: px.x, y: px.y });
        s.step();
        let click = s.sim.tick;
        s.sim.push(TacticalInput::Raw { event: RawInput::MouseButton { button: "Left".into(), down: true } });
        s.step();
        let click_was_ground = matches!(s.sim.last_pick, Some(PickHit::Ground { .. }));
        s.sim.push(TacticalInput::Raw { event: RawInput::MouseButton { button: "Left".into(), down: false } });
        let mut started = None;
        for _ in 0..60 {
            s.step();
            if let Some((t, _)) = s.sim.bus.log.iter().rev().find(|(t, e)| *t >= click && matches!(e, TacticalEvent::MoveStarted { .. })) {
                started = Some(*t);
                break;
            }
        }
        let lat = started.map(|t| t - click);
        let pick = s.sim.last_pick.clone();
        out.push(json!({"target": target.to_array(), "click_tick": click, "first_move_tick": started, "latency_ticks": lat, "frames_at_60hz": lat.map(|l| l / 2 + 1), "ground_click": click_was_ground, "pick": pick}));
        // Let it walk a bit, then stop.
        for _ in 0..30 {
            s.step();
        }
        for m in &mut s.sim.members {
            m.stop();
        }
    }
    let worst = out.iter().filter_map(|v| v["latency_ticks"].as_u64()).max();
    // Trials whose click landed on ground must all move on the next frame (a click that picked a
    // character or nothing is not a move order).
    let ground: Vec<&Value> = out.iter().filter(|v| v["ground_click"] == json!(true)).collect();
    let pass = !ground.is_empty() && ground.iter().all(|v| v["latency_ticks"].as_u64().is_some_and(|l| l <= 2));
    Ok(json!({"trials": out, "ground_click_trials": ground.len(), "worst_latency_ticks": worst, "tick_hz": s.sim.cfg.tick_hz, "target": "next frame", "pass": pass}))
}
