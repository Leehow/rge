//! P-10 evidence: skinned generated characters in the neutral studio (ADR-026).
//!
//! The studio matches `studio_glb` (gen3d trial): mid-grey ground and background, one sun plus
//! a neutral hemisphere, fixed exposure, AgX, no grading. Frames go through the same draw path
//! as the player window; the skeleton overlay is drawn on the captured frame from the CPU pose
//! (same `Rig::pose` the renderer's palette uses).
//!
//! Usage (GPU commands must run under `logs/gpu-lock.sh`):
//!   anim_studio automap <rig.glb> <height_m> <asset> <out.json>
//!   anim_studio flap <rig.glb> <height_m> <map.json> <flight.json> <out_dir> [frames]
//!   anim_studio walk <rig.glb> <height_m> <idle.glb> <walk.glb> <map.json> <out_dir>
//!                    [<sockets.json> <grips.json> <socket>=<prop_id>:<prop.glb> ...]
//!   anim_studio states <rig.glb> <height_m> <map.json> <flight.json> <routine.json> <out_dir> [<perch_variant.glb>]
//!   anim_studio loco <rig.glb> <height_m> <idle.glb> <walk.glb> <run.glb|-> <map.json> <sockets.json> <grips.json> <out_dir> [<socket>=<id>:<glb> ...]
//!   anim_studio motion <rig.glb> <height_m> <map.json> <flight.json> <out_dir>
//!   anim_studio sockets <rig.glb> <height_m> <map.json> <spec.json> <out.json>
//!   anim_studio retarget <rig.glb> <height_m> <map.json> <out_dir> <clip.glb>...
//!                    (8-frame side, front and back contact sheets per clip; clip name from the GLB)
//!   anim_studio cost <rig.glb> <height_m> <map.json> <flight.json> <width> <height> <frames>
use agf_assets::skinned_glb;
use agf_core::{
    Mode, Placement, Scene, Shape,
    animation::Rig,
    clip_mix::{ClipEntry, ClipMix},
    flight::{FlightDriver, FlightParams},
    mesh::Mesh,
    skeleton::{Resolved, SkeletonMap},
};
use agf_render::{Atmosphere, Environment, Graphics, PostFx, Renderer, SceneLightingExt};
use anyhow::{Context, Result, bail};
use glam::{Mat4, Vec3};
use image::{Rgb, RgbImage};
use std::{path::Path, sync::Arc};

fn setup(r: &mut Renderer, size: [u32; 2]) -> Result<()> {
    r.resize(size)?;
    r.clear_rgba = [0.215, 0.215, 0.215, 1.0];
    r.environment = Some(Environment { azimuth: 0.72, elevation: -0.72, illuminance: 24_000.0, ambient: 90.0, shadows: true });
    r.set_lighting_ext(SceneLightingExt {
        lights: vec![],
        atmosphere: Atmosphere {
            hemi_enabled: true,
            sky_color: [0.42, 0.44, 0.47],
            ground_color: [0.30, 0.30, 0.30],
            env_spec_strength: 0.5,
            fog_color: [0.215, 0.215, 0.215],
            fog_density: 0.0,
            fog_height_falloff: 0.0,
            fog_start: 1000.0,
            ..Default::default()
        },
    });
    r.set_post_fx(PostFx { enabled: true, exposure: 1.4, bloom_threshold: 100.0, bloom_intensity: 0.0, contrast: 1.0, saturation: 1.0, temperature: 0.0, vignette: 0.0, agx: true, look: None });
    r.set_vfx(Vec::new());
    Ok(())
}

struct Shot {
    focus: Vec3,
    dist: f32,
    yaw: f32,
    pitch: f32,
}

fn camera(shot: &Shot, size: [u32; 2]) -> agf_core::Camera {
    let pose = agf_core::camera::Pose {
        projection: agf_core::camera::Projection::Perspective,
        focus: agf_core::camera::Focus { u: shot.focus.x, v: shot.focus.z, h: shot.focus.y },
        distance: shot.dist,
        yaw_rad: shot.yaw,
        pitch_rad: shot.pitch,
        ortho_height: shot.dist,
        fov_y_rad: 0.72,
        near: 0.05,
        far: shot.dist * 20.0 + 200.0,
        controls: agf_core::camera::Controls { min_distance: 0.1, max_distance: 5000.0, min_ortho_height: 0.5, max_ortho_height: 1000.0, min_pitch_rad: -1.4, max_pitch_rad: 0.6 },
    };
    pose.camera(Mode::Diorama, size)
}

fn render(r: &mut Renderer, stage: &Scene, cam: agf_core::Camera, size: [u32; 2], t: f32) -> Result<RgbImage> {
    r.time_seconds = t;
    r.camera = Some(cam);
    let sub = r.draw(stage, Mode::Diorama, [0, 0, size[0], size[1]], false, None, None)?;
    r.gpu.wait(sub)?;
    let cap = r.capture()?;
    let mut img = RgbImage::new(size[0], size[1]);
    for y in 0..size[1] {
        for x in 0..size[0] {
            let o = ((y * cap.size[0] + x) * 4) as usize;
            img.put_pixel(x, y, Rgb([cap.pixels[o], cap.pixels[o + 1], cap.pixels[o + 2]]));
        }
    }
    Ok(img)
}

fn ground(span: f32) -> Shape {
    Shape {
        placement: Placement { model: Mat4::from_translation(Vec3::new(-span * 6.0, -0.1, -span * 6.0)) * Mat4::from_scale(Vec3::new(span * 12.0, 0.1, span * 12.0)), ..Default::default() },
        min: [0.; 3],
        max: [1.; 3],
        color: [0.215, 0.215, 0.215, 1.0],
        object: None,
        cell: None,
    }
}

fn subject(mesh: &Arc<Mesh>, model: Mat4) -> Shape {
    Shape {
        placement: Placement { mesh: Some(Arc::clone(mesh)), model, ..Default::default() },
        min: mesh.bounds[0],
        max: mesh.bounds[1],
        color: [1.; 4],
        object: Some("subject".into()),
        cell: None,
    }
}

/// Normalise (skinned path) and load a rigged GLB at `height` metres.
fn load_rigged(glb: &[u8], height: f32) -> Result<Mesh> {
    let (norm, report) = agf_assets::mesh_gen::normalize_glb(glb, Some(height))?;
    eprintln!("normalised: {}", serde_json::to_string(&report["skin"])?);
    agf_assets::model::load(&norm, None, |u| bail!("external {u}"))
}

fn read_map(path: &str, rig: &Rig) -> Result<Resolved> {
    SkeletonMap::from_json(&std::fs::read(path).with_context(|| format!("read {path}"))?)?.resolve(rig)
}

/// Draw a line with a 2-pixel pen.
fn line(img: &mut RgbImage, a: [f32; 2], b: [f32; 2], c: Rgb<u8>) {
    let n = ((b[0] - a[0]).abs().max((b[1] - a[1]).abs()).ceil() as usize).clamp(1, 8000);
    for i in 0..=n {
        let t = i as f32 / n as f32;
        let (x, y) = (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let (px, py) = (x as i64 + dx, y as i64 + dy);
            if px >= 0 && py >= 0 && (px as u32) < img.width() && (py as u32) < img.height() {
                img.put_pixel(px as u32, py as u32, c);
            }
        }
    }
}
fn disc(img: &mut RgbImage, p: [f32; 2], r: f32, c: Rgb<u8>) {
    let ri = r.ceil() as i64;
    for dy in -ri..=ri {
        for dx in -ri..=ri {
            if ((dx * dx + dy * dy) as f32) <= r * r {
                let (px, py) = (p[0] as i64 + dx, p[1] as i64 + dy);
                if px >= 0 && py >= 0 && (px as u32) < img.width() && (py as u32) < img.height() {
                    img.put_pixel(px as u32, py as u32, c);
                }
            }
        }
    }
}

