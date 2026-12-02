//! Bidirectional bridge between [`rge_script::ScriptHost`] (`HostState`) and
//! [`crate::play::session::Session`] (scene, actors, cameras, input, picking, UI, audio, world).
//!
//! Kept outside `Session` so `Session` stays `Send` for background world loading in `play::app`,
//! and compiled only when the opt-in `script` Cargo feature is enabled.
use super::camera_director::{self, Director};
use super::session::{ScriptAudioEvent, ScriptCameraOverride, Session};
use crate::actors::{ScriptActorOverride, ScriptCameraTrajectory};
use crate::outdoor_world::TimeOfDay;
use agf_core::play::input::InputRecording;
use agf_core::{Mode, Placement, Shape};
use anyhow::{Context, Result, bail};
use glam::{EulerRot, Mat4, Quat, Vec3};
use rge_script::{
    AudioCommand, CameraPose, EntityRecord, EntityTransform, LogLevel, ReloadOutcome, ScriptConfig,
    ScriptHost,
};
use rge_ui::{UiAction, UiPatch};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

/// Live Luau script host bound to a [`Session`].
pub struct ScriptBridge {
    pub host: ScriptHost,
    director: Director,
    modules: Vec<(String, PathBuf)>,
    synced_tick: u64,
    world_actor_ids: BTreeSet<String>,
    script_owned_entities: BTreeSet<String>,
    mirrored_snapshots: BTreeMap<String, (EntityTransform, Option<String>)>,
    prev_positions: BTreeMap<String, (f32, Vec3)>,
    last_anim_applied: BTreeMap<String, String>,
    last_world_revision: u64,
    last_time_of_day: f32,
    last_day_cycle_length_s: f32,
    last_season_phase: Option<f32>,
    last_season_cycle_s: f32,
    last_log_count: usize,
    camera_owned_by_script: bool,
    spawned_mesh_shapes: BTreeMap<String, usize>,
    last_reload_poll: Instant,
    /// Disk hot-reload poll cadence in seconds (live play only).
    pub hot_reload_interval_s: f32,
    /// Human-readable log of hot-reload attempts and outcomes.
    pub reload_events: Vec<String>,
}

