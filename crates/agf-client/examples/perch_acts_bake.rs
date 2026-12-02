//! CPU check of the opt-in perch acts on a real skinned rig: bake the four acts with mesh-driven
//! foot leveling, reload each clip from JSON, lint it at 60 Hz, measure per-toe slip and settled
//! per-toe heights, and trace the 0105 perch sequence scratch fade-out window (`14.80..14.90 s`)
//! per phase (blended pose, ankle target, IK residual, claw position after foot reset and toe
//! conform). Writes `OUT/summary.json` and `OUT/fadeout_trace.json`; no GPU, no world.
//!
//! Usage: cargo run --release -p agf-client --example perch_acts_bake -- OUT <model.glb> <skeleton-map.json|auto|wyvern_v2>
//! The model is a path or a file name searched in `.`, `examples/worlds` and `AGF_ASSET_PATH`.

use agf_core::{
    animation::{Clip, Pose, PoseDriver, Rig},
    flight::{FlightDriver, FlightParams, FlightState, StateKey},
    mesh::Mesh,
    perch_acts::{
        FootLockPhaseTrace, PerchActClip, PerchActConfig, PerchActKind, PerchActLintLimits,
        PerchRigInfo, bake_perch_act_with_mesh, lint_perch_act_with_mesh,
        measure_foot_mesh_contact,
    },
    skeleton::{SkeletonMap, auto_map},
};
use anyhow::{Context, Result, bail, ensure};
use glam::{Mat3, Mat4, Vec3};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Same actor size the perch review used (longest model extent, metres).
const TARGET_SIZE_M: f32 = 16.0;