/// Skeleton overlay: bones as lines, joints as discs, coloured by role (spine/neck/head white,
/// left limbs cyan, right limbs orange, tail green, unmapped grey).
fn overlay(img: &mut RgbImage, rig: &Rig, map: &Resolved, world: &[Mat4], model: Mat4, cam: &agf_core::Camera) {
    let mut colour = vec![Rgb([150u8, 150, 150]); rig.nodes.len()];
    let mut set = |ids: &[usize], c: [u8; 3]| ids.iter().for_each(|i| colour[*i] = Rgb(c));
    set(&map.spine, [255, 255, 255]);
    set(&map.neck, [255, 255, 255]);
    set(&map.head.into_iter().collect::<Vec<_>>(), [255, 230, 80]);
    set(&map.tail, [90, 230, 110]);
    for (side, c) in [(0, [60, 220, 255]), (1, [255, 150, 50])] {
        for limb in [&map.wings[side], &map.arms[side]].into_iter().flatten() {
            set(&limb.0, c);
            for f in &limb.1 {
                set(f, c);
            }
        }
        set(&map.legs[side], c);
    }
    let joints: Vec<usize> = rig.bindings.iter().map(|b| b.0).collect();
    let p = |i: usize| cam.project(model.transform_point3(world[i].w_axis.truncate()).to_array());
    for &j in &joints {
        let mut at = rig.nodes[j].parent;
        while let Some(q) = at {
            if joints.contains(&q) {
                line(img, p(q), p(j), colour[j]);
                break;
            }
            at = rig.nodes[q].parent;
        }
    }
    for &j in &joints {
        disc(img, p(j), 4.0, Rgb([20, 20, 20]));
        disc(img, p(j), 2.6, colour[j]);
    }
}

fn grid(frames: &[RgbImage], cols: u32) -> RgbImage {
    let (w, h) = (frames[0].width(), frames[0].height());
    let rows = (frames.len() as u32).div_ceil(cols);
    let mut out = RgbImage::from_pixel(w * cols, h * rows, Rgb([0, 0, 0]));
    for (i, f) in frames.iter().enumerate() {
        image::imageops::replace(&mut out, f, ((i as u32 % cols) * w) as i64, ((i as u32 / cols) * h) as i64);
    }
    out
}

fn save_jpeg(img: &RgbImage, path: &Path) -> Result<()> {
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut f, 88).encode_image(img)?;
    println!("wrote {}", path.display());
    Ok(())
}

fn gpu() -> Result<Renderer> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None).context("GPU_UNAVAILABLE")?;
    Renderer::new(gpu, [960, 720], None)
}

/// A copy of `mesh` (parts share their textures) with a flight driver of `params`.
fn with_flight(mesh: &Mesh, map: &Resolved, params: &FlightParams) -> Result<Arc<Mesh>> {
    let mut rig = mesh.rig.clone().context("no rig")?;
    rig.driver = Some(Arc::new(FlightDriver::new(&rig, map.clone(), params.clone())?));
    Ok(Arc::new(Mesh {
        rig: Some(rig),
        parts: mesh.parts.iter().map(|p| agf_core::mesh::Part { weather_masks: p.weather_masks.clone(), vertices: p.vertices.clone(), indices: p.indices.clone(), material: p.material.clone() }).collect(),
        bounds: mesh.bounds,
        ..Default::default()
    }))
}

/// Flap evidence: one wingbeat in 8 frames from the side and three-quarter views, plus banked
/// flap and banked glide variants, each with a skeleton-overlay twin; 30 fps video frames.
/// The whole creature (bind bounds grown by the wing sweep) fills about 70 % of the cell.
fn flap(a: &[String]) -> Result<()> {
    let (base, map, params) = flight_mesh(&a[0..4])?;
    let out = Path::new(&a[4]);
    std::fs::create_dir_all(out)?;
    let frames: usize = a.get(5).map_or(Ok(8), |s| s.parse())?;
    let size = [960, 720];
    let mut r = gpu()?;
    setup(&mut r, size)?;
    let (lo, hi) = (Vec3::from(base.bounds[0]), Vec3::from(base.bounds[1]));
    let span = (hi - lo).max_element();
    let lift = Vec3::Y * span * 0.35;
    let model = Mat4::from_translation(lift);
    let centre = (lo + hi) * 0.5 + lift;
    // Bounding sphere of the bind bounds, grown for the wing sweep; 70 % of the cell height.
    let radius = (hi - lo).length() * 0.5 * 1.08;
    let dist = radius / (0.72f32 * 0.5).tan() / 0.7;
    let f = map.forward;
    let side_yaw = f.x.atan2(f.z) + std::f32::consts::FRAC_PI_2;
    let period = 1.0 / params.flap_hz.max(1e-3);
    let t0 = 12.0;
    let variants: Vec<(&str, FlightParams, f32, f32)> = vec![
        ("side", params.clone(), side_yaw, -0.1),
        ("three_quarter", params.clone(), side_yaw + 0.8, -0.32),
        ("bank_flap", FlightParams { bank_deg: 25.0, ..params.clone() }, side_yaw + 0.8, -0.32),
        ("bank_glide", FlightParams { glide: 0.9, bank_deg: 25.0, ..params.clone() }, side_yaw + 0.8, -0.32),
    ];
    for (name, p, yaw, pitch) in &variants {
        let mesh = if *name == "side" || *name == "three_quarter" { base.clone() } else { with_flight(&base, &map, p)? };
        let rig = mesh.rig.as_ref().unwrap();
        let stage = Scene { visibility: None, bounds: [-span * 6.0, -span * 6.0, span * 6.0, span * 6.0], shapes: Arc::from([ground(span), subject(&mesh, model)]) };
        let cam = camera(&Shot { focus: centre, dist, yaw: *yaw, pitch: *pitch }, size);
        let mut plain = Vec::new();
        let mut bones = Vec::new();
        for k in 0..frames {
            let t = t0 + period * k as f32 / frames as f32;
            let img = render(&mut r, &stage, cam, size, t)?;
            let mut o = img.clone();
            overlay(&mut o, rig, &map, &rig.world(&rig.pose(None, t)), model, &cam);
            plain.push(img);
            bones.push(o);
        }
        save_jpeg(&grid(&plain, 4), &out.join(format!("wyvern_flap_strip_{name}.jpg")))?;
        save_jpeg(&grid(&bones, 4), &out.join(format!("wyvern_flap_skeleton_{name}.jpg")))?;
    }
    // Video frames: three cycles at 30 fps from the three-quarter view.
    let vid = out.join("frames");
    std::fs::create_dir_all(&vid)?;
    let stage = Scene { visibility: None, bounds: [-span * 6.0, -span * 6.0, span * 6.0, span * 6.0], shapes: Arc::from([ground(span), subject(&base, model)]) };
    let cam = camera(&Shot { focus: centre, dist, yaw: side_yaw + 0.8, pitch: -0.32 }, size);
    let n = (period * 3.0 * 30.0).round() as usize;
    for k in 0..n {
        render(&mut r, &stage, cam, size, t0 + k as f32 / 30.0)?.save(vid.join(format!("f{k:04}.png")))?;
    }
    println!("video frames {n} in {}", vid.display());
    Ok(())
}