impl ScriptBridge {
    /// Construct a sandboxed [`ScriptHost`] seeded from `session`, load all `scripts` (invoking
    /// `on_init`), and sync their initial state back to `session`.
    pub fn new(session: &mut Session, scripts: &[PathBuf], seed: u64) -> Result<Self> {
        let tick_hz = session.sim.controller.params.tick_hz;
        let cfg = ScriptConfig {
            seed,
            tick_hz,
            ..ScriptConfig::default()
        };
        let mut host = ScriptHost::new(cfg.clone())?;

        let initial_tod = session.bundle.world.hour;
        let initial_day_cycle_s = if session.bundle.world.day_cycle.enabled {
            session.bundle.world.day_cycle.day_length_s
        } else {
            0.0
        };
        let initial_season_phase = session
            .bundle
            .world
            .season
            .active
            .then_some(session.bundle.world.season.season_phase);
        let initial_season_cycle_s = session.bundle.world.season_cycle_length_s;
        let initial_world_json = load_initial_world_json(session);
        let t0 = session.world_t();

        let mut world_actor_ids = BTreeSet::new();
        let mut mirrored_snapshots = BTreeMap::new();
        {
            let mut h = host.state_mut();
            h.world_json = initial_world_json;
            h.time_of_day = initial_tod;
            h.day_cycle_length_s = initial_day_cycle_s;
            h.season_phase = initial_season_phase;
            h.season_cycle_length_s = initial_season_cycle_s;

            // Mirror named world cameras (read-only until script calls rge.camera.set/follow).
            for cam in &session.cameras {
                let c = cam.at_time(&session.bundle.world, t0, session.aspect);
                h.cameras.insert(
                    cam.name.to_string(),
                    CameraPose {
                        eye: c.eye.map(f64::from),
                        target: c.target.map(f64::from),
                        fov_deg: Some(f64::from(c.fov_y_rad.to_degrees())),
                        focal_length_mm: None,
                        time_of_day: Some(f64::from(hours_from_time_of_day(c.time))),
                    },
                );
            }

            // Mirror existing world actors so scripts can inspect or take over them by id.
            for (idx, actor) in session.bundle.world.actors.iter().enumerate() {
                let (pos, rot_deg, state) = if Some(idx) == session.hero_actor_index() {
                    (
                        session.sim.state.pos.to_array(),
                        [session.sim.state.yaw.to_degrees(), 0.0, 0.0],
                        Some("idle".to_string()),
                    )
                } else {
                    let pos = actor.position(t0);
                    let state = actor.routine.as_ref().map(|r| r.sample(t0).state);
                    (pos, [0.0; 3], state)
                };
                let tr = EntityTransform {
                    position: pos,
                    rotation_deg: rot_deg,
                    scale: [1.0; 3],
                };
                h.spawn_entity(
                    Some(actor.id.clone()),
                    Some(actor.model_name().to_string()),
                    tr.clone(),
                    state.clone(),
                );
                world_actor_ids.insert(actor.id.clone());
                mirrored_snapshots.insert(actor.id.clone(), (tr, state));
            }
            // Ensure hero id exists in HostState even when the hero GLB is absent from disk.
            let hero_id = &session.cfg.hero.actor;
            if !hero_id.is_empty() && !h.entities.contains_key(hero_id) {
                let tr = EntityTransform {
                    position: session.sim.state.pos.to_array(),
                    rotation_deg: [session.sim.state.yaw.to_degrees(), 0.0, 0.0],
                    scale: [1.0; 3],
                };
                h.spawn_entity(
                    Some(hero_id.clone()),
                    None,
                    tr.clone(),
                    Some("idle".to_string()),
                );
                mirrored_snapshots.insert(hero_id.clone(), (tr, Some("idle".to_string())));
            }
        }

        let mut modules = Vec::with_capacity(scripts.len());
        let mut used_names = BTreeSet::new();
        let mut director_path = None;
        for path in scripts {
            if path.file_stem().and_then(|s| s.to_str()) == Some(camera_director::MODULE) {
                if director_path.replace(path.clone()).is_some() {
                    bail!("only one play camera director file can be supplied");
                }
                continue;
            }
            let base = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("script")
                .to_string();
            let mut name = base.clone();
            let mut suffix = 2usize;
            while !used_names.insert(name.clone()) {
                name = format!("{base}_{suffix}");
                suffix += 1;
            }
            host.load_file(&name, path)
                .with_context(|| format!("load Luau script `{}`", path.display()))?;
            modules.push((name, path.clone()));
        }

        let synced_tick = session.sim.tick;
        let director = Director::new(cfg, director_path, session)?;
        let mut bridge = Self {
            host,
            director,
            modules,
            synced_tick,
            world_actor_ids,
            script_owned_entities: BTreeSet::new(),
            mirrored_snapshots,
            prev_positions: BTreeMap::new(),
            last_anim_applied: BTreeMap::new(),
            last_world_revision: 0,
            last_time_of_day: initial_tod,
            last_day_cycle_length_s: initial_day_cycle_s,
            last_season_phase: initial_season_phase,
            last_season_cycle_s: initial_season_cycle_s,
            last_log_count: 0,
            camera_owned_by_script: false,
            spawned_mesh_shapes: BTreeMap::new(),
            last_reload_poll: Instant::now(),
            hot_reload_interval_s: 0.25,
            reload_events: Vec::new(),
        };
        if let Some(ReloadOutcome::RolledBack { error, .. }) = bridge.director.poll_reload(session)
        {
            session.diagnostics.push(format!(
                "camera director: initial override rejected (using built-in director): {error}"
            ));
        }
        bridge.sync_to_session(session, 0.0);
        Ok(bridge)
    }

    /// Loaded `(module_name, file_path)` pairs.
    pub fn modules(&self) -> &[(String, PathBuf)] {
        &self.modules
    }

    /// Deliver incoming `rge-ui` actions to scripts (`rge.ui.poll_actions()`).
    pub fn push_ui_actions(&self, actions: impl IntoIterator<Item = UiAction>) {
        self.host.push_ui_actions(actions);
    }

