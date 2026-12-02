//! Tactical point-and-click mode on the playable demo world (`agf-tactical-play/0.1`,
//! interaction contract). The world, collision and actors come from the existing play session
//! (`play::session::Session`); this module adds the navmesh bake, the tactical simulation with
//! the local demo authority, actor presentation from the party members, occluder fades,
//! indicator overlays and outlines, and the offscreen replay / lint commands.
//!
//! ```text
//! agf tactical replay [TACTICAL_PLAY] --replay REC.json --out DIR [--size WxH] [--quality Q]
//! agf tactical lint   [TACTICAL_PLAY] --out DIR [--pairs N] [--clicks N] [--list-shapes PAT]
//! agf tactical hud-demo [TACTICAL_PLAY] --out DIR [--size WxH] [--quality Q]
//! agf tactical play   [TACTICAL_PLAY] [--size WxH] [--quality Q]
//! ```
pub mod hud;
pub mod replay;

use crate::play::config::PlayConfig;
use crate::play::session::Session;
use agf_core::play::collision::{ColliderKind, Ground, world_aabb};
use agf_core::play::controller::World;
use agf_core::play::input::InputMap;
use agf_core::tactical::camera::{Occluder, step_fades};
use agf_core::tactical::commands::DemoBackend;
use agf_core::tactical::data::TacticalFacts;
use agf_core::tactical::nav::hints::ArchNav;
use agf_core::tactical::nav::{NavMesh, default_cache_dir};
use agf_core::tactical::pick::{ActorProxy, ObjectProxy};
use agf_core::tactical::sim::{TacticalConfig, TacticalSim};
use agf_core::tactical::{TacticalEvent, events};
use anyhow::{Context, Result};
use glam::{EulerRot, Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const TACTICAL_PLAY_SCHEMA: &str = "agf-tactical-play/0.1";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartySpawn {
    pub actor: String,
    pub spawn: [f32; 2],
    #[serde(default)]
    pub yaw_deg: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NpcDesc {
    pub actor: String,
    pub radius_m: f32,
    pub height_m: f32,
}

/// `agf-tactical-play/0.1`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TacticalPlay {
    pub schema: String,
    /// The `agf-play/0.1` file whose world, controller and collision settings are used.
    pub play: String,
    /// World override (e.g. one with extra party members).
    #[serde(default)]
    pub world: Option<String>,
    /// Tactical bindings (`agf-input-map/0.1`).
    pub bindings: String,
    #[serde(default)]
    pub tactical: TacticalConfig,
    /// Backend facts the local demo authority serves.
    pub facts: TacticalFacts,
    pub party: Vec<PartySpawn>,
    #[serde(default)]
    pub npcs: Vec<NpcDesc>,
    /// Action animation name -> clip in the actor's locomotion actions.
    #[serde(default)]
    pub anims: BTreeMap<String, String>,
    /// `rge-arch-nav/0.1` document of the architecture kit (links, reachability lint).
    #[serde(default)]
    pub nav_hints: Option<String>,
    #[serde(default = "d_latency")]
    pub backend_latency_ticks: u64,
}
fn d_latency() -> u64 {
    6
}

pub fn default_tactical_file() -> PathBuf {
    agf_assets::tools_root().join("examples/play/castle-tactical.tactical.json")
}

/// Terrain as the controller's ground.
pub struct BundleGround<'a>(pub &'a crate::world_builder::WorldBundle);
impl Ground for BundleGround<'_> {
    fn height(&self, x: f32, z: f32) -> f32 {
        self.0.terrain(x, z)
    }
    fn water_level(&self) -> Option<f32> {
        Some(self.0.water_level)
    }
}

/// The loaded tactical session.
pub struct TacticalSession {
    pub desc: TacticalPlay,
    pub play: Session,
    pub sim: TacticalSim,
    pub nav: Arc<NavMesh>,
    /// Shape index of each party member's actor (and attachments).
    actor_index: BTreeMap<String, usize>,
    npc_index: Vec<(usize, NpcDesc)>,
    prev_yaw: BTreeMap<String, f32>,
    /// Original `color[3]` of shapes currently dimmed by tactical occluder fade, restored before
    /// the next LOD/fade pass so recovered shapes return to their un-faded alpha.
    prev_faded: Vec<(usize, f32)>,
    /// Live render occluders in `scene.shapes[scatter_start..]` (scatter, growth trees, P-14 near
    /// forest), kept separate from `sim.occluders` so load-time `CollisionWorld` owner indices used
    /// by picking and camera lint never drift when `update_lod` rebuilds the tail.
    tail_occluders: Vec<Occluder>,
    tail_fades: Vec<(usize, f32)>,
    pub diagnostics: Vec<String>,
    pub load_report: Value,
    last_t: f32,
    reported: std::collections::BTreeSet<String>,
}