fn flight_mesh(args: &[String]) -> Result<(Arc<Mesh>, Resolved, FlightParams)> {
    let mut mesh = load_rigged(&std::fs::read(&args[0])?, args[1].parse()?)?;
    let rig = mesh.rig.as_ref().context("no rig")?;
    let map = read_map(&args[2], rig)?;
    let params: FlightParams = serde_json::from_slice(&std::fs::read(&args[3])?)?;
    let driver = FlightDriver::new(rig, map.clone(), params.clone())?;
    mesh.rig.as_mut().unwrap().driver = Some(Arc::new(driver));
    // Membrane flutter (secondary motion, auto-detected between the finger chains).
    let soft = agf_core::soft::Soft::attach(&mut mesh, &map, agf_core::soft::SoftDesc::default())?;
    eprintln!("soft regions: {soft:?}");
    mesh.rig.as_mut().unwrap().soft = Some(soft);
    Ok((Arc::new(mesh), map, params))
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(String::as_str) {
        Some("automap") => {
            let mesh = load_rigged(&std::fs::read(&a[1])?, a[2].parse()?)?;
            let map = agf_core::skeleton::auto_map(mesh.rig.as_ref().context("no rig")?, &a[3])?;
            std::fs::write(&a[4], serde_json::to_string_pretty(&map)? + "\n")?;
            println!("{}", serde_json::to_string_pretty(&map)?);
        }
        Some("flap") => flap(&a[1..])?,
        Some("walk") => walk(&a[1..])?,
        Some("sockets") => sockets(&a[1..])?,
        Some("motion") => motion_views(&a[1..])?,
        Some("states") => states(&a[1..])?,
        Some("softcheck") => {
            // softcheck <rig.glb> <height> <map.json>: auto-detected soft regions (CPU only).
            let mut mesh = load_rigged(&std::fs::read(&a[1])?, a[2].parse()?)?;
            let map = read_map(&a[3], mesh.rig.as_ref().unwrap())?;
            let soft = agf_core::soft::Soft::attach(&mut mesh, &map, agf_core::soft::SoftDesc::default())?;
            println!("{soft:?}");
        }
        Some("loco") => loco(&a[1..])?,
        Some("retarget") => retarget_sheets(&a[1..])?,
        Some("cost") => cost(&a[1..])?,
        _ => bail!("usage: anim_studio automap|flap|walk|cost ..."),
    }
    Ok(())
}

/// Idle -> walk crossfade, walk played in place with its root motion moving the actor along a
/// straight path at the clip speed; strips with and without the skeleton, foot-slide CSV.
fn walk(a: &[String]) -> Result<()> {
    let height: f32 = a[1].parse()?;
    let base = std::fs::read(&a[0])?;
    let idle = std::fs::read(&a[2])?;
    let walk = std::fs::read(&a[3])?;
    let merged = skinned_glb::merge_clips(&base, &[(&idle, Some("idle")), (&walk, Some("walk"))])?;
    let mut mesh = load_rigged(&merged, height)?;
    let rig = mesh.rig.as_ref().context("no rig")?;
    let map = read_map(&a[4], rig)?;
    let out = Path::new(&a[5]);
    std::fs::create_dir_all(out)?;
    let idle_i = rig.clips.iter().position(|c| c.name == "idle").context("idle clip")?;
    let walk_i = rig.clips.iter().position(|c| c.name == "walk").context("walk clip")?;
    let fade_at = 1.0;
    let schedule = vec![
        ClipEntry { clip: idle_i, at_s: 0.0, fade_s: 0.0, speed: 1.0 },
        ClipEntry { clip: walk_i, at_s: fade_at, fade_s: 0.5, speed: 1.0 },
    ];
    let root = map.pelvis;
    let mix = ClipMix::new(rig, schedule.clone(), root, true)?;
    let baked = ClipMix::new(rig, schedule, root, false)?;
    let motion = mix.motion(walk_i);
    eprintln!("walk root motion: {:?} over {} s = {:.3} m/s", motion.displacement, motion.duration, motion.speed());
    let fwd = if motion.displacement.length() > 1e-3 { motion.direction() } else { Vec3::Z };
    let mix = Arc::new(mix);
    let rig_copy = rig.clone();
    mesh.rig.as_mut().unwrap().driver = Some(mix.clone());
    let mesh = Arc::new(mesh);
    // Actor transform: travel along `fwd` by the integrated clip speed.
    let actor = |t: f32| Mat4::from_translation(fwd * mix.distance(t));

    // Foot slide: world foot (ankle) and toe positions, in place + actor travel vs baked clip.
    let mut csv = String::from("t,weight_walk,left_x,left_y,left_z,right_x,right_y,right_z,baked_left_x,baked_left_z,speed\n");
    let feet: Vec<usize> = map.legs.iter().filter_map(|l| l.get(l.len().saturating_sub(2)).copied()).collect();
    anyhow::ensure!(feet.len() == 2, "map needs two legs");
    let mut samples: [Vec<(f32, Vec3)>; 2] = [vec![], vec![]];
    let mut baked_samples: [Vec<(f32, Vec3)>; 2] = [vec![], vec![]];
    let rig_b = { let mut r = rig_copy.clone(); r.driver = Some(Arc::new(baked)); r };
    let rig_m = mesh.rig.as_ref().unwrap();
    let dt = 1.0 / 120.0;
    let mut t = fade_at + 0.5 + 0.2;
    let end = t + motion.duration * 2.0;
    while t <= end {
        let w = rig_m.world(&rig_m.pose(None, t));
        let wb = rig_b.world(&rig_b.pose(None, t));
        let mut row = vec![t, mix.weights(t).last().map_or(0.0, |x| x.1)];
        for (s, &f) in feet.iter().enumerate() {
            let p = actor(t).transform_point3(w[f].w_axis.truncate());
            samples[s].push((t, p));
            baked_samples[s].push((t, wb[f].w_axis.truncate()));
            row.extend([p.x, p.y, p.z]);
        }
        row.extend([baked_samples[0].last().unwrap().1.x, baked_samples[0].last().unwrap().1.z, mix.speed(t)]);
        csv += &(row.iter().map(|v| format!("{v:.5}")).collect::<Vec<_>>().join(",") + "\n");
        t += dt;
    }
    std::fs::write(out.join("fighter_foot_slide.csv"), csv)?;
    let mut summary = serde_json::json!({"walk_speed_m_s": motion.speed(), "walk_displacement_m": motion.displacement.to_array(), "duration_s": motion.duration});
    for (s, name) in [(0, "left"), (1, "right")] {
        let (mean, peak, frac) = agf_core::clip_mix::foot_slide(&samples[s], 0.03);
        summary[name] = serde_json::json!({"planted_mean_m_s": mean, "planted_peak_m_s": peak, "planted_fraction": frac});
        let (bm, bp, _) = agf_core::clip_mix::foot_slide(&baked_samples[s], 0.03);
        summary[format!("{name}_baked_clip")] = serde_json::json!({"planted_mean_m_s": bm, "planted_peak_m_s": bp});
    }
    std::fs::write(out.join("fighter_foot_slide.json"), serde_json::to_string_pretty(&summary)? + "\n")?;
    println!("{}", serde_json::to_string_pretty(&summary)?);

    // Attachments: props in sockets (bone socket x prop grip inverse), ordinary shapes after
    // the subject, moved every frame from the CPU pose.
    let mut props: Vec<Shape> = Vec::new();
    let mut atts: Vec<agf_core::attach::Attachment> = Vec::new();
    if a.len() > 8 {
        let set: agf_core::attach::SocketSet = serde_json::from_slice(&std::fs::read(&a[6])?)?;
        let grips: agf_core::attach::GripSet = serde_json::from_slice(&std::fs::read(&a[7])?)?;
        for spec in &a[8..] {
            let (socket, rest) = spec.split_once('=').context("socket=prop_id:prop.glb")?;
            let (id, path) = rest.split_once(':').context("socket=prop_id:prop.glb")?;
            let prop = Arc::new(agf_assets::model::load(&std::fs::read(path)?, None, |u| bail!("external {u}"))?);
            let grip = grips.grips.get(id).with_context(|| format!("no grip for {id}"))?.matrix();
            let s = agf_core::attach::resolve(rig_m, &set.sockets, socket)?;
            atts.push(agf_core::attach::Attachment { parent: 1, shape: 2 + props.len(), socket: s, grip });
            props.push(subject(&prop, Mat4::IDENTITY));
        }
    }
    let stage_at = |t: f32, model: Mat4, span: f32| -> Scene {
        let mut shapes = vec![ground(span), subject(&mesh, model)];
        shapes.extend(props.iter().cloned());
        agf_core::attach::update(&mut shapes, &atts, t);
        Scene { visibility: None, bounds: [-span * 6.0, -span * 6.0, span * 6.0, span * 6.0], shapes: Arc::from(shapes) }
    };
    let suffix = if atts.is_empty() { "" } else { "_armed" };
    let size = [720, 900];
    let mut r = gpu()?;
    setup(&mut r, size)?;
    let span = height * 4.0;
    let mut plain = Vec::new();
    let mut bones = Vec::new();
    // Idle (2 frames), crossfade (2), walk (4): the camera tracks the actor from the side.
    let times = [0.2f32, 0.7, 1.15, 1.35, 1.8, 1.8 + motion.duration * 0.25, 1.8 + motion.duration * 0.5, 1.8 + motion.duration * 0.75];
    for &t in &times {
        let model = actor(t);
        let stage = stage_at(t, model, span);
        let focus = model.transform_point3(Vec3::Y * height * 0.5);
        let side = fwd.cross(Vec3::Y);
        let yaw = side.x.atan2(side.z);
        let cam = camera(&Shot { focus, dist: height * 2.4, yaw, pitch: -0.12 }, size);
        let img = render(&mut r, &stage, cam, size, t)?;
        let mut o = img.clone();
        overlay(&mut o, rig_m, &map, &rig_m.world(&rig_m.pose(None, t)), model, &cam);
        plain.push(img);
        bones.push(o);
    }
    save_jpeg(&grid(&plain, 4), &out.join(format!("fighter_idle_walk_strip{suffix}.jpg")))?;
    save_jpeg(&grid(&bones, 4), &out.join(format!("fighter_idle_walk_skeleton{suffix}.jpg")))?;
    Ok(())
}

