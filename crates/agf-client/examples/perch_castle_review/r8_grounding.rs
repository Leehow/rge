//! Shot-specific review/bake. The production flight and terrain code remain unchanged.

use super::*;
use agf_core::{
    animation::{Clip, Interpolation, Property},
    perch_acts::NamedTrack,
};
use glam::{Quat, Vec2};
use sha2::{Digest, Sha256};

pub(super) const WORLD: &str = "examples/worlds/headscratch-r8-shot-b-review.world.json";
// The frozen 007h B camera and merlon are retained, but this engine lacks the Shot B sky/AgX overrides.
const OMITTED_SHOT_B_WORLD_FIELDS: [&str; 2] =
    ["atmosphere.scattering.sky_exposure_ev", "render.look"];
const KEEP: &str = "rivervale-castle.bldg-keep";
pub(super) const ANCHOR: Vec3 = Vec3::new(54.417, 90.51, -38.004);
// 0204 reports a nominal feet centre, not a point tested for stone. The cap
// is L-shaped: its notch sits under this centre, with stone 10 cm to +Z.
const CAP: Vec2 = Vec2::new(55.642, -36.168);
const CAP_PROBE: Vec2 = Vec2::new(CAP.x, CAP.y + 0.10);
const YAW: f32 = 30.0;
const CONTACT_M: f32 = 0.03;

type Triangle = [Vec3; 3];

fn tower_triangles(shape: &Shape) -> Result<Vec<Triangle>> {
    let mesh = shape
        .placement
        .mesh
        .as_ref()
        .context("donjon has no mesh")?;
    let lo = Vec3::from(shape.min);
    let size = Vec3::from(shape.max) - lo;
    Ok(mesh
        .parts
        .iter()
        .flat_map(|part| {
            part.indices.chunks_exact(3).map(move |tri| {
                [tri[0], tri[1], tri[2]].map(|i| {
                    shape.placement.model.transform_point3(
                        lo + size * Vec3::from(part.vertices[i as usize].position),
                    )
                })
            })
        })
        .collect())
}

fn surface(tris: &[Triangle], x: f32, z: f32) -> Option<f32> {
    tris.iter()
        .filter_map(|&[a, b, c]| ray_triangle_y_any(x, z, a, b, c))
        .max_by(f32::total_cmp)
}

/// Broad-phase grid over the same triangles, not a sampled height map. The narrow
/// phase still intersects the real mesh, including holes between crenellations.
struct TowerSurface(std::collections::HashMap<(i32, i32), Vec<Triangle>>);

impl TowerSurface {
    fn new(tris: &[Triangle]) -> Self {
        let mut cells = std::collections::HashMap::<_, Vec<_>>::new();
        for &tri in tris {
            let lo = tri[0].min(tri[1]).min(tri[2]);
            let hi = tri[0].max(tri[1]).max(tri[2]);
            for z in lo.z.floor() as i32..=hi.z.floor() as i32 {
                for x in lo.x.floor() as i32..=hi.x.floor() as i32 {
                    cells.entry((x, z)).or_default().push(tri);
                }
            }
        }
        Self(cells)
    }

    fn height(&self, x: f32, z: f32) -> Option<f32> {
        surface(self.0.get(&(x.floor() as i32, z.floor() as i32))?, x, z)
    }
}

fn cap_triangles(tower: &[Triangle]) -> Vec<Triangle> {
    // Keep only horizontal triangles on the audited SE corner, not the sill,
    // recessed roof, adjacent merlons, or the turret peak.
    tower
        .iter()
        .copied()
        .filter(|tri| {
            tri.iter().all(|p| (p.y - ANCHOR.y).abs() <= CONTACT_M)
                && tri.iter().any(|p| Vec2::new(p.x, p.z).distance(CAP) < 1.35)
        })
        .collect()
}

fn sample(rig: &Rig, clip: &Clip, t: f32) -> Pose {
    let mut pose = rig.rest_pose();
    PerchActClip::sample_compiled_into(clip, t, &mut pose);
    pose
}

struct Sole {
    foot: Vec<usize>,
    toes: Vec<Vec<usize>>,
}

