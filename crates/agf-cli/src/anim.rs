//! `agf anim`: skeleton maps and humanoid retargeting (CPU only).
//!
//!   agf anim automap <rig.glb> <asset> <out.json>
//!   agf anim retarget <src.glb> <src_map.json> <dst.glb> <dst_map.json>
//!       --clips <src>[=<dst>],... --out <dir> [--foot-contact] [--align-limbs] [--src-ref <clip>@<seconds>]
//!       [--hz 30] [--height-m 1.8] [--root-scale <k>]
//!
//! Retarget writes one animation-only GLB per clip (`<dst>.glb`, merged by joint name through
//! `actors[].motion.extra_clips`) and `retarget-report.json` (per clip: contacts, foot slip in
//! model units and in metres at `--height-m`, flipped joints, rotation jumps, root travel).
use agf_assets::anim_glb;
use agf_core::{
    retarget::{Retarget, RetargetOptions},
    skeleton::SkeletonMap,
};
use anyhow::{Context, Result, bail};
use serde_json::json;
use std::path::Path;

pub fn run(args: &[String]) -> Result<serde_json::Value> {
    match args.first().map(String::as_str) {
        Some("automap") => {
            let [_, glb, asset, out] = args else { bail!("usage: agf anim automap <rig.glb> <asset> <out.json>") };
            let rig = anim_glb::load_rig(&std::fs::read(glb)?)?;
            let map = agf_core::skeleton::auto_map(&rig, asset)?;
            if let Some(dir) = Path::new(out).parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(out, serde_json::to_string_pretty(&map)? + "\n")?;
            Ok(serde_json::to_value(&map)?)
        }
        Some("retarget") => retarget(&args[1..]),
        _ => bail!("usage: agf anim automap|retarget ..."),
    }
}

fn retarget(a: &[String]) -> Result<serde_json::Value> {
    let mut pos = Vec::new();
    let (mut clips, mut out, mut opts, mut height_m, mut src_ref) = (None, None, RetargetOptions::default(), 1.8f32, None);
    let mut i = 0;
    while i < a.len() {
        let val = |i: usize| a.get(i + 1).with_context(|| format!("{} needs a value", a[i]));
        match a[i].as_str() {
            "--clips" => clips = Some(val(i)?.clone()),
            "--out" => out = Some(val(i)?.clone()),
            "--hz" => opts.sample_hz = val(i)?.parse()?,
            "--height-m" => height_m = val(i)?.parse()?,
            "--root-scale" => opts.root_scale = Some(val(i)?.parse()?),
            "--src-ref" => src_ref = Some(val(i)?.clone()),
            "--foot-contact" | "--align-limbs" => {
                if a[i] == "--foot-contact" {
                    opts.foot_contact = true;
                } else {
                    opts.align_limbs = true;
                }
                i += 1;
                continue;
            }
            s if s.starts_with("--") => bail!("unknown option {s}"),
            _ => {
                pos.push(a[i].clone());
                i += 1;
                continue;
            }
        }
        i += 2;
    }
    let [src_glb, src_map, dst_glb, dst_map] = pos.as_slice() else {
        bail!("usage: agf anim retarget <src.glb> <src_map.json> <dst.glb> <dst_map.json> --clips a[=b],... --out <dir>")
    };
    let clips = clips.context("--clips is required")?;
    let out = out.context("--out is required")?;
    let src_bytes = std::fs::read(src_glb).with_context(|| format!("read {src_glb}"))?;
    let dst_bytes = std::fs::read(dst_glb).with_context(|| format!("read {dst_glb}"))?;
    let src = anim_glb::load_rig(&src_bytes)?;
    let dst = anim_glb::load_rig(&dst_bytes)?;
    let sm = SkeletonMap::from_json(&std::fs::read(src_map)?)?.resolve(&src)?;
    let dm = SkeletonMap::from_json(&std::fs::read(dst_map)?)?.resolve(&dst)?;
    let clip_index = |n: &str| src.clips.iter().position(|c| c.name == n).with_context(|| format!("source has no clip `{n}`"));
    if let Some(r) = &src_ref {
        let (n, t) = r.split_once('@').context("--src-ref <clip>@<seconds>")?;
        opts.src_reference = Some((clip_index(n)?, t.parse()?));
    }
    let metres = height_m / anim_glb::bind_height(&dst_bytes)?;
    let rt = Retarget::new(&src, &sm, &dst, &dm, opts.clone())?;
    let dir = Path::new(&out);
    std::fs::create_dir_all(dir)?;
    let mut reports = Vec::new();
    for spec in clips.split(',').filter(|s| !s.is_empty()) {
        let (from, to) = spec.split_once('=').unwrap_or((spec, spec));
        let (clip, rep) = rt.clip(clip_index(from)?, to)?;
        let file = dir.join(format!("{to}.glb"));
        std::fs::write(&file, anim_glb::clip_glb(&dst_bytes, &clip)?)?;
        let mut r = serde_json::to_value(&rep)?;
        r["source_clip"] = json!(from);
        r["file"] = json!(file.file_name().unwrap().to_string_lossy());
        r["slip_max_cm_per_frame"] = json!(rep.slip_max * metres * 100.0);
        r["slip_mean_cm_per_frame"] = json!(rep.slip_mean * metres * 100.0);
        r["slip_max_before_ik_cm_per_frame"] = json!(rep.slip_max_before_ik * metres * 100.0);
        r["root_speed_m_s"] = json!(rep.root_displacement[0].hypot(rep.root_displacement[2]) * metres / rep.duration_s.max(1e-6));
        reports.push(r);
    }
    let report = json!({
        "schema": "agf-retarget-report/0.1",
        "source": Path::new(src_glb).file_name().map(|f| f.to_string_lossy()),
        "destination": Path::new(dst_glb).file_name().map(|f| f.to_string_lossy()),
        "options": opts,
        "leg_ratio": rt.leg_ratio,
        "metres_per_unit": metres,
        "height_m": height_m,
        "pairs": rt.pairs.len(),
        "clips": reports,
    });
    std::fs::write(dir.join("retarget-report.json"), serde_json::to_string_pretty(&report)? + "\n")?;
    Ok(report)
}