/// Turn a design-time socket spec (bone, placement and axis directions in the character's rest
/// frame) into manifest sockets (bone-local offsets). Spec entries:
/// `{"bone": .., "at": [forward, up, left] metres from the bone, "y": [f, u, l], "z": [f, u, l]}`
/// where `y`/`z` are the wanted socket axes in the rest pose (`z` is orthogonalised).
fn sockets(a: &[String]) -> Result<()> {
    let mesh = load_rigged(&std::fs::read(&a[0])?, a[1].parse()?)?;
    let rig = mesh.rig.as_ref().context("no rig")?;
    let map = read_map(&a[2], rig)?;
    let spec: serde_json::Value = serde_json::from_slice(&std::fs::read(&a[3])?)?;
    let world = rig.world(&rig.rest_pose());
    let (f, u) = (map.forward, map.up);
    let l = u.cross(f).normalize();
    let v = |x: &serde_json::Value| -> Result<Vec3> {
        let c: Vec<f32> = serde_json::from_value(x.clone())?;
        Ok(f * c[0] + u * c[1] + l * c[2])
    };
    let mut out = std::collections::BTreeMap::new();
    for (name, e) in spec["sockets"].as_object().context("spec.sockets")? {
        let bone_name = e["bone"].as_str().context("bone")?;
        let bone = rig.nodes.iter().position(|n| n.name == bone_name).with_context(|| format!("bone {bone_name}"))?;
        let frame = agf_core::attach::bone_frame(&world, bone);
        let y = v(&e["y"])?.normalize();
        let z = v(&e["z"])?;
        let z = (z - y * z.dot(y)).normalize();
        let x = y.cross(z);
        let want = Mat4::from_cols(x.extend(0.0), y.extend(0.0), z.extend(0.0), (frame.w_axis.truncate() + v(&e["at"])?).extend(1.0));
        let local = frame.inverse() * want;
        let (_, r, t) = local.to_scale_rotation_translation();
        let (ex, ey, ez) = r.to_euler(glam::EulerRot::XYZ);
        out.insert(
            name.clone(),
            agf_core::attach::SocketDesc {
                bone: bone_name.into(),
                offset: agf_core::attach::Frame { translation: t.to_array(), rotation_deg: [ex, ey, ez].map(f32::to_degrees), scale: 1.0 },
            },
        );
    }
    let set = agf_core::attach::SocketSet {
        schema: agf_core::attach::SOCKETS_SCHEMA.into(),
        asset: spec["asset"].as_str().unwrap_or("").into(),
        sockets: out,
        notes: vec![format!("generated by anim_studio sockets from {}", a[3])],
    };
    std::fs::write(&a[4], serde_json::to_string_pretty(&set)? + "\n")?;
    println!("{}", serde_json::to_string_pretty(&set)?);
    Ok(())
}

/// Frame cost at `width x height`: the flapping wyvern (skinned, palette updated every frame)
/// against the same mesh with the rig removed (static vertex path), averaged over `frames`.
fn cost(a: &[String]) -> Result<()> {
    let (mesh, _, params) = flight_mesh(&a[0..4])?;
    let size = [a[4].parse()?, a[5].parse()?];
    let frames: usize = a[6].parse()?;
    let mut still: Mesh = serde_json::from_value(serde_json::to_value(&*mesh)?)?;
    still.rig = None;
    let still = Arc::new(still);
    let mut r = gpu()?;
    setup(&mut r, size)?;
    let (lo, hi) = (Vec3::from(mesh.bounds[0]), Vec3::from(mesh.bounds[1]));
    let span = (hi - lo).max_element();
    let cam = camera(&Shot { focus: (lo + hi) * 0.5, dist: span * 1.6, yaw: 0.8, pitch: -0.3 }, size);
    let mut result = serde_json::json!({"size": size, "frames": frames, "vertices": mesh.parts.iter().map(|p| p.vertices.len()).sum::<usize>(), "joints": mesh.rig.as_ref().unwrap().bindings.len(), "flap_hz": params.flap_hz});
    // CPU pose + palette evaluation.
    let rig = mesh.rig.as_ref().unwrap();
    let t = std::time::Instant::now();
    for k in 0..frames {
        std::hint::black_box(rig.palette(None, 12.0 + k as f32 / 60.0));
    }
    result["cpu_pose_palette_ms"] = serde_json::json!(t.elapsed().as_secs_f64() * 1e3 / frames as f64);
    for (name, m) in [("static", &still), ("skinned", &mesh), ("static_again", &still), ("skinned_again", &mesh)] {
        let stage = Scene { visibility: None, bounds: [-span * 6.0, -span * 6.0, span * 6.0, span * 6.0], shapes: Arc::from([ground(span), subject(m, Mat4::IDENTITY)]) };
        for k in 0..5 {
            render(&mut r, &stage, cam, size, 12.0 + k as f32 / 60.0)?;
        }
        let start = std::time::Instant::now();
        for k in 0..frames {
            r.time_seconds = 12.0 + k as f32 / 60.0;
            r.camera = Some(cam);
            let sub = r.draw(&stage, Mode::Diorama, [0, 0, size[0], size[1]], false, None, None)?;
            r.gpu.wait(sub)?;
        }
        result[name] = serde_json::json!(start.elapsed().as_secs_f64() * 1e3 / frames as f64);
    }
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}

