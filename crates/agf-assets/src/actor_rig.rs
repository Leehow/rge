//! Loading a rigged actor from `actors[].motion` / `actors[].attach` data (ADR-026): merge the
//! extra clip GLBs, load the skinned mesh, read the skeleton map, put the pose driver on the
//! rig, and resolve attachments into prop shapes that follow their sockets.
//!
//! World loaders call [`load`] with a resolver for relative paths, then
//! [`attachments`] once the actor's shape index is known; every frame they set the actor's
//! transform from [`ActorMotion::transform`] (when it has a path) and call
//! [`agf_core::attach::update`].
use agf_core::{
    Placement, Shape,
    actor_motion::{ActorMotion, MotionDesc},
    attach::{AttachDesc, Attachment, Frame, SocketDesc, SocketSet},
    mesh::Mesh,
    skeleton::SkeletonMap,
};
use anyhow::{Context, Result, bail};
use std::{collections::BTreeMap, sync::Arc};

pub struct RiggedActor {
    pub mesh: Mesh,
    /// Secondary motion; call `set_actor_transform` each frame (and `set_wind`).
    pub soft: Option<Arc<agf_core::soft::Soft>>,
    pub motion: Option<ActorMotion>,
    pub sockets: BTreeMap<String, SocketDesc>,
}

/// Load `model` (GLB bytes) with `motion`; `read` resolves relative paths (clip GLBs, the
/// skeleton map, the sockets file).
pub fn load(model: &[u8], motion: Option<&MotionDesc>, read: &dyn Fn(&str) -> Result<Vec<u8>>) -> Result<RiggedActor> {
    let mut bytes = model.to_vec();
    if let Some(m) = motion
        && !m.extra_clips.is_empty()
    {
        let clips: Vec<(Vec<u8>, String)> = m.extra_clips.iter().map(|c| Ok((read(&c.model)?, c.name.clone()))).collect::<Result<_>>()?;
        let refs: Vec<(&[u8], Option<&str>)> = clips.iter().map(|(b, n)| (b.as_slice(), Some(n.as_str()))).collect();
        bytes = crate::skinned_glb::merge_clips(&bytes, &refs)?;
    }
    let mut mesh = crate::model::load(&bytes, None, |u| bail!("actor model must be a self-contained GLB (external `{u}`)"))?;
    let mut sockets = BTreeMap::new();
    let mut built = None;
    let mut soft = None;
    if let Some(m) = motion {
        if let Some(path) = &m.sockets {
            let set: SocketSet = serde_json::from_slice(&read(path)?).with_context(|| format!("sockets file {path}"))?;
            anyhow::ensure!(set.schema == agf_core::attach::SOCKETS_SCHEMA, "{path}: schema {}", set.schema);
            sockets = set.sockets;
        }
        let map = m.skeleton_map.as_deref().map(|p| SkeletonMap::from_json(&read(p)?)).transpose()?;
        if let (Some(sd), Some(map)) = (&m.soft, &map) {
            let resolved = map.resolve(mesh.rig.as_ref().context("soft needs a rigged model")?)?;
            let s = agf_core::soft::Soft::attach(&mut mesh, &resolved, sd.clone())?;
            mesh.rig.as_mut().unwrap().soft = Some(s.clone());
            soft = Some(s);
        }
        let rig_ref = mesh.rig.as_ref().context("actors[].motion needs a rigged model")?;
        let resolved_actions = resolve_perch_actions(&mesh, rig_ref, m, map.as_ref(), read)?;
        let am = ActorMotion::new_with_perch_actions(rig_ref, m, map.as_ref(), Some(&mesh), resolved_actions)?;
        mesh.rig.as_mut().unwrap().driver = am.driver.clone();
        built = Some(am);
    }
    Ok(RiggedActor { mesh, soft, motion: built, sockets })
}