fn rel(base: &Path, p: &str) -> PathBuf {
    base.join(p)
}

impl TacticalSession {
    pub fn load(file: &Path, threaded_hover: bool, progress: &dyn Fn(&str)) -> Result<Self> {
        let base = file.parent().unwrap_or(Path::new(".")).to_path_buf();
        let desc: TacticalPlay = serde_json::from_slice(&std::fs::read(file).with_context(|| format!("tactical file {}", file.display()))?)?;
        anyhow::ensure!(desc.schema == TACTICAL_PLAY_SCHEMA, "schema `{}` (expected {TACTICAL_PLAY_SCHEMA})", desc.schema);
        let play_file = rel(&base, &desc.play);
        let (cfg, play_dir) = PlayConfig::load(&play_file)?;
        let world = desc.world.as_ref().map(|w| rel(&base, w));
        let play = Session::load(cfg, &play_dir, world.as_deref(), progress)?;
        let mut diagnostics = play.diagnostics.clone();
        // Navmesh from the collision world (cached by tile content hash).
        progress("baking navmesh");
        let mut np = desc.tactical.nav.clone();
        let c = &play.cfg.controller;
        np.agent_radius_m = c.radius_m;
        np.agent_height_m = c.height_m;
        np.max_climb_m = c.step_height_m;
        np.max_slope_deg = c.slope_limit_deg;
        np.region = play.cfg.collision.region;
        let hints = match &desc.nav_hints {
            Some(h) => Some(ArchNav::from_json(&std::fs::read(rel(&base, h))?)?),
            None => None,
        };
        let links = hints.as_ref().map(|h| h.nav_links()).unwrap_or_default();
        let nav = Arc::new(NavMesh::bake(&play.collision, &np, links, Some(&default_cache_dir()))?);
        progress(&format!("navmesh: {} tiles ({} cached), {} polygons, {:.0} ms", nav.stats.tiles, nav.stats.tiles_from_cache, nav.stats.polygons, nav.stats.bake_ms));
        let map = InputMap::from_json(&std::fs::read(rel(&base, &desc.bindings)).with_context(|| format!("bindings {}", desc.bindings))?)?;
        let g = BundleGround(&play.bundle);
        let w = World { ground: &g, collision: &play.collision, bounds: None };
        let ctl = agf_core::play::controller::Controller::new(play.cfg.controller.clone());
        let mut spawns = Vec::new();
        for p in &desc.party {
            let want = Vec3::new(p.spawn[0], g.height(p.spawn[0], p.spawn[1]), p.spawn[1]);
            let at = nav.sample(want, 3.0).or_else(|| ctl.settle(&w, want.x, want.z)).unwrap_or(want);
            spawns.push((p.actor.clone(), at, p.yaw_deg.to_radians()));
        }
        let backend = Box::new(DemoBackend::new(desc.facts.clone(), desc.backend_latency_ticks));
        let mut sim = TacticalSim::new(desc.tactical.clone(), play.cfg.controller.clone(), map, backend, Arc::clone(&nav), &spawns, threaded_hover);
        // Settle party members on the floor.
        for m in &mut sim.members {
            if let Some((y, _)) = play.collision.floor_below(m.state.pos.x, m.state.pos.z, m.state.pos.y + 1.0, 3.0) {
                m.state.pos.y = y;
            }
        }
        let actors = &play.bundle.world.actors;
        let mut actor_index = BTreeMap::new();
        let mut actor_shapes = Vec::new();
        for p in &desc.party {
            match actors.iter().position(|a| a.id == p.actor) {
                Some(i) => {
                    actor_index.insert(p.actor.clone(), i);
                    let a = &actors[i];
                    actor_shapes.push((p.actor.clone(), std::iter::once(a.shape_index).chain(a.attachments.iter().map(|t| t.shape)).collect()));
                }
                None => diagnostics.push(format!("party actor `{}` not in the world (model missing?)", p.actor)),
            }
        }
        let mut npc_index = Vec::new();
        for n in &desc.npcs {
            match actors.iter().position(|a| a.id == n.actor) {
                Some(i) => {
                    npc_index.push((i, n.clone()));
                    let a = &actors[i];
                    actor_shapes.push((n.actor.clone(), std::iter::once(a.shape_index).chain(a.attachments.iter().map(|t| t.shape)).collect()));
                }
                None => diagnostics.push(format!("npc `{}` not in the world", n.actor)),
            }
        }
        sim.actor_shapes = actor_shapes;
        sim.objects = desc.facts.objects.iter().map(|o| ObjectProxy { id: o.id.clone(), lo: Vec3::from(o.bounds[0]), hi: Vec3::from(o.bounds[1]) }).collect();
        sim.occluders = occluders(&play, &sim.actor_shapes);
        let tail_occluders = tail_occluders(&play, &sim.actor_shapes);
        let load_report = json!({
            "navmesh": nav.stats,
            "occluders": sim.occluders.len(),
            "collision": play.collision_report,
            "party": spawns.iter().map(|s| json!({"actor": s.0, "at": s.1.to_array()})).collect::<Vec<_>>(),
        });
        let mut s = Self { desc, play, sim, nav, actor_index, npc_index, prev_yaw: BTreeMap::new(), prev_faded: Vec::new(), tail_occluders, tail_fades: Vec::new(), diagnostics, load_report, last_t: 0.0, reported: Default::default() };
        s.update_npcs();
        s.present(0.0);
        Ok(s)
    }

