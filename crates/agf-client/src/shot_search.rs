//! `agf shot lint|search`: composition lint on the CPU proxy and a camera search ranked by it
//! (docs/08 §8.3k). The search samples low cameras around the subject inside the stated
//! ranges, scores each by the summed lint penalty and refines around the best, so an agent can
//! find a strong angle and then confirm it with `agf scene-gate` on the GPU.
use crate::scene_gate::{GateCamera, load_cameras};
use crate::shot_proxy::{self, TerrainProxy};
use crate::world_builder::{self, WorldBundle};
use agf_assets::composition::{self, CompositionDesc};
use anyhow::{Context, Result, bail};
use glam::Vec3;
use serde_json::{Value, json};
use std::path::PathBuf;

const USAGE: &str = "agf shot lint --world <w.json> [--camera <name>] [--cameras <file>] [--size WxH] [--out <dir>]\n\
agf shot search --world <w.json> --camera <name> [--samples N] [--seed N] [--distance a,b] [--height a,b] [--fov a,b] [--yaw-span deg] [--top N] [--size WxH] [--out <dir>]";

struct Args {
    world: PathBuf,
    cameras: Option<PathBuf>,
    camera: Option<String>,
    size: [u32; 2],
    out: Option<PathBuf>,
    samples: usize,
    seed: u64,
    distance: Option<[f32; 2]>,
    height: [f32; 2],
    fov: Option<[f32; 2]>,
    yaw_span: f32,
    top: usize,
}

fn pair(s: &str) -> Result<[f32; 2]> {
    let (a, b) = s.split_once(',').context("expected a,b")?;
    Ok([a.trim().parse()?, b.trim().parse()?])
}

fn parse(args: &[String]) -> Result<Args> {
    let mut a = Args {
        world: PathBuf::new(),
        cameras: None,
        camera: None,
        size: [256, 144],
        out: None,
        samples: 160,
        seed: 1,
        distance: None,
        height: [0.8, 4.0],
        fov: None,
        yaw_span: 50.0,
        top: 5,
    };
    let mut world = None;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut next = || it.next().cloned().with_context(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--world" => world = Some(PathBuf::from(next()?)),
            "--cameras" => a.cameras = Some(next()?.into()),
            "--camera" => a.camera = Some(next()?),
            "--size" => {
                let v = next()?;
                let (w, h) = v.split_once('x').context("--size WxH")?;
                a.size = [w.parse()?, h.parse()?];
            }
            "--out" => a.out = Some(next()?.into()),
            "--samples" => a.samples = next()?.parse()?,
            "--seed" => a.seed = next()?.parse()?,
            "--distance" => a.distance = Some(pair(&next()?)?),
            "--height" => a.height = pair(&next()?)?,
            "--fov" => a.fov = Some(pair(&next()?)?),
            "--yaw-span" => a.yaw_span = next()?.parse()?,
            "--top" => a.top = next()?.parse()?,
            other => bail!("unknown shot argument `{other}`\n{USAGE}"),
        }
    }
    a.world = world.context(USAGE)?;
    Ok(a)
}

pub fn run(args: &[String]) -> Result<Value> {
    let (cmd, rest) = args.split_first().context(USAGE)?;
    let a = parse(rest)?;
    let start = std::time::Instant::now();
    let mut bundle = world_builder::build_world_file(&a.world, None)?;
    let cameras = match &a.cameras {
        Some(p) => load_cameras(p)?,
        None => world_builder::world_cameras(&bundle),
    };
    let clip = if bundle.has_far_ring { (0.2, 30_000.0) } else { (0.1, 2_000.0) };
    for d in &bundle.diagnostics {
        eprintln!("shot: world: {d}");
    }
    let terrain = proxy_terrain(&bundle);
    let build_ms = start.elapsed().as_secs_f64() * 1000.0;
    if let Some(o) = &a.out {
        std::fs::create_dir_all(o)?;
    }
    match cmd.as_str() {
        "lint" => {
            let mut shots = Vec::new();
            for cam in cameras.iter().filter(|c| a.camera.as_deref().is_none_or(|n| n == c.name)) {
                let Some(desc) = &cam.composition else { continue };
                let (report, file) = lint_one(&mut bundle, &terrain, cam, desc, &a, cam.name)?;
                let clip = if bundle.has_far_ring { (0.2, 30_000.0) } else { (0.1, 2_000.0) };
                let elements = if desc.elements.is_empty() {
                    Vec::new()
                } else {
                    let frame = shot_proxy::render(&bundle, &terrain, cam, desc, a.size, clip);
                    shot_proxy::measure_elements(&bundle, &frame, cam, desc, a.size, clip)
                };
                shots.push(json!({"camera": cam.name, "report": report, "proxy_png": file, "elements": elements, "elements_method": "cpu_proxy: element shapes rasterised alone; visible where their depth matches the full frame (+0.3 % + 5 cm); IoU of the visible box with the reference box"}));
            }
            Ok(json!({"kind": "shot_lint", "path": "cpu_proxy", "size": a.size, "build_ms": build_ms, "shots": shots}))
        }
        "search" => {
            let name = a.camera.as_deref().context("search needs --camera <name> (a camera with `composition`)")?;
            let base = cameras.iter().find(|c| c.name == name).with_context(|| format!("no camera `{name}`"))?.clone();
            let desc = base.composition.clone().with_context(|| format!("camera `{name}` has no composition"))?;
            search(&mut bundle, &terrain, &base, &desc, &a, clip, build_ms)
        }
        other => bail!("unknown shot command `{other}`\n{USAGE}"),
    }
}