    /// Immediately poll all file-backed scripts for changes on disk and hot-reload any modified
    /// modules (atomic rollback on syntax/runtime errors).
    pub fn poll_hot_reload(&mut self, session: &mut Session) -> Vec<ReloadOutcome> {
        let mut outcomes = self.host.poll_hot_reload();
        for outcome in &outcomes {
            self.report_reload(session, outcome);
        }
        if !outcomes.is_empty() {
            self.sync_to_session(session, 0.0);
        }
        if let Some(outcome) = self.director.poll_reload(session) {
            self.report_reload(session, &outcome);
            outcomes.push(outcome);
        }
        outcomes
    }

    fn report_reload(&mut self, session: &mut Session, outcome: &ReloadOutcome) {
        match outcome {
            ReloadOutcome::Reloaded {
                module,
                version,
                called_on_reload,
                elapsed_ms,
            } => {
                let msg = format!(
                    "script hot-reloaded `{module}` -> v{version} (on_reload={called_on_reload}, {elapsed_ms:.1} ms)"
                );
                eprintln!("agf play: {msg}");
                session.diagnostics.push(msg.clone());
                self.reload_events.push(msg);
            }
            ReloadOutcome::RolledBack {
                module,
                version,
                elapsed_ms,
                error,
            } => {
                let msg = format!(
                    "script hot-reload rolled back `{module}` (kept v{version}, {elapsed_ms:.1} ms): {error}"
                );
                eprintln!("agf play: {msg}");
                session.diagnostics.push(msg.clone());
                self.reload_events.push(msg);
            }
            ReloadOutcome::Unchanged => {}
        }
    }

    fn poll_live_reload(&mut self, session: &mut Session) {
        if self.last_reload_poll.elapsed().as_secs_f32() >= self.hot_reload_interval_s {
            self.last_reload_poll = Instant::now();
            self.poll_hot_reload(session);
        }
    }

    /// Advance the real live Session with the Luau director as the sole C/V selector.
    pub fn advance(&self, session: &mut Session, dt: f32) {
        session.advance_with_director(dt, Some(&mut |s| self.director.apply(s)));
    }

    /// Advance the real fixed-tick Session, optionally feeding an input recording.
    pub fn advance_fixed(&self, session: &mut Session, n: u32, rec: Option<&InputRecording>) {
        session.advance_fixed_with_director(n, rec, Some(&mut |s| self.director.apply(s)));
    }

    pub(super) fn advance_bench(&self, session: &mut Session, bench: &mut super::bench::Bench) {
        bench.step_with_director(session, Some(&mut |s| self.director.apply(s)));
    }

    /// Mirror current `Session` input, pointer, pick scene, non-script-owned actors, and world
    /// cameras into `HostState` before stepping Luau callbacks.
    pub fn sync_from_session(&mut self, session: &Session, pointer: [f32; 2], viewport: [u32; 2]) {
        agf_core::perf_span!("script.sync");
        self.host.set_input_frame(session.sim.last.clone());
        self.host.set_pointer(pointer[0], pointer[1]);
        let vw = [viewport[0].max(1), viewport[1].max(1)];
        let cam = session.pose().camera(Mode::Diorama, vw);
        self.host
            .set_pick_scene(cam, session.bundle.world.scene.clone());

        let t = session.world_t();
        let mut h = self.host.state_mut();

        // Update non-script-owned world actors & hero so scripts see current Rust simulation state.
        let hero_id = session.cfg.hero.actor.clone();
        if !hero_id.is_empty() && !self.script_owned_entities.contains(&hero_id) {
            let tr = EntityTransform {
                position: session.sim.state.pos.to_array(),
                rotation_deg: [session.sim.state.yaw.to_degrees(), 0.0, 0.0],
                scale: [1.0; 3],
            };
            let st = if session.sim.state.speed() > 0.1 {
                Some("moving".to_string())
            } else {
                Some("idle".to_string())
            };
            if let Some(ent) = h.entities.get_mut(&hero_id) {
                ent.transform = tr.clone();
                ent.state = st.clone();
            }
            self.mirrored_snapshots.insert(hero_id, (tr, st));
        }
        for (idx, actor) in session.bundle.world.actors.iter().enumerate() {
            if Some(idx) == session.hero_actor_index()
                || self.script_owned_entities.contains(&actor.id)
            {
                continue;
            }
            let tr = EntityTransform {
                position: actor.position(t),
                rotation_deg: [0.0; 3],
                scale: [1.0; 3],
            };
            let st = actor.routine.as_ref().map(|r| r.sample(t).state);
            if let Some(ent) = h.entities.get_mut(&actor.id) {
                ent.transform = tr.clone();
                ent.state = st.clone();
            }
            self.mirrored_snapshots
                .insert(actor.id.clone(), (tr, st));
        }

        // Mirror live world clock updates (e.g. automatic day_cycle progression or play keys).
        if (session.bundle.world.hour - self.last_time_of_day).abs() > 1e-4 {
            h.time_of_day = session.bundle.world.hour;
            self.last_time_of_day = session.bundle.world.hour;
        }
        let world_dc_s = if session.bundle.world.day_cycle.enabled {
            session.bundle.world.day_cycle.day_length_s
        } else {
            0.0
        };
        if (world_dc_s - self.last_day_cycle_length_s).abs() > 1e-4 {
            h.day_cycle_length_s = world_dc_s;
            self.last_day_cycle_length_s = world_dc_s;
        }

        // Refresh named world cameras unless the script currently owns that camera name.
        let active_script_cam = h.active_camera.clone();
        for gcam in &session.cameras {
            if active_script_cam.as_deref() == Some(gcam.name) {
                continue;
            }
            let c = gcam.at_time(&session.bundle.world, t, session.aspect);
            h.cameras.insert(
                gcam.name.to_string(),
                CameraPose {
                    eye: c.eye.map(f64::from),
                    target: c.target.map(f64::from),
                    fov_deg: Some(f64::from(c.fov_y_rad.to_degrees())),
                    focal_length_mm: None,
                    time_of_day: Some(f64::from(hours_from_time_of_day(c.time))),
                },
            );
        }
    }