    pub fn world_t(&self) -> f32 {
        (self.sim.tick as f64 * self.sim.tick_s() as f64) as f32
    }

    fn update_npcs(&mut self) {
        let t = self.world_t();
        let actors = &self.play.bundle.world.actors;
        self.sim.npcs = self.npc_index.iter().map(|(i, n)| ActorProxy { id: n.actor.clone(), feet: Vec3::from(actors[*i].position(t)), radius: n.radius_m, height: n.height_m }).collect();
    }

    /// Run one fixed tick of the tactical simulation, then present.
    pub fn step(&mut self) {
        self.update_npcs();
        let g = BundleGround(&self.play.bundle);
        let cw = &self.play.collision;
        let w = World { ground: &g, collision: cw, bounds: None };
        let surface = |p: Vec3| match cw.floor_below(p.x, p.z, p.y + 0.5, 1.5) {
            Some((_, ColliderKind::Terrain)) => "terrain".to_string(),
            Some((_, ColliderKind::Mesh)) => "stone".to_string(),
            Some((_, ColliderKind::Box)) => "wood".to_string(),
            Some((_, k)) => k.name().to_string(),
            None => "terrain".to_string(),
        };
        self.sim.step(&w, &surface);
    }

    /// Pose the scene for the current tick: world animation, party actors from their members
    /// (locomotion cue, actions), LOD/forest streaming, and occluder fades.
    pub fn present(&mut self, dt: f32) {
        let t = self.world_t();
        // Restore previous tactical fade overrides before animate/update_lod so recovered shapes
        // return to their un-faded alpha and LOD cross-fades are preserved.
        if !self.prev_faded.is_empty() {
            let shapes = Arc::make_mut(&mut self.play.bundle.world.scene.shapes);
            for (k, orig_a) in self.prev_faded.drain(..) {
                if let Some(sh) = shapes.get_mut(k) {
                    sh.color[3] = orig_a;
                }
            }
        }
        let world = &mut self.play.bundle.world;
        world.animate(t);
        // Action events -> one-shot clips.
        let pending: Vec<(u64, TacticalEvent)> = self.sim.bus.pending().to_vec();
        for (_, e) in &pending {
            if let TacticalEvent::ActionPlayed { actor, anim: Some(anim), .. } = e
                && let Some(&i) = self.actor_index.get(actor)
                && let Some(m) = world.actors[i].motion()
            {
                let clip = self.desc.anims.get(anim).cloned().unwrap_or_else(|| anim.clone());
                if let Err(err) = m.set_action(&clip)
                    && self.reported.insert(clip.clone())
                {
                    self.diagnostics.push(format!("action anim `{clip}`: {err:#}"));
                }
            }
        }
        for m in &self.sim.members {
            let Some(&i) = self.actor_index.get(&m.id) else { continue };
            let actor = &world.actors[i];
            let fwd = actor.motion().map_or(Vec3::Z, |mo| mo.model_forward);
            let mf = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or(Vec3::Z);
            let root = Mat4::from_rotation_translation(Quat::from_euler(EulerRot::YXZ, m.state.yaw, 0.0, 0.0) * Quat::from_rotation_arc(mf, Vec3::Z), m.state.pos);
            let model = actor.place(root);
            if let Some(mo) = actor.motion() {
                let prev = self.prev_yaw.get(&m.id).copied().unwrap_or(m.state.yaw);
                let turn = if dt > 0.0 { wrap(m.state.yaw - prev) / dt } else { 0.0 };
                mo.set_locomotion(m.cue.speed_m_s, turn, dt, actor.scale());
            }
            self.prev_yaw.insert(m.id.clone(), m.state.yaw);
            let shapes = Arc::make_mut(&mut world.scene.shapes);
            if let Some(sh) = shapes.get_mut(actor.shape_index) {
                sh.placement.model = model;
            }
            agf_core::attach::update(shapes, &actor.attachments, t);
            if let Some(soft) = &actor.soft {
                soft.set_actor_transform(model);
            }
        }
        self.last_t = t;
        // Run LOD and scatter/forest tail streaming BEFORE applying occluder fades so rebuilt
        // tree/forest shapes do not overwrite fade alpha. `sim.occluders` stays aligned with
        // load-time `CollisionWorld` owner indices; live tail shapes (`>= scatter_start`) track
        // their own occluders/fades in `tail_occluders` / `tail_fades`.
        let scatter_start = self.play.bundle.world.scatter_start;
        let lod_eye = self.sim.camera.eye;
        let before_lod = Arc::as_ptr(&self.play.bundle.world.scene.shapes);
        self.play.bundle.world.update_lod(lod_eye);
        let after_lod = Arc::as_ptr(&self.play.bundle.world.scene.shapes);
        if !std::ptr::addr_eq(after_lod, before_lod) {
            let new_tail = tail_occluders(&self.play, &self.sim.actor_shapes);
            remap_fades(&self.tail_occluders, &new_tail, &mut self.tail_fades, scatter_start);
            self.tail_occluders = new_tail;
        }
        let mut subjects: Vec<Vec3> = if self.sim.selection.is_empty() {
            self.sim.members.first().map(|m| m.feet()).into_iter().collect()
        } else {
            self.sim.selection.iter().filter_map(|id| self.sim.member(id).map(|m| m.feet())).collect()
        };
        if let Some(id) = self.sim.camera_focus.as_deref()
            && !self.sim.selection.iter().any(|s| s == id)
            && let Some(pos) = self.sim.target_pos(id)
        {
            subjects.push(pos);
        }
        if dt > 0.0 {
            step_fades(self.sim.camera.eye, &subjects, &self.tail_occluders, &self.sim.camera.params, &mut self.tail_fades, dt);
        }
        // Occluder fades: tint alpha drives the dither in the model shader. Static shapes
        // (`< scatter_start`) read from `sim.camera.fades`; live scatter/forest tail shapes
        // (`>= scatter_start`) read from `tail_fades`.
        if !self.sim.camera.fades.is_empty() || !self.tail_fades.is_empty() {
            let shapes = Arc::make_mut(&mut self.play.bundle.world.scene.shapes);
            for &(k, a) in self.sim.camera.fades.iter().filter(|(k, _)| *k < scatter_start).chain(self.tail_fades.iter().filter(|(k, _)| *k >= scatter_start)) {
                if let Some(sh) = shapes.get_mut(k) {
                    self.prev_faded.push((k, sh.color[3]));
                    sh.color[3] = sh.color[3].min(a);
                }
            }
        }
    }