fn resolve_perch_actions(
    mesh: &Mesh,
    rig: &agf_core::animation::Rig,
    m: &MotionDesc,
    map: Option<&SkeletonMap>,
    read: &dyn Fn(&str) -> Result<Vec<u8>>,
) -> Result<Vec<agf_core::flight::FlightPerchAction>> {
    if m.perch_actions.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::with_capacity(m.perch_actions.len());
    for pa in &m.perch_actions {
        let (clip, supports) = if let Some(existing) = rig.clips.iter().find(|c| c.name == pa.clip) {
            (existing.clone(), [true; 2])
        } else if pa.clip.ends_with(".json") {
            let bytes = read(&pa.clip).with_context(|| format!("perch_actions clip `{}`", pa.clip))?;
            let act_clip = agf_core::perch_acts::PerchActClip::from_json(&bytes)?;
            compile_perch_act(&act_clip, rig)?
        } else if let Some((kind, cfg)) = builtin_perch_act(&pa.clip) {
            let smap = map.context("built-in perch_actions clip needs a skeleton_map")?;
            let resolved = smap.resolve(rig)?;
            let mut baked = agf_core::perch_acts::bake_perch_act_with_mesh(
                rig,
                Some(mesh),
                resolved,
                kind,
                &smap.asset,
                m.skeleton_map.as_deref().unwrap_or("inline"),
                &cfg,
            )?;
            baked.name = pa.clip.clone();
            compile_perch_act(&baked, rig)?
        } else {
            bail!("perch_actions clip `{}` not found in extra_clips, JSON file, or built-in perch acts", pa.clip);
        };
        out.push(agf_core::flight::FlightPerchAction {
            clip,
            at_s: pa.at_s,
            fade_in_s: pa.fade_in_s,
            fade_out_s: pa.fade_out_s,
            speed: pa.speed,
            supports,
        });
    }
    Ok(out)
}

fn compile_perch_act(
    act: &agf_core::perch_acts::PerchActClip,
    rig: &agf_core::animation::Rig,
) -> Result<(agf_core::animation::Clip, [bool; 2])> {
    let supports = std::array::from_fn(|i| act.planted_windows.iter().any(|w| {
        w.foot == i && w.start_s <= 0.0 && w.end_s >= act.duration_s
    }));
    Ok((act.to_rig_clip(rig)?, supports))
}

fn builtin_perch_act(id: &str) -> Option<(agf_core::perch_acts::PerchActKind, agf_core::perch_acts::PerchActConfig)> {
    use agf_core::perch_acts::{PerchActConfig, PerchActKind};
    match id {
        "head_scratch_r7" => Some((PerchActKind::HeadScratch, PerchActConfig::profile_scratch_r7())),
        "head_scratch" => Some((PerchActKind::HeadScratch, PerchActConfig::deliberate_scratch())),
        "crouch" => Some((PerchActKind::Crouch, PerchActConfig::default())),
        "look_around" => Some((PerchActKind::LookAround, PerchActConfig::default())),
        "head_shake" => Some((PerchActKind::HeadShake, PerchActConfig::default())),
        _ => None,
    }
}

