//! GPU integration, determinism, scale & slope parity suite for GPU-SCATTER slice 2 (`claude/gpu-scatter-s2`).
//!
//! Marked `#[ignore]` so `--no-gpu` CPU test runs never touch the GPU. Run on a GPU host:
//!   cargo test --release -p agf-client --test gpu_scatter_s2 -- --ignored --nocapture
//!
//! Verifies on real GPU hardware:
//! 1. HARD determinism: two back-to-back independent ON-state runs (fresh `Graphics` + `Renderer`,
//!    fresh pipelines and GPU buffers) produce 0 px difference (`changed_pixels == 0, max_abs == 0`)
//!    AND bit-for-bit identical `GrassInstance` buffers in exact UNSORTED order on both
//!    `road_approach` and `hero_lakeside`.
//! 2. Deterministic overflow handling: when `max_instances` is deliberately capped below
//!    `total_requested`, both independent runs report identical `total_requested`, `overflow_count`,
//!    exact UNSORTED `GrassInstance` buffers (nearest-tile-first truncation), and 0 px difference.
//! 3. Scale & slope parity vs CPU OFF baseline: computes and exports same-camera OFF (CPU) vs
//!    ON (GPU) grass density (`/m^2`), height histograms, `pos_scale.w` distributions, and maximum
//!    placed terrain slope for both `road_approach` and `hero_lakeside`. Asserts zero blades on
//!    slopes steeper than the CPU meadow limit (34 deg + 0.5 deg tolerance) and bounded meadow scale.
//! 4. `world_hot` uniform-tier `hot == cold` 0 px parity and `"gpu_scatter"` hardware pass timing.
//!
//! Set `AGF_HOT_RELOAD_EVIDENCE_DIR=<dir>` to emit `gpu_scatter_s2.json` and review PNGs.
use agf_client::{
    outdoor_world::{RivervaleWorld, TimeOfDay},
    scene_gate::GateCamera,
    world_builder::{self, WorldBundle},
    world_hot::{HotWorld, RebuildTier},
    world_scatter::is_grass_scatter_rule,
};
use agf_core::Mode;
use agf_render::{AutoExposure, DrawIndexedIndirectGpu, GrassInstance, Graphics, Renderer};
use anyhow::{Context, Result};
use glam::{Mat4, Vec3, Vec4};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

const WIDTH: u32 = 1024;
const HEIGHT: u32 = 576;
const SAMPLES: u32 = 4;

fn root() -> PathBuf {
    agf_assets::tools_root()
}

fn evidence_dir() -> Option<PathBuf> {
    let raw = std::env::var("AGF_HOT_RELOAD_EVIDENCE_DIR").ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let p = PathBuf::from(trimmed);
    let abs = if p.is_absolute() { p } else { root().join(p) };
    std::fs::create_dir_all(&abs).ok()?;
    Some(abs)
}

fn gate_cam(name: &'static str, eye: [f32; 3], target: [f32; 3], fov_deg: f32) -> GateCamera {
    GateCamera {
        name,
        time: TimeOfDay::Daylight,
        hour: None,
        eye,
        target,
        fov_y_rad: fov_deg.to_radians(),
        hero: true,
        exposure_bias_ev: 0.0,
        lut: None,
        lut_strength: 1.0,
        composition: None,
        dof: None,
        rig: None,
        light_rig: None,
    }
}

fn apply_world(r: &mut Renderer, bundle: &WorldBundle, world: &RivervaleWorld) {
    r.set_clouds(world.clouds);
    r.set_cloud_occluders(&world.actor_spheres());
    r.set_outdoor(Some(Arc::clone(&world.outdoor)));
    r.set_surface(world.surface.clone());
    r.environment = Some(world.environment);
    r.clear_rgba = [0.02, 0.03, 0.05, 1.0];
    r.set_lighting_ext(world.lighting_ext.clone());
    r.set_post_fx(world.post_fx);
    r.set_vfx(world.base_vfx.clone());
    r.set_gi(bundle.gi.clone());
    r.set_grade(agf_render::Grade::default());
    r.set_auto_exposure(AutoExposure {
        enabled: false,
        ..Default::default()
    });
    r.profile_skip = 0;
    r.surface_profile_skip = 0;
}

fn capture_world_with_warmup(
    r: &mut Renderer,
    bundle: &WorldBundle,
    world: &RivervaleWorld,
    cam: &GateCamera,
    clip: (f32, f32),
    warmup: usize,
) -> Result<Vec<u8>> {
    let mut w = world.clone();
    w.animate(4.0);
    w.update_lod(Vec3::from(cam.eye));
    apply_world(r, bundle, &w);
    r.time_seconds = 4.0;
    r.camera = Some(cam.pose_range(clip.0, clip.1).camera(Mode::Diorama, [WIDTH, HEIGHT]));
    r.reset_temporal_history();
    let full = [0, 0, WIDTH, HEIGHT];
    // Match `scene_gate` cloud temporal warm-up when volumetric clouds are active.
    if warmup > 0 && w.clouds.active() {
        let mut last = None;
        for _ in 0..warmup {
            last = Some(r.draw(&w.scene, Mode::Diorama, full, false, None, None)?);
        }
        if let Some(t) = last {
            r.gpu.wait(t)?;
        }
    }
    let ticket = r.draw(&w.scene, Mode::Diorama, full, false, None, None)?;
    r.gpu.wait(ticket)?;
    Ok(r.capture()?.pixels)
}