    /// Renderer camera pose of the tactical camera.
    pub fn pose(&self) -> agf_core::camera::Pose {
        let v = self.sim.view();
        crate::play::session::pose_from(v.eye, v.target, v.fov_y_rad, self.play.clip)
    }

    /// Overlay for the renderer: indicator meshes and outline groups.
    pub fn overlay(&self) -> agf_render::TacticalOverlay {
        let cw = &self.play.collision;
        let nav = &self.nav;
        let drape = |p: Vec3| {
            cw.floor_below(p.x, p.z, p.y + 0.6, 1.6)
                .map(|(y, _)| y)
                .or_else(|| nav.sample(p, 0.5).map(|q| q.y))
                .unwrap_or(p.y)
        };
        let meshes = self.sim.overlays(&drape);
        let (sel, hov, hi) = self.sim.outline_targets();
        let p = &self.sim.cfg.palette;
        let outlines = vec![
            agf_render::OutlineGroup { shapes: hi, color: p.outline_highlight, width_px: 2.0, occluded_alpha: 0.0 },
            agf_render::OutlineGroup { shapes: hov, color: p.outline_hover, width_px: 2.0, occluded_alpha: 0.15 },
            agf_render::OutlineGroup { shapes: sel, color: p.outline_selected, width_px: 3.0, occluded_alpha: 0.3 },
        ];
        agf_render::TacticalOverlay { meshes, outlines, occluded_alpha: 0.3 }
    }

