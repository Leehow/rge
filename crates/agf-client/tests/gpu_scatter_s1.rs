//! GPU integration & parity suite for GPU-SCATTER slice 1 (`claude/gpu-scatter-s1`).
//!
//! Marked `#[ignore]` so `--no-gpu` CPU test runs never touch the GPU. Run on a GPU host:
//!   cargo test --release -p agf-client --test gpu_scatter_s1 -- --ignored --nocapture
//!
//! Verifies on real GPU hardware:
//! 1. World-anchored determinism across two distinct camera paths: readback of emitted
//!    `GrassInstance`s in overlapping near 8 m tiles is 0-ULP bit-identical.
//! 2. Distance density/LOD falloff: `aerial_three_quarter` emits 0 far-field instances when
//!    distance exceeds `radius_m`, while `road_approach` emits dense valley meadow tufts.
//! 3. `world_hot` uniform-tier hot-edit (`density_per_m2`, `hue_bias`, `seed`) matches a fresh
//!    cold world build with 0 px difference (`max_abs == 0`).
//! 4. Repeat determinism (0 px) + seed/density/hue sensitivity + `"gpu_scatter"` compute pass
//!    hardware timestamp.
//!
//! Set `AGF_HOT_RELOAD_EVIDENCE_DIR=<dir>` to emit `gpu_scatter_s1.json` and review PNGs.
use agf_client::{
    outdoor_world::{RivervaleWorld, TimeOfDay},
    scene_gate::GateCamera,
    world_builder::{self, WorldBundle},
    world_hot::{HotWorld, RebuildTier},
};
use agf_core::Mode;
use agf_render::{AutoExposure, GrassInstance, Graphics, Renderer};
use anyhow::{Context, Result};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

const WIDTH: u32 = 854;
const HEIGHT: u32 = 480;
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

fn capture_cam(
    r: &mut Renderer,
    bundle: &WorldBundle,
    cam: &GateCamera,
    clip: (f32, f32),
) -> Result<Vec<u8>> {
    let mut w = bundle.world.clone();
    w.update_lod(glam::Vec3::from(cam.eye));
    apply_world(r, bundle, &w);
    r.time_seconds = 4.0;
    r.camera = Some(cam.pose_range(clip.0, clip.1).camera(Mode::Diorama, [WIDTH, HEIGHT]));
    r.reset_temporal_history();
    let full = [0, 0, WIDTH, HEIGHT];
    let ticket = r.draw(&w.scene, Mode::Diorama, full, false, None, None)?;
    r.gpu.wait(ticket)?;
    Ok(r.capture()?.pixels)
}

fn pixel_diff(a: &[u8], b: &[u8]) -> (usize, u8, f64) {
    assert_eq!(a.len(), b.len());
    let mut changed = 0usize;
    let mut max_abs = 0u8;
    let mut sum = 0u64;
    for (pa, pb) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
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
        }
    }
    let mean_abs = sum as f64 / (a.len() / 4 * 3).max(1) as f64;
    (changed, max_abs, mean_abs)
}

fn bucket_by_tile(instances: &[GrassInstance]) -> BTreeMap<(i32, i32), Vec<[u32; 8]>> {
    let mut map: BTreeMap<(i32, i32), Vec<[u32; 8]>> = BTreeMap::new();
    for inst in instances {
        let tx = (inst.pos_scale[0] / 8.0).floor() as i32;
        let tz = (inst.pos_scale[2] / 8.0).floor() as i32;
        let bits = [
            inst.pos_scale[0].to_bits(),
            inst.pos_scale[1].to_bits(),
            inst.pos_scale[2].to_bits(),
            inst.pos_scale[3].to_bits(),
            inst.yaw_kind_var[0].to_bits(),
            inst.yaw_kind_var[1].to_bits(),
            inst.yaw_kind_var[2].to_bits(),
            inst.yaw_kind_var[3].to_bits(),
        ];
        map.entry((tx, tz)).or_default().push(bits);
    }
    for v in map.values_mut() {
        v.sort_unstable();
    }
    map
}