fn capture_world(
    r: &mut Renderer,
    bundle: &WorldBundle,
    world: &RivervaleWorld,
    cam: &GateCamera,
    clip: (f32, f32),
) -> Result<Vec<u8>> {
    capture_world_with_warmup(r, bundle, world, cam, clip, 32)
}

fn capture_cam(
    r: &mut Renderer,
    bundle: &WorldBundle,
    cam: &GateCamera,
    clip: (f32, f32),
) -> Result<Vec<u8>> {
    capture_world(r, bundle, &bundle.world, cam, clip)
}

fn pixel_diff_with_samples(a: &[u8], b: &[u8]) -> (usize, u8, f64, Vec<(u32, u32, [u8; 3], [u8; 3])>) {
    assert_eq!(a.len(), b.len());
    let mut changed = 0usize;
    let mut max_abs = 0u8;
    let mut sum = 0u64;
    let mut samples = Vec::new();
    for (idx, (pa, pb)) in a.chunks_exact(4).zip(b.chunks_exact(4)).enumerate() {
        let mut any = false;
        for c in 0..3 {
            let d = pa[c].abs_diff(pb[c]);
            if d > 0 {
                any = true;
            }
            max_abs = max_abs.max(d);
            sum += u64::from(d);
        }
        if any {
            changed += 1;
            if samples.len() < 16 {
                let x = (idx as u32) % WIDTH;
                let y = (idx as u32) / WIDTH;
                samples.push((x, y, [pa[0], pa[1], pa[2]], [pb[0], pb[1], pb[2]]));
            }
        }
    }
    let mean_abs = sum as f64 / (a.len() / 4 * 3).max(1) as f64;
    (changed, max_abs, mean_abs, samples)
}

fn pixel_diff(a: &[u8], b: &[u8]) -> (usize, u8, f64) {
    let (c, m, mean, _) = pixel_diff_with_samples(a, b);
    (c, m, mean)
}

fn instance_bits(instances: &[GrassInstance]) -> Vec<[u32; 8]> {
    instances
        .iter()
        .map(|inst| {
            [
                inst.pos_scale[0].to_bits(),
                inst.pos_scale[1].to_bits(),
                inst.pos_scale[2].to_bits(),
                inst.pos_scale[3].to_bits(),
                inst.yaw_kind_var[0].to_bits(),
                inst.yaw_kind_var[1].to_bits(),
                inst.yaw_kind_var[2].to_bits(),
                inst.yaw_kind_var[3].to_bits(),
            ]
        })
        .collect()
}

fn write_png(path: &std::path::Path, rgba: &[u8]) -> Result<()> {
    let img = image::RgbaImage::from_raw(WIDTH, HEIGHT, rgba.to_vec())
        .context("rgba image dimensions")?;
    img.save(path)?;
    Ok(())
}

/// Normalized inward-pointing frustum planes matching `agf_render::terrain_chunks::frustum_planes`.
fn camera_frustum_planes(cam: &GateCamera, clip: (f32, f32)) -> [Vec4; 6] {
    let view = Mat4::look_at_rh(Vec3::from(cam.eye), Vec3::from(cam.target), Vec3::Y);
    let proj = Mat4::perspective_rh(cam.fov_y_rad, WIDTH as f32 / HEIGHT as f32, clip.0, clip.1);
    let vp = proj * view;
    let r = [vp.row(0), vp.row(1), vp.row(2), vp.row(3)];
    let raw = [
        r[3] + r[0], // left
        r[3] - r[0], // right
        r[3] + r[1], // bottom
        r[3] - r[1], // top
        r[2],        // near (wgpu z in [0, 1])
        r[3] - r[2], // far
    ];
    raw.map(|p| {
        let len = p.truncate().length();
        if len > 1e-6 { p / len } else { p }
    })
}

fn sphere_in_frustum(planes: &[Vec4; 6], center: Vec3, radius: f32) -> bool {
    planes
        .iter()
        .all(|p| p.truncate().dot(center) + p.w >= -radius)
}

/// Exact CPU terrain slope (degrees) matching `agf_assets::scatter::Scatterer::normal` (`e = 0.5 m`).
fn terrain_slope_deg(bundle: &WorldBundle, x: f32, z: f32) -> f32 {
    let e = 0.5f32;
    let n = Vec3::new(
        bundle.terrain(x - e, z) - bundle.terrain(x + e, z),
        2.0 * e,
        bundle.terrain(x, z - e) - bundle.terrain(x, z + e),
    )
    .normalize_or(Vec3::Y);
    n.y.clamp(-1.0, 1.0).acos().to_degrees()
}