/// Reviewed `wyvern_rig_v2.skeleton.json` mapping for CPU verification without adding asset files
/// to an engine-only slice branch.
const WYVERN_V2_SKELETON_JSON: &str = r#"{
  "schema": "agf-skeleton-map/0.1",
  "asset": "wyvern_rig_v2",
  "kind": "winged",
  "forward": [1.0, 0.0, 0.0],
  "up": [0.0, 1.0, 0.0],
  "root": "tripo::Root",
  "pelvis": "tripo::Spine_0",
  "spine": ["tripo::Spine_0", "tripo::Spine_1"],
  "neck": ["bone_3", "bone_4", "bone_5", "bone_6"],
  "head": "bone_7",
  "jaw": null,
  "wing_l": {
    "arm": ["bone_9", "bone_10", "bone_11", "bone_12"],
    "fingers": [["bone_13", "bone_14"], ["bone_15", "bone_16"]]
  },
  "wing_r": {
    "arm": ["tripo::Spine_2", "bone_19", "bone_20", "bone_21"],
    "fingers": [["bone_22", "bone_23"], ["bone_24", "bone_25"]]
  },
  "leg_l": [
    "tripo::0_Left_Limb_0",
    "tripo::0_Left_Limb_1",
    "tripo::0_Left_Limb_2",
    "tripo::0_Left_Limb_3",
    "rigfix::L_Toe1_Toe",
    "rigfix::L_Toe1_Claw"
  ],
  "leg_r": [
    "bone_35",
    "tripo::0_Right_Limb_0",
    "tripo::0_Right_Limb_1",
    "tripo::0_Right_Limb_2",
    "rigfix::R_Toe1_Toe",
    "rigfix::R_Toe1_Claw"
  ],
  "tail": [
    "bone_41", "bone_42", "tripo::Tail_0", "tripo::Tail_1", "tripo::Tail_2",
    "tripo::Tail_3", "tripo::Tail_4", "tripo::Tail_5", "tripo::Tail_6",
    "tripo::Tail_7", "tripo::Tail_8", "tripo::Tail_9", "tripo::Tail_10",
    "tripo::Tail_11", "tripo::Tail_12"
  ],
  "unassigned": [
    "bone_8",
    "rigfix::L_Toe0_Toe", "rigfix::L_Toe0_Claw",
    "rigfix::R_Toe0_Toe", "rigfix::R_Toe0_Claw",
    "rigfix::L_Toe2_Toe", "rigfix::L_Toe2_Claw",
    "rigfix::R_Toe2_Toe", "rigfix::R_Toe2_Claw",
    "rigfix::L_Toe3_Toe", "rigfix::L_Toe3_Claw",
    "rigfix::R_Toe3_Toe", "rigfix::R_Toe3_Claw"
  ],
  "proposed_by": "wyvern_v2 reviewed preset",
  "reviewed": true
}"#;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [out, model, map_arg] = args.as_slice() else {
        bail!("usage: perch_acts_bake OUT <model.glb> <skeleton-map.json|auto|wyvern_v2>");
    };
    let out = Path::new(out);
    std::fs::create_dir_all(out.join("clips"))?;
    let model_path = resolve_model(model)?;
    let bytes =
        std::fs::read(&model_path).with_context(|| format!("read {}", model_path.display()))?;
    let mesh = agf_assets::model::load(&bytes, Some(0), |u| {
        bail!("external resource `{u}` unsupported")
    })?;
    let rig = mesh.rig.as_ref().context("model has no rig")?;
    let asset = Path::new(model)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("model")
        .to_string();
    let map = match map_arg.as_str() {
        "auto" => auto_map(rig, &asset)?,
        "wyvern_v2" => SkeletonMap::from_json(WYVERN_V2_SKELETON_JSON.as_bytes())?,
        path => SkeletonMap::from_json(&std::fs::read(path).with_context(|| format!("read {path}"))?)?,
    };
    let [lo, hi] = mesh.bounds;
    let scale = TARGET_SIZE_M / (Vec3::from(hi) - Vec3::from(lo)).max_element().max(1e-6);
    let cfg = PerchActConfig::default();
    let limits = PerchActLintLimits::default();

    let mut summary = json!({
        "schema": "agf-perch-acts-bake/0.2",
        "model": model,
        "skeleton_map": map_arg,
        "actor_scale": scale,
        "actor_size_m": TARGET_SIZE_M,
        "nodes": rig.nodes.len(),
        "bindings": rig.bindings.len(),
        "rest_palette_max_dev_from_identity": rest_palette_deviation(rig),
        "limits": serde_json::to_value(&limits)?,
    });
    let info = match PerchRigInfo::analyze_with_mesh(rig, Some(&mesh), map.resolve(rig)?, &cfg) {
        Ok(info) => info,
        Err(e) => {
            summary["analyze_error"] = json!(format!("{e:#}"));
            summary["all_pass"] = json!(false);
            return finish(out, &summary);
        }
    };
    summary["sole_pad_m"] = json!(info.sole_pad_rig * scale);
    summary["feet"] = feet_report(rig, &mesh, &info, scale);

    let mut all_pass = true;
    let mut acts = Vec::new();
    let mut baked_clips: Vec<(PerchActKind, PerchActClip)> = Vec::new();
    for act in PerchActKind::ALL {
        let entry = match run_act(
            rig,
            &mesh,
            &map,
            &info,
            act,
            &asset,
            map_arg,
            scale,
            &cfg,
            &limits,
            out,
        ) {
            Ok((v, clip)) => {
                baked_clips.push((act, clip));
                v
            }
            Err(e) => json!({ "act": act.as_str(), "pass": false, "error": format!("{e:#}") }),
        };
        all_pass &= entry["pass"].as_bool() == Some(true);
        println!(
            "{:<13} pass={} {}",
            act.as_str(),
            entry["pass"],
            entry
                .get("failures")
                .or(entry.get("error"))
                .cloned()
                .unwrap_or(Value::Null)
        );
        acts.push(entry);
    }
    summary["acts"] = Value::Array(acts);

    if let (Some((_, crouch)), Some((_, scratch))) = (
        baked_clips.iter().find(|(k, _)| *k == PerchActKind::Crouch),
        baked_clips
            .iter()
            .find(|(k, _)| *k == PerchActKind::HeadScratch),
    ) {
        match run_sequence_fadeout_check(rig, &mesh, &map, &info, crouch, scratch, scale, out) {
            Ok(seq_summary) => {
                println!(
                    "SEQ 0105      L_spd={:.4} m/s @t={:.4}s  R_spd={:.4} m/s @t={:.4}s  L_spread={:.4} m  R_spread={:.4} m  R_pen={:.4} m",
                    seq_summary["left_max_speed_m_s"].as_f64().unwrap_or(0.0),
                    seq_summary["left_max_speed_t_s"].as_f64().unwrap_or(0.0),
                    seq_summary["right_max_speed_m_s"].as_f64().unwrap_or(0.0),
                    seq_summary["right_max_speed_t_s"].as_f64().unwrap_or(0.0),
                    seq_summary["left_max_toe_spread_m"].as_f64().unwrap_or(0.0),
                    seq_summary["right_max_toe_spread_m"].as_f64().unwrap_or(0.0),
                    seq_summary["right_max_penetration_m"].as_f64().unwrap_or(0.0),
                );
                summary["sequence_0105"] = seq_summary;
            }
            Err(e) => {
                summary["sequence_0105_error"] = json!(format!("{e:#}"));
            }
        }
    }

    if let Some((_, scratch)) = baked_clips
        .iter()
        .find(|(k, _)| *k == PerchActKind::HeadScratch)
        && let Ok(compiled) = scratch.to_rig_clip(rig)
        && let Some(&leg) = info.ik_legs.first()
    {
        let foot = info
            .foot_levels
            .first()
            .and_then(|o| *o)
            .map_or(leg[2], |fl| fl.foot_node);
        let probe_times = [0.783f32, 0.800, 1.000, 2.867, 2.883, 2.950, 2.967];
        let mut diag = Vec::new();
        for &pt in &probe_times {
            let mut p = rig.rest_pose();
            PerchActClip::sample_compiled_into(&compiled, pt, &mut p);
            let w = rig.world(&p);
            let pa = w[leg[0]].w_axis.truncate();
            let pb = w[leg[1]].w_axis.truncate();
            let pf = w[foot].w_axis.truncate();
            let pc = w[leg[2]].w_axis.truncate();
            let u = (pa - pb).normalize_or_zero();
            let v = (pf - pb).normalize_or_zero();
            let knee_deg = u.dot(v).clamp(-1.0, 1.0).acos().to_degrees();
            let reach = pa.distance(pb) + pb.distance(pf);
            diag.push(json!({
                "t_s": pt,
                "knee_angle_deg": knee_deg,
                "hip_to_ankle_ratio": pa.distance(pf) / reach.max(1e-6),
                "hip_m": (pa * scale).to_array(),
                "knee_m": (pb * scale).to_array(),
                "ankle_m": (pf * scale).to_array(),
                "claw_m": (pc * scale).to_array(),
                "hip_rot": p.0[leg[0]].r.to_array(),
                "knee_rot": p.0[leg[1]].r.to_array(),
            }));
        }
        summary["head_scratch_diag"] = Value::Array(diag);
    }

    // Also bake & lint Round-7 profile HeadScratch (`head_scratch_r7`), export both PerchActClip
    // JSON and animation-only GLB (`extra_clips` format), and project onto the frozen 007h B camera.
    let r7_cfg = PerchActConfig::profile_scratch_r7();
    let r7_entry = match run_r7_profile_scratch(
        rig,
        &mesh,
        &bytes,
        &map,
        &asset,
        map_arg,
        scale,
        &r7_cfg,
        &limits,
        out,
    ) {
        Ok(v) => v,
        Err(e) => json!({ "act": "head_scratch_r7", "pass": false, "error": format!("{e:#}") }),
    };
    let r7_pass = r7_entry["pass"].as_bool() == Some(true);
    all_pass &= r7_pass;
    println!(
        "{:<13} pass={} {}",
        "head_scratch_r7",
        r7_entry["pass"],
        r7_entry
            .get("failures")
            .or(r7_entry.get("error"))
            .cloned()
            .unwrap_or(Value::Null)
    );
    summary["head_scratch_r7"] = r7_entry;

    summary["all_pass"] = json!(all_pass);
    println!("ALL_PASS={all_pass}");
    finish(out, &summary)
}