impl Sole {
    fn right(rig: &Rig, mesh: &Mesh, info: &PerchRigInfo) -> Result<Self> {
        let sole = info
            .foot_levels
            .get(1)
            .and_then(|p| *p)
            .context("right foot sole not resolved")?;
        let (_, toes) = info.toes.get(1).context("right foot toes not resolved")?;
        let mut nodes = vec![false; rig.nodes.len()];
        nodes[sole.foot_node] = true;
        let collect = |nodes: &[bool]| {
            vertex_shares(rig, mesh, nodes)
                .into_iter()
                .enumerate()
                .filter_map(|(i, share)| (share > 0.25).then_some(i))
                .collect::<Vec<_>>()
        };
        let mut foot = collect(&nodes);
        let toes: Vec<_> = toes
            .iter()
            .map(|toe| {
                let mut nodes = vec![false; rig.nodes.len()];
                for &j in &toe.joints {
                    nodes[j] = true;
                }
                collect(&nodes)
            })
            .collect();
        ensure!(
            toes.len() >= 2 && toes.iter().all(|toe| !toe.is_empty()),
            "missing skinned right-claw samples"
        );
        foot.extend(toes.iter().flatten().copied());
        foot.sort_unstable();
        foot.dedup();
        Ok(Self { foot, toes })
    }