/// Exact rendered tip height (metres) of a `GrassInstance` matching `build_grass_tuft_mesh` + `outdoor.wgsl::grass_vs`.
fn grass_instance_tip_height_m(inst: &GrassInstance) -> f32 {
    let scale = inst.pos_scale[3].max(0.05);
    let kind = inst.yaw_kind_var[1];
    let h_scale = inst.yaw_kind_var[3].max(0.1);
    let h_mult = if (0.5..1.5).contains(&kind) {
        1.35
    } else if (1.5..2.5).contains(&kind) {
        1.18
    } else if kind >= 2.5 {
        0.96
    } else {
        1.0
    };
    1.08 * scale * h_scale * h_mult
}

/// Visible eligible ground area (m^2) inside `cam`'s frustum, `field.rect`, `radius_m`, and `max_slope_deg`.
fn visible_eligible_area_m2(
    bundle_on: &WorldBundle,
    cam: &GateCamera,
    planes: &[Vec4; 6],
    radius_m: f32,
    max_slope_deg: f32,
) -> f64 {
    let Some(gpu_grass) = bundle_on.world.outdoor.gpu_grass.as_ref() else {
        return 0.0;
    };
    let field = &gpu_grass.field;
    let rect = field.rect;
    let step = 1.0f32;
    let mut area = 0.0f64;
    let mut z = rect[1] + 0.5 * step;
    while z < rect[3] {
        let mut x = rect[0] + 0.5 * step;
        while x < rect[2] {
            let d = (x - cam.eye[0]).hypot(z - cam.eye[2]);
            if d <= radius_m {
                let u = ((x - rect[0]) / (rect[2] - rect[0]).max(1e-3)).clamp(0.0, 1.0);
                let v = ((z - rect[1]) / (rect[3] - rect[1]).max(1e-3)).clamp(0.0, 1.0);
                let ix = ((u * (field.width - 1) as f32).round() as u32).min(field.width - 1);
                let iz = ((v * (field.height - 1) as f32).round() as u32).min(field.height - 1);
                let m = field.mask[(iz * field.width + ix) as usize];
                if m[2] > 5 {
                    let y = bundle_on.terrain(x, z);
                    if y >= bundle_on.water_level + 0.06
                        && terrain_slope_deg(bundle_on, x, z) <= max_slope_deg
                        && sphere_in_frustum(planes, Vec3::new(x, y + 0.35, z), 0.95)
                    {
                        area += f64::from(step * step);
                    }
                }
            }
            x += step;
        }
        z += step;
    }
    area
}