/// Resolve `attach` for the actor shape at `parent` (its mesh already placed): one prop shape
/// per entry (numbered from `first_index`) and the attachments that move them. `load_prop`
/// returns a prop's mesh and its manifest grip.
pub fn attachments(
    parent: usize,
    parent_mesh: &Mesh,
    sockets: &BTreeMap<String, SocketDesc>,
    attach: &[AttachDesc],
    first_index: usize,
    load_prop: &dyn Fn(&str) -> Result<(Arc<Mesh>, Option<Frame>)>,
) -> Result<(Vec<Shape>, Vec<Attachment>)> {
    let rig = parent_mesh.rig.as_ref().context("attach needs a rigged parent")?;
    let mut shapes = Vec::new();
    let mut atts = Vec::new();
    for a in attach {
        let socket = agf_core::attach::resolve(rig, sockets, &a.socket)?;
        let (mesh, grip) = load_prop(&a.model).with_context(|| format!("attach prop `{}`", a.model))?;
        let grip = a.grip.clone().or(grip).map_or(glam::Mat4::IDENTITY, |g| g.matrix());
        atts.push(Attachment { parent, shape: first_index + shapes.len(), socket, grip });
        shapes.push(Shape {
            placement: Placement { mesh: Some(Arc::clone(&mesh)), ..Default::default() },
            min: mesh.bounds[0],
            max: mesh.bounds[1],
            color: [1.0; 4],
            object: Some(format!("attach:{}", a.socket)),
            cell: None,
        });
    }
    Ok((shapes, atts))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_merges_clips_sets_the_driver_and_attaches_props() {
        let base = crate::skinned_glb::tests::skinned_strip(None);
        let clip = crate::skinned_glb::tests::skinned_strip(Some("x"));
        let map = {
            let m = crate::model::load(&base, None, |_| bail!("")).unwrap();
            let mut s = agf_core::skeleton::auto_map(m.rig.as_ref().unwrap(), "strip");
            // Two joints do not form a body; write a minimal map by hand.
            if s.is_err() {
                s = Ok(serde_json::from_value(serde_json::json!({
                    "schema": "agf-skeleton-map/0.1", "kind": "humanoid", "forward": [0, 0, 1], "up": [0, 1, 0], "pelvis": "root"
                }))
                .unwrap());
            }
            serde_json::to_vec(&s.unwrap()).unwrap()
        };
        let sockets = serde_json::to_vec(&serde_json::json!({
            "schema": "agf-sockets/0.1",
            "sockets": {"tip": {"bone": "bend", "translation": [0, 1, 0]}, "bad": {"bone": "nope"}}
        }))
        .unwrap();
        let read = |p: &str| -> Result<Vec<u8>> {
            Ok(match p {
                "bend.glb" => clip.clone(),
                "map.json" => map.clone(),
                "sockets.json" => sockets.clone(),
                _ => bail!("missing {p}"),
            })
        };
        let desc: MotionDesc = serde_json::from_value(serde_json::json!({
            "skeleton_map": "map.json", "sockets": "sockets.json",
            "extra_clips": [{"name": "bend", "model": "bend.glb"}],
            "clips": [{"clip": "bend"}]
        }))
        .unwrap();
        let actor = load(&base, Some(&desc), &read).unwrap();
        let rig = actor.mesh.rig.as_ref().unwrap();
        assert_eq!(rig.clips[0].name, "bend");
        assert!(rig.driver.is_some());
        let prop = Arc::new(Mesh { rig: None, parts: vec![], bounds: [[0.0; 3], [0.1; 3]], ..Default::default() });
        let load_prop = |_: &str| -> Result<(Arc<Mesh>, Option<Frame>)> { Ok((prop.clone(), None)) };
        let ok = [AttachDesc { socket: "tip".into(), model: "p.glb".into(), grip: None }];
        let (shapes, atts) = attachments(0, &actor.mesh, &actor.sockets, &ok, 1, &load_prop).unwrap();
        assert_eq!((shapes.len(), atts[0].shape), (1, 1));
        let bad = [AttachDesc { socket: "bad".into(), model: "p.glb".into(), grip: None }];
        let e = format!("{:#}", attachments(0, &actor.mesh, &actor.sockets, &bad, 1, &load_prop).err().unwrap());
        assert!(e.contains("SOCKET_BONE_MISSING"), "{e}");
    }

    /// Regression for the first playable build ("头都变形穿模了"): with auto soft regions on the
    /// real fighter, no head or neck vertex may be rebound to a secondary-motion slot, and the
    /// look-at must keep the head inside its limits even for a target straight behind.
    /// Needs the Tripo fighter (`AGF_ASSET_PATH` = records/tripo/glb); skipped otherwise.
    #[test]
    #[ignore]
    fn fighter_head_stays_rigid_with_auto_soft_and_look_at() {
        let Ok(dir) = std::env::var("AGF_ASSET_PATH") else { return };
        let dir = std::path::PathBuf::from(dir);
        let repo = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let read = |p: &str| -> Result<Vec<u8>> {
            let a = dir.join(p);
            let b = repo.join("assets/rigs").join(std::path::Path::new(p).file_name().unwrap());
            std::fs::read(&a).or_else(|_| std::fs::read(&b)).with_context(|| format!("read {p}"))
        };
        let model = read("fighter_hero_rig_4k.glb").unwrap();
        let desc: MotionDesc = serde_json::from_value(serde_json::json!({
            "skeleton_map": "fighter_hero_rig.skeleton.json",
            "extra_clips": [{"name": "idle", "model": "fighter_hero_anim_idle_4k.glb"},
                            {"name": "walk", "model": "fighter_hero_anim_walk_4k.glb"}],
            "locomotion": {"idle": "idle", "walk": "walk"},
            "look_at": {},
            "soft": {}
        }))
        .unwrap();
        let actor = load(&model, Some(&desc), &read).unwrap();
        let rig = actor.mesh.rig.as_ref().unwrap();
        let map = SkeletonMap::from_json(&read("fighter_hero_rig.skeleton.json").unwrap()).unwrap().resolve(rig).unwrap();
        let head_like: Vec<usize> = map.head.into_iter().chain(map.neck.iter().copied()).collect();
        let base = rig.bindings.len() + 1;
        let mut soft_on_head = 0usize;
        for part in &actor.mesh.parts {
            for v in &part.vertices {
                // dominant original (non-soft) joint
                let (mut best, mut bw) = (None, -1.0f32);
                for k in 0..4 {
                    let j = v.joints[k] as usize;
                    if j >= 1 && j < base && v.weights[k] > bw {
                        bw = v.weights[k];
                        best = Some(rig.bindings[j - 1].0);
                    }
                }
                let has_soft = (0..4).any(|k| v.joints[k] as usize >= base && v.weights[k] > 1e-3);
                if has_soft && best.is_some_and(|n| head_like.contains(&n)) {
                    soft_on_head += 1;
                }
            }
        }
        assert_eq!(soft_on_head, 0, "head/neck vertices must not be soft by default");
        // Look-at toward a target straight behind and above: the head may turn at most the limits.
        let m = actor.motion.as_ref().unwrap();
        let behind = map.forward * -5.0 + map.up * 3.0;
        m.set_look_target(Some(Arc::new(move |_t| Some((behind, glam::Mat4::IDENTITY)))));
        let rest = rig.world(&rig.rest_pose());
        let head = map.head.unwrap();
        for i in 0..120 {
            let t = i as f32 / 60.0;
            let w = rig.world(&rig.pose(None, t));
            let r0 = glam::Quat::from_mat4(&rest[head]).normalize();
            let r1 = glam::Quat::from_mat4(&w[head]).normalize();
            let ang = (r0.inverse() * r1).to_axis_angle().1.to_degrees();
            assert!(ang < 95.0, "head rotated {ang:.1} deg at t={t}");
        }
        // The play case: the dragon perched on the keep, 40 m up and 50 m ahead of a 1.8 m
        // fighter (about 38 deg up, rig-space units scaled by the actor). The head must lift
        // clearly less than the old 40 deg stop; compare with the clip-only pose so the idle
        // motion does not count.
        let scale = 1.8 / (rest[head].w_axis.truncate().dot(map.up)).max(1e-3);
        let above = map.forward * (50.0 / scale) + map.up * (40.0 / scale);
        let pitch_of = |w: &[glam::Mat4]| {
            let f = glam::Quat::from_mat4(&w[head]).normalize() * map.forward;
            f.dot(map.up).atan2(f.dot(map.forward)).to_degrees()
        };
        m.set_look_target(None);
        let base = pitch_of(&rig.world(&rig.pose(None, 3.0)));
        m.set_look_target(Some(Arc::new(move |_t| Some((above, glam::Mat4::IDENTITY)))));
        let lifted = pitch_of(&rig.world(&rig.pose(None, 3.0)));
        assert!(lifted - base > 5.0 && lifted - base < 25.0, "head lift {:.1} deg toward a perched dragon", lifted - base);
    }
}