#[allow(clippy::too_many_arguments)]
fn run_r7_profile_scratch(
    rig: &Rig,
    mesh: &Mesh,
    model_bytes: &[u8],
    map: &SkeletonMap,
    asset: &str,
    map_arg: &str,
    scale: f32,
    cfg: &PerchActConfig,
    limits: &PerchActLintLimits,
    out: &Path,
) -> Result<Value> {
    let info = PerchRigInfo::analyze_with_mesh(rig, Some(mesh), map.resolve(rig)?, cfg)?;
    let mut baked = bake_perch_act_with_mesh(
        rig,
        Some(mesh),
        map.resolve(rig)?,
        PerchActKind::HeadScratch,
        asset,
        map_arg,
        cfg,
    )?;
    baked.name = "head_scratch_r7".to_string();
    let json_path = out.join("clips").join("wyvern_head_scratch_r7.perch-act.json");
    let text = baked.to_json_pretty()?;
    std::fs::write(&json_path, &text)?;
    let clip = PerchActClip::from_json(text.as_bytes())?;
    ensure!(clip == baked, "r7 clip JSON round trip changed the clip");
    let compiled = clip.to_rig_clip(rig)?;
    let glb_bytes = agf_assets::anim_glb::clip_glb(model_bytes, &compiled)?;
    let glb_path = out.join("clips").join("wyvern_head_scratch_r7.glb");
    std::fs::write(&glb_path, &glb_bytes)?;

    let (rep, samples) = lint_perch_act_with_mesh(
        rig,
        Some(mesh),
        map.resolve(rig)?,
        &clip,
        scale,
        cfg,
        limits,
    )?;
    let slip = toe_slip(rig, &info, &clip, scale)?;

    // Shot B isolated projection, using the same frozen lens and framing as the GPU review.
    let anchor_pos = Vec3::new(54.417, 90.51, -38.004);
    let anchor_yaw = 30.0_f32.to_radians();
    let rest_yaw = info.map.forward.x.atan2(info.map.forward.z);
    let centre = info.stance.iter().copied().sum::<Vec3>() / info.stance.len().max(1) as f32;
    let deck = Vec3::new(centre.x, info.ground_y - info.sole_pad_rig, centre.z);
    let actor_model = Mat4::from_rotation_translation(
        glam::Quat::from_rotation_y(anchor_yaw) * glam::Quat::from_rotation_y(-rest_yaw),
        anchor_pos,
    ) * Mat4::from_scale(Vec3::splat(scale))
        * Mat4::from_translation(-deck);

    let world: agf_assets::world::WorldDesc = serde_json::from_str(include_str!(
        "../../../examples/worlds/headscratch-r8-shot-b-review.world.json"
    ))?;
    let cam = world.cameras.iter().find(|c| c.name == "dragon_visit_pov")
        .context("frozen 007h B camera missing")?;
    let eye = Vec3::from_array(cam.eye.map(|value| value.expect("fixed camera has all coordinates") as f32));
    let target = Vec3::from_array(cam.target.map(|value| value as f32));
    let fov_y = cam.fov_y_rad() as f32;
    let view = Mat4::look_at_rh(eye, target, Vec3::Y);
    let proj = Mat4::perspective_rh(fov_y, 854.0 / 480.0, 0.5, 2000.0);
    let vp = proj * view;
    let project = |p_rig: Vec3| -> [f32; 2] {
        let wp = actor_model.transform_point3(p_rig);
        let c = vp * wp.extend(1.0);
        let ndc = c.truncate() / c.w.max(1e-6);
        [(ndc.x * 0.5 + 0.5) * 854.0, (0.5 - ndc.y * 0.5) * 480.0]
    };

    let head_j = info.map.head.or(info.map.neck.last().copied()).unwrap_or(info.body_node);
    let chest_j = info.map.spine.last().copied().unwrap_or(info.body_node);
    let leg_l = info.ik_legs[0];
    let wing_r_wrist = info.wings.get(1).and_then(|w| w.arm.last().copied()).unwrap_or(chest_j);
    let wing_l_wrist = info.wings.first().and_then(|w| w.arm.last().copied()).unwrap_or(chest_j);
    let merlon_px_y = {
        let c = vp * anchor_pos.extend(1.0);
        (0.5 - (c.y / c.w.max(1e-6)) * 0.5) * 480.0
    };

    let anat = clip.scratch_anatomy.as_ref().context("r7 missing scratch_anatomy")?;
    let mut frames_24fps = Vec::new();
    let mut claw_ys = Vec::new();
    let mut claw_xs = Vec::new();
    let mut max_claw_front_of_chest_px = f32::NEG_INFINITY;
    let mut min_claw_above_merlon_px = f32::INFINITY;
    let mut min_wing_r_gap_from_head_px = f32::INFINITY;
    let fps = 24.0_f32;
    let n_frames = (clip.duration_s * fps).ceil() as usize;
    for f in 0..=n_frames {
        let t = (f as f32 / fps).min(clip.duration_s);
        let mut pose = rig.rest_pose();
        PerchActClip::sample_compiled_into(&compiled, t, &mut pose);
        let w = rig.world(&pose);
        let head_px = project(w[head_j].w_axis.truncate());
        let chest_px = project(w[chest_j].w_axis.truncate());
        let knee_px = project(w[leg_l[1]].w_axis.truncate());
        let claw_px = project(w[leg_l[2]].w_axis.truncate());
        let wing_r_px = project(w[wing_r_wrist].w_axis.truncate());
        let wing_l_px = project(w[wing_l_wrist].w_axis.truncate());
        let in_contact = t >= anat.contact_window_s[0] && t <= anat.contact_window_s[1];
        if in_contact {
            claw_xs.push(claw_px[0]);
            claw_ys.push(claw_px[1]);
            max_claw_front_of_chest_px = max_claw_front_of_chest_px.max(claw_px[0] - chest_px[0]);
            min_claw_above_merlon_px = min_claw_above_merlon_px.min(merlon_px_y - claw_px[1]);
            let d_wr_head = ((wing_r_px[0] - head_px[0]).powi(2) + (wing_r_px[1] - head_px[1]).powi(2)).sqrt();
            min_wing_r_gap_from_head_px = min_wing_r_gap_from_head_px.min(d_wr_head);
        }
        if t >= anat.contact_window_s[0] - 0.15 && t <= anat.contact_window_s[1] + 0.15 {
            frames_24fps.push(json!({
                "frame": f,
                "t_s": t,
                "head_px": head_px,
                "chest_px": chest_px,
                "knee_l_px": knee_px,
                "claw_l_px": claw_px,
                "wing_r_wrist_px": wing_r_px,
                "wing_l_wrist_px": wing_l_px,
                "claw_above_merlon_px": merlon_px_y - claw_px[1],
                "claw_front_of_chest_px": claw_px[0] - chest_px[0],
            }));
        }
    }
    let claw_span_x_px = claw_xs.iter().copied().fold(f32::NEG_INFINITY, f32::max)
        - claw_xs.iter().copied().fold(f32::INFINITY, f32::min);
    let claw_span_y_px = claw_ys.iter().copied().fold(f32::NEG_INFINITY, f32::max)
        - claw_ys.iter().copied().fold(f32::INFINITY, f32::min);
    let mean_contact_head_yaw_deg = {
        let cs: Vec<&agf_core::perch_acts::PerchActSample> =
            samples.iter().filter(|s| s.claw_contact).collect();
        cs.iter().map(|s| s.head_yaw_deg).sum::<f32>() / cs.len().max(1) as f32
    };

    Ok(json!({
        "act": "head_scratch_r7",
        "clip_id": clip.name,
        "duration_s": clip.duration_s,
        "glb_bytes": glb_bytes.len(),
        "pass": rep.pass,
        "failures": rep.failures,
        "scratch_anatomy": clip.scratch_anatomy,
        "head_scratch": rep.head_scratch,
        "mean_contact_head_yaw_deg": mean_contact_head_yaw_deg,
        "worst_planted_foot_speed_m_s": rep.worst_planted_foot_speed_m_s,
        "worst_body_pitch_rate_deg_s": rep.worst_body_pitch_rate_deg_s,
        "worst_body_pitch_accel_deg_s2": rep.worst_body_pitch_accel_deg_s2,
        "worst_neck_joint_deg": rep.worst_neck_joint_deg,
        "min_self_clearance_m": rep.min_self_clearance_m,
        "worst_clearance_pair": rep.worst_clearance_pair,
        "seam_start_spans": rep.seam_start_spans,
        "seam_end_spans": rep.seam_end_spans,
        "toe_slip": slip,
        "shot_b_480p_projection": {
            "merlon_px_y": merlon_px_y,
            "claw_contact_span_x_px": claw_span_x_px,
            "claw_contact_span_y_px": claw_span_y_px,
            "max_claw_front_of_chest_px": max_claw_front_of_chest_px,
            "min_claw_above_merlon_px": min_claw_above_merlon_px,
            "min_near_wing_wrist_to_head_px": min_wing_r_gap_from_head_px,
            "contact_frames_24fps": frames_24fps,
        }
    }))
}