/// Motion-vector debug views: the flapping wyvern at four phases, each frame rendered after the
/// previous one 1/30 s earlier; velocity shown as hue (direction) and brightness (magnitude in
/// render pixels, 8 px = full), unwritten pixels dark grey. Writes a strip next to the colour
/// frames and a JSON with per-frame statistics.
fn motion_views(a: &[String]) -> Result<()> {
    let (mesh, map, params) = flight_mesh(&a[0..4])?;
    let out = Path::new(&a[4]);
    std::fs::create_dir_all(out)?;
    let size = [960, 720];
    let mut r = gpu()?;
    setup(&mut r, size)?;
    r.motion_vectors = true;
    let (lo, hi) = (Vec3::from(mesh.bounds[0]), Vec3::from(mesh.bounds[1]));
    let span = (hi - lo).max_element();
    let lift = Vec3::Y * span * 0.35;
    let model = Mat4::from_translation(lift);
    let radius = (hi - lo).length() * 0.5 * 1.08;
    let dist = radius / (0.72f32 * 0.5).tan() / 0.7;
    let f = map.forward;
    let yaw = f.x.atan2(f.z) + std::f32::consts::FRAC_PI_2 + 0.8;
    let cam = camera(&Shot { focus: (lo + hi) * 0.5 + lift, dist, yaw, pitch: -0.32 }, size);
    let stage = Scene { visibility: None, bounds: [-span * 6.0, -span * 6.0, span * 6.0, span * 6.0], shapes: Arc::from([ground(span), subject(&mesh, model)]) };
    let period = 1.0 / params.flap_hz;
    let mut frames = Vec::new();
    let mut stats = Vec::new();
    for k in 0..4 {
        let t = 12.0 + period * k as f32 / 4.0;
        render(&mut r, &stage, cam, size, t - 1.0 / 30.0)?;
        let colour = render(&mut r, &stage, cam, size, t)?;
        let (msize, mv) = r.capture_motion()?.context("motion target not written")?;
        let mut img = RgbImage::new(msize[0], msize[1]);
        let (mut written, mut moving, mut peak) = (0usize, 0usize, 0f32);
        for (i, p) in mv.iter().enumerate() {
            let (x, y) = (i as u32 % msize[0], i as u32 / msize[0]);
            if p[2] < 0.5 {
                let c = colour.get_pixel(x.min(colour.width() - 1), y.min(colour.height() - 1)).0;
                img.put_pixel(x, y, Rgb(c.map(|v| v / 4)));
                continue;
            }
            written += 1;
            let px = Vec3::new(p[0] * msize[0] as f32, p[1] * msize[1] as f32, 0.0);
            let m = px.length();
            peak = peak.max(m);
            if m > 0.25 {
                moving += 1;
            }
            let h = (px.y.atan2(px.x) / std::f32::consts::TAU).rem_euclid(1.0) * 6.0;
            let v = (m / 8.0).clamp(0.08, 1.0);
            // HSV (s = 1) -> RGB.
            let rgb = [5.0f32, 3.0, 1.0].map(|n| {
                let k = (n + h).rem_euclid(6.0);
                let w = v - v * k.min(4.0 - k).clamp(0.0, 1.0);
                (w * 255.0) as u8
            });
            img.put_pixel(x, y, Rgb(rgb));
        }
        stats.push(serde_json::json!({"t": t, "written_px": written, "moving_px": moving, "peak_px": peak}));
        frames.push(colour);
        frames.push(img);
    }
    save_jpeg(&grid(&frames, 4), &out.join("wyvern_motion_vectors.jpg"))?;
    std::fs::write(out.join("wyvern_motion_vectors.json"), serde_json::to_string_pretty(&stats)? + "\n")?;
    println!("{}", serde_json::to_string_pretty(&stats)?);
    Ok(())
}

fn boxy(min: Vec3, max: Vec3, color: [f32; 4]) -> Shape {
    Shape {
        placement: Placement { model: Mat4::from_translation(min) * Mat4::from_scale(max - min), ..Default::default() },
        min: [0.; 3],
        max: [1.; 3],
        color,
        object: None,
        cell: None,
    }
}

