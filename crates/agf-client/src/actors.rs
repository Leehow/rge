//! World-file actors (`actors[]`, ADR-025): any model placed by data with a transform, an
//! optional keyframed path, an animation clip and per-part surface overrides (thin-surface
//! transmission, detail normal, specular occlusion, glossy coat). A creature, vehicle or hero
//! prop enters a scene the same way; nothing here knows what the model is.
//!
//! Model resolution: a `.glb`/`.gltf` path relative to the world file, then relative to each
//! directory in `AGF_ASSET_PATH` (`:`-separated; assets are project data, ADR-023), else a
//! prop-library id. A missing model is a diagnostic, not an error, so the world still renders.
use agf_assets::world_cinematic::{ActorDesc, SurfaceDesc};
use agf_core::{Placement, Shape, animation::{Playback, PoseDriver}, mesh::Mesh};
use anyhow::{Context, Result, bail};
use glam::{EulerRot, Mat4, Quat, Vec3};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
};

/// Runtime transform/state override driven by a Luau script (`ARCH-M2b`).
/// Purely additive: `None` unless a script claims the actor.
#[derive(Clone, Debug)]
pub struct ScriptActorOverride {
    /// World root transform (rotation + translation + scale of the actor pivot).
    pub root: Mat4,
    /// Logical state name set via `rge.entity.set_state` (e.g. `perch`, `flap`, `dive`).
    pub state: Option<String>,
    /// Optional perch surface world Y for flight driver foot IK when perched.
    pub perch_y: Option<f32>,
    /// Hide actor shape (when despawned via `rge.entity.despawn`).
    pub hidden: bool,
    /// World time (seconds) when `root` was sampled.
    pub sample_t: f32,
    /// Estimated world velocity (m/s) for look-ahead camera rigs (e.g. `dragon_chase`).
    pub velocity: Vec3,
}

#[cfg(feature = "script")]
#[derive(Clone, Debug)]
pub(crate) struct ScriptCameraTrajectory {
    pub routine: Arc<agf_core::routine::Routine>,
    pub time_offset_s: f32,
    pub scale: Vec3,
}

/// A placed actor: its shape index in the scene and what `animate` needs.
#[derive(Clone)]
pub struct ActorInstance {
    pub id: String,
    pub shape_index: usize,
    desc: ActorDesc,
    /// Uniform scale applied to the model (from `scale` or `size_m`).
    scale: f32,
    /// Model-space offset that puts the bounding-box centre at the actor position.
    pivot: Vec3,
    /// Largest model-space bounding-box extent and the box centre (framing).
    extent: f32,
    centre: Vec3,
    /// Rigged motion (P-10): its path transform replaces the keyframed `path` when present.
    motion: Option<Arc<agf_core::actor_motion::ActorMotion>>,
    /// Props on the actor's sockets (shapes right after the actor's).
    pub attachments: Vec<agf_core::attach::Attachment>,
    /// Looping world-time routine (perch / fly / land); wins over every other placement.
    pub routine: Option<Arc<agf_core::routine::Routine>>,
    /// Secondary cloth / hair (P-10 `motion.soft`): callers feed it the actor transform and wind.
    pub soft: Option<Arc<agf_core::soft::Soft>>,
    /// Active Luau script transform/state override (wins over JSON routine/path when set).
    script_override: Option<ScriptActorOverride>,
    /// Shared mirror of `script_override` so time-parameterized look-at closures stay in sync.
    script_override_shared: Arc<Mutex<Option<ScriptActorOverride>>>,
    /// Resolved world-space look-at target sampler (present when `actors[].look_at` is wired).
    look_at_target: Option<Arc<dyn Fn(f32) -> Option<Vec3> + Send + Sync>>,
    /// Exact trajectory of a script-authored routine pose, for camera queries only.
    #[cfg(feature = "script")]
    script_camera_trajectory: Option<ScriptCameraTrajectory>,
}

impl std::fmt::Debug for ActorInstance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActorInstance")
            .field("id", &self.id)
            .field("shape_index", &self.shape_index)
            .field("motion", &self.motion.is_some())
            .field("attachments", &self.attachments.len())
            .finish()
    }
}

/// Directories searched for relative model / texture paths: the world file's, then
/// `AGF_ASSET_PATH` and `AGF_PACK_DIR`.
pub fn search_dirs(base_dir: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![base_dir.to_path_buf()];
    for var in ["AGF_ASSET_PATH", "AGF_PACK_DIR"] {
        if let Some(v) = std::env::var_os(var) {
            dirs.extend(std::env::split_paths(&v).filter(|p| !p.as_os_str().is_empty()));
        }
    }
    dirs
}

/// First existing `dir/rel` (or `rel` itself when absolute).
pub fn resolve(rel: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    let p = Path::new(rel);
    if p.is_absolute() {
        return p.exists().then(|| p.to_path_buf());
    }
    dirs.iter().map(|d| d.join(rel)).find(|c| c.exists())
}

fn is_gltf(model: &str) -> bool {
    let l = model.to_ascii_lowercase();
    l.ends_with(".glb") || l.ends_with(".gltf")
}

pub(crate) fn load_gltf(path: &Path) -> Result<Mesh> {
    let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    let dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    agf_assets::model::load(&bytes, Some(0), |uri| {
        std::fs::read(dir.join(uri)).with_context(|| format!("read glTF resource {uri}"))
    })
}

fn load_image(rel: &str, dirs: &[PathBuf]) -> Result<Arc<agf_core::mesh::Image>> {
    let path = resolve(rel, dirs).with_context(|| format!("texture `{rel}` not found"))?;
    let bytes = std::fs::read(&path)?;
    Ok(Arc::new(
        agf_assets::model::image(&bytes).with_context(|| format!("decode {}", path.display()))?,
    ))
}

/// Apply `materials` overrides to the mesh parts (`"*"` first, then explicit indices).
pub fn apply_surfaces(
    mesh: &mut Mesh,
    materials: &std::collections::BTreeMap<String, SurfaceDesc>,
    dirs: &[PathBuf],
) -> Result<()> {
    let mut order: Vec<(&String, &SurfaceDesc)> = materials.iter().collect();
    order.sort_by_key(|(k, _)| k.as_str() != "*");
    for (key, sd) in order {
        let targets: Vec<usize> = if key == "*" {
            (0..mesh.parts.len()).collect()
        } else {
            let i: usize = key.parse()?;
            if i >= mesh.parts.len() {
                bail!(
                    "materials key `{key}`: the model has {} parts",
                    mesh.parts.len()
                );
            }
            vec![i]
        };
        let mask = sd
            .mask_map
            .as_deref()
            .map(|p| load_image(p, dirs))
            .transpose()?;
        let detail = sd
            .detail_normal
            .as_deref()
            .map(|p| load_image(p, dirs))
            .transpose()?;
        for i in targets {
            let m = &mut mesh.parts[i].material;
            let s = &mut m.surface;
            if let Some(v) = sd.transmission {
                s.transmission = v as f32;
                // Thin surfaces are seen from both sides.
                m.double_sided |= v > 0.0;
            }
            if let Some(c) = sd.transmission_color {
                s.transmission_color = c.map(|v| v as f32);
            }
            if let Some(v) = sd.thickness {
                s.thickness = v as f32;
            }
            if mask.is_some() {
                s.mask = mask.clone();
            }
            if detail.is_some() {
                s.detail_normal = detail.clone();
            }
            if let Some(v) = sd.detail_tiling {
                s.detail_tiling = v as f32;
            }
            if let Some(v) = sd.detail_strength {
                s.detail_strength = v as f32;
            }
            if let Some(v) = sd.specular_occlusion {
                s.specular_occlusion = v;
            }
            if let Some(v) = sd.gloss {
                s.gloss = v as f32;
            }
            if let Some(v) = sd.gloss_roughness {
                s.gloss_roughness = v as f32;
            }
            if let Some(v) = sd.gloss_variation {
                s.gloss_variation = v as f32;
            }
            if let Some(v) = sd.gloss_noise_tiling {
                s.gloss_noise_tiling = v as f32;
            }
            if let Some(v) = sd.metallic_scale {
                m.metallic = (m.metallic * v as f32).clamp(0.0, 1.0);
            }
            if let Some(v) = sd.roughness_scale {
                m.roughness = (m.roughness * v as f32).clamp(0.02, 1.0);
            }
        }
    }
    Ok(())
}