fn finish(out: &Path, summary: &Value) -> Result<()> {
    let path = out.join("summary.json");
    std::fs::write(&path, serde_json::to_string_pretty(summary)? + "\n")?;
    println!("wrote {}", path.display());
    Ok(())
}

fn resolve_model(name: &str) -> Result<PathBuf> {
    let direct = PathBuf::from(name);
    if direct.is_file() {
        return Ok(direct);
    }
    let candidates: Vec<String> = if name.contains('.') {
        vec![name.to_string()]
    } else {
        vec![format!("{name}.glb"), name.to_string()]
    };
    let mut dirs = vec![PathBuf::from("."), PathBuf::from("examples/worlds")];
    if let Some(v) = std::env::var_os("AGF_ASSET_PATH") {
        dirs.extend(std::env::split_paths(&v).filter(|p| !p.as_os_str().is_empty()));
    }
    for cand in &candidates {
        if let Some(found) = dirs.iter().map(|d| d.join(cand)).find(|p| p.is_file()) {
            return Ok(found);
        }
    }
    bail!("could not locate {name} ({candidates:?}) in {dirs:?} (set AGF_ASSET_PATH)")
}

/// Largest element of `palette - I` at rest: zero when rest-skinned vertices equal the stored ones,
/// non-zero for a repaired bind pose whose inverse binds no longer match the rest world matrices.
fn rest_palette_deviation(rig: &Rig) -> f32 {
    rig.palette_of(&rig.rest_pose())
        .iter()
        .map(|m| {
            (*m - Mat4::IDENTITY)
                .to_cols_array()
                .iter()
                .fold(0.0f32, |a, v| a.max(v.abs()))
        })
        .fold(0.0, f32::max)
}