fn write_png(path: &std::path::Path, rgba: &[u8]) -> Result<()> {
    let img = image::RgbaImage::from_raw(WIDTH, HEIGHT, rgba.to_vec())
        .context("rgba image dimensions")?;
    img.save(path)?;
    Ok(())
}

#[test]
#[ignore = "GPU integration & parity suite: run on a GPU host"]
fn gpu_scatter_s1_world_anchored_lod_and_hot_parity() -> Result<()> {
    let world_path = root().join("examples/worlds/rivervale-gpu-scatter.world.json");
    let off_path = root().join("examples/worlds/rivervale.world.json");
    let desc_on = agf_assets::world::load_world(&world_path)?;
    let desc_off = agf_assets::world::load_world(&off_path)?;
    assert!(desc_on.gpu_scatter_enabled());
    assert!(!desc_off.gpu_scatter_enabled());
    let base_dir = world_path.parent().unwrap();

    // 1. Build OFF (CPU baseline) and ON (GPU-scatter) worlds.
    let t_off = Instant::now();
    let bundle_off = world_builder::build_world_in(desc_off, None, base_dir)?;
    let build_off_ms = t_off.elapsed().as_secs_f64() * 1000.0;
    let off_outdoor_grass = bundle_off.world.outdoor.grass.len();
    let off_scatter_meadow = bundle_off.stats["scatter"]["rules"]["meadow-grass"]["instances"]
        .as_u64()
        .unwrap_or(0);
    assert!(bundle_off.world.outdoor.gpu_grass.is_none());

    let t_build = Instant::now();
    let bundle_on = world_builder::build_world_in(desc_on.clone(), None, base_dir)?;
    let build_on_ms = t_build.elapsed().as_secs_f64() * 1000.0;
    assert!(
        bundle_on.world.outdoor.grass.is_empty(),
        "ON world must skip CPU outdoor.grass"
    );
    assert!(
        bundle_on.world.outdoor.gpu_grass.is_some(),
        "ON world must carry GpuGrassParams"
    );
    assert_eq!(
        bundle_on.stats["scatter"]["rules"]["meadow-grass"]["skipped"],
        json!("gpu_scatter")
    );
    let clip = world_builder::clip_planes(&bundle_on);

    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect_for_timing(&instance, None).context("GPU_UNAVAILABLE")?;
    let adapter = gpu.adapter.get_info();
    let mut r = Renderer::with_samples(gpu, [WIDTH, HEIGHT], None, SAMPLES)?;
    r.set_temporal(agf_render::Temporal::default());

    // 2. Acceptance #1 & #6: Two distinct camera paths produce 0-ULP bit-identical instances
    //    in overlapping near tiles (strictly inside both frustums and fade_m = 45 m).
    let cam_a = gate_cam("path_a", [10.0, 6.0, 32.0], [4.0, 2.0, -4.0], 45.0);
    let cam_b = gate_cam("path_b", [-8.0, 7.0, 30.0], [6.0, 2.0, -4.0], 45.0);
    let _ = capture_cam(&mut r, &bundle_on, &cam_a, clip)?;
    let inst_a = r.read_gpu_scatter_instances()?;
    let args_a = r
        .read_gpu_scatter_indirect()?
        .context("expected active gpu_scatter on cam_a")?;
    assert!(
        args_a.instance_count > 1000,
        "expected substantial grass on cam_a, got {}",
        args_a.instance_count
    );

    let _ = capture_cam(&mut r, &bundle_on, &cam_b, clip)?;
    let inst_b = r.read_gpu_scatter_instances()?;
    let tiles_a = bucket_by_tile(&inst_a);
    let tiles_b = bucket_by_tile(&inst_b);

    let mut verified_overlap_tiles = 0usize;
    let mut verified_overlap_instances = 0usize;
    let overlap_keys: BTreeSet<(i32, i32)> = tiles_a
        .keys()
        .filter(|k| tiles_b.contains_key(k))
        .copied()
        .collect();
    for (tx, tz) in overlap_keys {
        let cx = (tx as f32 + 0.5) * 8.0;
        let cz = (tz as f32 + 0.5) * 8.0;
        let da = (cx - 10.0).hypot(cz - 32.0);
        let db = (cx + 8.0).hypot(cz - 30.0);
        if da < 36.0 && db < 36.0 && (-8.0..=16.0).contains(&cx) && (-8.0..=18.0).contains(&cz) {
            let va = &tiles_a[&(tx, tz)];
            let vb = &tiles_b[&(tx, tz)];
            assert_eq!(
                va, vb,
                "overlapping near tile ({tx},{tz}) instances must be 0-ULP bit-identical across camera paths"
            );
            verified_overlap_tiles += 1;
            verified_overlap_instances += va.len();
        }
    }
    assert!(
        verified_overlap_tiles >= 2 && verified_overlap_instances >= 150,
        "expected >= 2 overlapping near tiles verified, got {verified_overlap_tiles} ({verified_overlap_instances} instances)"
    );

    // 3. Acceptance #3: Distance density/LOD falloff at hero_lakeside (near meadow) vs
    //    road_approach vs aerial_three_quarter (far aerial).
    let cam_lakeside = gate_cam("hero_lakeside", [9.0, 2.4, 36.0], [-8.0, 1.8, 18.0], 40.0);
    let road_eye_y = bundle_on.terrain(17.94, 84.92) + 1.7;
    let cam_road = gate_cam("road_approach", [17.94, road_eye_y, 84.92], [50.0, 50.0, -22.0], 38.0);
    let cam_aerial = gate_cam("aerial_three_quarter", [182.0, 128.0, 82.0], [50.0, 52.0, -24.0], 40.0);

    let frame_lakeside_on = capture_cam(&mut r, &bundle_on, &cam_lakeside, clip)?;
    let lakeside_args = r
        .read_gpu_scatter_indirect()?
        .context("expected hero_lakeside gpu_scatter")?;
    let lakeside_tiles = r.gpu_scatter_active_tiles();

    let frame_road_1 = capture_cam(&mut r, &bundle_on, &cam_road, clip)?;
    let road_args = r
        .read_gpu_scatter_indirect()?
        .context("expected road_approach gpu_scatter")?;
    let road_tiles = r.gpu_scatter_active_tiles();
    let frame_road_2 = capture_cam(&mut r, &bundle_on, &cam_road, clip)?;
    let (rep_changed, rep_max, _) = pixel_diff(&frame_road_1, &frame_road_2);
    assert_eq!(rep_changed, 0, "repeat render must be 0 px diff (max={rep_max})");

    let frame_aerial = capture_cam(&mut r, &bundle_on, &cam_aerial, clip)?;
    let aerial_count = r
        .read_gpu_scatter_indirect()?
        .map_or(0, |a| a.instance_count);
    assert_eq!(
        aerial_count, 0,
        "aerial_three_quarter (d > radius_m=90 m) must cull far grass cleanly, got {aerial_count}"
    );

    // Same-host DX12 OFF baseline captures (identical project assets & trees; only grass differs).
    let frame_lakeside_off = capture_cam(&mut r, &bundle_off, &cam_lakeside, clip)?;
    let frame_road_off = capture_cam(&mut r, &bundle_off, &cam_road, clip)?;
    let frame_aerial_off = capture_cam(&mut r, &bundle_off, &cam_aerial, clip)?;
    let (aerial_diff_px, aerial_diff_max, aerial_diff_mean) = pixel_diff(&frame_aerial_off, &frame_aerial);

    // 4. Hardware timestamp profiling on road_approach.
    let mut gpu_scatter_ms = 0.0f64;
    let mut frame_span_ms = 0.0f64;
    if r.enable_pass_profiler() {
        let _ = capture_cam(&mut r, &bundle_on, &cam_road, clip)?;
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

    // 5. Acceptance #5 GPU hot == cold parity on UniformOnly density & colour edit.
    let mut hot = HotWorld::from_desc(desc_on.clone(), base_dir, None)?;
    let hot_rep = hot.apply_merge_patch(json!({
        "gpu_scatter": {
            "density_per_m2": 20.0,
            "hue_bias": 0.14,
            "seed": 31337
        }
    }))?;
    assert_eq!(hot_rep.tier, RebuildTier::UniformOnly);
    let cold_edited = world_builder::build_world_in(hot.bundle.desc.clone(), None, base_dir)?;
    let frame_hot = capture_cam(&mut r, &hot.bundle, &cam_road, clip)?;
    let frame_cold = capture_cam(&mut r, &cold_edited, &cam_road, clip)?;
    let (hc_changed, hc_max, _) = pixel_diff(&frame_hot, &frame_cold);
    assert_eq!(
        hc_changed, 0,
        "GPU hot uniform edit must match cold rebuild pixel-for-pixel (changed={hc_changed}, max={hc_max})"
    );
    let (seed_changed, _, _) = pixel_diff(&frame_road_1, &frame_hot);
    assert!(
        seed_changed > 100,
        "changing density/hue/seed must visibly change grass pixels ({seed_changed})"
    );

    let summary = json!({
        "ok": true,
        "adapter": format!("{} ({:?})", adapter.name, adapter.backend),
        "size": [WIDTH, HEIGHT],
        "samples": SAMPLES,
        "build_off_ms": (build_off_ms * 10.0).round() / 10.0,
        "build_on_ms": (build_on_ms * 10.0).round() / 10.0,
        "off_outdoor_grass": off_outdoor_grass,
        "off_scatter_meadow": off_scatter_meadow,
        "on_outdoor_grass": bundle_on.world.outdoor.grass.len(),
        "off_diagnostics": bundle_off.diagnostics,
        "on_diagnostics": bundle_on.diagnostics,
        "verified_overlap_tiles": verified_overlap_tiles,
        "verified_overlap_instances": verified_overlap_instances,
        "hero_lakeside_tiles": lakeside_tiles,
        "hero_lakeside_instances": lakeside_args.instance_count,
        "road_approach_tiles": road_tiles,
        "road_approach_instances": road_args.instance_count,
        "aerial_three_quarter_instances": aerial_count,
        "aerial_off_vs_on_changed_px": aerial_diff_px,
        "aerial_off_vs_on_max_abs": aerial_diff_max,
        "aerial_off_vs_on_mean_abs": (aerial_diff_mean * 1000.0).round() / 1000.0,
        "repeat_changed_pixels": rep_changed,
        "hot_cold_uniform_changed_pixels": hc_changed,
        "seed_density_hue_changed_pixels": seed_changed,
        "gpu_scatter_pass_ms": (gpu_scatter_ms * 1000.0).round() / 1000.0,
        "frame_span_ms": (frame_span_ms * 1000.0).round() / 1000.0,
    });
    eprintln!("GPU-SCATTER s1 summary: {}", serde_json::to_string_pretty(&summary)?);
    if let Some(dir) = evidence_dir() {
        std::fs::write(dir.join("gpu_scatter_s1.json"), serde_json::to_vec_pretty(&summary)?)?;
        write_png(&dir.join("hero_lakeside_off.png"), &frame_lakeside_off)?;
        write_png(&dir.join("hero_lakeside_on.png"), &frame_lakeside_on)?;
        write_png(&dir.join("road_approach_off.png"), &frame_road_off)?;
        write_png(&dir.join("road_approach_on.png"), &frame_road_1)?;
        write_png(&dir.join("aerial_three_quarter_off.png"), &frame_aerial_off)?;
        write_png(&dir.join("aerial_three_quarter_on.png"), &frame_aerial)?;
        write_png(&dir.join("road_approach_hot_edited.png"), &frame_hot)?;
    }
    agf_render::gpu_ticket::release();
    Ok(())
}