/// Flight state machine evidence: a routine (`{"states": [...], "period_s": ..}`) on the
/// wyvern; per state an 8-frame strip (with skeleton twin) from the side, a roof block under
/// the perch (foot IK onto its top, tail over its back edge), the body raised along a simple
/// lift profile in the flying states (the actor transform's job in a world).
fn states(a: &[String]) -> Result<()> {
    let (base, map, params) = flight_mesh(&a[0..4])?;
    let routine: serde_json::Value = serde_json::from_slice(&std::fs::read(&a[4])?)?;
    let keys: Vec<agf_core::flight::StateKey> = serde_json::from_value(routine["states"].clone())?;
    let period: Option<f32> = serde_json::from_value(routine["period_s"].clone())?;
    let out = Path::new(&a[5]);
    std::fs::create_dir_all(out)?;
    let mut rig = base.rig.clone().context("no rig")?;
    let idles: Vec<agf_core::flight::PerchIdle> = serde_json::from_value(routine["perch_idles"].clone()).unwrap_or_default();
    let seed = routine["idle_seed"].as_u64().unwrap_or(0) as u32;
    let driver = Arc::new(FlightDriver::new(&rig, map.clone(), params.clone())?.with_states(keys.clone(), period)?.with_perch_idles(idles, seed));
    let (lo, hi) = (Vec3::from(base.bounds[0]), Vec3::from(base.bounds[1]));
    let span = (hi - lo).max_element();
    // The roof top is at `roof_y` in the world; the model sits on it (ground 0 in rig space)
    // and rises from there in the flying states.
    let roof_y = (hi.y - lo.y) * 0.5;
    driver.set_ground(Some(0.0));
    rig.driver = Some(driver.clone());
    let mesh = Arc::new(Mesh {
        rig: Some(rig),
        parts: base.parts.iter().map(|p| agf_core::mesh::Part { weather_masks: p.weather_masks.clone(), vertices: p.vertices.clone(), indices: p.indices.clone(), material: p.material.clone() }).collect(),
        bounds: base.bounds,
        ..Default::default()
    });
    let rig = mesh.rig.as_ref().unwrap();
    let f = map.forward;
    let left = Vec3::Y.cross(f).normalize();
    let side_yaw = f.x.atan2(f.z) + std::f32::consts::FRAC_PI_2;
    let size = [960, 720];
    let mut r = gpu()?;
    setup(&mut r, size)?;
    // Roof: under the body, its back edge just behind the hips so the tail hangs over it.
    let pelvis = rig.world(&rig.rest_pose())[map.pelvis].w_axis.truncate();
    let back = pelvis - f * span * 0.08;
    let corners = [back - left * span * 0.6, back + f * span * 0.9 + left * span * 0.6];
    let roof = boxy(Vec3::new(corners[0].x.min(corners[1].x), -0.1, corners[0].z.min(corners[1].z)), Vec3::new(corners[0].x.max(corners[1].x), roof_y, corners[0].z.max(corners[1].z)), [0.32, 0.25, 0.2, 1.0]);
    let pelvis = pelvis + Vec3::Y * roof_y;
    let _ = pelvis;
    let lift = span * 0.45;
    let state_at = |t: f32| keys.iter().rposition(|k| k.at_s <= t).map(|i| (keys[i].state, t - keys[i].at_s, keys.get(i + 1).map_or(period.unwrap_or(t + 1.0), |n| n.at_s) - keys[i].at_s));
    use agf_core::flight::FlightState as S;
    let ramp = |u: f32| (u.clamp(0.0, 1.0) * std::f32::consts::PI).cos() * -0.5 + 0.5;
    let height = |t: f32| match state_at(t) {
        Some((S::Perch, _, _)) | None => 0.0,
        Some((S::Takeoff, l, len)) => lift * ramp((l / len - 0.3) / 0.7),
        Some((S::Land, l, len)) => lift * (1.0 - ramp(l / (len * 0.65))),
        Some((S::Dive, l, len)) => lift * (1.0 - 0.5 * ramp(l / len)),
        _ => lift,
    };
    let radius = (hi - lo).length() * 0.5;
    let dist = radius / (0.72f32 * 0.5).tan() / 0.75;
    let mut summary = Vec::new();
    for (i, k) in keys.iter().enumerate() {
        let end = keys.get(i + 1).map_or(period.unwrap_or(k.at_s + 3.0), |n| n.at_s);
        let name = format!("{:?}", k.state).to_lowercase();
        if summary.iter().any(|(n, _): &(String, f32)| *n == name) {
            continue;
        }
        let mut plain = Vec::new();
        let mut bones = Vec::new();
        for f8 in 0..8 {
            let t = k.at_s + (end - k.at_s) * (f8 as f32 + 0.5) / 8.0;
            let y = height(t);
            let model = Mat4::from_translation(Vec3::Y * (roof_y + y));
            let mut shapes = vec![ground(span), subject(&mesh, model)];
            shapes.push(roof.clone());
            let stage = Scene { visibility: None, bounds: [-span * 6.0, -span * 6.0, span * 6.0, span * 6.0], shapes: Arc::from(shapes) };
            let cam = camera(&Shot { focus: (lo + hi) * 0.5 + Vec3::Y * (roof_y + lift * 0.45), dist: dist * 1.05, yaw: side_yaw + 0.35, pitch: -0.12 }, size);
            let img = render(&mut r, &stage, cam, size, t)?;
            let mut o = img.clone();
            overlay(&mut o, rig, &map, &rig.world(&rig.pose(None, t)), model, &cam);
            plain.push(img);
            bones.push(o);
        }
        save_jpeg(&grid(&plain, 4), &out.join(format!("wyvern_state_{name}.jpg")))?;
        save_jpeg(&grid(&bones, 4), &out.join(format!("wyvern_state_{name}_skeleton.jpg")))?;
        summary.push((name, k.at_s));
    }
    // Perch idles: one strip per kind found in the first perch (8 frames across the idle).
    let mut idle_list: Vec<(agf_core::flight::IdleKind, f32, f32)> = Vec::new();
    let mut tt = 0.0f32;
    while tt < period.unwrap_or(30.0) {
        if let Some((kind, u, start)) = driver.idle_at(tt)
            && !idle_list.iter().any(|(k, _, _)| *k == kind)
        {
            let dur = if u > 0.0 { (tt - start) / u } else { 2.0 };
            idle_list.push((kind, start, dur));
        }
        tt += 0.05;
    }
    for (kind, start, dur) in &idle_list {
        let name = format!("{kind:?}").to_lowercase();
        let mut plain = Vec::new();
        for f8 in 0..8 {
            let t = start + dur * (f8 as f32 + 0.5) / 8.0;
            let model = Mat4::from_translation(Vec3::Y * roof_y);
            let stage = Scene { visibility: None, bounds: [-span * 6.0, -span * 6.0, span * 6.0, span * 6.0], shapes: Arc::from(vec![ground(span), subject(&mesh, model), roof.clone()]) };
            let head = rig.world(&rig.pose(None, t))[map.head.unwrap_or(map.pelvis)].w_axis.truncate() + Vec3::Y * roof_y;
            let pel = rig.world(&rig.pose(None, t))[map.pelvis].w_axis.truncate() + Vec3::Y * roof_y;
            let cam = camera(&Shot { focus: (head + pel) * 0.5, dist: span * 0.85, yaw: side_yaw + 0.5, pitch: -0.18 }, size);
            plain.push(render(&mut r, &stage, cam, size, t)?);
        }
        save_jpeg(&grid(&plain, 4), &out.join(format!("wyvern_idle_{name}.jpg")))?;
    }
    // Foot contact on the roof during the perch: lowest leg-tip height vs the roof top.
    let mut contact = Vec::new();
    for k in keys.iter().filter(|k| k.state == S::Perch) {
        for n in 0..20 {
            let t = k.at_s + k.blend_s + 0.1 * n as f32;
            let w = rig.world(&rig.pose(None, t));
            // Model sits on the roof: rig-space height of the leg tips above the rig ground (0).
            let tips: Vec<f32> = map.legs.iter().filter_map(|l| l.last()).map(|&j| w[j].w_axis.y).collect();
            contact.push(tips);
        }
    }
    // Perch variant comparison: the separately generated perched mesh, scaled to the posed
    // flight rig's perch height, side by side with the posed flight rig.
    if let Some(path) = a.get(6) {
        let t = keys.iter().find(|k| k.state == S::Perch).map_or(2.0, |k| k.at_s + 2.0);
        let w = rig.world(&rig.pose(None, t));
        let joints: Vec<usize> = rig.bindings.iter().map(|b| b.0).collect();
        let (ylo, yhi) = joints.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |a, j| (a.0.min(w[*j].w_axis.y), a.1.max(w[*j].w_axis.y)));
        let variant = Arc::new(load_rigged(&std::fs::read(path)?, (yhi - ylo) * 1.15)?);
        let model = Mat4::from_translation(Vec3::Y * roof_y);
        let offset = left * span * 0.9;
        let mut shapes = vec![ground(span), subject(&mesh, model), roof.clone(), subject(&variant, Mat4::from_translation(Vec3::Y * roof_y + offset))];
        shapes.push(boxy(Vec3::new(corners[0].x.min(corners[1].x), -0.1, corners[0].z.min(corners[1].z)) + offset, Vec3::new(corners[0].x.max(corners[1].x), roof_y, corners[0].z.max(corners[1].z)) + offset, [0.32, 0.25, 0.2, 1.0]));
        let stage = Scene { visibility: None, bounds: [-span * 6.0, -span * 6.0, span * 6.0, span * 6.0], shapes: Arc::from(shapes) };
        let mut views = Vec::new();
        for yaw in [side_yaw, side_yaw + 0.8, side_yaw + std::f32::consts::PI] {
            let cam = camera(&Shot { focus: Vec3::Y * (roof_y + (yhi - ylo) * 0.5) + offset * 0.5 + f * span * 0.1, dist: span * 1.6, yaw, pitch: -0.15 }, size);
            views.push(render(&mut r, &stage, cam, size, t)?);
        }
        save_jpeg(&grid(&views, 3), &out.join("wyvern_perch_compare.jpg"))?;
    }
    std::fs::write(out.join("wyvern_states.json"), serde_json::to_string_pretty(&serde_json::json!({"states": summary, "roof_y": roof_y, "perch_leg_tip_minus_roof": contact}))? + "\n")?;
    Ok(())
}