    /// Advance the script host in exact tick lockstep with `session.sim.tick`, optionally polling
    /// hot reload, and sync all mutations back to `session`.
    pub fn step(
        &mut self,
        session: &mut Session,
        dt_s: f32,
        pointer: [f32; 2],
        viewport: [u32; 2],
        poll_reload: bool,
    ) -> Result<()> {
        if poll_reload {
            self.poll_live_reload(session);
        }
        self.sync_from_session(session, pointer, viewport);
        let delta_ticks = session.sim.tick.saturating_sub(self.synced_tick);
        let tick_s = f64::from(session.tick_s());
        for _ in 0..delta_ticks {
            self.synced_tick += 1;
            let exact_world_t = f64::from((self.synced_tick as f64 * tick_s) as f32);
            let _perf_tick = agf_core::perf::span("script.tick");
            self.host.tick_at(exact_world_t)?;
        }
        self.sync_to_session(session, dt_s);
        Ok(())
    }

    /// Apply every mutation made by scripts in `HostState` back into `session` (actors, hero,
    /// procedural meshes, camera, world fields, UI, audio, logs) and refresh presentation.
    pub fn sync_to_session(&mut self, session: &mut Session, dt_s: f32) {
        agf_core::perf_span!("script.sync");
        let (
            entities_snapshot,
            active_camera,
            active_camera_pose,
            world_rev,
            world_json,
            tod_hours,
            day_cycle_length_s,
            season_phase,
            season_cycle_s,
            ui_data,
            ui_patches,
            ui_toasts,
            ui_actions_out,
            audio_cmds,
            new_logs,
        ) = {
            let mut h = self.host.state_mut();
            let entities: BTreeMap<String, EntityRecord> = h.entities.clone();
            let active_cam = h.active_camera.clone();
            let active_pose = h.active_camera_pose();
            let world_rev = h.world_revision;
            let world_json = if world_rev != self.last_world_revision {
                Some(h.world_json.clone())
            } else {
                None
            };
            let tod_hours = h.time_of_day;
            let day_cycle_length_s = h.day_cycle_length_s;
            let season_phase = h.season_phase;
            let season_cycle_s = h.season_cycle_length_s;
            let ui_data = h.ui_data.clone();
            let ui_patches: Vec<UiPatch> = h.ui_patches.drain(..).collect();
            let ui_toasts: Vec<(String, f32)> = h.ui_toasts.drain(..).collect();
            let ui_actions_out: Vec<UiAction> = h.ui_actions_out.drain(..).collect();
            let audio_cmds: Vec<AudioCommand> = h.audio_commands.drain(..).collect();
            let new_logs: Vec<_> = if h.logs.len() > self.last_log_count {
                let slice = h.logs[self.last_log_count..].to_vec();
                self.last_log_count = h.logs.len();
                slice
            } else {
                Vec::new()
            };
            (
                entities,
                active_cam,
                active_pose,
                world_rev,
                world_json,
                tod_hours,
                day_cycle_length_s,
                season_phase,
                season_cycle_s,
                ui_data,
                ui_patches,
                ui_toasts,
                ui_actions_out,
                audio_cmds,
                new_logs,
            )
        };

        let t_now = session.world_t();
        let hero_idx = session.hero_actor_index();
        let hero_id = session.cfg.hero.actor.clone();

        // 1. Entities -> real world actors / hero / procedural meshes.
        for (id, rec) in &entities_snapshot {
            let mutated = self.script_owned_entities.contains(id)
                || match self.mirrored_snapshots.get(id) {
                    None => true,
                    Some((prev_tr, prev_st)) => {
                        *prev_tr != rec.transform
                            || *prev_st != rec.state
                            || rec.routine_sample.is_some()
                            || rec.move_to.is_some()
                            || rec.anim.is_some()
                            || !rec.attachments.is_empty()
                    }
                };
            if !mutated {
                continue;
            }
            self.script_owned_entities.insert(id.clone());

            if id == &hero_id {
                session.sim.state.pos = Vec3::from(rec.transform.position);
                session.sim.state.yaw = rec.transform.rotation_deg[0].to_radians();
                if let Some(h) = hero_idx
                    && let Some(anim) = &rec.anim
                    && self.last_anim_applied.get(id).map(String::as_str) != Some(anim.clip.as_str())
                {
                    self.last_anim_applied.insert(id.clone(), anim.clip.clone());
                    if let Some(m) = session.bundle.world.actors[h].motion()
                        && let Err(e) = m.set_action(&anim.clip)
                    {
                        session.diagnostics.push(format!(
                            "script play_anim `{id}` clip `{}`: {e:#}",
                            anim.clip
                        ));
                    }
                }
                continue;
            }

            if let Some(actor_idx) = session
                .bundle
                .world
                .actors
                .iter()
                .position(|a| a.id == *id)
            {
                let pos_now = Vec3::from(rec.transform.position);
                let velocity = match self.prev_positions.get(id) {
                    Some(&(t_prev, p_prev)) if (t_now - t_prev) > 1e-5 => {
                        (pos_now - p_prev) / (t_now - t_prev)
                    }
                    _ => Vec3::ZERO,
                };
                self.prev_positions.insert(id.clone(), (t_now, pos_now));

                let camera_trajectory = rec.routine_sample.as_ref().and_then(|sample| {
                    // A callback that stops writing poses must not leave its curve driving the camera.
                    if sample.world_time_s != t_now {
                        return None;
                    }
                    let routine = self.host.state().routines.get(&sample.handle)?.clone();
                    Some(ScriptCameraTrajectory {
                        routine,
                        time_offset_s: sample.routine_time_s - sample.world_time_s,
                        scale: Vec3::from(rec.transform.scale),
                    })
                });
                let actor = &mut session.bundle.world.actors[actor_idx];
                let root = actor.script_root_from_euler(
                    rec.transform.position,
                    rec.transform.rotation_deg,
                    rec.transform.scale,
                );
                let perch_y = (rec.state.as_deref() == Some("perch"))
                    .then_some(rec.transform.position[1]);
                actor.set_script_routine_override(
                    ScriptActorOverride {
                        root,
                        state: rec.state.clone(),
                        perch_y,
                        hidden: false,
                        sample_t: t_now,
                        velocity,
                    },
                    camera_trajectory,
                );
                if let Some(anim) = &rec.anim
                    && self.last_anim_applied.get(id).map(String::as_str)
                        != Some(anim.clip.as_str())
                {
                    self.last_anim_applied.insert(id.clone(), anim.clip.clone());
                    if let Some(m) = actor.motion()
                        && let Err(e) = m.set_action(&anim.clip)
                    {
                        session.diagnostics.push(format!(
                            "script play_anim `{id}` clip `{}`: {e:#}",
                            anim.clip
                        ));
                    }
                }
            } else if let Some(model_handle) = &rec.model {
                // Dynamically spawned procedural mesh entity (from `rge.geom.build_mesh` / `preset_mesh`).
                self.sync_procedural_entity(session, id, model_handle, &rec.transform);
            }
        }

        // Hide world actors explicitly despawned by scripts.
        for id in &self.world_actor_ids {
            if !entities_snapshot.contains_key(id)
                && let Some(actor) = session
                    .bundle
                    .world
                    .actors
                    .iter_mut()
                    .find(|a| a.id == *id)
            {
                actor.set_script_override(Some(ScriptActorOverride {
                    root: Mat4::IDENTITY,
                    state: None,
                    perch_y: None,
                    hidden: true,
                    sample_t: t_now,
                    velocity: Vec3::ZERO,
                }));
            }
        }

        // Hide procedural shapes whose entities were despawned.
        let despawned_procs: Vec<usize> = self
            .spawned_mesh_shapes
            .iter()
            .filter(|(id, _)| !entities_snapshot.contains_key(*id))
            .map(|(_, &idx)| idx)
            .collect();
        if !despawned_procs.is_empty() {
            let shapes = Arc::make_mut(&mut session.bundle.world.scene.shapes);
            for idx in despawned_procs {
                if let Some(sh) = shapes.get_mut(idx) {
                    sh.placement.model = Mat4::from_scale(Vec3::ZERO);
                }
            }
        }

        // 2. Camera override (`rge.camera.set` / `rge.camera.follow`).
        if let (Some(name), Some(pose)) = (active_camera, active_camera_pose) {
            self.camera_owned_by_script = true;
            let fov_y_rad = if let Some(d) = pose.fov_deg {
                (d as f32).to_radians()
            } else if let Some(f) = pose.focal_length_mm {
                2.0 * (12.0_f32 / (f as f32).max(1.0)).atan()
            } else {
                session.cfg.camera.fov_deg.to_radians()
            };
            session.script_camera = Some(ScriptCameraOverride {
                name,
                eye: Vec3::from(pose.eye.map(|v| v as f32)),
                target: Vec3::from(pose.target.map(|v| v as f32)),
                fov_y_rad,
            });
            if let Some(h) = pose.time_of_day {
                let h = h as f32;
                if (session.bundle.world.hour - h.rem_euclid(24.0)).abs() > 1e-4 {
                    session.bundle.world.set_hour(h);
                }
            }
        } else if self.camera_owned_by_script {
            self.camera_owned_by_script = false;
            session.script_camera = None;
        }

        // 3. World time-of-day, continuous 24h cycle & live world JSON fields.
        if (day_cycle_length_s - self.last_day_cycle_length_s).abs() > 1e-4 {
            self.last_day_cycle_length_s = day_cycle_length_s;
            session.bundle.world.set_day_cycle(day_cycle_length_s);
        }
        if (tod_hours - self.last_time_of_day).abs() > 1e-4 {
            self.last_time_of_day = tod_hours;
            session.script_time_of_day_hours = Some(tod_hours);
            session.bundle.world.set_hour(tod_hours);
        }
        if season_phase != self.last_season_phase {
            self.last_season_phase = season_phase;
            if let Some(p) = season_phase {
                session.bundle.world.set_season_phase(p);
            }
        }
        if (season_cycle_s - self.last_season_cycle_s).abs() > 1e-4 {
            self.last_season_cycle_s = season_cycle_s;
            session.bundle.world.season_cycle_length_s = season_cycle_s.max(0.0);
        }
        if let Some(wj) = world_json {
            self.last_world_revision = world_rev;
            session.script_world_revision = world_rev;
            apply_live_world_fields(session, &wj);
        }

        // 4. UI data, patches, toasts, and outgoing actions.
        session.script_ui.data = ui_data;
        for patch in ui_patches {
            match patch {
                UiPatch::SetText { id, text } => {
                    session.script_ui.text_overrides.insert(id, text);
                }
                UiPatch::SetVisible { id, visible } => {
                    session.script_ui.visibility_overrides.insert(id, visible);
                }
                _ => {}
            }
        }
        session.script_ui.toasts.extend(ui_toasts);
        for action in ui_actions_out {
            if let UiAction::Click {
                action: Some(act), ..
            } = &action
            {
                match act.as_str() {
                    "toggle_help" => session.show_help = !session.show_help,
                    "toggle_stats" => session.show_stats = !session.show_stats,
                    "toggle_mute" => session.muted = !session.muted,
                    "quit" => session.quit = true,
                    _ => {}
                }
            }
            session.script_ui.actions_out.push(action);
        }

        // 5. Audio command queue.
        for cmd in audio_cmds {
            let ev = match cmd {
                AudioCommand::Play {
                    handle,
                    clip_id,
                    bus,
                    volume,
                    pitch,
                    looping,
                    position,
                } => ScriptAudioEvent {
                    kind: "play".into(),
                    clip_id: Some(clip_id),
                    handle: Some(handle),
                    bus: Some(bus),
                    volume: Some(volume),
                    pitch: Some(pitch),
                    looping: Some(looping),
                    position,
                },
                AudioCommand::Stop { handle } => ScriptAudioEvent {
                    kind: "stop".into(),
                    clip_id: None,
                    handle: Some(handle),
                    bus: None,
                    volume: None,
                    pitch: None,
                    looping: None,
                    position: None,
                },
                AudioCommand::SetBusVolume { bus, volume } => ScriptAudioEvent {
                    kind: "set_bus_volume".into(),
                    clip_id: None,
                    handle: None,
                    bus: Some(bus),
                    volume: Some(volume),
                    pitch: None,
                    looping: None,
                    position: None,
                },
            };
            session.script_audio.push(ev);
        }

        // 6. Logs.
        for entry in new_logs {
            let lvl = match entry.level {
                LogLevel::Debug => "debug",
                LogLevel::Info => "info",
                LogLevel::Warn => "warn",
                LogLevel::Error => "error",
            };
            session
                .diagnostics
                .push(format!("script [{lvl}] @{}: {}", entry.tick, entry.message));
        }

        // 7. Re-pose scene shapes, hero look-at, attachments, and LOD.
        session.refresh_script_presentation(dt_s);
    }