/// Terrain proxy: exact heights over the patch rect (0.5 m) or the central 400 m.
pub fn proxy_terrain(bundle: &WorldBundle) -> TerrainProxy {
    let rect = bundle.desc.patches.first().map_or([-200.0, -200.0, 200.0, 200.0], |p| p.rect_m.map(|v| v as f32));
    TerrainProxy::new(bundle, rect, 0.5)
}

fn lint_one(
    bundle: &mut WorldBundle,
    terrain: &TerrainProxy,
    cam: &GateCamera,
    desc: &CompositionDesc,
    a: &Args,
    tag: &str,
) -> Result<(composition::Report, Option<String>)> {
    let clip = if bundle.has_far_ring { (0.2, 30_000.0) } else { (0.1, 2_000.0) };
    bundle.world.update_lod(Vec3::from(cam.eye));
    let frame = shot_proxy::render(bundle, terrain, cam, desc, a.size, clip);
    let report = composition::evaluate(&frame, desc);
    let file = match &a.out {
        Some(o) => {
            let p = o.join(format!("{tag}-proxy.png"));
            shot_proxy::class_image(&frame).save(&p)?;
            Some(p.display().to_string())
        }
        None => None,
    };
    Ok((report, file))
}

struct Rng(u64);
impl Rng {
    fn f(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((x ^ (x >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    }
    fn range(&mut self, r: [f32; 2]) -> f32 {
        r[0] + (r[1] - r[0]) * self.f()
    }
}

/// World-space bounds of the shapes whose object id matches `names`.
pub fn object_bounds(bundle: &WorldBundle, names: &[String]) -> Option<(Vec3, Vec3)> {
    let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    for s in bundle.world.scene.shapes.iter() {
        let Some(id) = &s.object else { continue };
        if !composition::matches(names, id) {
            continue;
        }
        for k in 0..8 {
            let c = Vec3::new(
                if k & 1 == 0 { s.min[0] } else { s.max[0] },
                if k & 2 == 0 { s.min[1] } else { s.max[1] },
                if k & 4 == 0 { s.min[2] } else { s.max[2] },
            );
            let p = s.placement.model.transform_point3(c);
            lo = lo.min(p);
            hi = hi.max(p);
        }
    }
    lo.x.is_finite().then_some((lo, hi))
}

#[allow(clippy::too_many_arguments)]
fn search(
    bundle: &mut WorldBundle,
    terrain: &TerrainProxy,
    base: &GateCamera,
    desc: &CompositionDesc,
    a: &Args,
    clip: (f32, f32),
    build_ms: f64,
) -> Result<Value> {
    let (lo, hi) = object_bounds(bundle, &desc.subject).context("no shape matches the composition subject ids")?;
    let c = (lo + hi) * 0.5;
    let ext = hi - lo;
    let base_eye = Vec3::from(base.eye);
    let base_d = Vec3::new(base_eye.x - c.x, 0.0, base_eye.z - c.z);
    let base_yaw = base_d.z.atan2(base_d.x);
    let dist = a.distance.unwrap_or([base_d.length() * 0.6, base_d.length() * 1.3]);
    let fov = a.fov.unwrap_or_else(|| {
        let f = base.fov_y_rad.to_degrees();
        [f * 0.8, f * 1.25]
    });
    let mut rng = Rng(a.seed);
    let t0 = std::time::Instant::now();
    let mut scored: Vec<(f64, GateCamera, composition::Report)> = Vec::new();
    let eval = |bundle: &mut WorldBundle, cam: GateCamera, scored: &mut Vec<(f64, GateCamera, composition::Report)>| {
        bundle.world.update_lod(Vec3::from(cam.eye));
        let frame = shot_proxy::render(bundle, terrain, &cam, desc, a.size, clip);
        let r = composition::evaluate(&frame, desc);
        // A camera buried in geometry right in front of the lens is not a shot.
        let centre = frame.depth[(frame.height / 2 * frame.width + frame.width / 2) as usize];
        let blocked = if centre < 1.5 { 5.0 } else { 0.0 };
        scored.push((r.penalty + blocked, cam, r));
    };
    let make = |rng: &mut Rng, yaw: f32, d: f32, up: f32, fov_deg: f32| -> GateCamera {
        // Stand on land: step toward the subject until the ground is above the water.
        let mut d = d;
        let (mut x, mut z) = (c.x + yaw.cos() * d, c.z + yaw.sin() * d);
        while terrain.height(x, z) < terrain.water_level + 0.4 && d > 8.0 {
            d -= 2.0;
            x = c.x + yaw.cos() * d;
            z = c.z + yaw.sin() * d;
        }
        let g = terrain.height(x, z).max(terrain.water_level);
        let side = Vec3::new(-yaw.sin(), 0.0, yaw.cos());
        let tgt = c + side * (rng.f() - 0.5) * ext.x.max(ext.z) * 0.5 + Vec3::Y * ext.y * rng.range([-0.15, 0.35]);
        let mut cam = base.clone();
        cam.eye = [x, g + up, z];
        cam.target = tgt.to_array();
        cam.fov_y_rad = fov_deg.to_radians();
        cam
    };
    let n_global = (a.samples * 3 / 4).max(1);
    for _ in 0..n_global {
        let yaw = base_yaw + (rng.f() - 0.5) * 2.0 * a.yaw_span.to_radians();
        let d = rng.range(dist);
        let up = rng.range(a.height);
        let f = rng.range(fov);
        let cam = make(&mut rng, yaw, d, up, f);
        eval(bundle, cam, &mut scored);
    }
    // Refine around the four best.
    scored.sort_by(|x, y| x.0.total_cmp(&y.0));
    let seeds: Vec<GateCamera> = scored.iter().take(4).map(|s| s.1.clone()).collect();
    let per = (a.samples - n_global) / seeds.len().max(1);
    for s in &seeds {
        for _ in 0..per {
            let e = Vec3::from(s.eye);
            let mut cam = s.clone();
            let jitter = Vec3::new(rng.f() - 0.5, 0.0, rng.f() - 0.5) * dist[1] * 0.08;
            let (x, z) = (e.x + jitter.x, e.z + jitter.z);
            let up = (e.y - terrain.height(e.x, e.z).max(terrain.water_level)).clamp(a.height[0], a.height[1]);
            cam.eye = [x, terrain.height(x, z).max(terrain.water_level) + up + (rng.f() - 0.5) * 0.6, z];
            let t = Vec3::from(s.target) + Vec3::new(rng.f() - 0.5, rng.f() - 0.5, rng.f() - 0.5) * ext.y * 0.15;
            cam.target = t.to_array();
            cam.fov_y_rad = (s.fov_y_rad.to_degrees() + (rng.f() - 0.5) * 4.0).clamp(fov[0], fov[1]).to_radians();
            eval(bundle, cam, &mut scored);
        }
    }
    let evaluated = scored.len();
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    scored.sort_by(|x, y| x.0.total_cmp(&y.0));
    // Baseline: the camera as authored.
    let (base_report, base_png) = lint_one(bundle, terrain, base, desc, a, &format!("{}-current", base.name))?;
    let mut ranked = Vec::new();
    for (k, (score, cam, report)) in scored.iter().take(a.top).enumerate() {
        let png = match &a.out {
            Some(_) => lint_one(bundle, terrain, cam, desc, a, &format!("{}-rank{}", base.name, k + 1))?.1,
            None => None,
        };
        ranked.push(json!({
            "rank": k + 1,
            "score": score,
            "pass": report.pass,
            // Paste-ready world camera fields.
            "camera": {
                "name": base.name,
                "eye": cam.eye.map(|v| (v * 100.0).round() / 100.0),
                "target": cam.target.map(|v| (v * 100.0).round() / 100.0),
                "fov_deg": (cam.fov_y_rad.to_degrees() * 10.0).round() / 10.0,
            },
            "checks": report.checks,
            "proxy_png": png,
        }));
    }
    Ok(json!({
        "kind": "shot_search",
        "path": "cpu_proxy",
        "camera": base.name,
        "subject_bounds": [lo.to_array(), hi.to_array()],
        "evaluated": evaluated,
        "search_ms": ms,
        "build_ms": build_ms,
        "size": a.size,
        "current": {"score": base_report.penalty, "pass": base_report.pass, "checks": base_report.checks, "proxy_png": base_png},
        "ranked": ranked,
    }))
}