/// Settled-pose contact plus mirror sign, conformed toe joints, and per-toe reachability geometry
/// of each leveled foot.
fn feet_report(rig: &Rig, mesh: &Mesh, info: &PerchRigInfo, scale: f32) -> Value {
    let centre = info.stance.iter().copied().sum::<Vec3>() / info.stance.len().max(1) as f32;
    let deck = Vec3::new(centre.x, info.ground_y - info.sole_pad_rig, centre.z);
    let model = Mat4::from_scale(Vec3::splat(scale)) * Mat4::from_translation(-deck);
    let contact = measure_foot_mesh_contact(rig, mesh, info, &info.settled_pose, model);
    let world_settled = rig.world(&info.settled_pose);
    let pal_settled = rig.palette_of(&info.settled_pose);
    let mut node_to_pal: std::collections::BTreeMap<usize, u16> = std::collections::BTreeMap::new();
    for (bi, &(ni, _)) in rig.bindings.iter().enumerate() {
        node_to_pal.insert(ni, (bi + 1) as u16);
    }
    let all_verts: Vec<&agf_core::mesh::Vertex> =
        mesh.parts.iter().flat_map(|p| p.vertices.iter()).collect();
    let skin_model = |v: &agf_core::mesh::Vertex| -> Vec3 {
        let p = Vec3::from(v.position);
        let mut out = Vec3::ZERO;
        let mut w_sum = 0.0f32;
        for k in 0..4 {
            let w = v.weights[k];
            if w > 0.0 {
                let idx = (v.joints[k] as usize).min(pal_settled.len().saturating_sub(1));
                out += pal_settled[idx].transform_point3(p) * w;
                w_sum += w;
            }
        }
        let skinned = if w_sum > 1e-5 { out / w_sum } else { p };
        model.transform_point3(rig.denormalize.transform_point3(skinned))
    };
    contact
        .iter()
        .enumerate()
        .map(|(li, c)| {
            let fl = info.foot_levels.get(li).copied().flatten();
            let conformed: Vec<Value> = info
                .toe_conform
                .get(li)
                .map_or(&[][..], |v| v.as_slice())
                .iter()
                .map(|&(j, target_r)| {
                    let dq = rig.nodes[j].rotation.inverse() * target_r;
                    let deg = 2.0 * dq.w.abs().clamp(0.0, 1.0).acos().to_degrees();
                    json!({ "joint": rig.nodes[j].name, "angle_from_rest_deg": deg })
                })
                .collect();
            let toe_geom: Vec<Value> = info
                .toes
                .get(li)
                .map(|(_, tlist)| {
                    let toe_pals: Vec<Vec<u16>> = tlist
                        .iter()
                        .map(|t| {
                            t.joints
                                .iter()
                                .filter_map(|j| node_to_pal.get(j).copied())
                                .collect()
                        })
                        .collect();
                    tlist
                        .iter()
                        .enumerate()
                        .map(|(ti, t)| {
                            let rj = t.joints.first().copied().unwrap_or(0);
                            let cj = t.joints.last().copied().unwrap_or(rj);
                            let r_pos = model.transform_point3(world_settled[rj].w_axis.truncate());
                            let c_pos = model.transform_point3(world_settled[cj].w_axis.truncate());
                            let chain_pals = &toe_pals[ti];
                            let other_pals: Vec<u16> = toe_pals
                                .iter()
                                .enumerate()
                                .filter(|&(k, _)| k != ti)
                                .flat_map(|(_, ps)| ps.iter().copied())
                                .collect();
                            let mut dom_count = 0usize;
                            let mut touches_count = 0usize;
                            let mut max_dist_from_root = 0.0f32;
                            let mut dom_min_y = f32::INFINITY;
                            for &v in &all_verts {
                                let w_tot: f32 = v.weights.iter().copied().filter(|&w| w > 0.0).sum();
                                if w_tot <= 1e-6 {
                                    continue;
                                }
                                let w_this: f32 = v
                                    .joints
                                    .iter()
                                    .zip(v.weights.iter())
                                    .filter(|&(j, _)| chain_pals.contains(j))
                                    .map(|(_, &w)| w)
                                    .sum();
                                if w_this <= 0.0 {
                                    continue;
                                }
                                if v.joints
                                    .iter()
                                    .zip(v.weights.iter())
                                    .any(|(j, &w)| chain_pals.contains(j) && w > 0.25)
                                {
                                    touches_count += 1;
                                }
                                let w_other: f32 = v
                                    .joints
                                    .iter()
                                    .zip(v.weights.iter())
                                    .filter(|&(j, _)| other_pals.contains(j))
                                    .map(|(_, &w)| w)
                                    .sum();
                                if w_this > 0.25 * w_tot && w_this >= w_other {
                                    dom_count += 1;
                                    let vp = skin_model(v);
                                    dom_min_y = dom_min_y.min(vp.y);
                                    max_dist_from_root = max_dist_from_root.max(vp.distance(r_pos));
                                }
                            }
                            json!({
                                "toe_index": ti,
                                "root_joint": rig.nodes[rj].name,
                                "claw_joint": rig.nodes[cj].name,
                                "root_y_m": r_pos.y,
                                "claw_y_m": c_pos.y,
                                "dom_min_y_m": if dom_min_y.is_finite() { json!(dom_min_y) } else { Value::Null },
                                "max_dom_vert_dist_from_root_m": max_dist_from_root,
                                "theoretical_min_y_m": r_pos.y - max_dist_from_root,
                                "dom_verts": dom_count,
                                "touches_verts": touches_count,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            json!({
                "leg": li,
                "foot_node": fl.map(|f| rig.nodes[f.foot_node].name.clone()),
                "rest_basis_det": fl.map(|f| Mat3::from_mat4(info.rest_world[f.foot_node]).determinant()),
                "sole_search_turn_deg": fl.and_then(|f| f.search).map(|s| s.turn_deg),
                "toes": info.toes.get(li).map_or(0, |(_, t)| t.len()),
                "settled_gap_m": c.gap_m,
                "settled_penetration_m": c.penetration_m,
                "settled_toe_min_y_m": c.toe_min_y_m,
                "settled_toe_spread_m": c.toe_spread_m,
                "front_toe_forward_dot": c.front_toe_forward_dot,
                "toe_conform_joints": conformed,
                "toe_reachability": toe_geom,
            })
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn run_act(
    rig: &Rig,
    mesh: &Mesh,
    map: &SkeletonMap,
    info: &PerchRigInfo,
    act: PerchActKind,
    asset: &str,
    map_arg: &str,
    scale: f32,
    cfg: &PerchActConfig,
    limits: &PerchActLintLimits,
    out: &Path,
) -> Result<(Value, PerchActClip)> {
    let baked =
        bake_perch_act_with_mesh(rig, Some(mesh), map.resolve(rig)?, act, asset, map_arg, cfg)?;
    let text = baked.to_json_pretty()?;
    std::fs::write(
        out.join("clips")
            .join(format!("{}.clip.json", act.as_str())),
        &text,
    )?;
    let clip = PerchActClip::from_json(text.as_bytes())?;
    ensure!(clip == baked, "clip JSON round trip changed the clip");
    let (rep, _) = lint_perch_act_with_mesh(
        rig,
        Some(mesh),
        map.resolve(rig)?,
        &clip,
        scale,
        cfg,
        limits,
    )?;
    let slip = toe_slip(rig, info, &clip, scale)?;
    let mut val = json!({
        "act": act.as_str(),
        "pass": rep.pass,
        "failures": rep.failures,
        "duration_s": rep.duration_s,
        "worst_planted_foot_speed_m_s": rep.worst_planted_foot_speed_m_s,
        "worst_foot_surface_err_m": rep.worst_foot_surface_err_m,
        "min_foot_h_m": rep.min_foot_h_m,
        "worst_hip_foot_ratio": rep.worst_hip_foot_ratio,
        "knee_angle_deg": [rep.min_knee_angle_deg, rep.max_knee_angle_deg],
        "worst_pose_pop_spans": rep.worst_pose_pop_spans,
        "worst_body_pitch_rate_deg_s": rep.worst_body_pitch_rate_deg_s,
        "worst_body_pitch_accel_deg_s2": rep.worst_body_pitch_accel_deg_s2,
        "seam_spans": [rep.seam_start_spans, rep.seam_end_spans],
        "min_self_clearance_m": rep.min_self_clearance_m,
        "toe_slip": slip,
    });
    if let Some(anat) = clip.scratch_anatomy.as_ref() {
        val["effector"] = json!(format!("{:?}", anat.effector));
        val["hind_reach_ratio"] = json!(anat.hind_reach_ratio);
    }
    if let Some(scratch) = rep.head_scratch.as_ref() {
        val["head_side_tilt_deg"] = json!(scratch.head_side_tilt_deg);
        val["head_pitch_max_deg"] = json!(scratch.head_pitch_max_deg);
        val["body_aftershock_deg"] = json!(scratch.body_aftershock_deg);
    }
    Ok((val, clip))
}

fn smootherstep(u: f32, a: f32, b: f32) -> f32 {
    let x = ((u - a) / (b - a).max(1e-6)).clamp(0.0, 1.0);
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
}

fn smooth01(t: f32, a: f32, b: f32) -> f32 {
    let u = ((t - a) / (b - a).max(1e-6)).clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

fn timeline_jaw_close_deg(seconds: f32) -> f32 {
    let land_open = smooth01(seconds, 1.3, 2.7) * (1.0 - smooth01(seconds, 4.0, 4.9));
    let takeoff_open = smooth01(seconds, 15.5, 16.7) * (1.0 - smooth01(seconds, 17.5, 18.7));
    let base_close = if seconds < 4.5 {
        36.0 * (1.0 - land_open) + 42.0 * smooth01(seconds, 4.0, 4.9) * (1.0 - land_open)
    } else if seconds <= 15.5 {
        41.25 + 0.75 * (std::f32::consts::TAU * 0.25 * seconds).sin()
    } else {
        let climb_close =
            36.0 * smooth01(seconds, 17.5, 18.8) + 41.0 * (1.0 - smooth01(seconds, 15.5, 16.5));
        climb_close * (1.0 - takeoff_open)
    };
    base_close.clamp(0.0, 44.0)
}

struct ClipSlot {
    name: String,
    clip: Clip,
    start_s: f32,
    fade_in_s: f32,
    fade_out_s: f32,
}

impl ClipSlot {
    fn weight_and_time(&self, perch_local_t: f32) -> Option<(f32, f32)> {
        let end = self.start_s + self.clip.duration;
        if perch_local_t < self.start_s || perch_local_t > end {
            return None;
        }
        let elapsed = (perch_local_t - self.start_s).max(0.0);
        let remain = (end - perch_local_t).max(0.0);
        let w_in = if self.fade_in_s > 1e-5 {
            smootherstep(elapsed, 0.0, self.fade_in_s)
        } else {
            1.0
        };
        let w_out = if self.fade_out_s > 1e-5 {
            smootherstep(remain, 0.0, self.fade_out_s)
        } else {
            1.0
        };
        let w = w_in.min(w_out);
        if w <= 1e-6 {
            return None;
        }
        Some((w, elapsed.clamp(0.0, self.clip.duration)))
    }
}

/// Pure-CPU replication of 0105 `PerchSequenceDriver` across `t = 5.0..=15.0 s`, writing detailed
/// per-phase `FootLockPhaseTrace` rows for every 60 Hz frame in `14.75..=14.95 s` (scratch fade-out).
#[allow(clippy::too_many_arguments)]
fn run_sequence_fadeout_check(
    rig: &Rig,
    mesh: &Mesh,
    map: &SkeletonMap,
    info: &PerchRigInfo,
    crouch_clip: &PerchActClip,
    scratch_clip: &PerchActClip,
    scale: f32,
    out: &Path,
) -> Result<Value> {
    let perch_start_s = 4.0f32;
    let perch_end_s = 15.5f32;
    let crouch_start_local = 3.0f32;
    let scratch_start_local = 6.70f32;
    let slots = [
        ClipSlot {
            name: crouch_clip.name.clone(),
            clip: crouch_clip.to_rig_clip(rig)?,
            start_s: crouch_start_local,
            fade_in_s: 0.30,
            fade_out_s: 0.30,
        },
        ClipSlot {
            name: scratch_clip.name.clone(),
            clip: scratch_clip.to_rig_clip(rig)?,
            start_s: scratch_start_local,
            fade_in_s: 0.30,
            fade_out_s: 0.30,
        },
    ];
    let base_fp = FlightParams {
        flap_hz: 0.9,
        flap_amplitude_deg: 30.0,
        dihedral_deg: 12.0,
        ..FlightParams::default()
    };
    let flight = FlightDriver::new(rig, map.resolve(rig)?, base_fp)?
        .with_states(
            vec![
                StateKey {
                    state: FlightState::Land,
                    at_s: 0.0,
                    blend_s: 0.0,
                },
                StateKey {
                    state: FlightState::Perch,
                    at_s: perch_start_s,
                    blend_s: 0.4,
                },
                StateKey {
                    state: FlightState::Takeoff,
                    at_s: perch_end_s,
                    blend_s: 0.3,
                },
                StateKey {
                    state: FlightState::Flap,
                    at_s: 19.0,
                    blend_s: 0.4,
                },
            ],
            None,
        )?
        .with_perch_idles(Vec::new(), 1);
    flight.set_ground(Some(info.ground_y));

    let left_lift_local = scratch_clip
        .scratch_anatomy
        .as_ref()
        .map(|a| (scratch_start_local + a.foot_lift_s, scratch_start_local + a.foot_down_s));
    let (lift_start_t, lift_end_t) = scratch_clip
        .scratch_anatomy
        .as_ref()
        .map_or((99.0, 99.0), |a| {
            let base_t = perch_start_s + scratch_start_local;
            (base_t + a.foot_lift_s - 0.02, base_t + a.foot_down_s + 0.02)
        });

    let feet_center = if info.stance.len() >= 2 {
        (info.stance[0] + info.stance[1]) * 0.5
    } else {
        Vec3::new(0.0, info.ground_y, 0.0)
    };
    let deck_ref = Vec3::new(feet_center.x, info.ground_y - info.sole_pad_rig, feet_center.z);
    let base_model = Mat4::from_scale(Vec3::splat(scale)) * Mat4::from_translation(-deck_ref);

    let dt = 1.0f32 / 60.0;
    let n_steps = ((15.0f32 - 5.0f32) / dt).round() as usize;
    let mut prev_pos: [Option<Vec3>; 2] = [None, None];
    let mut prev_planted = [false, false];
    let mut origin_xz: [Option<[f32; 2]>; 2] = [None, None];
    let mut max_speed = [0.0f32; 2];
    let mut max_speed_t = [0.0f32; 2];
    let mut max_slide = [0.0f32; 2];
    let mut max_gap = [0.0f32; 2];
    let mut max_pen = [0.0f32; 2];
    let mut max_spread = [0.0f32; 2];
    let mut min_fwd_dot = [1.0f32; 2];
    let mut fadeout_rows: Vec<Value> = Vec::new();
    let mut t05_toes: [Vec<f32>; 2] = [Vec::new(), Vec::new()];

    for step in 0..=n_steps {
        let t = 5.0 + step as f32 * dt;
        let mut pose = rig.rest_pose();
        flight.drive(rig, t, &mut pose);
        info.apply_jaw_close(&mut pose, timeline_jaw_close_deg(t));
        let perch_level_w = smooth01(t, perch_start_s - 0.10, perch_start_s + 0.35)
            * (1.0 - smooth01(t, perch_end_s + 0.75, perch_end_s + 1.15));
        if perch_level_w > 1e-4 {
            info.level_planted_feet(rig, &mut pose, &[true, true], &[perch_level_w, perch_level_w]);
        }
        let mut active_slot: Option<(&str, f32, f32)> = None;
        let mut traces: Vec<FootLockPhaseTrace> = Vec::new();
        let in_trace_window = (14.75..=15.15).contains(&t);
        if t >= perch_start_s && t <= perch_end_s {
            let perch_local = t - perch_start_s;
            for slot in &slots {
                if let Some((w, clip_t)) = slot.weight_and_time(perch_local) {
                    let mut act_pose = rig.rest_pose();
                    PerchActClip::sample_compiled_into(&slot.clip, clip_t, &mut act_pose);
                    pose = pose.blend(&act_pose, w);
                    active_slot = Some((slot.name.as_str(), w, clip_t));
                    break;
                }
            }
            if active_slot.is_some() && perch_level_w > 1e-4 {
                let left_planted =
                    left_lift_local.is_none_or(|(a, b)| perch_local < a || perch_local > b);
                if in_trace_window {
                    traces = info.level_planted_feet_traced(
                        rig,
                        &mut pose,
                        &[left_planted, true],
                        &[perch_level_w, perch_level_w],
                    );
                } else {
                    info.level_planted_feet(
                        rig,
                        &mut pose,
                        &[left_planted, true],
                        &[perch_level_w, perch_level_w],
                    );
                }
            }
        }

        let w = rig.world(&pose);
        let planted_now = [!(t >= lift_start_t && t <= lift_end_t), true];
        let mut step_spd = [0.0f32; 2];
        let mut claw_m = [[0.0f32; 3]; 2];
        for li in 0..2 {
            let p = base_model.transform_point3(w[info.ik_legs[li][2]].w_axis.truncate());
            claw_m[li] = p.to_array();
            if planted_now[li] {
                if let Some(r0) = origin_xz[li] {
                    let dx = p.x - r0[0];
                    let dz = p.z - r0[1];
                    max_slide[li] = max_slide[li].max((dx * dx + dz * dz).sqrt());
                } else {
                    origin_xz[li] = Some([p.x, p.z]);
                }
                if prev_planted[li]
                    && let Some(pp) = prev_pos[li]
                {
                    let spd = p.distance(pp) / dt;
                    step_spd[li] = spd;
                    if spd > max_speed[li] {
                        max_speed[li] = spd;
                        max_speed_t[li] = t;
                    }
                }
            }
            prev_pos[li] = Some(p);
            prev_planted[li] = planted_now[li];
        }

        if in_trace_window {
            let legs_m: Vec<Value> = traces
                .iter()
                .map(|tr| {
                    json!({
                        "leg": tr.leg,
                        "planted": tr.planted,
                        "level_weight": tr.level_weight,
                        "extra_body_drop_m": tr.extra_body_drop_rig * scale,
                        "blended_hip_m": base_model.transform_point3(Vec3::from(tr.blended_hip_rig)).to_array(),
                        "blended_knee_m": base_model.transform_point3(Vec3::from(tr.blended_knee_rig)).to_array(),
                        "blended_ankle_m": base_model.transform_point3(Vec3::from(tr.blended_ankle_rig)).to_array(),
                        "blended_claw_m": base_model.transform_point3(Vec3::from(tr.blended_claw_rig)).to_array(),
                        "ankle_target_m": base_model.transform_point3(Vec3::from(tr.ankle_target_rig)).to_array(),
                        "hip_to_ankle_target_m": tr.hip_to_ankle_target_rig * scale,
                        "chain_reach_m": tr.chain_reach_rig * scale,
                        "ik_residual_m": tr.ik_residual_rig * scale,
                        "ik_refused": tr.ik_refused,
                        "claw_before_reset_m": base_model.transform_point3(Vec3::from(tr.claw_before_reset_rig)).to_array(),
                        "claw_after_reset_m": base_model.transform_point3(Vec3::from(tr.claw_after_reset_rig)).to_array(),
                        "claw_after_toe_conform_m": base_model.transform_point3(Vec3::from(tr.claw_after_toe_conform_rig)).to_array(),
                        "claw_error_after_reset_m": tr.claw_error_after_reset_rig * scale,
                        "claw_error_after_toe_conform_m": tr.claw_error_after_toe_conform_rig * scale,
                    })
                })
                .collect();
            fadeout_rows.push(json!({
                "t_s": t,
                "active_slot": active_slot.map(|(n, w, ct)| json!({ "name": n, "blend_w": w, "clip_t_s": ct })),
                "left_claw_world_m": claw_m[0],
                "left_speed_m_s": step_spd[0],
                "right_claw_world_m": claw_m[1],
                "right_speed_m_s": step_spd[1],
                "phases": legs_m,
            }));
        }

        if step % 12 == 0 {
            let contact = measure_foot_mesh_contact(rig, mesh, info, &pose, base_model);
            if step == 0 {
                t05_toes = [contact[0].toe_min_y_m.clone(), contact[1].toe_min_y_m.clone()];
            }
            for li in 0..2 {
                if planted_now[li] {
                    max_gap[li] = max_gap[li].max(contact[li].gap_m);
                    max_pen[li] = max_pen[li].max(contact[li].penetration_m);
                    max_spread[li] = max_spread[li].max(contact[li].toe_spread_m);
                    min_fwd_dot[li] = min_fwd_dot[li].min(contact[li].front_toe_forward_dot);
                }
            }
        }
    }

    let trace_doc = json!({
        "schema": "agf-perch-fadeout-trace/0.1",
        "window_s": [14.75, 15.15],
        "frames": fadeout_rows,
    });
    std::fs::write(
        out.join("fadeout_trace.json"),
        serde_json::to_string_pretty(&trace_doc)? + "\n",
    )?;

    Ok(json!({
        "window_s": [5.0, 15.0],
        "left_max_speed_m_s": max_speed[0],
        "left_max_speed_t_s": max_speed_t[0],
        "left_max_slide_m": max_slide[0],
        "left_max_gap_m": max_gap[0],
        "left_max_penetration_m": max_pen[0],
        "left_max_toe_spread_m": max_spread[0],
        "left_min_forward_dot": min_fwd_dot[0],
        "left_t05_toe_min_y_m": t05_toes[0],
        "right_max_speed_m_s": max_speed[1],
        "right_max_speed_t_s": max_speed_t[1],
        "right_max_slide_m": max_slide[1],
        "right_max_gap_m": max_gap[1],
        "right_max_penetration_m": max_pen[1],
        "right_max_toe_spread_m": max_spread[1],
        "right_min_forward_dot": min_fwd_dot[1],
        "right_t05_toe_min_y_m": t05_toes[1],
        "fadeout_trace_frames": fadeout_rows.len(),
    }))
}

/// For every planted window, the largest drift of each toe tip from where it was at the start of
/// the window and its largest 60 Hz speed (metres at actor scale). Rear toes point against `forward`
/// in the rest pose.
fn toe_slip(rig: &Rig, info: &PerchRigInfo, clip: &PerchActClip, scale: f32) -> Result<Value> {
    let compiled = clip.to_rig_clip(rig)?;
    let hz = 60.0f32;
    let mut rows = Vec::new();
    for w in &clip.planted_windows {
        let Some((_, toes)) = info.toes.get(w.foot) else {
            continue;
        };
        let Some(fl) = info.foot_levels.get(w.foot).copied().flatten() else {
            continue;
        };
        let foot_rest = info.rest_world[fl.foot_node].w_axis.truncate();
        let tips: Vec<(usize, bool)> = toes
            .iter()
            .filter_map(|t| t.joints.last().copied())
            .map(|j| {
                (
                    j,
                    (info.rest_world[j].w_axis.truncate() - foot_rest).dot(info.map.forward) < 0.0,
                )
            })
            .collect();
        let steps = ((w.end_s - w.start_s) * hz).floor().max(0.0) as usize;
        let mut start: Vec<Vec3> = Vec::new();
        let mut prev: Vec<Vec3> = Vec::new();
        let mut drift = vec![0.0f32; tips.len()];
        let mut speed = vec![0.0f32; tips.len()];
        for i in 0..=steps {
            let t = (w.start_s + i as f32 / hz).min(w.end_s);
            let mut pose: Pose = rig.rest_pose();
            PerchActClip::sample_compiled_into(&compiled, t, &mut pose);
            let world = rig.world(&pose);
            let now: Vec<Vec3> = tips
                .iter()
                .map(|&(j, _)| world[j].w_axis.truncate() * scale)
                .collect();
            if i == 0 {
                start = now.clone();
            } else {
                for k in 0..tips.len() {
                    drift[k] = drift[k].max(now[k].distance(start[k]));
                    speed[k] = speed[k].max(now[k].distance(prev[k]) * hz);
                }
            }
            prev = now;
        }
        let worst = |rear: bool, v: &[f32]| {
            tips.iter()
                .zip(v)
                .filter(|((_, r), _)| *r == rear)
                .map(|(_, x)| *x)
                .fold(0.0f32, f32::max)
        };
        rows.push(json!({
            "foot": w.foot,
            "window_s": [w.start_s, w.end_s],
            "front_toes": tips.iter().filter(|(_, r)| !r).count(),
            "rear_toes": tips.iter().filter(|(_, r)| *r).count(),
            "front_max_drift_m": worst(false, &drift),
            "rear_max_drift_m": worst(true, &drift),
            "front_max_speed_m_s": worst(false, &speed),
            "rear_max_speed_m_s": worst(true, &speed),
        }));
    }
    Ok(Value::Array(rows))
}