fn rotation(deg: [f64; 3]) -> Quat {
    let [yaw, pitch, roll] = deg.map(|v| (v as f32).to_radians());
    Quat::from_euler(EulerRot::YXZ, yaw, pitch, roll)
}

impl ActorInstance {
    /// Set or clear a Luau script transform/state override (purely additive; `None` restores
    /// JSON routine/path behaviour).
    pub fn set_script_override(&mut self, ov: Option<ScriptActorOverride>) {
        self.script_override = ov.clone();
        *self.script_override_shared.lock().unwrap_or_else(|e| e.into_inner()) = ov;
        #[cfg(feature = "script")]
        {
            self.script_camera_trajectory = None;
        }
    }

    #[cfg(feature = "script")]
    pub(crate) fn set_script_routine_override(
        &mut self,
        ov: ScriptActorOverride,
        trajectory: Option<ScriptCameraTrajectory>,
    ) {
        self.script_override = Some(ov.clone());
        *self.script_override_shared.lock().unwrap_or_else(|e| e.into_inner()) = Some(ov);
        self.script_camera_trajectory = trajectory;
    }

    /// Active Luau script override, if any.
    pub fn script_override(&self) -> Option<&ScriptActorOverride> {
        self.script_override.as_ref()
    }

    /// Authored model path / prop-library id from the world descriptor.
    pub fn model_name(&self) -> &str {
        &self.desc.model
    }

    /// Build a world root transform from script `EntityTransform` Euler degrees `[yaw, pitch, bank]`
    /// matching [`agf_core::routine::RoutinePose::transform`] for this actor's `model_forward`.
    pub fn script_root_from_euler(
        &self,
        position: [f32; 3],
        rotation_deg: [f32; 3],
        scale: [f32; 3],
    ) -> Mat4 {
        let [yaw, pitch, bank] = [
            rotation_deg[0].to_radians(),
            rotation_deg[1].to_radians(),
            rotation_deg[2].to_radians(),
        ];
        let fwd = self.motion.as_ref().map_or(Vec3::Z, |m| m.model_forward);
        let mf = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or(Vec3::Z);
        let rest_yaw = mf.x.atan2(mf.z);
        let q = Quat::from_euler(EulerRot::YXZ, yaw, -pitch, 0.0);
        let roll = Quat::from_axis_angle(q * Vec3::Z, bank);
        Mat4::from_rotation_translation(
            roll * q * Quat::from_rotation_y(-rest_yaw),
            Vec3::from(position),
        ) * Mat4::from_scale(Vec3::from(scale))
    }

    /// World transform at time `t` (seconds).
    pub fn transform(&self, t: f32) -> Mat4 {
        eval_actor_transform(
            &self.desc,
            self.scale,
            self.pivot,
            self.motion.as_deref(),
            self.routine.as_deref(),
            self.script_override.as_ref(),
            t,
        )
    }

    /// World-space target position resolved by `actors[].look_at` at time `t`, if active.
    pub fn look_at_world_target(&self, t: f32) -> Option<Vec3> {
        self.look_at_target.as_ref().and_then(|f| f(t))
    }

    fn transform_eval(&self) -> ActorTransformEval {
        ActorTransformEval {
            desc: self.desc.clone(),
            scale: self.scale,
            pivot: self.pivot,
            centre: self.centre,
            motion: self.motion.as_ref().map(Arc::downgrade),
            routine: self.routine.clone(),
            script_override: Arc::clone(&self.script_override_shared),
        }
    }

    /// Rigged motion (P-10), for callers that drive the actor (locomotion, look-at).
    pub fn motion(&self) -> Option<&Arc<agf_core::actor_motion::ActorMotion>> {
        self.motion.as_ref()
    }

    /// Uniform model scale (from `scale` or `size_m`).
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Shape transform for an externally driven root (rotation + translation of the pivot),
    /// e.g. the demo character controller (ADR-028).
    pub fn place(&self, root: Mat4) -> Mat4 {
        root * Mat4::from_scale(Vec3::splat(self.scale)) * Mat4::from_translation(-self.pivot)
    }

    /// Bounding-sphere radius of the placed model (metres): half its largest extent.
    pub fn radius(&self) -> f32 {
        self.extent * self.scale * 0.5
    }

    /// World position of the actor's pivot point at time `t`.
    pub fn position(&self, t: f32) -> [f32; 3] {
        self.transform(t).transform_point3(self.pivot).to_array()
    }

    /// World position of the model's bounding-box centre at time `t` (camera framing).
    pub fn centre(&self, t: f32) -> [f32; 3] {
        self.transform(t).transform_point3(self.centre).to_array()
    }

    /// Sample the script's compiled trajectory for chase framing/visibility. Arbitrary
    /// transform writers without a routine keep the original velocity-based prediction.
    pub(crate) fn camera_transform(&self, t: f32) -> Mat4 {
        #[cfg(feature = "script")]
        if let Some(ov) = &self.script_override
            && !ov.hidden
            && let Some(track) = &self.script_camera_trajectory
        {
            let fwd = self.motion.as_ref().map_or(Vec3::Z, |m| m.model_forward);
            let root = track.routine.sample(t + track.time_offset_s).transform(fwd);
            return self.place(root * Mat4::from_scale(track.scale));
        }
        self.transform(t)
    }

    pub(crate) fn camera_centre(&self, t: f32) -> [f32; 3] {
        self.camera_transform(t)
            .transform_point3(self.centre)
            .to_array()
    }

    /// Update the actor's shape for time `t`.
    pub fn animate(&self, shapes: &mut [Shape], t: f32) {
        if let Some(s) = shapes.get_mut(self.shape_index) {
            let m = self.transform(t);
            s.placement.model = m;
            // Perched on a routine anchor or script state: the feet settle on the surface (P-10 perch IK).
            if let Some(ov) = &self.script_override {
                if let Some(motion) = &self.motion {
                    motion.set_perch_surface(m, ov.perch_y);
                }
            } else if let (Some(r), Some(motion)) = (&self.routine, &self.motion) {
                let p = r.sample(t);
                motion.set_perch_contact(
                    m,
                    (p.state == "perch").then_some(p.position.y),
                    r.perch_support_at(p.segment),
                );
            }
        }
    }

    pub fn is_animated(&self) -> bool {
        self.script_override.is_some()
            || self.desc.path.is_some()
            || self.desc.look_at.is_some()
            || self.routine.is_some()
            || self.motion.as_ref().is_some_and(|m| m.path.is_some())
            || !self.attachments.is_empty()
    }
}

fn eval_actor_transform(
    d: &ActorDesc,
    scale: f32,
    pivot: Vec3,
    motion: Option<&agf_core::actor_motion::ActorMotion>,
    routine: Option<&agf_core::routine::Routine>,
    script_override: Option<&ScriptActorOverride>,
    t: f32,
) -> Mat4 {
    if let Some(ov) = script_override {
        if ov.hidden {
            return Mat4::from_scale(Vec3::ZERO);
        }
        let dt = t - ov.sample_t;
        let root = if dt.abs() > 1e-6 && ov.velocity.length_squared() > 1e-8 {
            Mat4::from_translation(ov.velocity * dt) * ov.root
        } else {
            ov.root
        };
        return root * Mat4::from_scale(Vec3::splat(scale)) * Mat4::from_translation(-pivot);
    }
    if let Some(r) = routine {
        let fwd = motion.map_or(Vec3::Z, |m| m.model_forward);
        return r.sample(t).transform(fwd)
            * Mat4::from_scale(Vec3::splat(scale))
            * Mat4::from_translation(-pivot);
    }
    if let Some(m) = motion.and_then(|m| m.transform(t)) {
        return m * Mat4::from_scale(Vec3::splat(scale)) * Mat4::from_translation(-pivot);
    }
    let (pos, rot) = match &d.path {
        Some(p) => {
            let (pos, rot, tangent) = p.sample(t as f64);
            let rot = match rot {
                Some(r) => rotation(r),
                None if p.orient_to_path => {
                    let tv = Vec3::new(tangent[0] as f32, tangent[1] as f32, tangent[2] as f32);
                    let base = rotation(d.rotation_deg);
                    if tv.length_squared() > 1e-10 {
                        let f = tv.normalize();
                        // Model forward is +Z: yaw toward the tangent, pitch to climb/dive.
                        let yaw = f.x.atan2(f.z);
                        let pitch = -f.y.clamp(-1.0, 1.0).asin();
                        Quat::from_euler(EulerRot::YXZ, yaw, pitch, 0.0) * base
                    } else {
                        base
                    }
                }
                None => rotation(d.rotation_deg),
            };
            (pos, rot)
        }
        None => (d.position, rotation(d.rotation_deg)),
    };
    let p = Vec3::new(pos[0] as f32, pos[1] as f32, pos[2] as f32);
    Mat4::from_rotation_translation(rot, p)
        * Mat4::from_scale(Vec3::splat(scale))
        * Mat4::from_translation(-pivot)
}