/// Controller-style locomotion evidence: speed ramps idle -> walk -> run (walk stand-in) ->
/// walk -> idle at 60 Hz, the actor moving by the commanded speed; the head looks at a point
/// circling overhead (the dragon stand-in). Strip with skeleton twin and a foot-slide summary.
fn loco(a: &[String]) -> Result<()> {
    let height: f32 = a[1].parse()?;
    let has_run = a[4] != "-";
    let (idle_b, walk_b) = (std::fs::read(&a[2])?, std::fs::read(&a[3])?);
    let run_b = if has_run { std::fs::read(&a[4])? } else { Vec::new() };
    let mut clips: Vec<(&[u8], Option<&str>)> = vec![(&idle_b, Some("idle")), (&walk_b, Some("walk"))];
    if has_run {
        clips.push((&run_b, Some("run")));
    }
    let merged = skinned_glb::merge_clips(&std::fs::read(&a[0])?, &clips)?;
    let a = &a[1..];
    let mut mesh = load_rigged(&merged, height)?;
    let smap = SkeletonMap::from_json(&std::fs::read(&a[4])?)?;
    let desc: agf_core::actor_motion::MotionDesc = serde_json::from_value(serde_json::json!({
        "locomotion": if has_run { serde_json::json!({"idle": "idle", "walk": "walk", "run": "run"}) } else { serde_json::json!({"idle": "idle", "walk": "walk"}) },
        "look_at": {}
    }))?;
    let motion = agf_core::actor_motion::ActorMotion::new(mesh.rig.as_ref().unwrap(), &desc, Some(&smap))?;
    mesh.rig.as_mut().unwrap().driver = motion.driver.clone();
    // Secondary motion (surcoat hem, hair), auto-detected from the skeleton and geometry.
    let resolved = smap.resolve(mesh.rig.as_ref().unwrap())?;
    let soft = agf_core::soft::Soft::attach(&mut mesh, &resolved, agf_core::soft::SoftDesc::default())?;
    eprintln!("soft regions: {soft:?}");
    mesh.rig.as_mut().unwrap().soft = Some(soft.clone());
    let mesh = Arc::new(mesh);
    let rig_m = mesh.rig.as_ref().unwrap();
    let map = smap.resolve(rig_m)?;
    let out = Path::new(&a[7]);
    std::fs::create_dir_all(out)?;
    let set: agf_core::attach::SocketSet = serde_json::from_slice(&std::fs::read(&a[5])?)?;
    let grips: agf_core::attach::GripSet = serde_json::from_slice(&std::fs::read(&a[6])?)?;
    let mut props = Vec::new();
    let mut atts = Vec::new();
    for spec in &a[8..] {
        let (socket, rest) = spec.split_once('=').context("socket=prop_id:prop.glb")?;
        let (id, path) = rest.split_once(':').context("socket=prop_id:prop.glb")?;
        let prop = Arc::new(agf_assets::model::load(&std::fs::read(path)?, None, |u| bail!("external {u}"))?);
        let grip = grips.grips.get(id).with_context(|| format!("no grip for {id}"))?.matrix();
        atts.push(agf_core::attach::Attachment { parent: 1, shape: 2 + props.len(), socket: agf_core::attach::resolve(rig_m, &set.sockets, socket)?, grip });
        props.push(subject(&prop, Mat4::IDENTITY));
    }
    let loco_h = motion.locomotion.clone().unwrap();
    let (walk, run) = loco_h.speeds();
    // Commanded speed profile (s -> m/s).
    let total = 9.0f32;
    let cmd = |t: f32| -> f32 {
        let k = |a: f32, b: f32| ((t - a) / (b - a)).clamp(0.0, 1.0);
        walk * k(1.0, 2.0) + (run - walk) * k(3.5, 4.5) - (run - walk) * k(6.0, 6.8) - walk * k(7.5, 8.3)
    };
    let fwd = map.forward;
    // The look target circles above and ahead of the actor (world space).
    let target = |t: f32, pos: Vec3| pos + Vec3::new((t * 0.7).cos() * 8.0, 6.0, (t * 0.7).sin() * 8.0);
    let dt = 1.0 / 60.0;
    let mut x = 0.0f32;
    let mut frames: Vec<(f32, Mat4)> = Vec::new();
    let mut feet: [Vec<(f32, Vec3)>; 2] = [vec![], vec![]];
    let toes: Vec<usize> = map.legs.iter().filter_map(|l| l.get(l.len().saturating_sub(2)).copied()).collect();
    let mut samples_at: Vec<f32> = (0..8).map(|i| 0.5 + i as f32 * (total - 1.0) / 7.0).collect();
    samples_at.reverse();
    let mut t = 0.0f32;
    let mut speeds = Vec::new();
    let mut soft_ms: Vec<f64> = Vec::new();
    while t < total {
        let v = cmd(t);
        motion.set_locomotion(v, 0.0, dt, 1.0);
        x += v * dt;
        t += dt;
        let model = Mat4::from_translation(fwd * x);
        let tgt = target(t, model.w_axis.truncate());
        motion.set_look_target(Some(Arc::new(move |_| Some((tgt, model)))));
        soft.set_actor_transform(model);
        let ts = std::time::Instant::now();
        std::hint::black_box(rig_m.palette(None, t));
        soft_ms.push(ts.elapsed().as_secs_f64() * 1e3);
        let w = rig_m.world(&rig_m.pose(None, t));
        for (s, &j) in toes.iter().enumerate() {
            feet[s].push((t, model.transform_point3(w[j].w_axis.truncate())));
        }
        speeds.push(v);
        if samples_at.last().is_some_and(|s| t >= *s) {
            samples_at.pop();
            frames.push((t, model));
        }
    }
    soft_ms.sort_by(f64::total_cmp);
    let hem = soft.displacements().iter().map(|d| d.length()).fold(0.0f32, f32::max);
    let mut summary = serde_json::json!({"soft": {"vertices_per_region": soft.vertices, "extra_palette": agf_core::animation::SoftBody::count(&*soft), "cpu_pose_palette_soft_ms_median": soft_ms[soft_ms.len() / 2], "last_max_displacement_m": hem}, "walk_speed_m_s": walk, "run_speed_m_s": run, "run_clip": has_run, "note": "look-at target set per frame as a constant (smoothing restarts); see unit tests for the smoothed path"});
    for (s, name) in [(0, "left"), (1, "right")] {
        let (mean, peak, frac) = agf_core::clip_mix::foot_slide(&feet[s], 0.03);
        summary[name] = serde_json::json!({"planted_mean_m_s": mean, "planted_peak_m_s": peak, "planted_fraction": frac});
    }
    let tag = if has_run { "" } else { "_standin" };
    std::fs::write(out.join(format!("fighter_locomotion{tag}.json")), serde_json::to_string_pretty(&summary)? + "\n")?;
    println!("{}", serde_json::to_string_pretty(&summary)?);
    // Render the captured frames by replaying the controller to each time (state is driven).
    let size = [720, 900];
    let mut r = gpu()?;
    setup(&mut r, size)?;
    let span = height * 4.0;
    let mut plain = Vec::new();
    let mut bones = Vec::new();
    let replay = Arc::clone(&loco_h);
    let _ = replay;
    // Re-run the input sequence, stopping at each frame time.
    let motion2 = agf_core::actor_motion::ActorMotion::new(rig_m, &desc, Some(&smap))?;
    let mut rig2 = rig_m.clone();
    rig2.driver = motion2.driver.clone();
    let mesh2 = Arc::new(Mesh { rig: Some(rig2), parts: mesh.parts.iter().map(|p| agf_core::mesh::Part { weather_masks: p.weather_masks.clone(), vertices: p.vertices.clone(), indices: p.indices.clone(), material: p.material.clone() }).collect(), bounds: mesh.bounds, ..Default::default() });
    let rig2 = mesh2.rig.as_ref().unwrap();
    // Actor position along the walk axis at time t (same integration as above).
    let frames_x = |t: f32| {
        let mut x = 0.0f32;
        let mut s = 0.0f32;
        while s < t - 1e-4 {
            x += cmd(s) * dt;
            s += dt;
        }
        x
    };
    let mut t = 0.0f32;
    for (ft, model) in &frames {
        while t < *ft - 1e-4 {
            motion2.set_locomotion(cmd(t), 0.0, dt, 1.0);
            t += dt;
            // Keep the cloth simulation stepping between the rendered frames.
            let xm = frames_x(t);
            soft.set_actor_transform(Mat4::from_translation(fwd * xm));
            std::hint::black_box(rig2.palette(None, t));
        }
        soft.set_actor_transform(*model);
        let tgt = target(*ft, model.w_axis.truncate());
        let m = *model;
        motion2.set_look_target(Some(Arc::new(move |_| Some((tgt, m)))));
        let mut shapes = vec![ground(span), subject(&mesh2, *model)];
        shapes.extend(props.iter().cloned());
        agf_core::attach::update(&mut shapes, &atts, *ft);
        shapes.push(boxy(tgt - Vec3::splat(0.25), tgt + Vec3::splat(0.25), [0.9, 0.3, 0.2, 1.0]));
        let stage = Scene { visibility: None, bounds: [-span * 6.0, -span * 6.0, span * 6.0, span * 6.0], shapes: Arc::from(shapes) };
        let side = fwd.cross(Vec3::Y);
        let cam = camera(&Shot { focus: model.transform_point3(Vec3::Y * height * 0.55), dist: height * 2.6, yaw: side.x.atan2(side.z) + 0.5, pitch: -0.1 }, size);
        let img = render(&mut r, &stage, cam, size, *ft)?;
        let mut o = img.clone();
        overlay(&mut o, rig2, &map, &rig2.world(&rig2.pose(None, *ft)), *model, &cam);
        plain.push(img);
        bones.push(o);
    }
    save_jpeg(&grid(&plain, 4), &out.join(format!("fighter_locomotion_strip{tag}.jpg")))?;
    save_jpeg(&grid(&bones, 4), &out.join(format!("fighter_locomotion_skeleton{tag}.jpg")))?;
    Ok(())
}