    pub fn status(&self) -> Value {
        json!({
            "tick": self.sim.tick,
            "selected": self.sim.selection,
            "members": self.sim.members.iter().map(|m| json!({"id": m.id, "pos": m.feet().to_array(), "speed": m.state.speed(), "order": m.order.is_some()})).collect::<Vec<_>>(),
            "camera": {"eye": self.sim.camera.eye.to_array(), "zoom": self.sim.camera.zoom, "yaw": self.sim.camera.yaw, "attached": self.sim.camera.attached, "focus": self.sim.camera_focus},
            "faded": self.sim.faded,
            "hover": self.sim.hover,
            "cursor": self.sim.cursor_kind,
            "targeting": self.sim.targeting.as_ref().map(|t| json!({"action": t.action.id, "valid": t.valid, "target": t.target})),
        })
    }
}

fn wrap(a: f32) -> f32 {
    (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

/// Remap faded shape indices after `update_lod` rebuilds `scene.shapes[scatter_start..]`: static
/// shapes keep their index, and rebuilt scatter/forest shapes carry over their fade alpha by
/// matching world AABB centres within 0.5 m so fades stay continuous across tile/LOD updates.
fn remap_fades(old_occ: &[Occluder], new_occ: &[Occluder], fades: &mut Vec<(usize, f32)>, scatter_start: usize) {
    if fades.is_empty() {
        return;
    }
    let old_by_shape: BTreeMap<usize, Vec3> = old_occ.iter().map(|o| (o.shape, (o.lo + o.hi) * 0.5)).collect();
    let mut remapped: Vec<(usize, f32)> = Vec::with_capacity(fades.len());
    for &(shape, alpha) in fades.iter() {
        if shape < scatter_start {
            remapped.push((shape, alpha));
        } else if let Some(&c) = old_by_shape.get(&shape)
            && let Some(m) = new_occ
                .iter()
                .filter(|o| o.shape >= scatter_start)
                .filter_map(|o| {
                    let d2 = ((o.lo + o.hi) * 0.5).distance_squared(c);
                    (d2 <= 0.25).then_some((d2, o.shape))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
        {
            remapped.push((m.1, alpha));
        }
    }
    remapped.sort_by_key(|(k, _)| *k);
    remapped.dedup_by(|a, b| {
        if a.0 == b.0 {
            b.1 = b.1.min(a.1);
            true
        } else {
            false
        }
    });
    *fades = remapped;
}

/// Fadeable occluders: placed models (buildings, walls, rocks, trees) inside the collision
/// region (padded by max camera zoom so foliage around the eye fades too) at least 0.6 m tall,
/// except actors. Terrain is never faded (the camera collides with it).
fn occluders(play: &Session, actor_shapes: &[(String, Vec<usize>)]) -> Vec<Occluder> {
    occluders_from(play, actor_shapes, 0)
}

/// Live render occluders in the per-camera tail `scene.shapes[scatter_start..]`.
fn tail_occluders(play: &Session, actor_shapes: &[(String, Vec<usize>)]) -> Vec<Occluder> {
    occluders_from(play, actor_shapes, play.bundle.world.scatter_start)
}

fn occluders_from(play: &Session, actor_shapes: &[(String, Vec<usize>)], start: usize) -> Vec<Occluder> {
    let skip: Vec<usize> = actor_shapes.iter().flat_map(|(_, s)| s.iter().copied()).chain(play.bundle.world.actors.iter().map(|a| a.shape_index)).collect();
    let [rx0, rz0, rx1, rz1] = play.cfg.collision.region;
    let margin = 45.0;
    let (x0, z0, x1, z1) = (rx0 - margin, rz0 - margin, rx1 + margin, rz1 + margin);
    let mut out = Vec::new();
    for (i, s) in play.bundle.world.scene.shapes.iter().enumerate().skip(start) {
        if skip.contains(&i) || s.placement.mesh.is_none() {
            continue;
        }
        let (lo, hi) = world_aabb(s.placement.model, s.min, s.max);
        if !lo.is_finite() || !hi.is_finite() || hi.x < x0 || lo.x > x1 || hi.z < z0 || lo.z > z1 {
            continue;
        }
        let size = hi - lo;
        // Anything that can hide a character's legs (fences, low walls) up to whole buildings.
        if size.y < 0.6 || size.x.max(size.z) > 150.0 {
            continue;
        }
        out.push(Occluder { shape: i, lo, hi });
    }
    out
}

/// Draw one frame of the tactical session (world + tactical overlay, without HUD).
pub fn draw(r: &mut agf_render::Renderer, s: &TacticalSession) -> Result<wgpu::SubmissionIndex> {
    draw_with_ui(r, s, None, None)
}

/// Draw one frame of the tactical session with an optional `egui` HUD pass and render target
/// (shared by both native window and offscreen capture).
pub fn draw_with_ui(
    r: &mut agf_render::Renderer,
    s: &TacticalSession,
    ui: Option<(&crate::egui::Context, crate::egui::FullOutput)>,
    target: Option<&wgpu::TextureView>,
) -> Result<wgpu::SubmissionIndex> {
    let size = r.size;
    let full = [0, 0, size[0], size[1]];
    r.time_seconds = s.world_t();
    crate::scene_gate::apply_world(r, &s.play.bundle.world);
    r.set_depth_of_field(Default::default());
    r.camera = Some(s.pose().camera(agf_core::Mode::Diorama, size));
    r.set_tactical_overlay(Some(s.overlay()));
    r.draw(&s.play.bundle.world.scene, agf_core::Mode::Diorama, full, false, ui, target)
}

/// `agf tactical ...`
pub fn run(args: &[String]) -> Result<Value> {
    match args.first().map(String::as_str) {
        Some("replay") => replay::run(&args[1..]),
        Some("lint") => replay::lint(&args[1..]),
        Some("hud-demo") => hud::run_hud_demo(&args[1..]),
        Some("play") => hud::run_window(&args[1..]),
        _ => anyhow::bail!("usage: agf tactical replay|lint|hud-demo|play [TACTICAL_PLAY] ..."),
    }
}

#[allow(dead_code)]
fn _events(_: &events::EventBus) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_files_parse() {
        let f = default_tactical_file();
        let d: TacticalPlay = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        assert_eq!(d.schema, TACTICAL_PLAY_SCHEMA);
        let base = f.parent().unwrap();
        InputMap::from_json(&std::fs::read(base.join(&d.bindings)).unwrap()).unwrap();
        assert!(d.facts.interaction.party.iter().all(|p| d.party.iter().any(|s| &s.actor == p)));
        let rec: agf_core::tactical::sim::TacticalRecording = serde_json::from_slice(&std::fs::read(base.join("castle-tactical.replay.json")).unwrap()).unwrap();
        rec.validate().unwrap();
        assert!(rec.captures.len() >= 10);
    }

    #[test]
    fn remap_fades_tracks_shifted_scatter_shapes_and_keeps_static() {
        let old = vec![
            Occluder { shape: 10, lo: Vec3::new(0.0, 0.0, 0.0), hi: Vec3::new(2.0, 4.0, 2.0) },
            Occluder { shape: 105, lo: Vec3::new(10.0, 0.0, 10.0), hi: Vec3::new(14.0, 8.0, 14.0) },
            Occluder { shape: 108, lo: Vec3::new(30.0, 0.0, 30.0), hi: Vec3::new(34.0, 8.0, 34.0) },
        ];
        let new = vec![
            Occluder { shape: 10, lo: Vec3::new(0.0, 0.0, 0.0), hi: Vec3::new(2.0, 4.0, 2.0) },
            // Tree 105 shifted to 112 with slight LOD box jitter.
            Occluder { shape: 112, lo: Vec3::new(10.05, 0.0, 9.95), hi: Vec3::new(14.05, 8.1, 14.0) },
        ];
        let mut fades = vec![(10, 0.2), (105, 0.18), (108, 0.3)];
        remap_fades(&old, &new, &mut fades, 100);
        assert_eq!(fades, vec![(10, 0.2), (112, 0.18)]);
    }
}
