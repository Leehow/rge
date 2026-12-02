//! Opt-in 007h diagnostic. Neither this world nor these jobs are part of the runtime defaults.
use agf_assets::world::{WorldDesc, load_world, load_world_bytes};
use agf_assets::world_cinematic::ActorKey;
use agf_client::{actors, cinematic};
use agf_core::skeleton::Resolved;
use anyhow::{Context, Result, ensure};
use glam::{Mat3, Mat4, Quat, Vec3};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};

const WORLD: &str = "examples/worlds/diag/hero-lookat-review.world.json";
const CAMERA: &str = "hero_three_quarter";
const FIRST: usize = 192;
const END: usize = 384;
const FPS: f32 = 24.0;
const ANGLE_EPS: f32 = 0.001;
// Separate diagnostic residual budget: the authored 60° values are rotation stops, not
// a permitted target error. The archived B plate's maximum head error was 9.90°.
const ERROR_MAX_DEG: f32 = 15.0;
const HERO_ASSETS: [(&str, &str); 2] = [
    (
        "fighter_hero_rig_4k.glb",
        "56c221524d9be48e4dd07b3bfe81b3294c98371db32769043842064dbbdef7fd",
    ),
    (
        "fighter_hero_anim_idle_4k.glb",
        "7432fe5a1e52247ca81052b7d13882c8c7a32216bf50614662f2803d8ce2c083",
    ),
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn world_path() -> PathBuf {
    repo_root().join(WORLD)
}

fn evidence_dir() -> Result<PathBuf> {
    let path = PathBuf::from(
        std::env::var_os("AGF_HOT_RELOAD_EVIDENCE_DIR")
            .context("request test-filter evidence_dir")?,
    );
    ensure!(
        path.file_name().is_some(),
        "expected a job-specific output directory"
    );
    // Cargo launches integration tests with the package directory as cwd; the desk
    // sends a repository-relative runs/ path and pulls from the repository root.
    let path = repo_root().join(path);
    fs::create_dir_all(&path)?;
    Ok(path)
}

fn validated_world(path: &Path) -> Result<WorldDesc> {
    let desc = load_world(path)?;
    let dir = path.parent().context("world directory")?;
    let dirs = actors::search_dirs(dir);
    for (name, expected) in HERO_ASSETS {
        let path = actors::resolve(name, &dirs).with_context(|| format!("missing {name}"))?;
        let actual = format!("{:x}", Sha256::digest(fs::read(path)?));
        ensure!(actual == expected, "{name} does not match 007h: {actual}");
    }
    Ok(desc)
}

fn orientation(m: Mat4) -> Quat {
    let x = m.x_axis.truncate().normalize();
    let y = m.y_axis.truncate();
    let y = (y - x * y.dot(x)).normalize();
    Quat::from_mat3(&Mat3::from_cols(x, y, x.cross(y))).normalize()
}

fn angles(dir: Vec3, map: &Resolved) -> [f32; 2] {
    let f = dir.dot(map.forward);
    let side = dir.dot(map.up.cross(map.forward).normalize());
    [
        side.atan2(f).to_degrees(),
        dir.dot(map.up).atan2(side.hypot(f)).to_degrees(),
    ]
}

#[test]
#[ignore = "opt-in 007h review; requires archived hero assets on the desk compute host"]
fn hero_lookat_007h_telemetry() -> Result<()> {
    let out = evidence_dir()?;
    let path = world_path();
    let desc = validated_world(&path)?;
    let mut diagnostics = Vec::new();
    let (shapes, actors) = actors::build_actors(
        &desc.actors,
        path.parent().context("world directory")?,
        0,
        &mut diagnostics,
    );
    ensure!(diagnostics.is_empty(), "actor diagnostics: {diagnostics:?}");
    ensure!(actors.len() == 2 && actors[0].id == "hero" && actors[1].id == "target-point");
    let hero = &actors[0];
    let shape = &shapes[hero.shape_index];
    let rig = shape
        .placement
        .mesh
        .as_ref()
        .and_then(|m| m.rig.as_ref())
        .context("007h hero rig")?;
    let motion = hero.motion().context("007h hero idle motion")?;
    let solver = motion.look_at.as_ref().context("007h look-at solver")?;
    let idle = solver.animation_driver().context("007h idle pose driver")?;
    let map = motion
        .resolved_map
        .as_ref()
        .context("007h hero skeleton map")?;
    let head = map.head.context("hero head joint")?;
    let neck = *map.neck.last().context("hero neck joint")?;
    let rest = rig.world(&rig.rest_pose());
    let params = &solver.params;
    let keys = &desc.actors[1]
        .path
        .as_ref()
        .context("007h trajectory")?
        .keys;
    ensure!(keys.len() == END, "expected A pre-roll and all B frames");
    for (i, key) in keys.iter().enumerate() {
        ensure!(
            (key.t - i as f64 / f64::from(FPS)).abs() < 1e-9,
            "bad route time at frame {i}"
        );
    }

    // The archived Mixamo rig has no independent eyeball joints. Report inherited head
    // direction explicitly; refuse to silently label a different rig's actual eyes as a proxy.
    ensure!(
        !rig.nodes
            .iter()
            .any(|node| node.name.to_ascii_lowercase().contains("eye")),
        "007h eye proxy needs re-evaluation for a rig with eye nodes"
    );
    let mut csv = BufWriter::new(fs::File::create(out.join("hero-lookat-per-frame.csv"))?);
    writeln!(
        csv,
        "global_frame,time_s,target_x_m,target_y_m,target_z_m,head_yaw_deg,head_pitch_deg,neck_yaw_deg,neck_pitch_deg,eye_yaw_deg,eye_pitch_deg,eye_source,head_eye_proxy_error_deg,neck_error_deg,idle_head_error_deg,requested_yaw_deg,requested_pitch_deg,applied_yaw_deg,applied_pitch_deg,yaw_request_clamped,pitch_request_past_soft_limit,yaw_give_up,yaw_at_applied_stop,pitch_at_applied_stop"
    )?;

    let mut errors = Vec::new();
    let mut peak_error = 0.0f32;
    let mut sum_error = 0.0;
    let mut sum_idle_error = 0.0;
    for (frame, key) in keys.iter().enumerate().skip(FIRST) {
        let t = FIRST as f32 / FPS + (frame - FIRST) as f32 / FPS;
        let target = hero
            .look_at_world_target(t)
            .with_context(|| format!("target missing at {frame}"))?;
        let expected = Vec3::from(key.position.map(|v| v as f32));
        ensure!(
            target.distance(expected) < 0.001,
            "route changed at frame {frame}"
        );

        let playback = shape.placement.playback;
        let pose = rig.pose(playback, t);
        let idle_pose = rig.pose_with_driver(playback, t, Some(idle.as_ref()));
        let current = rig.world(&pose);
        let idle_world = rig.world(&idle_pose);
        let model = hero.transform(t);
        let rig_to_world = model * agf_core::attach::mesh_to_shape(shape, rig);
        let measure = |joint: usize, current: &[Mat4]| {
            let fwd =
                (orientation(current[joint]) * orientation(rest[joint]).inverse()) * map.forward;
            let joint_pos = rig_to_world.transform_point3(current[joint].w_axis.truncate());
            let facing = rig_to_world.transform_vector3(fwd).normalize();
            let aim = (target - joint_pos).normalize();
            (angles(fwd, map), facing.angle_between(aim).to_degrees())
        };
        let ([hy, hp], error) = measure(head, &current);
        let ([ny, np], neck_error) = measure(neck, &current);
        let (_, idle_error) = measure(head, &idle_world);
        let [yaw, pitch] = solver.resolved_angles(t).map(f32::to_degrees);
        // Use the actual solver input (rest-eye origin in model space), not the final
        // animated eye proxy. Pitch is soft saturation, not a hard request clamp.
        let [requested_yaw, requested_pitch] = angles(
            model.inverse().transform_point3(target) - rest[head].w_axis.truncate(),
            map,
        );
        let pitched_limit = if requested_pitch < 0.0 {
            params.max_pitch_down_deg
        } else {
            params.max_pitch_up_deg
        };
        let give_up = requested_yaw.abs() > params.give_up_yaw_deg;
        let yaw_request_clamped = !give_up && requested_yaw.abs() > params.max_yaw_deg;
        let pitch_request_past_soft_limit = !give_up && requested_pitch.abs() > pitched_limit;
        let yaw_at_applied_stop = yaw.abs() >= params.max_yaw_deg - ANGLE_EPS;
        let pitch_at_applied_stop = pitch >= params.max_pitch_up_deg - ANGLE_EPS
            || pitch <= -params.max_pitch_down_deg + ANGLE_EPS;
        writeln!(
            csv,
            "{frame},{t:.6},{:.6},{:.6},{:.6},{hy:.6},{hp:.6},{ny:.6},{np:.6},{hy:.6},{hp:.6},inherited_head_proxy,{error:.6},{neck_error:.6},{idle_error:.6},{requested_yaw:.6},{requested_pitch:.6},{yaw:.6},{pitch:.6},{yaw_request_clamped},{pitch_request_past_soft_limit},{give_up},{yaw_at_applied_stop},{pitch_at_applied_stop}",
            target.x, target.y, target.z,
        )?;

        let in_limits = |y: f32, p: f32| {
            y.abs() <= params.max_yaw_deg + ANGLE_EPS
                && p >= -params.max_pitch_down_deg - ANGLE_EPS
                && p <= params.max_pitch_up_deg + ANGLE_EPS
        };
        if !in_limits(yaw, pitch) || !in_limits(hy, hp) || !in_limits(ny, np) {
            errors.push(format!("{frame}: yaw/pitch outside configured bounds"));
        }
        if !error.is_finite()
            || error > ERROR_MAX_DEG
            || !neck_error.is_finite()
            || !idle_error.is_finite()
        {
            errors.push(format!(
                "{frame}: invalid or excessive head/eye-proxy residual ({error:.3}°)"
            ));
        }
        if pose
            .0
            .iter()
            .zip(&idle_pose.0)
            .enumerate()
            .any(|(i, (on, off))| {
                on.t != off.t
                    || on.s != off.s
                    || (i != head && !map.neck.contains(&i) && on.r != off.r)
            })
        {
            errors.push(format!("{frame}: look-at changed a non-driven channel"));
        }
        peak_error = peak_error.max(error);
        sum_error += error;
        sum_idle_error += idle_error;
    }
    csv.flush()?;
    let count = (END - FIRST) as f32;
    println!(
        "007h B: {} frames, head/eye proxy error mean={:.3}°, max={peak_error:.3}°; idle mean={:.3}°",
        END - FIRST,
        sum_error / count,
        sum_idle_error / count
    );
    ensure!(
        errors.is_empty(),
        "{} bad checks: {:?}",
        errors.len(),
        &errors[..errors.len().min(12)]
    );
    ensure!(
        sum_error < sum_idle_error,
        "look-at did not improve aim over the same idle"
    );
    Ok(())
}

#[test]
#[ignore = "opt-in 007h review; requires archived hero assets on the desk compute host"]
fn hero_lookat_007h_yaw_limit_telemetry() -> Result<()> {
    let path = world_path();
    let dir = path.parent().context("world directory")?;
    let mut desc = validated_world(&path)?;
    // Isolate the absolute rotation limit on the real rig at rest. The original
    // telemetry test separately exercises the active idle layer on the 007h path.
    let motion = desc.actors[0].motion.as_mut().context("hero motion")?;
    motion.clips.clear();
    motion.extra_clips.clear();
    let mut diagnostics = Vec::new();
    let (shapes, actors) = actors::build_actors(&desc.actors, dir, 0, &mut diagnostics);
    ensure!(
        diagnostics.is_empty() && actors.len() == 2,
        "{diagnostics:?}"
    );
    let hero = &actors[0];
    let shape = &shapes[hero.shape_index];
    let rig = shape
        .placement
        .mesh
        .as_ref()
        .and_then(|mesh| mesh.rig.as_ref())
        .context("hero rig")?;
    let map = hero
        .motion()
        .and_then(|motion| motion.resolved_map.as_ref())
        .context("hero skeleton map")?;
    let head = map.head.context("hero head joint")?;
    let neck = *map.neck.last().context("hero neck joint")?;
    let rest = rig.world(&rig.rest_pose());
    let rest_eye = rest[head].w_axis.truncate();
    let side = map.up.cross(map.forward).normalize();
    let model = hero.transform(0.0);
    let keys = &mut desc.actors[1].path.as_mut().context("target path")?.keys;
    // Hold past the 60° stop but within the 120° acquisition range. Then cross
    // the rear seam (+180° to -180°) while the target is out of view on both sides.
    *keys = [
        (0.0, 35.0f32),
        (1.0, 100.0),
        (6.0, 100.0),
        (7.0, 170.0),
        (9.0, 190.0),
        (11.0, 190.0),
    ]
    .into_iter()
    .map(|(t, yaw)| {
        let (sin, cos) = yaw.to_radians().sin_cos();
        let target = model.transform_point3(rest_eye + 5.0 * (map.forward * cos + side * sin));
        ActorKey {
            t,
            position: target.to_array().map(f64::from),
            rotation_deg: None,
        }
    })
    .collect();
    let (shapes, actors) = actors::build_actors(&desc.actors, dir, 0, &mut diagnostics);
    ensure!(
        diagnostics.is_empty() && actors.len() == 2,
        "{diagnostics:?}"
    );
    let hero = &actors[0];
    let placement = &shapes[hero.shape_index].placement;
    let rig = placement
        .mesh
        .as_ref()
        .and_then(|mesh| mesh.rig.as_ref())
        .context("limit test hero rig")?;
    let solver = hero
        .motion()
        .and_then(|motion| motion.look_at.as_ref())
        .context("limit test look-at solver")?;
    ensure!(
        solver.animation_driver().is_none() && placement.playback.is_none(),
        "limit test must start from rest"
    );
    let mut csv = BufWriter::new(fs::File::create(
        evidence_dir()?.join("hero-lookat-yaw-limit.csv"),
    )?);
    writeln!(
        csv,
        "time_s,requested_yaw_deg,requested_pitch_deg,applied_yaw_deg,applied_pitch_deg,head_yaw_deg,head_pitch_deg,neck_yaw_deg,neck_pitch_deg"
    )?;
    let mut prev = [0.0f32; 3];
    let mut requested_stop = false;
    let mut applied_stop = false;
    let mut before_seam = false;
    let mut after_seam = false;
    let mut peak = 0.0f32;
    for frame in 0..=264 {
        let t = frame as f32 / FPS;
        let target = hero
            .look_at_world_target(t)
            .context("missing limit target")?;
        let [request, request_pitch] = angles(
            hero.transform(t).inverse().transform_point3(target) - rest_eye,
            map,
        );
        let [yaw, pitch] = solver.resolved_angles(t).map(f32::to_degrees);
        let posed = rig.world(&rig.pose(placement.playback, t));
        let measure = |joint: usize| {
            angles(
                (orientation(posed[joint]) * orientation(rest[joint]).inverse()) * map.forward,
                map,
            )
        };
        let [hy, hp] = measure(head);
        let [ny, np] = measure(neck);
        writeln!(
            csv,
            "{t:.6},{request:.6},{request_pitch:.6},{yaw:.6},{pitch:.6},{hy:.6},{hp:.6},{ny:.6},{np:.6}"
        )?;
        for angle in [yaw, pitch, hy, hp, ny, np] {
            ensure!(
                angle.abs() <= 60.0 + ANGLE_EPS,
                "frame {frame}: output {angle}°"
            );
        }
        for (current, previous) in [yaw, hy, ny].into_iter().zip(&mut prev) {
            ensure!(
                current >= -ANGLE_EPS && (current - *previous).abs() < 5.0,
                "frame {frame}: yaw flipped or jumped from {previous}° to {current}°"
            );
            *previous = current;
        }
        peak = peak.max(yaw);
        if (1.0..=6.0).contains(&t) && (95.0..105.0).contains(&request) {
            requested_stop = true;
            applied_stop |= yaw >= 59.95 && hy >= 59.95;
        }
        before_seam |= request > 175.0;
        after_seam |= request < -175.0;
    }
    csv.flush()?;
    ensure!(
        requested_stop && applied_stop,
        "yaw did not reach its 60° stop: peak {peak:.4}°"
    );
    ensure!(
        before_seam && after_seam,
        "target did not cross the rear yaw seam"
    );
    ensure!(
        prev.iter().all(|angle| angle.abs() < 0.1),
        "yaw did not return to neutral: {prev:?}"
    );
    println!(
        "007h rear sweep: 265 frames, applied yaw peak {peak:.4}°; rear seam crossed without a flip"
    );
    Ok(())
}

fn capture(world: &Path, out: &Path) -> Result<Value> {
    let mut report = cinematic::run(&[
        "--world".into(),
        world.to_str().context("UTF-8 world path")?.into(),
        "--camera".into(),
        CAMERA.into(),
        "--time-s".into(),
        (FIRST as f32 / FPS).to_string(),
        "--fps".into(),
        FPS.to_string(),
        "--frames".into(),
        (END - FIRST).to_string(),
        "--size".into(),
        "1920x1080".into(),
        "--samples".into(),
        "4".into(),
        "--warmup".into(),
        "0".into(),
        "--temporal".into(),
        "off".into(),
        "--mp4".into(),
        "off".into(),
        "--out".into(),
        out.to_str().context("UTF-8 output path")?.into(),
    ])?;
    ensure!(
        report["size"] == json!([1920, 1080])
            && report["frames"] == json!(END - FIRST)
            && report["adapter"]
                .as_str()
                .is_some_and(|name| name.contains("RTX 5080")),
        "unexpected capture report: {report}"
    );
    report["backend"] = json!(agf_render::planned_backend_tag());
    for field in ["world_file", "frames_dir", "mp4_target"] {
        report
            .as_object_mut()
            .context("capture report object")?
            .remove(field);
    }
    Ok(report)
}

#[test]
#[ignore = "opt-in 007h review capture on leehowpc/DX12"]
fn hero_lookat_007h_render() -> Result<()> {
    ensure!(
        agf_render::planned_backend_tag() == "dx12",
        "diagnostic render requires DX12"
    );
    let out = evidence_dir()?;
    let path = world_path();
    let desc = validated_world(&path)?;
    let mut diagnostics = Vec::new();
    let (_, actors) = actors::build_actors(
        &desc.actors,
        path.parent().context("world directory")?,
        0,
        &mut diagnostics,
    );
    ensure!(
        diagnostics.is_empty() && actors.len() == 2,
        "diagnostic actors: {diagnostics:?}"
    );
    ensure!(
        actors[0].look_at_world_target(FIRST as f32 / FPS).is_some(),
        "look-at inactive"
    );

    // Only review stills and small receipts are pulled. The two full sequences remain on PC.
    let scratch = out.with_extension("raw");
    fs::create_dir_all(&scratch)?;
    // Build both variants beside one another so all relative actor paths resolve identically.
    let mut enabled: Value = serde_json::from_slice(&fs::read(&path)?)?;
    let dir = path.parent().context("world directory")?;
    let field = &mut enabled["actors"][0]["motion"]["skeleton_map"];
    let source = dir.join(field.as_str().context("skeleton map path")?);
    *field = json!(source.to_str().context("UTF-8 skeleton map path")?);
    let mut disabled = enabled.clone();
    disabled["actors"][0]
        .as_object_mut()
        .context("hero actor")?
        .remove("look_at");

    for (label, world) in [("on", enabled), ("off", disabled)] {
        let bytes = serde_json::to_vec(&world)?;
        load_world_bytes(&bytes)?;
        let world_path = scratch.join(format!("{label}.world.json"));
        fs::write(&world_path, bytes)?;
        let raw = scratch.join(label);
        let report = capture(&world_path, &raw)?;
        fs::write(
            out.join(format!("{label}-capture.json")),
            serde_json::to_vec_pretty(&report)?,
        )?;
        for frame in [192, 216, 267, 383] {
            let source = raw.join("frames").join(format!("{:05}.jpg", frame - FIRST));
            let pixels = image::open(source)?.into_rgb8();
            ensure!(pixels.dimensions() == (1920, 1080));
            let file = fs::File::create(out.join(format!("{label}-f{frame}.jpg")))?;
            image::codecs::jpeg::JpegEncoder::new_with_quality(BufWriter::new(file), 88)
                .encode_image(&pixels)?;
        }
    }
    println!(
        "Full 007h diagnostic frame sequences: {}",
        scratch.display()
    );
    Ok(())
}