/// Retargeted-clip evidence: each clip GLB merged onto the rig by joint name, 8 frames over one
/// clip cycle from the side and from the front, with skeleton-overlay twins. The camera follows
/// the hips horizontally (the clips keep their root motion).
fn retarget_sheets(a: &[String]) -> Result<()> {
    let height: f32 = a[1].parse()?;
    let base = std::fs::read(&a[0])?;
    let out = Path::new(&a[3]);
    std::fs::create_dir_all(out)?;
    let clips: Vec<Vec<u8>> = a[4..].iter().map(std::fs::read).collect::<std::io::Result<_>>()?;
    let refs: Vec<(&[u8], Option<&str>)> = clips.iter().map(|c| (c.as_slice(), None)).collect();
    let merged = skinned_glb::merge_clips(&base, &refs)?;
    let mesh = Arc::new(load_rigged(&merged, height)?);
    let rig = mesh.rig.as_ref().context("no rig")?;
    let map = read_map(&a[2], rig)?;
    let size = [480, 600];
    let mut r = gpu()?;
    setup(&mut r, size)?;
    let span = height * 4.0;
    let f = map.forward;
    let side = f.cross(Vec3::Y);
    for (ci, clip) in rig.clips.iter().enumerate() {
        // Camera yaw convention: yaw = atan2(d.x, d.z) puts the camera on the -d side.
        for (view, yaw) in [("side", side.x.atan2(side.z)), ("front", (-f.x).atan2(-f.z)), ("back", f.x.atan2(f.z))] {
            let (mut plain, mut bones) = (Vec::new(), Vec::new());
            for k in 0..8 {
                let t = clip.duration * k as f32 / 8.0;
                let play = agf_core::animation::Playback { clip: ci, speed: 1.0, looping: false, start: 0.0 };
                let pose = rig.pose(Some(play), t);
                let world = rig.world(&pose);
                let hips = world[map.pelvis].w_axis.truncate();
                let mut placed = Mesh { rig: Some({ let mut q = rig.clone(); q.driver = None; q }), parts: mesh.parts.iter().map(|p| agf_core::mesh::Part { weather_masks: p.weather_masks.clone(), vertices: p.vertices.clone(), indices: p.indices.clone(), material: p.material.clone() }).collect(), bounds: mesh.bounds, ..Default::default() };
                // Freeze the pose at `t` whatever time the renderer asks for.
                placed.rig.as_mut().unwrap().driver = Some(Arc::new(Frozen(pose.clone())));
                let placed = Arc::new(placed);
                let stage = Scene { visibility: None, bounds: [-span * 6.0, -span * 6.0, span * 6.0, span * 6.0], shapes: Arc::from([ground(span), subject(&placed, Mat4::IDENTITY)]) };
                let focus = Vec3::new(hips.x, height * 0.5, hips.z);
                let cam = camera(&Shot { focus, dist: height * 2.3, yaw, pitch: -0.1 }, size);
                let img = render(&mut r, &stage, cam, size, t)?;
                let mut o = img.clone();
                overlay(&mut o, rig, &map, &world, Mat4::IDENTITY, &cam);
                plain.push(img);
                bones.push(o);
            }
            save_jpeg(&grid(&plain, 4), &out.join(format!("{}_{view}.jpg", clip.name)))?;
            save_jpeg(&grid(&bones, 4), &out.join(format!("{}_{view}_skeleton.jpg", clip.name)))?;
        }
    }
    Ok(())
}

#[derive(Debug)]
struct Frozen(agf_core::animation::Pose);
impl agf_core::animation::PoseDriver for Frozen {
    fn drive(&self, _: &Rig, _: f32, pose: &mut agf_core::animation::Pose) {
        *pose = self.0.clone();
    }
}