#[derive(Clone)]
struct ActorTransformEval {
    desc: ActorDesc,
    scale: f32,
    pivot: Vec3,
    centre: Vec3,
    motion: Option<Weak<agf_core::actor_motion::ActorMotion>>,
    routine: Option<Arc<agf_core::routine::Routine>>,
    script_override: Arc<Mutex<Option<ScriptActorOverride>>>,
}

impl ActorTransformEval {
    fn transform(&self, t: f32) -> Mat4 {
        let ov = self.script_override.lock().unwrap_or_else(|e| e.into_inner());
        eval_actor_transform(
            &self.desc,
            self.scale,
            self.pivot,
            self.motion.as_ref().and_then(Weak::upgrade).as_deref(),
            self.routine.as_deref(),
            ov.as_ref(),
            t,
        )
    }

    fn centre(&self, t: f32) -> Vec3 {
        self.transform(t).transform_point3(self.centre)
    }
}

fn resolve_target_bone(
    rig: &agf_core::animation::Rig,
    motion: Option<&agf_core::actor_motion::ActorMotion>,
    actor_id: &str,
    bone: &str,
) -> Option<usize> {
    if let Some(m) = motion
        && let Some(idx) = m.resolve_bone(rig, bone)
    {
        return Some(idx);
    }
    if let Some(idx) = rig.nodes.iter().position(|n| n.name == bone) {
        return Some(idx);
    }
    let map = agf_core::skeleton::auto_map(rig, actor_id)
        .ok()
        .and_then(|m| m.resolve(rig).ok())?;
    match bone {
        "head" => map.head,
        "jaw" => map.jaw,
        "neck" => map.neck.last().copied(),
        "chest" => map.spine.last().copied(),
        "pelvis" => Some(map.pelvis),
        "root" => map.root,
        _ => None,
    }
}

/// Wire deterministic, time-seekable `actors[].look_at` targets across built actors.
///
/// Actors without `look_at` are untouched (zero diff). When `look_at` is set, the looker's
/// `ActorMotion::set_look_target` receives a pure time-parameterized resolver that evaluates
/// the target actor's world position (or posed bone position + world offset) and the looker's
/// world transform at each fixed smoothing tick from `t = 0`.
/// The resident bundle owns motions/meshes; callbacks borrow them weakly so a solver cannot
/// retain itself or keep an old bundle alive across a structural hot reload.
fn wire_actor_look_at(
    actors: &mut [ActorInstance],
    shapes: &[Shape],
    first_index: usize,
    diagnostics: &mut Vec<String>,
) {
    struct TargetInfo {
        eval: ActorTransformEval,
        mesh: Option<Weak<Mesh>>,
        playback: Option<Playback>,
        animation_driver: Option<Arc<dyn PoseDriver>>,
        bone_idx: Option<usize>,
    }

    let mut resolved: Vec<(usize, Arc<agf_core::actor_motion::ActorMotion>, ActorTransformEval, TargetInfo, Vec3)> =
        Vec::new();

    for (i, actor) in actors.iter().enumerate() {
        let Some(la) = &actor.desc.look_at else {
            continue;
        };
        let Some(motion) = actor.motion.as_ref().filter(|m| m.look_at.is_some()) else {
            diagnostics.push(format!(
                "actors: `{}` look_at inactive (no rigged look_at motion driver)",
                actor.id
            ));
            continue;
        };
        let Some(j) = actors.iter().position(|other| other.id == la.target) else {
            diagnostics.push(format!(
                "actors: `{}` look_at target `{}` not loaded; look_at inactive",
                actor.id, la.target
            ));
            continue;
        };
        if j == i {
            diagnostics.push(format!("actors: `{}` look_at cannot target itself", actor.id));
            continue;
        }
        let target = &actors[j];
        let target_shape = target
            .shape_index
            .checked_sub(first_index)
            .and_then(|idx| shapes.get(idx));
        let target_mesh = target_shape.and_then(|s| s.placement.mesh.clone());
        let target_playback = target_shape.and_then(|s| s.placement.playback);
        let bone_idx = match &la.bone {
            None => None,
            Some(bone_name) => match target_mesh.as_ref().and_then(|m| m.rig.as_ref()) {
                Some(rig) => match resolve_target_bone(rig, target.motion.as_deref(), &target.id, bone_name) {
                    Some(idx) => Some(idx),
                    None => {
                        diagnostics.push(format!(
                            "actors: `{}` look_at bone `{bone_name}` not found on target `{}`; using target centre",
                            actor.id, target.id
                        ));
                        None
                    }
                },
                None => {
                    diagnostics.push(format!(
                        "actors: `{}` look_at bone `{bone_name}` requested on unrigged target `{}`; using target centre",
                        actor.id, target.id
                    ));
                    None
                }
            },
        };
        let animation_driver = match target.motion.as_ref().and_then(|m| m.look_at.as_ref()) {
            Some(look) => look.animation_driver(),
            None => target_mesh.as_ref().and_then(|mesh| mesh.rig.as_ref()?.driver.clone()),
        };
        let offset = Vec3::new(la.offset[0] as f32, la.offset[1] as f32, la.offset[2] as f32);
        resolved.push((
            i,
            Arc::clone(motion),
            actor.transform_eval(),
            TargetInfo {
                eval: target.transform_eval(),
                mesh: target_mesh.as_ref().map(Arc::downgrade),
                playback: target_playback,
                animation_driver,
                bone_idx,
            },
            offset,
        ));
    }

    for (i, motion, looker_eval, target, offset) in resolved {
        let target_pos_at: Arc<dyn Fn(f32) -> Option<Vec3> + Send + Sync> = Arc::new(move |tau: f32| {
            let base = if let (Some(node), Some(mesh)) =
                (target.bone_idx, target.mesh.as_ref().and_then(Weak::upgrade))
                && let Some(rig) = &mesh.rig
            {
                // A target bone is sourced from animation, never another LookAt solver.
                // Sampling the full pose here can recursively lock a solver's tick state.
                let pose = rig.pose_with_driver(target.playback, tau, target.animation_driver.as_deref());
                let world = rig.world(&pose);
                let local = world.get(node)?.w_axis.truncate();
                target.eval.transform(tau).transform_point3(local)
            } else {
                target.eval.centre(tau)
            };
            Some(base + offset)
        });
        let target_for_driver = Arc::clone(&target_pos_at);
        motion.set_look_target(Some(Arc::new(move |tau: f32| {
            target_for_driver(tau).map(|pos| (pos, looker_eval.transform(tau)))
        })));
        actors[i].look_at_target = Some(target_pos_at);
    }
}