    fn sync_procedural_entity(
        &mut self,
        session: &mut Session,
        id: &str,
        mesh_handle: &str,
        tr: &EntityTransform,
    ) {
        let model = matrix_from_entity_transform(tr);
        if let Some(&shape_idx) = self.spawned_mesh_shapes.get(id) {
            let shapes = Arc::make_mut(&mut session.bundle.world.scene.shapes);
            if let Some(sh) = shapes.get_mut(shape_idx) {
                sh.placement.model = model;
            }
            return;
        }
        let glb_opt = self
            .host
            .state()
            .meshes
            .get(mesh_handle)
            .map(|m| m.glb_bytes.clone());
        let Some(glb) = glb_opt else {
            return;
        };
        let mesh = match agf_assets::model::load(&glb, Some(0), |uri| {
            bail!("procedural mesh `{mesh_handle}` references external URI `{uri}`")
        }) {
            Ok(m) => Arc::new(m),
            Err(e) => {
                session
                    .diagnostics
                    .push(format!("script spawn `{id}` mesh `{mesh_handle}`: {e:#}"));
                return;
            }
        };
        let [lo, hi] = mesh.bounds;
        let shape = Shape {
            placement: Placement {
                mesh: Some(mesh),
                model,
                ..Default::default()
            },
            min: lo,
            max: hi,
            color: [1.0; 4],
            object: Some(id.to_string()),
            cell: None,
        };
        let world = &mut session.bundle.world;
        let mut shapes = world.scene.shapes.to_vec();
        let insert_at = world.scatter_start.min(shapes.len());
        let tail = shapes.split_off(insert_at);
        let idx = shapes.len();
        shapes.push(shape);
        world.scatter_start = shapes.len();
        shapes.extend(tail);
        world.scene.shapes = Arc::from(shapes);
        self.spawned_mesh_shapes.insert(id.to_string(), idx);
    }