    fn check(&self, points: &[Vec3], cap: &[Triangle], delta: Vec3) -> Option<(f32, usize, Vec3)> {
        let contact = |indices: &[usize]| {
            indices
                .iter()
                .filter_map(|&i| {
                    let p = points[i] + delta;
                    surface(cap, p.x, p.z).map(|y| (p.y - y, p))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
        };
        let (signed, at) = contact(&self.foot)?;
        let claws = self
            .toes
            .iter()
            .filter(|indices| contact(indices).is_some_and(|(d, _)| d.abs() <= CONTACT_M))
            .count();
        Some((signed, claws, at))
    }
}

fn fit_sole(
    sole: &Sole,
    points: &[Vec3],
    cap: &[Triangle],
    tower: &[Triangle],
    eye: Vec3,
) -> Result<Vec3> {
    let lowest = |indices: &[usize]| {
        indices
            .iter()
            .map(|&i| points[i])
            .min_by(|a, b| a.y.total_cmp(&b.y))
            .expect("nonempty sole samples")
    };
    let centre = sole.toes.iter().map(|ids| lowest(ids)).sum::<Vec3>() / sole.toes.len() as f32;
    let guess = Vec3::new(CAP.x - centre.x, 0.0, CAP.y - centre.z);
    // One fixed XZ offset for the whole clip. Do not chase the foot frame by frame.
    let mut best: Option<(usize, f32, Vec3)> = None;
    for z in -14..=14 {
        for x in -14..=14 {
            let search = Vec3::new(x as f32 * 0.05, 0.0, z as f32 * 0.05);
            let mut d = guess + search;
            if let Some((signed, _, _)) = sole.check(points, cap, d) {
                d.y = -signed;
                if let Some((_, claws, at)) = sole.check(points, cap, d) {
                    // Prefer a practical footprint and retain the audited centre as a tie-break.
                    let sight = at + Vec3::Y * 0.08 - eye;
                    let hidden = tower.iter().any(|&tri| {
                        ray_triangle(eye, sight.normalize(), tri)
                            .is_some_and(|t| t < sight.length() - 0.01)
                    });
                    let score = Vec2::new(at.x, at.z).distance(CAP)
                        + search.length()
                        + if hidden { 3.0 } else { 0.0 };
                    if best.is_none_or(|(n, s, _)| claws > n || (claws == n && score < s)) {
                        best = Some((claws, score, d));
                    }
                }
            }
        }
    }
    let (claws, _, d) = best.context("no right-claw contact found on this merlon")?;
    ensure!(
        claws >= 2,
        "could not put at least two right claws on the merlon"
    );
    Ok(d)
}

/// Aim the tail beyond the cap before curving it down. Each local correction is limited
/// and preserves the existing segment lengths; no root or leg rotations are changed.
fn hang_tail(
    rig: &Rig,
    pose: &mut Pose,
    chain: &[usize],
    outward_rig: Vec3,
    bend: f32,
    weight: f32,
) {
    if weight <= 0.0 {
        return;
    }
    for (i, edge) in chain.windows(2).enumerate() {
        let [j, child] = [edge[0], edge[1]];
        if rig.nodes[child].parent != Some(j) {
            continue;
        }
        let fk = rig.world(pose);
        let w = fk[j];
        let original = (fk[child].w_axis - w.w_axis).truncate().normalize_or_zero();
        if original == Vec3::ZERO {
            continue;
        }
        let u = (i as f32 / (chain.len() - 2) as f32).clamp(0.0, 1.0);
        let angle = (-0.04 + bend * ((u - 0.23) / 0.77).clamp(0.0, 1.0)).clamp(-0.12, 1.4);
        let dir = outward_rig * angle.cos() - Vec3::Y * angle.sin();
        let inv = w.inverse();
        let from = inv.transform_vector3(original).normalize_or_zero();
        let to = inv.transform_vector3(dir).normalize_or_zero();
        if from == Vec3::ZERO || to == Vec3::ZERO {
            continue;
        }
        let turn = Quat::from_rotation_arc(from, to);
        let max_turn = (12.0 + 20.0 * u).to_radians();
        let angle = turn.angle_between(Quat::IDENTITY);
        let fraction = if angle > max_turn {
            max_turn / angle
        } else {
            1.0
        };
        pose.0[j].r = (pose.0[j].r * Quat::IDENTITY.slerp(turn, weight * fraction)).normalize();
    }
}

fn tail_stats(
    tower: &TowerSurface,
    shape: &Shape,
    rig: &Rig,
    pose: &Pose,
    chain: &[usize],
    tip_ids: &[usize],
) -> (Vec3, f32, usize) {
    let tip = shape
        .placement
        .model
        .transform_point3(rig.world(pose)[*chain.last().unwrap()].w_axis.truncate());
    let points = skinned_world_points(shape, rig, pose);
    let mut max_burial = 0.0_f32;
    let mut exterior_under_cap = 0;
    for &i in tip_ids {
        let p = points[i];
        if let Some(y) = tower.height(p.x, p.z) {
            max_burial = max_burial.max(y - p.y);
        } else if p.y < ANCHOR.y - 0.2 {
            exterior_under_cap += 1;
        }
    }
    (tip, max_burial, exterior_under_cap)
}

fn weight(t: f32, duration: f32) -> f32 {
    let s = (t / 0.8).min((duration - t) / 0.8).clamp(0.0, 1.0);
    s * s * (3.0 - 2.0 * s)
}

fn apply_tail_offsets(pose: &mut Pose, offsets: &[(usize, Quat)], blend: f32) {
    for &(j, correction) in offsets {
        pose.0[j].r = (pose.0[j].r * Quat::IDENTITY.slerp(correction, blend)).normalize();
    }
}

fn bake_tail(rig: &Rig, source: &Clip, clip: &mut PerchActClip, offsets: &[(usize, Quat)]) {
    let count = (clip.duration_s * clip.sample_hz).ceil() as usize;
    let times: Vec<_> = (0..=count)
        .map(|i| (i as f32 / clip.sample_hz).min(clip.duration_s))
        .collect();
    let poses: Vec<_> = times
        .iter()
        .map(|&t| {
            let mut p = sample(rig, source, t);
            apply_tail_offsets(&mut p, offsets, weight(t, clip.duration_s));
            p
        })
        .collect();
    for &(j, _) in offsets {
        let node = &rig.nodes[j].name;
        clip.tracks
            .retain(|c| &c.node != node || c.property != Property::Rotation);
        clip.tracks.push(NamedTrack {
            node: node.clone(),
            property: Property::Rotation,
            interpolation: Interpolation::Linear,
            times: times.clone(),
            values: poses.iter().map(|p| p.0[j].r.to_array()).collect(),
        });
    }
}

fn view(cam: &GateCamera, size: [u32; 2]) -> LookView {
    let eye = Vec3::from(cam.eye);
    LookView::new(
        eye,
        Vec3::from(cam.target) - eye,
        (cam.fov_y_rad * 0.5).tan(),
        size[0] as f32 / size[1] as f32,
    )
}

fn crop(img: &RgbImage, cam: &GateCamera, p: Vec3, [w, h]: [u32; 2]) -> RgbImage {
    let v = view(cam, [img.width(), img.height()]);
    let (x, y, _) = v.screen(v.local(p), [img.width() as usize, img.height() as usize]);
    let x = (x.round() as i32 - (w / 2) as i32).clamp(0, (img.width() - w) as i32) as u32;
    let y = (y.round() as i32 - (h / 2) as i32).clamp(0, (img.height() - h) as i32) as u32;
    image::imageops::crop_imm(img, x, y, w, h).to_image()
}

// Keep the original 155:110 framing scale when possible and the same rectangle
// in every panel. Add room only if the measured motion needs it.
fn strip_rect(lo: Vec2, hi: Vec2, [w, h]: [u32; 2]) -> Result<[u32; 4]> {
    let size = Vec2::new(w as f32, h as f32);
    ensure!(
        lo.is_finite()
            && hi.is_finite()
            && lo.cmpge(Vec2::ZERO).all()
            && hi.cmpge(lo).all()
            && hi.cmplt(size).all(),
        "scratch subject is outside the authored camera: {lo:?}..{hi:?} in {size:?}"
    );
    let padded_lo = (lo - Vec2::splat(8.0)).floor().max(Vec2::ZERO);
    let padded_hi = (hi + Vec2::splat(8.0)).ceil().min(size);
    let span = padded_hi - padded_lo;
    let units = (span.x / 31.0).max(span.y / 22.0).ceil().max(5.0) as u32;
    let [cw, ch] = [31 * units, 22 * units];
    ensure!(
        cw <= w && ch <= h,
        "scratch subject cannot fit a strip panel"
    );
    let extent = Vec2::new(cw as f32, ch as f32);
    let origin = ((padded_lo + padded_hi - extent) * 0.5)
        .round()
        .clamp(Vec2::ZERO, size - extent);
    ensure!(
        origin.cmple(padded_lo).all() && (origin + extent).cmpge(padded_hi).all(),
        "strip rectangle misses the scratch subject"
    );
    Ok([origin.x as u32, origin.y as u32, cw, ch])
}

fn grab(
    renderer: &mut Renderer,
    world: &RivervaleWorld,
    clip: (f32, f32),
    cam: &GateCamera,
    size: [u32; 2],
) -> Result<RgbImage> {
    renderer.camera = Some(cam.pose_range(clip.0, clip.1).camera(Mode::Diorama, size));
    renderer.reset_temporal_history();
    let ticket = renderer.draw(
        &world.scene,
        Mode::Diorama,
        [0, 0, size[0], size[1]],
        false,
        None,
        None,
    )?;
    renderer.gpu.wait(ticket)?;
    capture_rgb(renderer, size)
}

pub(super) fn frozen_camera(bundle: &world_builder::WorldBundle) -> Result<GateCamera> {
    world_builder::world_cameras(bundle)
        .into_iter()
        .find(|c| c.name == "dragon_visit_pov")
        .context("frozen 007h B camera missing")
}

pub(super) fn donjon(bundle: &world_builder::WorldBundle) -> Result<&Shape> {
    let why: Vec<_> = bundle
        .diagnostics
        .iter()
        .filter(|d| d.contains(KEEP) || d.contains("castle_flat_top"))
        .cloned()
        .collect();
    bundle
        .world
        .scene
        .shapes
        .iter()
        .find(|s| s.object.as_deref() == Some(KEEP))
        .filter(|s| s.placement.mesh.is_some())
        .with_context(|| format!("shot's exact donjon was not loaded: {why:?}"))
}

pub(super) fn run(out: &Path, model: &str, library_hash: &str) -> Result<()> {
    let mut bundle = world_builder::build_world_file(Path::new(WORLD), None)?;
    let cam = frozen_camera(&bundle)?;
    std::fs::create_dir_all(out)?;
    let planes = world_builder::clip_planes(&bundle);
    let keep = donjon(&bundle)?;
    let tower = tower_triangles(keep)?;
    let cap = cap_triangles(&tower);
    let cap_probe_y = surface(&cap, CAP_PROBE.x, CAP_PROBE.y);
    let (world_min, world_max) = tower.iter().flatten().copied().fold(
        (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
        |(lo, hi), p| (lo.min(p), hi.max(p)),
    );
    let merlon_probe = json!({
        "model_local_bounds_m": [keep.min, keep.max],
        "model_to_world_columns": keep.placement.model.to_cols_array(),
        "mesh_world_bounds_m": [world_min.to_array(), world_max.to_array()],
        "tower_triangles": tower.len(),
        "cap_triangles": cap.len(),
        "audit_feet_centre_xz_m": CAP.to_array(),
        "audit_feet_centre_tower_y_m": surface(&tower, CAP.x, CAP.y),
        "audit_feet_centre_cap_y_m": surface(&cap, CAP.x, CAP.y),
        "cap_probe_xz_m": CAP_PROBE.to_array(),
        "cap_probe_tower_y_m": surface(&tower, CAP_PROBE.x, CAP_PROBE.y),
        "cap_probe_cap_y_m": cap_probe_y,
    });
    std::fs::write(
        out.join("merlon-probe.json"),
        serde_json::to_vec_pretty(&merlon_probe)?,
    )?;
    ensure!(
        cap_probe_y.is_some(),
        "no stone at the audited merlon cap probe: {merlon_probe}"
    );
    let roof = TowerSurface::new(&tower);
    let bytes = std::fs::read(resolve_model(model)?)?;
    let mut mesh = agf_assets::model::load(&bytes, Some(0), |u| {
        bail!("external resource `{u}` unsupported")
    })?;
    for part in &mut mesh.parts {
        part.material.metallic = (part.material.metallic * 0.15).clamp(0.0, 1.0);
        part.material.surface.specular_occlusion = true;
        part.material.surface.transmission = 0.43;
        part.material.surface.transmission_color = [1.0, 0.37, 0.2];
        part.material.surface.thickness = 0.1;
        part.material.surface.gloss = 0.17;
        part.material.surface.gloss_roughness = 0.2;
        part.material.surface.gloss_variation = 0.7;
        part.material.surface.gloss_noise_tiling = 40.0;
    }
    let rig = mesh.rig.as_ref().context("wyvern rig is required")?.clone();
    let map = SkeletonMap::from_json(WYVERN_V2_SKELETON_JSON.as_bytes())?;
    let cfg = PerchActConfig::profile_scratch_r7();
    let info = PerchRigInfo::analyze_with_mesh(&rig, Some(&mesh), map.resolve(&rig)?, &cfg)?;
    let mut act = bake_perch_act_with_mesh(
        &rig,
        Some(&mesh),
        map.resolve(&rig)?,
        PerchActKind::HeadScratch,
        "wyvern_rig_v2",
        "wyvern_v2",
        &cfg,
    )?;
    act.name = "head_scratch_r8".into();
    let anatomy = act
        .scratch_anatomy
        .as_ref()
        .context("missing r7 scratch anatomy")?;
    ensure!(
        anatomy.effector == ScratchEffector::HindFootLeft,
        "r7 scratch must keep left scratching foot"
    );
    let start = (anatomy.contact_window_s[0] - 0.10).max(0.0);
    let time = |i: u32| start + i as f32 / R7_SHOT_B_FPS as f32;
    let r7 = act.to_rig_clip(&rig)?;
    let still_7 = sample(&rig, &r7, R7_SHOT_B_STILL_T);
    let [lo, hi] = mesh.bounds.map(Vec3::from);
    let scale = TARGET_SIZE_M / (hi - lo).max_element();
    let pivot = Vec3::new(0.5 * (lo.x + hi.x), lo.y, 0.5 * (lo.z + hi.z));
    let rotation = Mat4::from_rotation_y(YAW.to_radians() - map.forward[0].atan2(map.forward[2]));
    let before = Mat4::from_translation(ANCHOR)
        * rotation
        * Mat4::from_scale(Vec3::splat(scale))
        * Mat4::from_translation(-pivot);
    let curve_pose = Arc::new(Mutex::new(still_7.clone()));
    mesh.rig.as_mut().unwrap().driver = Some(Arc::new(SharedPoseDriver(Arc::clone(&curve_pose))));
    let mesh = Arc::new(mesh);
    let mut actor = Shape {
        placement: Placement {
            mesh: Some(Arc::clone(&mesh)),
            model: before,
            ..Default::default()
        },
        min: lo.to_array(),
        max: hi.to_array(),
        color: [1.0; 4],
        object: Some("dragon_perched".into()),
        cell: None,
    };
    let sole = Sole::right(&rig, &mesh, &info)?;
    let before_points = skinned_world_points(&actor, &rig, &still_7);
    let before_contact = sole.check(&before_points, &cap, Vec3::ZERO);
    let delta = fit_sole(&sole, &before_points, &cap, &tower, Vec3::from(cam.eye))?;
    actor.placement.model = Mat4::from_translation(delta) * before;

    let tail = &info.map.tail;
    ensure!(tail.len() >= 4, "missing tail chain");
    let tip_ids: Vec<_> = vertex_shares(&rig, &mesh, &subtree_mask(&rig, &[tail[tail.len() / 2]]))
        .into_iter()
        .enumerate()
        .filter_map(|(i, share)| (share > 0.5).then_some(i))
        .collect();
    ensure!(!tip_ids.is_empty(), "no skinned distal tail samples");
    let mut candidates = Vec::new();
    for deg in (0..360).step_by(15) {
        let az = (deg as f32).to_radians();
        let dir = rotation
            .inverse()
            .transform_vector3(Vec3::new(az.cos(), 0.0, az.sin()));
        for bend in [0.95, 1.2, 1.45] {
            let mut hanging_still = still_7.clone();
            hang_tail(&rig, &mut hanging_still, tail, dir, bend, 1.0);
            // Fixed offsets preserve the original small tail counter-motions throughout
            // the three strokes instead of steering it to a new target on every frame.
            let offsets: Vec<_> = tail[..tail.len() - 1]
                .iter()
                .map(|&j| {
                    (
                        j,
                        (still_7.0[j].r.inverse() * hanging_still.0[j].r).normalize(),
                    )
                })
                .collect();
            let mut score = 0.0_f32;
            for t in [time(0), R7_SHOT_B_STILL_T, time(18), time(35)] {
                let mut p = sample(&rig, &r7, t);
                apply_tail_offsets(&mut p, &offsets, weight(t, act.duration_s));
                let (tip, buried, under) = tail_stats(&roof, &actor, &rig, &p, tail, &tip_ids);
                score += 30.0 * buried + (tip.y - ANCHOR.y + 0.45).max(0.0) * 3.0;
                if under == 0 {
                    score += 3.0;
                }
            }
            let turn = offsets
                .iter()
                .map(|(_, q)| q.angle_between(Quat::IDENTITY))
                .sum::<f32>();
            candidates.push((score + 0.025 * turn, offsets));
        }
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut selected = None;
    for (_, offsets) in candidates.into_iter().take(4) {
        let mut candidate = act.clone();
        bake_tail(&rig, &r7, &mut candidate, &offsets);
        let (lint, _) = lint_perch_act_with_mesh(
            &rig,
            Some(&mesh),
            map.resolve(&rig)?,
            &candidate,
            scale,
            &cfg,
            &PerchActLintLimits::default(),
        )?;
        let pass = lint.pass;
        if selected.is_none() || pass {
            selected = Some((candidate, lint));
        }
        if pass {
            break;
        }
    }
    let (grounded_act, lint) = selected.context("no tail candidate")?;
    let is_tail_rotation = |track: &NamedTrack| {
        track.property == Property::Rotation
            && tail.iter().any(|&j| rig.nodes[j].name == track.node)
    };
    ensure!(
        act.tracks
            .iter()
            .filter(|t| !is_tail_rotation(t))
            .eq(grounded_act.tracks.iter().filter(|t| !is_tail_rotation(t))),
        "grounding altered a non-tail track"
    );
    let act = grounded_act;
    let r8 = act.to_rig_clip(&rig)?;
    let scratch = lint
        .head_scratch
        .as_ref()
        .context("missing scratch lint metrics")?;
    ensure!(
        scratch.stroke_peak_times_s.len() == 3,
        "expected three r7 strokes"
    );
    let still = sample(&rig, &r8, R7_SHOT_B_STILL_T);
    let mut rows = Vec::new();
    let mut max_contact = 0.0_f32;
    let mut max_burial = 0.0_f32;
    let mut min_claws = usize::MAX;
    let mut min_exterior = usize::MAX;
    let mut highest_tip = f32::NEG_INFINITY;
    let mut foot_at = Vec3::ZERO;
    let mut start_shape = actor.clone();
    start_shape.placement.model = Mat4::IDENTITY;
    let start_low = skinned_world_points(&start_shape, &rig, &sample(&rig, &r8, 0.0))
        .into_iter()
        .map(|p| p.y)
        .fold(f32::INFINITY, f32::min);
    let preview_y_shift = ANCHOR.y
        - actor
            .placement
            .model
            .transform_point3(Vec3::Y * start_low)
            .y;
    let mut preview_max_error = 0.0_f32;
    let mut preview_min_claws = usize::MAX;
    for t in std::iter::once(R7_SHOT_B_STILL_T).chain((0..R7_SHOT_B_FRAMES).map(time)) {
        let p = sample(&rig, &r8, t);
        let points = skinned_world_points(&actor, &rig, &p);
        let (error, claws, at) = sole
            .check(&points, &cap, Vec3::ZERO)
            .with_context(|| format!("no support-claw stone intersection at clip t={t:.3}"))?;
        if rows.is_empty() {
            foot_at = at;
        }
        let (tip, buried, exterior) = tail_stats(&roof, &actor, &rig, &p, tail, &tip_ids);
        let (preview_error, preview_claws, _) = sole
            .check(&points, &cap, Vec3::Y * preview_y_shift)
            .context("runtime-aligned projection missed the cap")?;
        preview_max_error = preview_max_error.max(preview_error.abs());
        preview_min_claws = preview_min_claws.min(preview_claws);
        max_contact = max_contact.max(error.abs());
        min_claws = min_claws.min(claws);
        max_burial = max_burial.max(buried);
        min_exterior = min_exterior.min(exterior);
        highest_tip = highest_tip.max(tip.y);
        rows.push(json!({"clip_t_s":t,"signed_contact_m":error,"claws_within_3cm":claws,
                         "support_point_m":at.to_array(),"tail_tip_m":tip.to_array(),
                         "distal_tail_max_burial_m":buried,"distal_tail_vertices_below_cap_outside_wall":exterior}));
    }
    let ok = max_contact <= CONTACT_M
        && min_claws >= 2
        && max_burial <= CONTACT_M
        && min_exterior > 0
        && highest_tip < ANCHOR.y - 0.2
        && lint.pass;
    let (adapter, mut renderer) = startup::join_renderer(startup::spawn_renderer(SIZE, 1))?;
    let mut metrics = json!({
        "commit":std::env::var("AGF_BUILD_COMMIT").unwrap_or_else(|_| "unknown".into()),
        "backend":format!("{:?}", adapter.backend), "adapter":adapter.name,
        "world":WORLD,"shot_source_commit":"50289145","keep":KEEP,"merlon":"keep_se_merlon_5",
        "capture_scope":"isolated_007h_b_camera_geometry_review_not_color_matched",
        "omitted_shot_b_world_fields":OMITTED_SHOT_B_WORLD_FIELDS,
        "cap_triangles":cap.len(),"tower_triangles":tower.len(),"source_anchor_m":ANCHOR.to_array(),"yaw_deg":YAW,
        "solved_anchor_xz_m":[ANCHOR.x + delta.x, ANCHOR.z + delta.z],
        "static_actor_delta_m":delta.to_array(),"preview_runtime_y_correction_from_direct_m":preview_y_shift,
        "preview_runtime_estimated_max_abs_contact_m":preview_max_error,
        "preview_runtime_estimated_min_supported_claws":preview_min_claws,
        "camera":{"name":cam.name,"eye":cam.eye,"target":cam.target,"fov_y_rad":cam.fov_y_rad},
        "library_manifest_sha256":library_hash,"dragon_sha256":format!("{:x}",Sha256::digest(&bytes)),
        "before_still_signed_contact_m":before_contact.map(|p|p.0),
        "max_abs_contact_m":max_contact,"min_supported_claws":min_claws,
        "tail_max_distal_burial_m":max_burial,"tail_highest_tip_y_m":highest_tip,"tail_min_exterior_under_cap":min_exterior,
        "scratch":scratch,"scratch_lint_failures":lint.failures,"samples":rows,
        "diagnostics":bundle.diagnostics,"geometry_gate_pass":ok,
    });
    let write_metrics = |m: &Value| -> Result<()> {
        std::fs::write(out.join("metrics.json"), serde_json::to_vec_pretty(m)?)?;
        Ok(())
    };
    write_metrics(&metrics)?;
    std::fs::write(
        out.join("wyvern_head_scratch_r8.perch-act.json"),
        act.to_json_pretty()?,
    )?;
    std::fs::write(
        out.join("wyvern_head_scratch_r8.glb"),
        agf_assets::anim_glb::clip_glb(&bytes, &r8)?,
    )?;

    let world = &mut bundle.world;
    world.set_time_of_day(cam.time);
    world.animate(267.0 / 24.0);
    world.update_lod(Vec3::from(cam.eye));
    let scene = world.scene.shapes.to_vec();
    let put = |world: &mut RivervaleWorld, shape: &Shape, m: Mat4| {
        let mut list = scene.clone();
        let mut a = shape.clone();
        a.placement.model = m;
        list.push(a);
        world.scene.shapes = Arc::from(list);
    };
    put(world, &actor, before);
    apply_world(&mut renderer, world);
    renderer.set_temporal(Temporal {
        enabled: false,
        ..Temporal::default()
    });
    renderer.set_gi(bundle.gi.clone());
    let grade = shot_look::grade_for(Some(&cam), true, &mut shot_look::Luts::default())?;
    let l = grade.lut.as_deref().map(|l| (l, grade.lut_strength));
    let key_to_fill = bundle
        .desc
        .sky
        .as_ref()
        .and_then(|s| s.light_rig.as_ref())
        .and_then(|r| r.rig.key_to_fill)
        .map_or(4.0, |b| 0.5 * (b[0] + b[1]) as f32);
    let grey = shot_look::incident_grey(world.environment.illuminance, key_to_fill, &world.post_fx);
    renderer.set_auto_exposure(shot_look::exposure_for_view(
        AutoExposure {
            enabled: false,
            ..AutoExposure::default()
        },
        bundle
            .desc
            .render
            .as_ref()
            .and_then(|r| r.auto_exposure.as_ref()),
        &world.post_fx,
        l,
        Some((grey, 0.18)),
    ));
    renderer.set_grade(grade);
    renderer.time_seconds = 267.0 / 24.0;
    let prior = grab(&mut renderer, world, planes, &cam, SIZE)?;
    put(world, &actor, actor.placement.model);
    *curve_pose.lock().unwrap() = still;
    let grounded = grab(&mut renderer, world, planes, &cam, SIZE)?;
    save_jpg(&grounded, &out.join("head-scratch-r8-side.jpg"))?;
    let close = crop(&grounded, &cam, foot_at, [190, 145]);
    save_jpg(
        &image::imageops::resize(&close, 570, 435, image::imageops::FilterType::Lanczos3),
        &out.join("head-scratch-r8-foot.jpg"),
    )?;
    let mut pair = RgbImage::new(1920, 540);
    for (i, img) in [&prior, &grounded].into_iter().enumerate() {
        image::imageops::replace(
            &mut pair,
            &image::imageops::resize(img, 960, 540, image::imageops::FilterType::Lanczos3),
            (i * 960) as i64,
            0,
        );
    }
    save_jpg(&pair, &out.join("head-scratch-r8-pair.jpg"))?;
    // Frame the posed head/neck and raised left hind leg in all six samples,
    // rather than scaling an offset from the still's rig-space head joint.
    let head = info
        .map
        .neck
        .first()
        .copied()
        .or(info.map.head)
        .context("no head landmark")?;
    let limb = *info.map.legs[0]
        .first()
        .context("no left hind leg landmark")?;
    let subject: Vec<_> = vertex_shares(&rig, &mesh, &subtree_mask(&rig, &[head, limb]))
        .into_iter()
        .enumerate()
        .filter_map(|(i, share)| (share >= 0.5).then_some(i))
        .collect();
    ensure!(subject.len() >= 32, "missing scratch subject mesh vertices");
    let strip_frames: Vec<_> = scratch
        .stroke_peak_times_s
        .iter()
        .flat_map(|&peak| {
            let last = R7_SHOT_B_FRAMES - 1;
            let peak_id = ((peak - start) * R7_SHOT_B_FPS as f32)
                .round()
                .clamp(0.0, last as f32) as u32;
            [peak_id, (peak_id + 4).min(last)]
        })
        .collect();
    let camera = cam
        .pose_range(planes.0, planes.1)
        .camera(Mode::Diorama, LOOP_SIZE);
    let view_proj = Mat4::from_cols_array(&camera.matrix());
    let poses: Vec<_> = strip_frames
        .iter()
        .map(|&frame| sample(&rig, &r8, time(frame)))
        .collect();
    let mut bounds = Vec::with_capacity(poses.len());
    for (&frame, pose) in strip_frames.iter().zip(&poses) {
        let points = skinned_world_points(&actor, &rig, pose);
        let mut lo = Vec2::splat(f32::INFINITY);
        let mut hi = Vec2::splat(f32::NEG_INFINITY);
        for &i in &subject {
            let p = points[i];
            let clip = view_proj * p.extend(1.0);
            ensure!(
                clip.is_finite() && clip.w > 0.0 && (0.0..=clip.w).contains(&clip.z),
                "scratch subject clips in depth at frame {frame}"
            );
            let px = Vec2::from_array(camera.project(p.to_array()));
            lo = lo.min(px);
            hi = hi.max(px);
        }
        bounds.push((lo, hi));
    }
    let (lo, hi) = bounds.iter().fold(
        (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY)),
        |(lo, hi), &(a, b)| (lo.min(a), hi.max(b)),
    );
    let [x, y, w, h] = strip_rect(lo, hi, LOOP_SIZE)?;
    metrics["strip_frames_24fps"] = json!(strip_frames);
    metrics["strip_framing"] = json!({
        "source_size_px": LOOP_SIZE,
        "crop_xywh_px": [x, y, w, h],
        "subject_vertex_count": subject.len(),
        "subject_xyxy_px_by_frame": bounds.iter().map(|(lo, hi)| [lo.x, lo.y, hi.x, hi.y]).collect::<Vec<_>>(),
    });
    write_metrics(&metrics)?;
    renderer.resize(LOOP_SIZE)?;
    let mut strip = RgbImage::new(6 * 310, 220);
    for (i, pose) in poses.into_iter().enumerate() {
        *curve_pose.lock().unwrap() = pose;
        let im = grab(&mut renderer, world, planes, &cam, LOOP_SIZE)?;
        let im = image::imageops::crop_imm(&im, x, y, w, h).to_image();
        image::imageops::replace(
            &mut strip,
            &image::imageops::resize(&im, 310, 220, image::imageops::FilterType::Lanczos3),
            (i * 310) as i64,
            0,
        );
    }
    save_jpg(&strip, &out.join("head-scratch-r8-strip.jpg"))?;
    ensure!(
        ok,
        "r8 geometry/pose gate failed (see metrics): foot {max_contact:.4} m, claws {min_claws}, tail burial {max_burial:.4} m, distal exterior {min_exterior}, highest tip {highest_tip:.3} m, lint {}",
        lint.pass
    );
    Ok(())
}