/// The actor's motion with its state timeline and loop period taken from the routine. Segment
/// names that are not flight states (`perch|takeoff|flap|glide|dive|land`) keep the previous
/// state (reported).
fn routine_motion(
    m: &agf_core::actor_motion::MotionDesc,
    r: &agf_core::routine::Routine,
    id: &str,
    diagnostics: &mut Vec<String>,
) -> agf_core::actor_motion::MotionDesc {
    let mut m = m.clone();
    m.path = None;
    m.period_s = Some(r.period());
    if m.perch_actions.is_empty() {
        for (seg_start, _seg_dur, pa) in r.perch_actions() {
            m.perch_actions.push(agf_core::actor_motion::PerchActionDesc {
                clip: pa.clip.clone(),
                at_s: seg_start + pa.start_s,
                fade_in_s: pa.fade_in_s,
                fade_out_s: pa.fade_out_s,
                speed: pa.speed,
            });
        }
    }
    if !m.states.is_empty() {
        // Explicit motion states win (e.g. to hold a pose while a driver state is being fixed).
        return m;
    }
    m.states = r
        .timeline()
        .into_iter()
        .filter_map(|(name, at, dur)| {
            match serde_json::from_value::<agf_core::flight::FlightState>(serde_json::Value::String(name.clone())) {
                Ok(state) => Some(agf_core::flight::StateKey { state, at_s: at, blend_s: (dur * 0.25).min(0.8) }),
                Err(_) => {
                    diagnostics.push(format!("actors: `{id}` routine state `{name}` is not a flight state; previous state kept"));
                    None
                }
            }
        })
        .collect();
    if r.desc.start_s != 0.0 {
        diagnostics.push(format!("actors: `{id}` routine start_s is ignored by the motion states (they run on world time)"));
    }
    m
}

/// Load and place every actor. Shapes are numbered from `first_index`. Missing models and bad
/// overrides are reported in `diagnostics` and the actor is skipped.
pub fn build_actors(
    descs: &[ActorDesc],
    base_dir: &Path,
    first_index: usize,
    diagnostics: &mut Vec<String>,
) -> (Vec<Shape>, Vec<ActorInstance>) {
    let dirs = search_dirs(base_dir);
    let mut shapes = Vec::new();
    let mut actors = Vec::new();
    for d in descs {
        let routine = match &d.routine {
            None => None,
            Some(rel) => match resolve(rel, &dirs)
                .with_context(|| format!("routine `{rel}` not found"))
                .and_then(|p| Ok(std::fs::read(p)?))
                .and_then(|b| agf_core::routine::Routine::from_json(&b))
            {
                Ok(r) => Some(Arc::new(r)),
                Err(e) => {
                    diagnostics.push(format!("actors: `{}` routine ignored: {e:#}", d.id));
                    None
                }
            },
        };
        // One timeline: a routine drives the motion states too (its segment names are the flight
        // states, its period the driver's loop); the routine owns the transform, so the motion
        // path is dropped.
        let mut motion_desc = match (&d.motion, &routine) {
            (Some(m), Some(r)) => Some(routine_motion(m, r, &d.id, diagnostics)),
            (m, _) => m.clone(),
        };
        if let (Some(la), Some(m)) = (&d.look_at, &mut motion_desc) {
            m.look_at = Some(la.to_look_at_params());
        }
        let mut motion = None;
        let mut soft = None;
        let mut sockets = Default::default();
        let mesh = if is_gltf(&d.model) {
            match resolve(&d.model, &dirs) {
                Some(p) if motion_desc.is_some() => (|| {
                    // Rigged actor (P-10): merges extra clips, reads the skeleton map and sets
                    // the pose driver on the rig.
                    let bytes = std::fs::read(&p)?;
                    let read = |rel: &str| -> Result<Vec<u8>> {
                        let f =
                            resolve(rel, &dirs).with_context(|| format!("`{rel}` not found"))?;
                        Ok(std::fs::read(f)?)
                    };
                    let r = agf_assets::actor_rig::load(&bytes, motion_desc.as_ref(), &read)?;
                    motion = r.motion.map(Arc::new);
                    soft = r.soft.clone();
                    sockets = r.sockets;
                    Ok(r.mesh)
                })(),
                Some(p) => load_gltf(&p),
                None => Err(anyhow::anyhow!(
                    "model `{}` not found next to the world file or in AGF_ASSET_PATH",
                    d.model
                )),
            }
        } else {
            agf_assets::props::PropLibrary::open_default().and_then(|lib| {
                crate::world_scatter::prop_mesh(&lib, &d.model).map(|m| (*m).clone_mesh())
            })
        };
        let mut mesh = match mesh {
            Ok(m) => m,
            Err(e) => {
                diagnostics.push(format!("actors: `{}` skipped: {e:#}", d.id));
                continue;
            }
        };
        if let Some(la) = &d.look_at
            && motion.is_none()
        {
            match mesh.rig.as_mut() {
                Some(rig) => {
                    let look_desc = agf_core::actor_motion::MotionDesc {
                        look_at: Some(la.to_look_at_params()),
                        ..Default::default()
                    };
                    match agf_core::skeleton::auto_map(rig, &d.id).and_then(|map| {
                        agf_core::actor_motion::ActorMotion::new(rig, &look_desc, Some(&map))
                    }) {
                        Ok(am) => {
                            rig.driver = am.driver.clone();
                            motion = Some(Arc::new(am));
                        }
                        Err(e) => {
                            diagnostics.push(format!("actors: `{}` look_at disabled: {e:#}", d.id));
                        }
                    }
                }
                None => {
                    diagnostics.push(format!(
                        "actors: `{}` look_at ignored: model has no rig",
                        d.id
                    ));
                }
            }
        }
        if let Err(e) = apply_surfaces(&mut mesh, &d.materials, &dirs) {
            diagnostics.push(format!("actors: `{}` materials ignored: {e:#}", d.id));
        }
        let [lo, hi] = mesh.bounds;
        let extent = Vec3::from(hi) - Vec3::from(lo);
        let scale = match d.size_m {
            Some(s) => s as f32 / extent.max_element().max(1e-6),
            None => d.scale as f32,
        };
        let mut pivot = (Vec3::from(lo) + Vec3::from(hi)) * 0.5;
        match d.pivot.as_deref() {
            None | Some("center") => {}
            Some("base") => pivot.y = lo[1],
            Some(other) => diagnostics.push(format!(
                "actors: `{}` pivot `{other}` is not center|base",
                d.id
            )),
        }
        let playback = match (&d.clip, &mesh.rig) {
            // A body motion driver (flight/locomotion/clips) owns the pose; a look-at-only motion
            // layers on top of the actor's clip playback.
            _ if motion.as_ref().is_some_and(|m| m.has_body_driver()) => None,
            (None, _) => None,
            (Some(_), None) => {
                diagnostics.push(format!(
                    "actors: `{}` has a clip but the model has no rig",
                    d.id
                ));
                None
            }
            (Some(c), Some(rig)) => {
                let index = match c {
                    serde_json::Value::Number(n) => n.as_u64().map(|v| v as usize),
                    serde_json::Value::String(s) => rig.clips.iter().position(|k| &k.name == s),
                    _ => None,
                };
                match index.filter(|&i| i < rig.clips.len()) {
                    Some(clip) => Some(Playback {
                        clip,
                        speed: d.clip_speed.unwrap_or(1.0) as f32,
                        looping: true,
                        start: 0.0,
                    }),
                    None => {
                        diagnostics.push(format!("actors: `{}` clip {c} not in the model", d.id));
                        None
                    }
                }
            }
        };
        let mut inst = ActorInstance {
            id: d.id.clone(),
            shape_index: first_index + shapes.len(),
            desc: d.clone(),
            scale,
            pivot,
            extent: extent.max_element(),
            centre: (Vec3::from(lo) + Vec3::from(hi)) * 0.5,
            motion,
            attachments: Vec::new(),
            routine,
            soft,
            script_override: None,
            script_override_shared: Arc::new(Mutex::new(None)),
            look_at_target: None,
            #[cfg(feature = "script")]
            script_camera_trajectory: None,
        };
        // Each actor owns its mesh Arc: the joint palette is keyed by mesh pointer.
        let mesh = Arc::new(mesh);
        shapes.push(Shape {
            placement: Placement {
                mesh: Some(Arc::clone(&mesh)),
                model: inst.transform(0.0),
                playback,
                ..Default::default()
            },
            min: lo,
            max: hi,
            color: [1.0; 4],
            object: Some(d.id.clone()),
            cell: None,
        });
        if !d.attach.is_empty() {
            let load_prop = |m: &str| -> Result<(Arc<Mesh>, Option<agf_core::attach::Frame>)> {
                let p = resolve(m, &dirs)
                    .filter(|_| is_gltf(m))
                    .with_context(|| format!("prop `{m}` not found (glTF path)"))?;
                Ok((Arc::new(load_gltf(&p)?), None))
            };
            let next = first_index + shapes.len();
            match agf_assets::actor_rig::attachments(
                inst.shape_index,
                &mesh,
                &sockets,
                &d.attach,
                next,
                &load_prop,
            ) {
                Ok((props, att)) => {
                    shapes.extend(props);
                    inst.attachments = att;
                }
                Err(e) => {
                    diagnostics.push(format!("actors: `{}` attachments skipped: {e:#}", d.id))
                }
            }
        }
        actors.push(inst);
    }
    wire_actor_look_at(&mut actors, &shapes, first_index, diagnostics);
    (shapes, actors)
}