    /// Inspect all loaded module states as a JSON object keyed by module name.
    pub fn modules_summary(&self) -> Value {
        let mut map = serde_json::Map::new();
        for (name, path) in &self.modules {
            let version = self.host.module_version(name).unwrap_or(0);
            let state = self
                .host
                .module_state_json(name)
                .unwrap_or(Value::Null);
            map.insert(
                name.clone(),
                json!({
                    "path": path.file_name().and_then(|s| s.to_str()).unwrap_or(""),
                    "version": version,
                    "state": state,
                }),
            );
        }
        Value::Object(map)
    }
}

fn matrix_from_entity_transform(tr: &EntityTransform) -> Mat4 {
    let [yaw, pitch, bank] = [
        tr.rotation_deg[0].to_radians(),
        tr.rotation_deg[1].to_radians(),
        tr.rotation_deg[2].to_radians(),
    ];
    let q = Quat::from_euler(EulerRot::YXZ, yaw, -pitch, 0.0);
    let roll = Quat::from_axis_angle(q * Vec3::Z, bank);
    Mat4::from_rotation_translation(roll * q, Vec3::from(tr.position))
        * Mat4::from_scale(Vec3::from(tr.scale))
}

fn load_initial_world_json(session: &Session) -> Value {
    if let Ok(bytes) = std::fs::read(&session.world_path)
        && let Ok(v) = serde_json::from_slice::<Value>(&bytes)
    {
        return v;
    }
    json!({ "id": session.bundle.desc.id })
}