struct GrassDistribution {
    count: usize,
    density_per_m2: f64,
    bins_m: [(&'static str, usize); 7],
    mean_height_m: f64,
    p50_height_m: f64,
    p95_height_m: f64,
    max_height_m: f64,
    meadow_max_height_m: f64,
    scale_min: f64,
    scale_mean: f64,
    scale_max: f64,
    max_slope_deg: f64,
    steep_gt_34_5_deg: usize,
    by_kind: [usize; 4],
}

impl GrassDistribution {
    fn from_samples(
        samples: &[(f32, f32, f32, usize)], // (tip_height_m, pos_scale, slope_deg, kind_0..3)
        visible_area_m2: f64,
    ) -> Self {
        let mut heights: Vec<f32> = samples.iter().map(|s| s.0).collect();
        heights.sort_by(f32::total_cmp);
        let mut bins = [
            ("0.0-0.2", 0usize),
            ("0.2-0.4", 0usize),
            ("0.4-0.6", 0usize),
            ("0.6-0.8", 0usize),
            ("0.8-1.0", 0usize),
            ("1.0-1.5", 0usize),
            ("1.5+", 0usize),
        ];
        let mut sum_h = 0.0f64;
        let mut sum_s = 0.0f64;
        let mut s_min = f64::INFINITY;
        let mut s_max = 0.0f64;
        let mut max_slope = 0.0f64;
        let mut steep = 0usize;
        let mut meadow_max = 0.0f64;
        let mut by_kind = [0usize; 4];
        for &(h, sc, slope, kind) in samples {
            let idx = if h < 0.2 {
                0
            } else if h < 0.4 {
                1
            } else if h < 0.6 {
                2
            } else if h < 0.8 {
                3
            } else if h < 1.0 {
                4
            } else if h < 1.5 {
                5
            } else {
                6
            };
            bins[idx].1 += 1;
            sum_h += f64::from(h);
            sum_s += f64::from(sc);
            s_min = s_min.min(f64::from(sc));
            s_max = s_max.max(f64::from(sc));
            max_slope = max_slope.max(f64::from(slope));
            if slope > 34.5 {
                steep += 1;
            }
            if kind == 0 {
                meadow_max = meadow_max.max(f64::from(h));
            }
            by_kind[kind.min(3)] += 1;
        }
        let n = samples.len();
        let pct = |p: f64| -> f64 {
            if heights.is_empty() {
                0.0
            } else {
                let i = ((heights.len() - 1) as f64 * p).round() as usize;
                f64::from(heights[i.min(heights.len() - 1)])
            }
        };
        Self {
            count: n,
            density_per_m2: if visible_area_m2 > 0.0 {
                n as f64 / visible_area_m2
            } else {
                0.0
            },
            bins_m: bins,
            mean_height_m: if n > 0 { sum_h / n as f64 } else { 0.0 },
            p50_height_m: pct(0.50),
            p95_height_m: pct(0.95),
            max_height_m: heights.last().copied().map_or(0.0, f64::from),
            meadow_max_height_m: meadow_max,
            scale_min: if n > 0 { s_min } else { 0.0 },
            scale_mean: if n > 0 { sum_s / n as f64 } else { 0.0 },
            scale_max: s_max,
            max_slope_deg: max_slope,
            steep_gt_34_5_deg: steep,
            by_kind,
        }
    }

    fn to_json(&self) -> Value {
        let r3 = |v: f64| (v * 1000.0).round() / 1000.0;
        let r2 = |v: f64| (v * 100.0).round() / 100.0;
        let mut hist = serde_json::Map::new();
        for (label, c) in self.bins_m {
            let pct = if self.count > 0 {
                (c as f64 / self.count as f64 * 1000.0).round() / 10.0
            } else {
                0.0
            };
            hist.insert(label.to_owned(), json!({"count": c, "pct": pct}));
        }
        json!({
            "count": self.count,
            "density_per_m2": r3(self.density_per_m2),
            "height_m": {
                "mean": r3(self.mean_height_m),
                "p50": r3(self.p50_height_m),
                "p95": r3(self.p95_height_m),
                "max": r3(self.max_height_m),
                "meadow_max": r3(self.meadow_max_height_m),
                "histogram": hist,
            },
            "pos_scale": {
                "min": r3(self.scale_min),
                "mean": r3(self.scale_mean),
                "max": r3(self.scale_max),
            },
            "max_slope_deg": r2(self.max_slope_deg),
            "steep_gt_34_5_deg": self.steep_gt_34_5_deg,
            "by_kind": {
                "meadow": self.by_kind[0],
                "reed": self.by_kind[1],
                "barley": self.by_kind[2],
                "wildflower": self.by_kind[3],
            },
        })
    }
}

fn collect_cpu_grass_distribution(
    bundle_off: &WorldBundle,
    cam: &GateCamera,
    planes: &[Vec4; 6],
    visible_area_m2: f64,
    radius_m: f32,
) -> (GrassDistribution, usize, usize) {
    let eye = Vec3::from(cam.eye);
    let mut samples: Vec<(f32, f32, f32, usize)> = Vec::new();
    let mut outdoor_vis = 0usize;
    let mut scatter_vis = 0usize;

    for inst in &bundle_off.world.outdoor.grass {
        let p = Vec3::new(inst.pos_scale[0], inst.pos_scale[1], inst.pos_scale[2]);
        if (p.x - eye.x).hypot(p.z - eye.z) > radius_m {
            continue;
        }
        if !sphere_in_frustum(planes, p + Vec3::Y * 0.35, 0.95) {
            continue;
        }
        let h = grass_instance_tip_height_m(inst);
        let slope = terrain_slope_deg(bundle_off, p.x, p.z);
        let kind = (inst.yaw_kind_var[1].round() as usize).min(3);
        samples.push((h, inst.pos_scale[3], slope, kind));
        outdoor_vis += 1;
    }

    for cached in &bundle_off.scatter_cache.rules {
        if !is_grass_scatter_rule(&cached.rule) {
            continue;
        }
        let is_reed = cached.rule.id.contains("reed");
        for item in &cached.items {
            let local_g = item.group.saturating_sub(cached.group_base);
            let Some(group) = cached.groups.get(local_g) else {
                continue;
            };
            let d = item.pos.distance(eye);
            if let Some(&cull_m) = group.switch_m.last()
                && d >= cull_m
            {
                continue;
            }
            if !sphere_in_frustum(planes, item.pos + Vec3::Y * 0.35, 0.95) {
                continue;
            }
            let (sc, _, _) = item.model.to_scale_rotation_translation();
            let mesh_h = group.lods.first().map_or(0.45, |m| m.bounds[1][1]);
            let tip_h = mesh_h * sc.y;
            let slope = terrain_slope_deg(bundle_off, item.pos.x, item.pos.z);
            samples.push((tip_h, sc.y, slope, usize::from(is_reed)));
            scatter_vis += 1;
        }
    }

    (
        GrassDistribution::from_samples(&samples, visible_area_m2),
        outdoor_vis,
        scatter_vis,
    )
}

fn collect_gpu_grass_distribution(
    bundle_on: &WorldBundle,
    instances: &[GrassInstance],
    visible_area_m2: f64,
) -> GrassDistribution {
    let samples: Vec<(f32, f32, f32, usize)> = instances
        .iter()
        .map(|inst| {
            let h = grass_instance_tip_height_m(inst);
            let slope = terrain_slope_deg(bundle_on, inst.pos_scale[0], inst.pos_scale[2]);
            let kind = (inst.yaw_kind_var[1].round() as usize).min(3);
            (h, inst.pos_scale[3], slope, kind)
        })
        .collect();
    GrassDistribution::from_samples(&samples, visible_area_m2)
}

struct RunArtifacts {
    adapter: String,
    road_rgba: Vec<u8>,
    road_args: DrawIndexedIndirectGpu,
    road_inst: Vec<GrassInstance>,
    road_tiles: u32,
    lakeside_rgba: Vec<u8>,
    lakeside_args: DrawIndexedIndirectGpu,
    lakeside_inst: Vec<GrassInstance>,
    lakeside_tiles: u32,
    overflow_rgba: Vec<u8>,
    overflow_args: DrawIndexedIndirectGpu,
    overflow_inst: Vec<GrassInstance>,
    aerial_rgba: Vec<u8>,
    aerial_count: u32,
    gpu_scatter_ms: f64,
    frame_span_ms: f64,
}

fn run_independent_gpu_pass(
    bundle_on: &WorldBundle,
    world_overflow: &RivervaleWorld,
    cam_road: &GateCamera,
    cam_lakeside: &GateCamera,
    cam_aerial: &GateCamera,
    clip: (f32, f32),
    profile_pass: bool,
) -> Result<RunArtifacts> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect_for_timing(&instance, None).context("GPU_UNAVAILABLE")?;
    let info = gpu.adapter.get_info();
    let adapter = format!("{} ({:?})", info.name, info.backend);
    let mut r = Renderer::with_samples(gpu, [WIDTH, HEIGHT], None, SAMPLES)?;
    r.set_temporal(agf_render::Temporal::default());

    let road_rgba = capture_cam(&mut r, bundle_on, cam_road, clip)?;
    let road_args = r
        .read_gpu_scatter_indirect()?
        .context("expected active gpu_scatter on road_approach")?;
    let road_inst = r.read_gpu_scatter_instances()?;
    let road_tiles = r.gpu_scatter_active_tiles();

    let lakeside_rgba = capture_cam(&mut r, bundle_on, cam_lakeside, clip)?;
    let lakeside_args = r
        .read_gpu_scatter_indirect()?
        .context("expected active gpu_scatter on hero_lakeside")?;
    let lakeside_inst = r.read_gpu_scatter_instances()?;
    let lakeside_tiles = r.gpu_scatter_active_tiles();

    let overflow_rgba = capture_world(&mut r, bundle_on, world_overflow, cam_road, clip)?;
    let overflow_args = r
        .read_gpu_scatter_indirect()?
        .context("expected active gpu_scatter on overflow test")?;
    let overflow_inst = r.read_gpu_scatter_instances()?;

    let aerial_rgba = capture_cam(&mut r, bundle_on, cam_aerial, clip)?;
    let aerial_count = r
        .read_gpu_scatter_indirect()?
        .map_or(0, |a| a.instance_count);

    let mut gpu_scatter_ms = 0.0f64;
    let mut frame_span_ms = 0.0f64;
    if profile_pass && r.enable_pass_profiler() {
        let _ = capture_world_with_warmup(&mut r, bundle_on, &bundle_on.world, cam_road, clip, 0)?;
        let profile = r.take_pass_profile()?;
        gpu_scatter_ms = profile
            .iter()
            .find(|(k, _)| k == "gpu_scatter")
            .map(|(_, ms)| *ms)
            .unwrap_or(0.0);
        frame_span_ms = profile
            .iter()
            .find(|(k, _)| k == "frame_span")
            .map(|(_, ms)| *ms)
            .unwrap_or(0.0);
    }

    drop(r);
    agf_render::gpu_ticket::release();

    Ok(RunArtifacts {
        adapter,
        road_rgba,
        road_args,
        road_inst,
        road_tiles,
        lakeside_rgba,
        lakeside_args,
        lakeside_inst,
        lakeside_tiles,
        overflow_rgba,
        overflow_args,
        overflow_inst,
        aerial_rgba,
        aerial_count,
        gpu_scatter_ms,
        frame_span_ms,
    })
}

#[test]
#[ignore = "GPU integration, determinism & parity suite (s2): run on a GPU host"]
fn gpu_scatter_s2_determinism_scale_and_slope_parity() -> Result<()> {
    let world_path = root().join("examples/worlds/rivervale-gpu-scatter.world.json");
    let off_path = root().join("examples/worlds/rivervale.world.json");
    let desc_on = agf_assets::world::load_world(&world_path)?;
    let desc_off = agf_assets::world::load_world(&off_path)?;
    assert!(desc_on.gpu_scatter_enabled());
    assert!(!desc_off.gpu_scatter_enabled());
    let base_dir = world_path.parent().unwrap();

    // 1. Build OFF (CPU baseline), ON (GPU scatter), and Overflow-capped ON worlds.
    let t_off = Instant::now();
    let bundle_off = world_builder::build_world_in(desc_off, None, base_dir)?;
    let build_off_ms = t_off.elapsed().as_secs_f64() * 1000.0;

    let t_on = Instant::now();
    let bundle_on = world_builder::build_world_in(desc_on.clone(), None, base_dir)?;
    let build_on_ms = t_on.elapsed().as_secs_f64() * 1000.0;

    // Clone the ON world with `max_instances = 512` (below road_approach's ~875 surviving
    // instances) to verify deterministic nearest-first overflow truncation on GPU.
    const OVERFLOW_CAP: u32 = 512;
    let mut world_overflow = bundle_on.world.clone();
    {
        let mut o = (*world_overflow.outdoor).clone();
        o.gpu_grass.as_mut().expect("gpu_grass").max_instances = OVERFLOW_CAP;
        o.revision = o.revision.wrapping_add(1);
        world_overflow.outdoor = Arc::new(o);
    }
    let clip = world_builder::clip_planes(&bundle_on);

    let cam_lakeside = gate_cam("hero_lakeside", [9.0, 2.4, 36.0], [-8.0, 1.8, 18.0], 40.0);
    let road_eye_y = bundle_on.terrain(17.94, 84.92) + 1.7;
    let cam_road = gate_cam("road_approach", [17.94, road_eye_y, 84.92], [50.0, 50.0, -22.0], 38.0);
    let cam_aerial = gate_cam("aerial_three_quarter", [182.0, 128.0, 82.0], [50.0, 52.0, -24.0], 40.0);

    // 2. HARD requirement: TWO completely independent back-to-back ON-state runs on the same host.
    let run1 = run_independent_gpu_pass(
        &bundle_on,
        &world_overflow,
        &cam_road,
        &cam_lakeside,
        &cam_aerial,
        clip,
        true,
    )?;
    let run2 = run_independent_gpu_pass(
        &bundle_on,
        &world_overflow,
        &cam_road,
        &cam_lakeside,
        &cam_aerial,
        clip,
        false,
    )?;

    let (road_b2b_px, road_b2b_max, _, road_b2b_samples) =
        pixel_diff_with_samples(&run1.road_rgba, &run2.road_rgba);
    let (lake_b2b_px, lake_b2b_max, _, lake_b2b_samples) =
        pixel_diff_with_samples(&run1.lakeside_rgba, &run2.lakeside_rgba);
    let (ov_b2b_px, ov_b2b_max, _, ov_b2b_samples) =
        pixel_diff_with_samples(&run1.overflow_rgba, &run2.overflow_rgba);
    let road_buf_eq = instance_bits(&run1.road_inst) == instance_bits(&run2.road_inst);
    let lake_buf_eq = instance_bits(&run1.lakeside_inst) == instance_bits(&run2.lakeside_inst);
    let ov_buf_eq = instance_bits(&run1.overflow_inst) == instance_bits(&run2.overflow_inst);
    eprintln!(
        "DIAG b2b: road=(px={road_b2b_px}, max={road_b2b_max}, buf_eq={road_buf_eq}, args1={:?}, args2={:?}) \
         lakeside=(px={lake_b2b_px}, max={lake_b2b_max}, buf_eq={lake_buf_eq}, args1={:?}, args2={:?}) \
         overflow=(px={ov_b2b_px}, max={ov_b2b_max}, buf_eq={ov_buf_eq}, args1={:?}, args2={:?})",
        run1.road_args, run2.road_args, run1.lakeside_args, run2.lakeside_args, run1.overflow_args, run2.overflow_args
    );
    if !road_b2b_samples.is_empty() {
        eprintln!("DIAG road diff pixels (first 16): {:?}", road_b2b_samples);
    }
    if !lake_b2b_samples.is_empty() {
        eprintln!("DIAG lakeside diff pixels (first 16): {:?}", lake_b2b_samples);
    }
    if !ov_b2b_samples.is_empty() {
        eprintln!("DIAG overflow diff pixels (first 16): {:?}", ov_b2b_samples);
    }

    // 3. OFF (CPU) reference renders (also test OFF back-to-back on hero_lakeside for diagnostics)
    //    + world_hot uniform hot==cold check.
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect_for_timing(&instance, None).context("GPU_UNAVAILABLE")?;
    let mut r_ref = Renderer::with_samples(gpu, [WIDTH, HEIGHT], None, SAMPLES)?;
    r_ref.set_temporal(agf_render::Temporal::default());
    let road_off_rgba = capture_cam(&mut r_ref, &bundle_off, &cam_road, clip)?;
    let lakeside_off_rgba = capture_cam(&mut r_ref, &bundle_off, &cam_lakeside, clip)?;
    let aerial_off_rgba = capture_cam(&mut r_ref, &bundle_off, &cam_aerial, clip)?;
    let (aerial_diff_px, aerial_diff_max, aerial_diff_mean) =
        pixel_diff(&aerial_off_rgba, &run1.aerial_rgba);

    let mut hot = HotWorld::from_desc(desc_on.clone(), base_dir, None)?;
    let hot_rep = hot.apply_merge_patch(json!({
        "gpu_scatter": {
            "density_per_m2": 5.5,
            "hue_bias": 0.14,
            "seed": 31337
        }
    }))?;
    assert_eq!(hot_rep.tier, RebuildTier::UniformOnly);
    let cold_edited = world_builder::build_world_in(hot.bundle.desc.clone(), None, base_dir)?;
    let frame_hot = capture_cam(&mut r_ref, &hot.bundle, &cam_road, clip)?;
    let frame_cold = capture_cam(&mut r_ref, &cold_edited, &cam_road, clip)?;
    let (hc_changed, hc_max, _) = pixel_diff(&frame_hot, &frame_cold);
    drop(r_ref);
    agf_render::gpu_ticket::release();

    // 4. Same-camera OFF (CPU) vs ON (GPU) density, height histogram & slope parity table.
    let radius_m = bundle_on
        .world
        .outdoor
        .gpu_grass
        .as_ref()
        .map_or(85.0, |g| g.radius_m);
    let road_planes = camera_frustum_planes(&cam_road, clip);
    let lake_planes = camera_frustum_planes(&cam_lakeside, clip);
    let road_area_m2 = visible_eligible_area_m2(&bundle_on, &cam_road, &road_planes, radius_m, 34.0);
    let lake_area_m2 = visible_eligible_area_m2(&bundle_on, &cam_lakeside, &lake_planes, radius_m, 34.0);

    let (road_cpu, road_cpu_outdoor, road_cpu_scatter) =
        collect_cpu_grass_distribution(&bundle_off, &cam_road, &road_planes, road_area_m2, radius_m);
    let road_gpu = collect_gpu_grass_distribution(&bundle_on, &run1.road_inst, road_area_m2);

    let (lake_cpu, lake_cpu_outdoor, lake_cpu_scatter) =
        collect_cpu_grass_distribution(&bundle_off, &cam_lakeside, &lake_planes, lake_area_m2, radius_m);
    let lake_gpu = collect_gpu_grass_distribution(&bundle_on, &run1.lakeside_inst, lake_area_m2);

    // Emit JSON + PNGs BEFORE final assertions so full diagnostic evidence is always captured.
    let summary = json!({
        "ok": road_b2b_px == 0 && lake_b2b_px == 0 && ov_b2b_px == 0 && road_buf_eq && lake_buf_eq && ov_buf_eq && hc_changed == 0 && road_gpu.steep_gt_34_5_deg == 0 && lake_gpu.steep_gt_34_5_deg == 0,
        "adapter": run1.adapter,
        "size": [WIDTH, HEIGHT],
        "samples": SAMPLES,
        "build_off_ms": (build_off_ms * 10.0).round() / 10.0,
        "build_on_ms": (build_on_ms * 10.0).round() / 10.0,
        "determinism": {
            "road_approach_back_to_back_changed_px": road_b2b_px,
            "road_approach_back_to_back_max_abs": road_b2b_max,
            "road_approach_unsorted_buffer_equal": road_buf_eq,
            "hero_lakeside_back_to_back_changed_px": lake_b2b_px,
            "hero_lakeside_back_to_back_max_abs": lake_b2b_max,
            "hero_lakeside_unsorted_buffer_equal": lake_buf_eq,
            "overflow_cap": OVERFLOW_CAP,
            "overflow_total_requested": run1.overflow_args.total_requested,
            "overflow_count": run1.overflow_args.overflow_count,
            "overflow_back_to_back_changed_px": ov_b2b_px,
            "overflow_back_to_back_max_abs": ov_b2b_max,
            "overflow_unsorted_buffer_equal": ov_buf_eq,
            "hot_cold_uniform_changed_px": hc_changed,
            "hot_cold_uniform_max_abs": hc_max,
        },
        "perf": {
            "gpu_scatter_pass_ms": (run1.gpu_scatter_ms * 1000.0).round() / 1000.0,
            "frame_span_ms": (run1.frame_span_ms * 1000.0).round() / 1000.0,
        },
        "cameras": {
            "road_approach": {
                "visible_eligible_area_m2": (road_area_m2 * 10.0).round() / 10.0,
                "active_tiles": run1.road_tiles,
                "cpu_off_outdoor_vis": road_cpu_outdoor,
                "cpu_off_scatter_vis": road_cpu_scatter,
                "cpu_off": road_cpu.to_json(),
                "gpu_on": road_gpu.to_json(),
            },
            "hero_lakeside": {
                "visible_eligible_area_m2": (lake_area_m2 * 10.0).round() / 10.0,
                "active_tiles": run1.lakeside_tiles,
                "cpu_off_outdoor_vis": lake_cpu_outdoor,
                "cpu_off_scatter_vis": lake_cpu_scatter,
                "cpu_off": lake_cpu.to_json(),
                "gpu_on": lake_gpu.to_json(),
            },
            "aerial_three_quarter": {
                "gpu_on_instances": run1.aerial_count,
                "off_vs_on_changed_px": aerial_diff_px,
                "off_vs_on_max_abs": aerial_diff_max,
                "off_vs_on_mean_abs": (aerial_diff_mean * 1000.0).round() / 1000.0,
            },
        },
    });
    eprintln!("GPU-SCATTER s2 summary: {}", serde_json::to_string_pretty(&summary)?);

    if let Some(dir) = evidence_dir() {
        std::fs::write(dir.join("gpu_scatter_s2.json"), serde_json::to_vec_pretty(&summary)?)?;
        write_png(&dir.join("road_approach_off.png"), &road_off_rgba)?;
        write_png(&dir.join("road_approach_on.png"), &run1.road_rgba)?;
        write_png(&dir.join("road_approach_on_run2.png"), &run2.road_rgba)?;
        write_png(&dir.join("hero_lakeside_off.png"), &lakeside_off_rgba)?;
        write_png(&dir.join("hero_lakeside_on.png"), &run1.lakeside_rgba)?;
        write_png(&dir.join("hero_lakeside_on_run2.png"), &run2.lakeside_rgba)?;
        write_png(&dir.join("aerial_three_quarter_off.png"), &aerial_off_rgba)?;
        write_png(&dir.join("aerial_three_quarter_on.png"), &run1.aerial_rgba)?;
    }

    // 5. Enforce all s2 assertions.
    assert!(road_buf_eq, "road_approach GPU instance buffer MUST be bit-identical in exact UNSORTED order");
    assert!(lake_buf_eq, "hero_lakeside GPU instance buffer MUST be bit-identical in exact UNSORTED order");
    assert!(ov_buf_eq, "overflow-truncated GPU instance buffer MUST be bit-identical in exact UNSORTED order");
    assert_eq!(run1.road_args, run2.road_args);
    assert_eq!(run1.lakeside_args, run2.lakeside_args);
    assert_eq!(run1.road_args.overflow_count, 0, "road_approach must not overflow");
    assert_eq!(run1.lakeside_args.overflow_count, 0, "hero_lakeside must not overflow");
    assert_eq!(run1.road_args.instance_count, run1.road_args.total_requested);
    assert_eq!(run1.lakeside_args.instance_count, run1.lakeside_args.total_requested);
    assert_eq!(run1.overflow_args, run2.overflow_args);
    assert_eq!(run1.overflow_args.instance_count, OVERFLOW_CAP);
    assert!(run1.overflow_args.total_requested > OVERFLOW_CAP && run1.overflow_args.overflow_count > 0);
    assert_eq!(
        run1.overflow_args.total_requested - run1.overflow_args.instance_count,
        run1.overflow_args.overflow_count
    );
    assert_eq!(run1.aerial_count, 0, "aerial_three_quarter must emit 0 grass instances");
    assert_eq!(
        road_b2b_px, 0,
        "ON road_approach back-to-back independent runs MUST be 0 px (changed={road_b2b_px}, max={road_b2b_max})"
    );
    assert_eq!(
        lake_b2b_px, 0,
        "ON hero_lakeside back-to-back independent runs MUST be 0 px (changed={lake_b2b_px}, max={lake_b2b_max})"
    );
    assert_eq!(
        ov_b2b_px, 0,
        "overflow-truncated back-to-back independent runs MUST be 0 px (changed={ov_b2b_px}, max={ov_b2b_max})"
    );
    assert_eq!(
        hc_changed, 0,
        "GPU hot uniform edit must match cold rebuild 0 px (changed={hc_changed}, max={hc_max})"
    );
    assert_eq!(
        road_gpu.steep_gt_34_5_deg, 0,
        "road_approach GPU grass must have 0 instances on slopes > 34.5 deg (max_slope={:.2} deg)",
        road_gpu.max_slope_deg
    );
    assert_eq!(
        lake_gpu.steep_gt_34_5_deg, 0,
        "hero_lakeside GPU grass must have 0 instances on slopes > 34.5 deg (max_slope={:.2} deg)",
        lake_gpu.max_slope_deg
    );
    assert!(
        road_gpu.meadow_max_height_m <= 0.70,
        "road_approach GPU meadow max height {:.3} m exceeds CPU meadow ceiling (0.70 m)",
        road_gpu.meadow_max_height_m
    );
    assert!(
        lake_gpu.meadow_max_height_m <= 0.70,
        "hero_lakeside GPU meadow max height {:.3} m exceeds CPU meadow ceiling (0.70 m)",
        lake_gpu.meadow_max_height_m
    );

    Ok(())
}