/// Deep copy of a mesh (library meshes are shared; actors own theirs to apply overrides).
trait CloneMesh {
    fn clone_mesh(&self) -> Mesh;
}
impl CloneMesh for Mesh {
    fn clone_mesh(&self) -> Mesh {
        Mesh {
            // Library props are static meshes; a rigged model is loaded from its file instead.
            rig: None,
            parts: self
                .parts
                .iter()
                .map(|p| agf_core::mesh::Part {
                    weather_masks: p.weather_masks.clone(),
                    vertices: p.vertices.clone(),
                    indices: p.indices.clone(),
                    material: p.material.clone(),
                })
                .collect(),
            bounds: self.bounds,
            casts_shadow: self.casts_shadow,
            shadow_lod: self.shadow_lod,
            asset_category: self.asset_category,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meadow_scale_figure_is_grounded_and_1p8_metres_tall() -> Result<()> {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/ground/scale-figure-1p8m.gltf");
        let [lo, hi] = load_gltf(&p)?.bounds;
        assert!(lo[1].abs() < 1e-6, "feet at {}", lo[1]);
        assert!((hi[1] - lo[1] - 1.8).abs() < 1e-6, "bounds {lo:?}..{hi:?}");
        Ok(())
    }
    use agf_assets::world_cinematic::{ActorKey, ActorPathDesc};

    fn desc(path: Option<ActorPathDesc>) -> ActorDesc {
        ActorDesc {
            id: "a".into(),
            model: "missing.glb".into(),
            position: [10.0, 3000.0, -5.0],
            rotation_deg: [90.0, 0.0, 0.0],
            scale: 2.0,
            size_m: None,
            path,
            clip: None,
            clip_speed: None,
            materials: Default::default(),
            motion: None,
            attach: Vec::new(),
            routine: None,
            pivot: None,
            look_at: None,
        }
    }

    #[test]
    fn perch_routine_maps_action_time_and_support_without_overriding_explicit_actions() {
        use agf_core::actor_motion::MotionDesc;
        use agf_core::routine::Routine;
        let routine = Routine::from_json(br#"{
            "schema": "agf-routine/0.1",
            "anchors": {
                "merlon": {"position": [0, 30, 0], "support_at_m": [1, 30, -2]}
            },
            "segments": [
                {"state": "land", "duration_s": 3, "points": [[10, 40, -10]], "to": "merlon"},
                {"state": "perch", "duration_s": 7, "at": "merlon",
                 "perch_actions": [{"clip": "head_scratch_r7", "start_s": 0.75}]},
                {"state": "takeoff", "duration_s": 3, "from": "merlon", "points": [[10, 40, -10]]}
            ]
        }"#).unwrap();
        let m = MotionDesc::default();
        let mut diagnostics = Vec::new();
        let translated = routine_motion(&m, &routine, "wyvern", &mut diagnostics);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(translated.perch_actions.len(), 1);
        assert_eq!(translated.perch_actions[0].at_s, 3.75);
        assert_eq!(translated.period_s, Some(13.0));
        assert_eq!(routine.perch_support_at(routine.sample(4.0).segment), Some(Vec3::new(1.0, 30.0, -2.0)));
        assert_eq!(routine.perch_support_at(routine.sample(1.0).segment), None);

        let mut explicit = translated.clone();
        explicit.perch_actions[0].at_s = 4.25;
        let result = routine_motion(&explicit, &routine, "wyvern", &mut diagnostics);
        assert_eq!(result.perch_actions, explicit.perch_actions);
        assert!(m.perch_actions.is_empty());
    }

    #[test]
    fn missing_model_is_a_diagnostic_not_an_error() {
        let mut diags = Vec::new();
        let (shapes, actors) =
            build_actors(&[desc(None)], Path::new("/nonexistent"), 0, &mut diags);
        assert!(shapes.is_empty() && actors.is_empty());
        assert!(diags[0].contains("not found"), "{diags:?}");
    }

    #[test]
    fn transform_places_pivot_at_position_and_follows_path() {
        let inst = ActorInstance {
            id: "a".into(),
            shape_index: 0,
            desc: desc(None),
            scale: 2.0,
            pivot: Vec3::new(0.0, 1.0, 0.0),
            extent: 1.0,
            centre: Vec3::ZERO,
            motion: None,
            attachments: Vec::new(),
            routine: None,
            soft: None,
            script_override: None,
            script_override_shared: Arc::new(Mutex::new(None)),
            look_at_target: None,
            #[cfg(feature = "script")]
            script_camera_trajectory: None,
        };
        let m = inst.transform(0.0);
        let c = m.transform_point3(Vec3::new(0.0, 1.0, 0.0));
        assert!((c - Vec3::new(10.0, 3000.0, -5.0)).length() < 1e-3);
        // yaw 90 degrees turns model +Z toward +X.
        let f = m.transform_vector3(Vec3::Z).normalize();
        assert!((f - Vec3::X).length() < 1e-4, "{f:?}");
        let path = ActorPathDesc {
            keys: vec![
                ActorKey {
                    t: 0.0,
                    position: [0.0, 0.0, 0.0],
                    rotation_deg: None,
                },
                ActorKey {
                    t: 1.0,
                    position: [0.0, 0.0, 100.0],
                    rotation_deg: None,
                },
            ],
            looping: false,
            orient_to_path: true,
        };
        let inst = ActorInstance {
            desc: desc(Some(path)),
            pivot: Vec3::ZERO,
            ..inst
        };
        let p = inst.transform(0.5).transform_point3(Vec3::ZERO);
        assert!((p.z - 50.0).abs() < 1.0);
        assert!(inst.is_animated());
    }

    #[test]
    fn surface_overrides_apply_to_star_then_index() {
        let part = |_| agf_core::mesh::Part {
            weather_masks: None,
            vertices: vec![],
            indices: vec![],
            material: Default::default(),
        };
        let mut mesh = Mesh {
            rig: None,
            parts: (0..2).map(part).collect(),
            bounds: [[0.0; 3], [1.0; 3]],
            ..Default::default()
        };
        let mut mats = std::collections::BTreeMap::new();
        mats.insert(
            "*".to_string(),
            SurfaceDesc {
                specular_occlusion: Some(true),
                ..Default::default()
            },
        );
        mats.insert(
            "1".to_string(),
            SurfaceDesc {
                transmission: Some(0.8),
                gloss: Some(0.5),
                ..Default::default()
            },
        );
        apply_surfaces(&mut mesh, &mats, &[]).unwrap();
        assert!(mesh.parts[0].material.surface.specular_occlusion);
        assert_eq!(mesh.parts[0].material.surface.transmission, 0.0);
        assert_eq!(mesh.parts[1].material.surface.transmission, 0.8);
        assert!(mesh.parts[1].material.double_sided);
        assert!(mesh.parts[1].material.surface.any());
        mats.insert("7".to_string(), SurfaceDesc::default());
        assert!(apply_surfaces(&mut mesh, &mats, &[]).is_err());
    }
}

#[cfg(test)]
mod look_at_tests {
    use super::*;
    use agf_assets::world_cinematic::{ActorKey, ActorLookAtDesc, ActorPathDesc};
    use agf_core::{
        actor_motion::{ActorMotion, MotionDesc},
        animation::{Clip, Curve, Interpolation, Playback, Property},
    };

    fn make_rigged_actor(
        id: &str,
        position: [f64; 3],
        path: Option<ActorPathDesc>,
        look_at: Option<ActorLookAtDesc>,
        with_idle_clip: bool,
        shape_index: usize,
    ) -> (Shape, ActorInstance, agf_core::synthetic_rig::WingedIds) {
        let (mut rig, ids) = agf_core::synthetic_rig::winged();
        let map = agf_core::skeleton::auto_map(&rig, id).unwrap();
        let playback = if with_idle_clip {
            // Simple breathing/sway clip on pelvis & chest to represent body idle.
            let q0 = Quat::IDENTITY;
            let q1 = Quat::from_rotation_y(0.15);
            rig.clips.push(Clip {
                name: "idle".into(),
                duration: 2.0,
                curves: vec![Curve {
                    node: ids.pelvis,
                    property: Property::Rotation,
                    interpolation: Interpolation::Linear,
                    times: vec![0.0, 1.0, 2.0],
                    values: vec![
                        glam::Vec4::from_array(q0.to_array()),
                        glam::Vec4::from_array(q1.to_array()),
                        glam::Vec4::from_array(q0.to_array()),
                    ],
                }],
            });
            Some(Playback {
                clip: 0,
                speed: 1.0,
                looping: true,
                start: 0.0,
            })
        } else {
            None
        };
        let motion = match &look_at {
            Some(la) => {
                let mdesc = MotionDesc {
                    look_at: Some(la.to_look_at_params()),
                    ..Default::default()
                };
                let am = ActorMotion::new(&rig, &mdesc, Some(&map)).unwrap();
                rig.driver = am.driver.clone();
                Some(Arc::new(am))
            }
            None => {
                // Keep resolved_map on target actors (like a rigged dragon with skeleton_map).
                let am = ActorMotion::new(&rig, &MotionDesc::default(), Some(&map)).unwrap();
                Some(Arc::new(am))
            }
        };
        let mesh = Arc::new(Mesh {
            rig: Some(rig),
            parts: Vec::new(),
            bounds: [[-1.0, 0.0, -1.0], [1.0, 2.0, 1.0]],
            ..Default::default()
        });
        let desc = ActorDesc {
            id: id.into(),
            model: format!("{id}.glb"),
            position,
            rotation_deg: [0.0; 3],
            scale: 1.0,
            size_m: None,
            path,
            clip: with_idle_clip.then(|| serde_json::json!("idle")),
            clip_speed: None,
            materials: Default::default(),
            motion: None,
            attach: Vec::new(),
            routine: None,
            pivot: None,
            look_at,
        };
        let inst = ActorInstance {
            id: id.into(),
            shape_index,
            desc,
            scale: 1.0,
            pivot: Vec3::ZERO,
            extent: 2.0,
            centre: Vec3::new(0.0, 1.0, 0.0),
            motion,
            attachments: Vec::new(),
            routine: None,
            soft: None,
            script_override: None,
            script_override_shared: Arc::new(Mutex::new(None)),
            look_at_target: None,
            #[cfg(feature = "script")]
            script_camera_trajectory: None,
        };
        let shape = Shape {
            placement: Placement {
                mesh: Some(mesh),
                model: inst.transform(0.0),
                playback,
                ..Default::default()
            },
            min: [-1.0, 0.0, -1.0],
            max: [1.0, 2.0, 1.0],
            color: [1.0; 4],
            object: Some(id.into()),
            cell: None,
        };
        (shape, inst, ids)
    }

    fn head_yaw_pitch_deg(shape: &Shape, head: usize, t: f32) -> (f32, f32) {
        let rig = shape.placement.mesh.as_ref().unwrap().rig.as_ref().unwrap();
        let w = rig.world(&rig.pose(shape.placement.playback, t));
        let m = glam::Mat3::from_mat4(w[head]);
        let x = m.x_axis.normalize();
        let y = (m.y_axis - x * x.dot(m.y_axis)).normalize();
        let rot = Quat::from_mat3(&glam::Mat3::from_cols(x, y, x.cross(y)));
        let f = rot * Vec3::Z;
        let yaw = f.x.atan2(f.z).to_degrees();
        let pitch = f.y.atan2(Vec3::new(f.x, 0.0, f.z).length().max(1e-6)).to_degrees();
        (yaw, pitch)
    }

    #[test]
    fn look_at_follows_target_bone_and_offset_with_body_idle_unchanged() {
        let dragon_path = ActorPathDesc {
            keys: vec![
                ActorKey {
                    t: 0.0,
                    position: [0.0, 2.0, 12.0],
                    rotation_deg: None,
                },
                ActorKey {
                    t: 3.0,
                    position: [12.0, 8.0, 12.0],
                    rotation_deg: None,
                },
            ],
            looping: false,
            orient_to_path: false,
        };
        let la: ActorLookAtDesc = serde_json::from_value(serde_json::json!({
            "target": "dragon",
            "bone": "head",
            "offset": [0.0, 0.5, 0.0],
            "smooth_s": 0.25
        }))
        .unwrap();

        let first_index = 17;
        let (dragon_shape, dragon_inst, dragon_ids) =
            make_rigged_actor("dragon", [0.0, 2.0, 12.0], Some(dragon_path), None, true, first_index);
        let (hero_shape, hero_inst, hero_ids) =
            make_rigged_actor("hero", [0.0, 0.0, 0.0], None, Some(la), true, first_index + 1);
        let (ref_shape, _, _) =
            make_rigged_actor("hero_ref", [0.0, 0.0, 0.0], None, None, true, 0);

        let mut shapes = vec![dragon_shape, hero_shape];
        let mut actors = vec![dragon_inst, hero_inst];
        let mut diags = Vec::new();
        wire_actor_look_at(&mut actors, &shapes, first_index, &mut diags);
        assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
        assert!(actors[1].is_animated());

        // Verify resolved world target tracks the dragon's posed head bone + offset.
        let t = 3.0;
        let resolved = actors[1].look_at_world_target(t).expect("target resolved");
        let dragon_rig = shapes[0].placement.mesh.as_ref().unwrap().rig.as_ref().unwrap();
        let dragon_world = dragon_rig.world(&dragon_rig.pose(shapes[0].placement.playback, t));
        let expected_head = actors[0]
            .transform(t)
            .transform_point3(dragon_world[dragon_ids.head].w_axis.truncate())
            + Vec3::new(0.0, 0.5, 0.0);
        assert!(
            resolved.distance(expected_head) < 1e-4,
            "resolved {resolved:?} vs expected dragon head+offset {expected_head:?}"
        );

        // Animate at t=3.0 and check head turned left (+yaw) and up (+pitch) toward the dragon.
        for a in &actors {
            a.animate(&mut shapes, t);
        }
        let (yaw, pitch) = head_yaw_pitch_deg(&shapes[1], hero_ids.head, t);
        assert!(yaw > 25.0 && yaw <= 60.0 + 1e-2, "expected left yaw toward dragon: {yaw}");
        assert!(pitch > 10.0 && pitch <= 60.0 + 1e-2, "expected upward pitch toward dragon: {pitch}");

        // Verify non-head/neck joints (body idle) are bit-for-bit identical to hero without look_at.
        let hero_rig = shapes[1].placement.mesh.as_ref().unwrap().rig.as_ref().unwrap();
        let ref_rig = ref_shape.placement.mesh.as_ref().unwrap().rig.as_ref().unwrap();
        let hero_pose = hero_rig.pose(shapes[1].placement.playback, t);
        let ref_pose = ref_rig.pose(ref_shape.placement.playback, t);
        let resolved_map = actors[1].motion.as_ref().unwrap().resolved_map.as_ref().unwrap();
        let head_neck: Vec<usize> = resolved_map
            .neck
            .iter()
            .copied()
            .chain(resolved_map.head)
            .collect();
        for (idx, (a, b)) in hero_pose.0.iter().zip(&ref_pose.0).enumerate() {
            if !head_neck.contains(&idx) {
                assert_eq!(a, b, "body joint {idx} changed when only head/neck should move");
            }
        }
    }

    #[test]
    fn look_at_target_bone_uses_animation_even_when_target_also_looks() {
        let look = |target: &str, bone: Option<&str>| {
            let mut value = serde_json::json!({"target": target, "smooth_s": 0});
            if let Some(bone) = bone {
                value["bone"] = serde_json::json!(bone);
            }
            serde_json::from_value::<ActorLookAtDesc>(value).unwrap()
        };
        let (target_shape, target, ids) = make_rigged_actor(
            "target", [0.0, 0.0, 10.0], None, Some(look("goal", None)), true, 1,
        );
        let rig = target_shape.placement.mesh.as_ref().unwrap().rig.as_ref().unwrap();
        let tip = rig.nodes.iter().position(|n| n.parent == Some(ids.head)).unwrap();
        let (source_shape, source, _) = make_rigged_actor(
            "source", [0.0, 0.0, 0.0], None, Some(look("target", Some(&rig.nodes[tip].name))), false, 0,
        );
        let (goal_shape, goal, _) = make_rigged_actor("goal", [12.0, 3.0, 22.0], None, None, false, 2);
        let (control_shape, _, _) = make_rigged_actor("target", [0.0, 0.0, 10.0], None, None, true, 1);
        let control = control_shape.placement.mesh.as_ref().unwrap().rig.as_ref().unwrap();
        let placement = target_shape.placement.playback;

        let shapes = [source_shape, target_shape, goal_shape];
        let mut actors = [source, target, goal];
        let mut diagnostics = Vec::new();
        wire_actor_look_at(&mut actors, &shapes, 0, &mut diagnostics);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");

        let rig = shapes[1].placement.mesh.as_ref().unwrap().rig.as_ref().unwrap();
        let t = 1.0;
        let root = actors[1].transform(t);
        let point = |rig: &agf_core::animation::Rig, play| {
            root.transform_point3(rig.world(&rig.pose(play, t))[tip].w_axis.truncate())
        };
        let animated = point(control, placement);
        assert!(animated.distance(point(control, None)) > 1e-3, "clip must move the target bone");
        assert!(animated.distance(point(rig, placement)) > 1e-3, "target's own look must move the bone");
        assert_eq!(
            actors[0].look_at_world_target(t).unwrap().to_array().map(f32::to_bits),
            animated.to_array().map(f32::to_bits)
        );
    }

    #[test]
    fn look_at_respects_default_and_custom_yaw_pitch_clamps() {
        // Target at ~100 deg yaw (left and slightly behind) and ~78 deg up: default clamp is +/-60 deg.
        let la_default: ActorLookAtDesc =
            serde_json::from_value(serde_json::json!({ "target": "dragon", "smooth_s": 0.15 }))
                .unwrap();
        let (d_shape, d_inst, _) =
            make_rigged_actor("dragon", [10.0, 50.0, -2.0], None, None, false, 0);
        let (h_shape, h_inst, h_ids) =
            make_rigged_actor("hero", [0.0, 0.0, 0.0], None, Some(la_default), false, 1);
        let shapes = vec![d_shape, h_shape];
        let mut actors = vec![d_inst, h_inst];
        let mut diags = Vec::new();
        wire_actor_look_at(&mut actors, &shapes, 0, &mut diags);
        assert!(diags.is_empty(), "{diags:?}");

        let look = actors[1].motion.as_ref().unwrap().look_at.as_ref().unwrap();
        for step in 0..=180 {
            let t = step as f32 / 60.0;
            let [yaw, pitch] = look.resolved_angles(t);
            assert!(
                yaw.to_degrees().abs() <= 60.0 + 1e-3,
                "default yaw clamp exceeded at t={t}: {}",
                yaw.to_degrees()
            );
            assert!(
                pitch.to_degrees().abs() <= 60.0 + 1e-3,
                "default pitch clamp exceeded at t={t}: {}",
                pitch.to_degrees()
            );
        }
        let (yaw_deg, pitch_deg) = head_yaw_pitch_deg(&shapes[1], h_ids.head, 3.0);
        assert!(yaw_deg > 50.0 && yaw_deg <= 60.5, "settled near 60 deg yaw clamp: {yaw_deg}");
        assert!(pitch_deg > 30.0 && pitch_deg <= 60.5, "settled inside 60 deg pitch clamp: {pitch_deg}");

        // Custom tighter clamp: max_yaw_deg = 25, max_pitch_deg = 15.
        let la_tight: ActorLookAtDesc = serde_json::from_value(serde_json::json!({
            "target": "dragon",
            "max_yaw_deg": 25.0,
            "max_pitch_deg": 15.0,
            "smooth_s": 0.15
        }))
        .unwrap();
        let (d2, di2, _) = make_rigged_actor("dragon", [10.0, 50.0, -2.0], None, None, false, 0);
        let (h2, hi2, _) = make_rigged_actor("hero", [0.0, 0.0, 0.0], None, Some(la_tight), false, 1);
        let shapes2 = vec![d2, h2];
        let mut actors2 = vec![di2, hi2];
        wire_actor_look_at(&mut actors2, &shapes2, 0, &mut diags);
        let look2 = actors2[1].motion.as_ref().unwrap().look_at.as_ref().unwrap();
        let [y2, p2] = look2.resolved_angles(3.0);
        assert!(y2.to_degrees().abs() <= 25.0 + 1e-3, "tight yaw clamp: {}", y2.to_degrees());
        assert!(p2.to_degrees().abs() <= 15.0 + 1e-3, "tight pitch clamp: {}", p2.to_degrees());
    }

    #[test]
    fn look_at_smoothing_has_bounded_velocity_and_acceleration() {
        let measure = |smooth_s: f64| -> (f32, f32) {
            let path = ActorPathDesc {
                keys: vec![
                    ActorKey {
                        t: 0.0,
                        position: [15.0, 6.0, 10.0],
                        rotation_deg: None,
                    },
                    ActorKey {
                        t: 1.5,
                        position: [-15.0, 1.0, 10.0],
                        rotation_deg: None,
                    },
                    ActorKey {
                        t: 3.0,
                        position: [15.0, 9.0, 10.0],
                        rotation_deg: None,
                    },
                ],
                looping: false,
                orient_to_path: false,
            };
            let la: ActorLookAtDesc = serde_json::from_value(serde_json::json!({
                "target": "dragon",
                "bone": "head",
                "smooth_s": smooth_s
            }))
            .unwrap();
            let (d, di, _) = make_rigged_actor("dragon", [15.0, 6.0, 10.0], Some(path), None, false, 0);
            let (h, hi, _) = make_rigged_actor("hero", [0.0, 0.0, 0.0], None, Some(la), false, 1);
            let shapes = vec![d, h];
            let mut actors = vec![di, hi];
            let mut diags = Vec::new();
            wire_actor_look_at(&mut actors, &shapes, 0, &mut diags);
            let look = actors[1].motion.as_ref().unwrap().look_at.as_ref().unwrap();
            let dt = 1.0 / 60.0;
            let samples: Vec<[f32; 2]> = (0..=180).map(|i| look.resolved_angles(i as f32 * dt)).collect();
            let (mut max_v, mut max_a) = (0.0f32, 0.0f32);
            for i in 1..samples.len() {
                for axis in 0..2 {
                    let v = (samples[i][axis] - samples[i - 1][axis]).abs() / dt;
                    max_v = max_v.max(v);
                    if i >= 2 {
                        let vp = (samples[i - 1][axis] - samples[i - 2][axis]) / dt;
                        let vc = (samples[i][axis] - samples[i - 1][axis]) / dt;
                        max_a = max_a.max((vc - vp).abs() / dt);
                    }
                }
            }
            (max_v, max_a)
        };

        let (v_fast, a_fast) = measure(0.35);
        let (v_slow, a_slow) = measure(0.8);
        assert!(v_fast.is_finite() && a_fast.is_finite());
        assert!(v_slow > 0.05 && v_slow < v_fast, "larger smooth_s must lower peak velocity: {v_slow} vs {v_fast}");
        assert!(a_slow > 0.05 && a_slow < a_fast, "larger smooth_s must lower peak accel: {a_slow} vs {a_fast}");
    }

    #[test]
    fn look_at_absent_and_zero_weight_are_zero_diff() {
        let (d0, di0, _) = make_rigged_actor("dragon", [10.0, 5.0, 10.0], None, None, false, 0);
        let (h0, hi0, _) = make_rigged_actor("hero", [0.0, 0.0, 0.0], None, None, true, 1);
        let mut shapes_absent = vec![d0, h0];
        let mut actors_absent = vec![di0, hi0];
        let mut diags = Vec::new();
        wire_actor_look_at(&mut actors_absent, &shapes_absent, 0, &mut diags);
        assert!(actors_absent[1].look_at_world_target(1.5).is_none());

        let la_zero: ActorLookAtDesc = serde_json::from_value(serde_json::json!({
            "target": "dragon",
            "bone": "head",
            "weight": 0.0
        }))
        .unwrap();
        let (d1, di1, _) = make_rigged_actor("dragon", [10.0, 5.0, 10.0], None, None, false, 0);
        let (h1, hi1, _) = make_rigged_actor("hero", [0.0, 0.0, 0.0], None, Some(la_zero), true, 1);
        let mut shapes_zero = vec![d1, h1];
        let mut actors_zero = vec![di1, hi1];
        wire_actor_look_at(&mut actors_zero, &shapes_zero, 0, &mut diags);

        for t in [0.0f32, 0.5, 1.5, 3.0] {
            for a in &actors_absent {
                a.animate(&mut shapes_absent, t);
            }
            for a in &actors_zero {
                a.animate(&mut shapes_zero, t);
            }
            let r0 = shapes_absent[1].placement.mesh.as_ref().unwrap().rig.as_ref().unwrap();
            let r1 = shapes_zero[1].placement.mesh.as_ref().unwrap().rig.as_ref().unwrap();
            assert_eq!(
                r0.palette(shapes_absent[1].placement.playback, t),
                r1.palette(shapes_zero[1].placement.playback, t),
                "weight=0 must be bit-identical to absent look_at at t={t}"
            );
        }
    }

    #[test]
    fn look_at_deterministic_seek_for_offline_capture() {
        let dragon_path = ActorPathDesc {
            keys: vec![
                ActorKey {
                    t: 0.0,
                    position: [-10.0, 4.0, 15.0],
                    rotation_deg: None,
                },
                ActorKey {
                    t: 2.0,
                    position: [8.0, 12.0, 12.0],
                    rotation_deg: None,
                },
                ActorKey {
                    t: 4.0,
                    position: [14.0, 5.0, 6.0],
                    rotation_deg: None,
                },
            ],
            looping: false,
            orient_to_path: true,
        };
        let la: ActorLookAtDesc = serde_json::from_value(serde_json::json!({
            "target": "dragon",
            "bone": "head",
            "offset": [0.0, 0.3, 0.0],
            "smooth_s": 0.35
        }))
        .unwrap();
        let (d, di, _) = make_rigged_actor("dragon", [-10.0, 4.0, 15.0], Some(dragon_path), None, true, 0);
        let (h, hi, _) = make_rigged_actor("hero", [0.0, 0.0, 0.0], None, Some(la), true, 1);
        let mut shapes = vec![d, h];
        let mut actors = vec![di, hi];
        let mut diags = Vec::new();
        wire_actor_look_at(&mut actors, &shapes, 0, &mut diags);

        let eval = |shapes: &mut [Shape], t: f32| {
            for a in &actors {
                a.animate(shapes, t);
            }
            let rig = shapes[1].placement.mesh.as_ref().unwrap().rig.as_ref().unwrap();
            rig.palette(shapes[1].placement.playback, t)
        };

        // Sequential playback 0.0 -> 4.0 in 0.25 s steps.
        let times = [0.0f32, 0.75, 1.85, 2.5, 4.0];
        let mut seq = Vec::new();
        for step in 0..=16 {
            let t = step as f32 * 0.25;
            let pal = eval(&mut shapes, t);
            if times.contains(&t) {
                seq.push((t, pal));
            }
        }
        // Include non-grid time 1.85 via sequential stepping from 0.
        let p_185_seq = {
            let _ = eval(&mut shapes, 0.0);
            for step in 1..=7 {
                let _ = eval(&mut shapes, step as f32 * 0.25);
            }
            eval(&mut shapes, 1.85)
        };

        // Random offline capture seek order must match bit-for-bit.
        assert_eq!(eval(&mut shapes, 4.0), seq.iter().find(|(t, _)| *t == 4.0).unwrap().1);
        assert_eq!(eval(&mut shapes, 0.75), seq.iter().find(|(t, _)| *t == 0.75).unwrap().1);
        assert_eq!(eval(&mut shapes, 1.85), p_185_seq);
        assert_eq!(eval(&mut shapes, 2.5), seq.iter().find(|(t, _)| *t == 2.5).unwrap().1);
        assert_eq!(eval(&mut shapes, 0.0), seq.iter().find(|(t, _)| *t == 0.0).unwrap().1);
        assert_eq!(eval(&mut shapes, 4.0), seq.iter().find(|(t, _)| *t == 4.0).unwrap().1);
    }

    #[test]
    fn look_at_world_schema_and_loader_validation() {
        let valid = serde_json::json!({
            "schema": "agf-world/0.1",
            "id": "client-lookat-valid",
            "terrain": { "size_m": 256, "resolution": 65, "seed": 1 },
            "actors": [
                { "id": "dragon", "model": "wyvern_rig_4k.glb", "position": [10, 15, 20] },
                {
                    "id": "hero",
                    "model": "fighter_hero_rig_4k.glb",
                    "position": [0, 0, 0],
                    "look_at": { "target": "dragon", "bone": "head" }
                }
            ]
        });
        let world = agf_assets::world::load_world_bytes(&serde_json::to_vec(&valid).unwrap()).unwrap();
        let la = world.actors[1].look_at.as_ref().unwrap();
        assert_eq!(la.target, "dragon");
        assert_eq!(la.bone.as_deref(), Some("head"));
        assert_eq!(la.max_yaw_deg, 60.0);
        assert_eq!(la.max_pitch_deg, 60.0);

        let missing_target = serde_json::json!({
            "schema": "agf-world/0.1",
            "id": "client-lookat-missing",
            "terrain": { "size_m": 256, "resolution": 65, "seed": 1 },
            "actors": [
                {
                    "id": "hero",
                    "model": "fighter_hero_rig_4k.glb",
                    "position": [0, 0, 0],
                    "look_at": { "target": "no_such_actor" }
                }
            ]
        });
        assert!(
            agf_assets::world::load_world_bytes(&serde_json::to_vec(&missing_target).unwrap()).is_err()
        );
    }
}

#[cfg(test)]
mod castle_probe {
    /// Manual probe (needs the wyvern GLB via AGF_ASSET_PATH): where the castle dragon is.
    #[test]
    #[ignore]
    fn castle_dragon_positions() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/worlds");
        let desc = agf_assets::world::load_world(root.join("castle-dragon.world.json")).unwrap();
        let mut diags = Vec::new();
        let (shapes, actors) = super::build_actors(&desc.actors, &root, 0, &mut diags);
        println!("diags {diags:?}");
        let a = &actors[0];
        let s = &shapes[0];
        println!(
            "bounds {:?} {:?} scale {} pivot {:?}",
            s.min, s.max, a.scale, a.pivot
        );
        for t in [0.0f32, 5.0, 10.0, 17.0, 20.0, 30.0, 50.0, 70.0, 80.0, 90.0] {
            let m = a.transform(t);
            let lo = m.transform_point3(glam::Vec3::from(s.min));
            let hi = m.transform_point3(glam::Vec3::from(s.max));
            println!(
                "t {t:5.1} pos {:?} box {:?}..{:?} state {:?}",
                a.position(t),
                lo,
                hi,
                a.routine.as_ref().map(|r| r.sample(t).state)
            );
            let rig = s.placement.mesh.as_ref().unwrap().rig.as_ref().unwrap();
            let pal = rig.palette(None, t);
            let bad = pal.iter().filter(|m| !m.is_finite()).count();
            let max_t = pal
                .iter()
                .map(|m| m.w_axis.truncate().length())
                .fold(0.0f32, f32::max);
            let min_scale = pal
                .iter()
                .map(|m| m.x_axis.truncate().length())
                .fold(f32::MAX, f32::min);
            println!(
                "    palette {} joints, non-finite {bad}, max translation {max_t:.3}, min x-scale {min_scale:.3}",
                pal.len()
            );
            let mut shapes2 = shapes.clone();
            a.animate(&mut shapes2, t);
            let pal = rig.palette(None, t);
            let ys: Vec<f32> = pal
                .iter()
                .map(|j| (m * *j).transform_point3(glam::Vec3::new(0.0, 0.4, 0.0)).y)
                .collect();
            let (mn, mx) = ys
                .iter()
                .fold((f32::MAX, f32::MIN), |(a, b), &y| (a.min(y), b.max(y)));
            println!("    after animate: joint-space probe world y {mn:.1}..{mx:.1}");
        }
    }
}