fn hours_from_time_of_day(tod: TimeOfDay) -> f32 {
    tod.default_hour()
}

#[allow(dead_code)]
fn time_of_day_from_hours(hours: f32) -> TimeOfDay {
    TimeOfDay::from_hour(hours)
}

fn apply_live_world_fields(session: &mut Session, world_json: &Value) {
    let w = &mut session.bundle.world;
    if let Some(v) = world_json.pointer("/clouds/coverage").and_then(Value::as_f64) {
        w.clouds.coverage = (v as f32).clamp(0.0, 1.0);
    }
    if let Some(v) = world_json
        .pointer("/clouds/density_per_km")
        .and_then(Value::as_f64)
    {
        w.clouds.density = (v as f32).max(0.0) / 1000.0;
    }
    if let Some(v) = world_json.pointer("/clouds/enabled").and_then(Value::as_bool) {
        w.clouds.enabled = v;
    }
    if let Some(arr) = world_json
        .pointer("/clouds/wind_m_s")
        .and_then(Value::as_array)
        && arr.len() >= 2
        && let (Some(wx), Some(wz)) = (arr[0].as_f64(), arr[1].as_f64())
    {
        w.clouds.wind_m_s = [wx as f32, wz as f32];
    }
    if let Some(v) = world_json.pointer("/water/level").and_then(Value::as_f64) {
        let mut next_outdoor = (*w.outdoor).clone();
        next_outdoor.water.level = v as f32;
        w.outdoor = Arc::new(next_outdoor);
    }
    if let Some(sfx_val) = world_json.pointer("/season_fx")
        && let Ok(sfx) = serde_json::from_value::<agf_assets::world::SeasonDesc>(sfx_val.clone())
    {
        w.set_season_state(sfx.resolve(), sfx.cycle_length_s.max(0.0), sfx.particles);
    }
}

/// Canonical pure-CPU frame summary of a [`Session`] (with or without scripts) so JSON-routine
/// runs and Luau-scripted runs can be aligned frame-by-frame and hashed deterministically.
pub fn cpu_frame_summary(session: &Session, script: Option<&ScriptBridge>) -> Value {
    let mut body = session.cpu_summary();
    if let Some(sb) = script {
        if let Some(obj) = body.as_object_mut() {
            obj.remove("digest_sha256");
            obj.insert(
                "script".to_string(),
                json!({
                    "modules": sb.modules_summary(),
                    "rng_draws": sb.host.state().total_rng_draws(),
                    "emitted_events": sb.host.state().emitted_events.len(),
                    "reloads": sb.reload_events,
                }),
            );
        }
        let canonical = serde_json::to_vec(&body).unwrap_or_default();
        let digest = Sha256::digest(&canonical);
        let mut hex = String::with_capacity(64);
        for b in digest {
            use std::fmt::Write;
            let _ = write!(&mut hex, "{b:02x}");
        }
        body["digest_sha256"] = Value::String(hex);
    }
    body
}
