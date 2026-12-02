//! The tactical simulation (contract §2–§5, §10): one fixed-tick loop that turns input into
//! camera motion, hover, selection, targeting, intents, commands and party locomotion.
//!
//! **One input path.** The window, a replay file and tests all push [`TacticalInput`] values
//! (raw keys and buttons through the data-driven [`InputMap`], absolute cursor positions, the
//! viewport size, and UI requests from the egui layer); events are stamped with the tick that
//! consumes them, so a recording replays to the same selection, paths, commands and positions.
//!
//! **Interfaces for the UI lane** (documented in the contract §11): [`TacticalSim::ui_state`]
//! (selection, party, hover info, cursor, targeting, turn, walk toggle), [`TacticalSim::actions_of`]
//! and [`TacticalSim::context_actions`] (the action lists), [`UiRequest`] (select, begin or cancel
//! targeting, choose a context action, toggle walk, highlight, end turn, recentre) and the
//! [`EventBus`] (`sim.bus.drain()`).
use super::action_policy::{
    ActionSummary, ContextMenuRequest, DEFAULT_MAX_GROUND_HEIGHT_DELTA_M, TacticalActionPolicy,
    TargetLegalityProbe, TargetPickKind, default_context_actions, default_target_legality,
    validate_context_menu_selection, validate_target_legality,
};
use super::camera::{CameraInput, Occluder, TacticalCamera, TacticalCameraParams};
use super::commands::{CommandTracker, Outcome, TacticalBackend, TacticalInputKind};
use super::data::{ActionAnim, ActionDef, TacticalFacts, TargetKind, TurnMode};
use super::events::{EventBus, TacticalEvent};
use super::indicators::{self as ind, IndicatorPalette, OverlayMesh, OverlayStyle};
use super::nav::hover::{HoverPaths, HoverRequest};
use super::nav::{NavMesh, NavPath, smooth};
use super::party::{LocomotionParams, Member, formation};
use super::pick::{ActorProxy, ObjectProxy, PickHit, PickScene, View};
use crate::play::controller::{Controller, ControllerParams, World};
use crate::play::input::{InputMap, InputMapper, RawInput};
use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const TACTICAL_SCHEMA: &str = "agf-tactical/0.1";
pub const REPLAY_SCHEMA: &str = "agf-tactical-replay/0.1";

/// The tactical block of a play file (`agf-tactical/0.1`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TacticalConfig {
    pub schema: String,
    pub camera: TacticalCameraParams,
    pub locomotion: LocomotionParams,
    pub nav: super::nav::NavParams,
    pub palette: IndicatorPalette,
    /// Reach of melee / interact actions with `range_m` 0 (m).
    pub interact_range_m: f32,
    /// Hover tooltip delay (s).
    pub tooltip_delay_s: f32,
    /// Hover path requests: at most one per this many ticks, and only after the cursor moved
    /// this many pixels.
    pub hover_every_ticks: u64,
    pub hover_move_px: f32,
    /// Holding the move button re-paths to the cursor this often (ticks).
    pub hold_repath_ticks: u64,
    /// Unreachable targets fall back to the nearest reachable point within this radius (m).
    pub fallback_m: f32,
    /// Jump arc apex (m) and the time the leap takes (s).
    pub jump_apex_m: f32,
    pub jump_s: f32,
    pub tick_hz: f32,
}
impl Default for TacticalConfig {
    fn default() -> Self {
        Self {
            schema: TACTICAL_SCHEMA.into(),
            camera: Default::default(),
            locomotion: Default::default(),
            nav: Default::default(),
            palette: Default::default(),
            interact_range_m: 1.6,
            tooltip_delay_s: 0.3,
            hover_every_ticks: 3,
            hover_move_px: 3.0,
            hold_repath_ticks: 30,
            fallback_m: 6.0,
            jump_apex_m: 1.2,
            jump_s: 0.7,
            tick_hz: 120.0,
        }
    }
}

/// A request from the UI layer (hotbar, portraits, context menu, controls card). Recorded like
/// raw input.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "request", rename_all = "snake_case")]
pub enum UiRequest {
    Select { actor: String, add: bool },
    BeginTargeting { action: String },
    CancelTargeting,
    /// A context-menu choice (or a hotbar action on an already known target).
    ChooseAction { action: String, target: Option<String>, point: Option<[f32; 3]> },
    ToggleWalk,
    Highlight { on: bool },
    EndTurn,
    Recenter,
    /// Focus the tactical camera on a named actor (party member, NPC, or interactable object)
    /// without altering party selection.
    FocusCamera { actor: String },
}

/// One input event of the tactical mode.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TacticalInput {
    /// Absolute cursor position (physical pixels, origin top-left).
    Cursor { x: f32, y: f32 },
    Viewport { width: f32, height: f32 },
    Raw { event: RawInput },
    Ui { request: UiRequest },
    /// Scripted aim: move the cursor to the pixel where a world point (or an actor's or
    /// object's centre) is seen through the current view. The click itself still goes through
    /// the pixel -> ray pick, as a player's would.
    Aim {
        #[serde(default)]
        point: Option<[f32; 3]>,
        #[serde(default)]
        target: Option<String>,
        /// A ground point `[x, z]` (height from the terrain).
        #[serde(default)]
        ground: Option<[f32; 2]>,
    },
}

/// A recorded tactical session (`agf-tactical-replay/0.1`): events by tick, plus named capture
/// points for review sheets.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TacticalRecording {
    pub schema: String,
    pub tick_hz: f32,
    pub viewport: [f32; 2],
    pub events: Vec<(u64, TacticalInput)>,
    #[serde(default)]
    pub tail_ticks: u64,
    /// `(tick, label)`: capture a frame after this tick.
    #[serde(default)]
    pub captures: Vec<(u64, String)>,
}
impl TacticalRecording {
    pub fn length_ticks(&self) -> u64 {
        self.events.last().map_or(0, |e| e.0).max(self.captures.last().map_or(0, |c| c.0)) + self.tail_ticks
    }
    pub fn at(&self, tick: u64) -> impl Iterator<Item = &TacticalInput> {
        let a = self.events.partition_point(|e| e.0 < tick);
        let b = self.events.partition_point(|e| e.0 <= tick);
        self.events[a..b].iter().map(|e| &e.1)
    }
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(self.schema == REPLAY_SCHEMA, "replay schema `{}` (expected {REPLAY_SCHEMA})", self.schema);
        anyhow::ensure!(self.events.windows(2).all(|w| w[0].0 <= w[1].0), "events must be in tick order");
        anyhow::ensure!(self.captures.windows(2).all(|w| w[0].0 <= w[1].0), "captures must be in tick order");
        Ok(())
    }
}

/// Cursor the UI should show (the UI lane draws it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorKind {
    #[default]
    Default,
    Select,
    MoveRun,
    MoveWalk,
    Talk,
    Attack,
    Interact,
    Examine,
    NotAllowed,
    Target,
    TargetInvalid,
}

/// What is under the cursor.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct HoverInfo {
    /// Actor or object id (None: ground or nothing).
    pub target: Option<String>,
    /// `actor`, `party`, `object`, `ground`, `blocked`, `none`.
    pub kind: String,
    pub name: Option<String>,
    pub facts: Vec<String>,
    pub verbs: Vec<String>,
    pub point: Option<[f32; 3]>,
    /// Hovered for at least the tooltip delay.
    pub tooltip: bool,
    pub since_tick: u64,
}

/// Targeting mode (§5): an action chosen, waiting for a target.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Targeting {
    pub actor: String,
    pub action: ActionDef,
    pub valid: bool,
    pub target: Option<String>,
    pub point: Option<[f32; 3]>,
    pub reason: Option<String>,
}

/// Movement preview for the hovered ground point.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Preview {
    pub path: Option<NavPath>,
    /// Metres of the path inside the movement budget (turn-based).
    pub reachable_m: Option<f32>,
    pub run: bool,
    pub compute_us: u64,
}

/// What the UI reads each frame.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct TacticalUiState {
    pub tick: u64,
    pub party: Vec<PartyEntry>,
    pub selected: Vec<String>,
    pub hover: Option<HoverInfo>,
    pub cursor: CursorKind,
    pub targeting: Option<Targeting>,
    pub walk: bool,
    pub highlight_all: bool,
    pub turn_mode: TurnMode,
    pub active_actor: Option<String>,
    pub movement_budget_m: Option<f32>,
    pub round: u32,
    pub preview_length_m: Option<f32>,
    pub camera_focus: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct PartyEntry {
    pub id: String,
    pub name: String,
    pub selected: bool,
    pub moving: bool,
    pub status: Vec<(String, f32)>,
    pub hotkey: usize,
}

/// One cancellable intent: approach-then-act (§10.1) or a jump.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Intent {
    pub actor: String,
    pub action: ActionDef,
    pub target: Option<String>,
    pub point: Option<[f32; 3]>,
    /// `approach`, `waiting` (sent, awaiting acceptance), `done`.
    pub phase: String,
    pub command_id: Option<String>,
    planned: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Leap {
    actor: String,
    from: Vec3,
    to: Vec3,
    t0: u64,
    ticks: u64,
    apex: f32,
}

pub struct TacticalSim {
    pub cfg: TacticalConfig,
    pub controller: Controller,
    pub mapper: InputMapper,
    pub camera: TacticalCamera,
    /// Named actor (or object) the camera is explicitly focused on (`None` follows selection).
    pub camera_focus: Option<String>,
    pub members: Vec<Member>,
    pub selection: Vec<String>,
    pub hover: Option<HoverInfo>,
    pub cursor_kind: CursorKind,
    pub cursor: Option<Vec2>,
    pub viewport: Vec2,
    pub targeting: Option<Targeting>,
    pub intents: Vec<Intent>,
    pub walk: bool,
    pub highlight_all: bool,
    ui_highlight: bool,
    pub tick: u64,
    carry_s: f32,
    pending: Vec<TacticalInput>,
    pub recording: Option<TacticalRecording>,
    pub bus: EventBus,
    pub tracker: CommandTracker,
    pub backend: Box<dyn TacticalBackend>,
    pub nav: Arc<NavMesh>,
    hover_paths: HoverPaths,
    pub preview: Preview,
    last_request: Option<(Vec2, Vec3, u64)>,
    serial: u64,
    /// Non-party actors (NPCs, creatures) for picking, set by the client each tick.
    pub npcs: Vec<ActorProxy>,
    pub objects: Vec<ObjectProxy>,
    pub occluders: Vec<Occluder>,
    pub faded: Vec<usize>,
    leaps: Vec<Leap>,
    hold_from: Option<u64>,
    last_hold_point: Option<Vec3>,
    /// Pick results of the last tick (tests and reports).
    pub last_pick: Option<PickHit>,
    /// Latency of each move order: ticks from click to first movement.
    pub latencies: Vec<u64>,
    /// Shape-index map for actors (client fills it; outlines and highlight).
    pub actor_shapes: Vec<(String, Vec<usize>)>,
    /// Optional read-only policy overriding action-menu composition and target-legality rules.
    action_policy: Option<Box<dyn TacticalActionPolicy>>,
}

fn dist_xz(a: Vec3, b: Vec3) -> f32 {
    Vec2::new(a.x - b.x, a.z - b.z).length()
}

impl TacticalSim {
    /// `spawns`: party members (id, feet, yaw). `map`: the tactical bindings.
    pub fn new(cfg: TacticalConfig, controller: ControllerParams, map: InputMap, backend: Box<dyn TacticalBackend>, nav: Arc<NavMesh>, spawns: &[(String, Vec3, f32)], threaded_hover: bool) -> Self {
        let mut members: Vec<Member> = spawns.iter().map(|(id, p, y)| Member::new(id, *p, *y)).collect();
        // Party order follows the backend's party list.
        let party = backend.facts().interaction.party.clone();
        members.sort_by_key(|m| party.iter().position(|p| *p == m.id).unwrap_or(usize::MAX));
        let start = members.first().map_or(Vec3::ZERO, |m| m.feet());
        let selection = members.first().map(|m| vec![m.id.clone()]).unwrap_or_default();
        let hover_paths = if threaded_hover { HoverPaths::threaded(Arc::clone(&nav)) } else { HoverPaths::inline(Arc::clone(&nav)) };
        let mut bus = EventBus::default();
        bus.keep_log = true;
        Self {
            camera: TacticalCamera::new(cfg.camera.clone(), start),
            camera_focus: None,
            controller: Controller::new(ControllerParams { tick_hz: cfg.tick_hz, ..controller }),
            mapper: InputMapper::new(map),
            members,
            selection,
            hover: None,
            cursor_kind: CursorKind::Default,
            cursor: None,
            viewport: Vec2::new(1920.0, 1080.0),
            targeting: None,
            intents: Vec::new(),
            walk: false,
            highlight_all: false,
            ui_highlight: false,
            tick: 0,
            carry_s: 0.0,
            pending: Vec::new(),
            recording: None,
            bus,
            tracker: CommandTracker::new("tac"),
            backend,
            nav,
            hover_paths,
            preview: Preview::default(),
            last_request: None,
            serial: 0,
            npcs: Vec::new(),
            objects: Vec::new(),
            occluders: Vec::new(),
            faded: Vec::new(),
            leaps: Vec::new(),
            hold_from: None,
            last_hold_point: None,
            last_pick: None,
            latencies: Vec::new(),
            actor_shapes: Vec::new(),
            action_policy: None,
            cfg,
        }
    }
    pub fn set_action_policy(&mut self, policy: Box<dyn TacticalActionPolicy>) {
        self.action_policy = Some(policy);
    }
    pub fn clear_action_policy(&mut self) {
        self.action_policy = None;
    }
    pub fn facts(&self) -> &TacticalFacts {
        self.backend.facts()
    }
    pub fn tick_s(&self) -> f32 {
        1.0 / self.cfg.tick_hz
    }
    pub fn member(&self, id: &str) -> Option<&Member> {
        self.members.iter().find(|m| m.id == id)
    }
    fn member_mut(&mut self, id: &str) -> Option<&mut Member> {
        self.members.iter_mut().find(|m| m.id == id)
    }
    pub fn leader(&self) -> Option<&str> {
        self.selection.first().map(String::as_str)
    }
    pub fn push(&mut self, e: TacticalInput) {
        self.pending.push(e);
    }
    pub fn start_recording(&mut self) {
        self.recording = Some(TacticalRecording { schema: REPLAY_SCHEMA.into(), tick_hz: self.cfg.tick_hz, viewport: self.viewport.to_array(), ..Default::default() });
    }
    /// Feed a recording's events for the current tick.
    pub fn feed(&mut self, rec: &TacticalRecording) {
        let due: Vec<TacticalInput> = rec.at(self.tick).cloned().collect();
        self.pending.extend(due);
    }

    /// The view the renderer draws and picking uses.
    pub fn view(&self) -> View {
        View { eye: self.camera.eye, target: self.camera.look_at(), fov_y_rad: self.camera.fov_rad(), viewport: self.viewport, near: 0.1, far: 4000.0 }
    }

    /// Actions of a party member (the hotbar).
    pub fn actions_of(&self, actor: &str) -> Vec<ActionDef> {
        self.facts().actor(actor).map(|a| a.actions.clone()).unwrap_or_default()
    }
    /// Actions the leader can use on a target (the context menu), filtered by its verbs.
    pub fn context_actions(&self, target: &str) -> Vec<ActionDef> {
        let Some(leader) = self.leader() else { return vec![] };
        let inter = self.facts().interactable(target);
        let verbs = inter.map(|i| i.verbs.clone()).unwrap_or_default();
        let hostile = inter.is_some_and(|i| i.hostile);
        let acts = self.actions_of(leader);
        if let Some(policy) = &self.action_policy {
            let req = ContextMenuRequest {
                actor_id: leader.to_string(),
                target_id: target.to_string(),
                target_verbs: verbs.clone(),
                target_hostile: hostile,
                actions: acts.iter().map(ActionSummary::from_def).collect(),
            };
            if let Some(selected) = policy.compose_context_menu(&req)
                && let Some(validated) = validate_context_menu_selection(leader, target, &acts, &selected)
            {
                return validated;
            }
        }
        default_context_actions(&acts, &verbs)
    }

    pub fn ui_state(&self) -> TacticalUiState {
        let f = self.facts();
        TacticalUiState {
            tick: self.tick,
            party: f
                .interaction
                .party
                .iter()
                .enumerate()
                .map(|(i, id)| PartyEntry {
                    id: id.clone(),
                    name: f.name(id).unwrap_or(id).to_string(),
                    selected: self.selection.contains(id),
                    moving: self.member(id).is_some_and(|m| m.is_moving()),
                    status: f.actor(id).map(|a| a.status.clone()).unwrap_or_default(),
                    hotkey: i + 1,
                })
                .collect(),
            selected: self.selection.clone(),
            hover: self.hover.clone(),
            cursor: self.cursor_kind,
            targeting: self.targeting.clone(),
            walk: self.walk,
            highlight_all: self.highlight_all,
            turn_mode: f.turn.mode,
            active_actor: f.turn.active_actor.clone(),
            movement_budget_m: f.turn.movement_budget_m,
            round: f.turn.round,
            preview_length_m: self.preview.path.as_ref().map(|p| p.length_m),
            camera_focus: self.camera_focus.clone(),
        }
    }

    /// Advance real time; returns ticks run.
    pub fn advance(&mut self, dt: f32, w: &World, surface: &dyn Fn(Vec3) -> String) -> u32 {
        let h = self.tick_s();
        self.carry_s += dt.clamp(0.0, 0.25);
        let mut n = 0;
        while self.carry_s >= h {
            self.carry_s -= h;
            self.step(w, surface);
            n += 1;
        }
        n
    }

    /// One fixed tick.
    pub fn step(&mut self, w: &World, surface: &dyn Fn(Vec3) -> String) {
        let h = self.tick_s();
        let tick = self.tick;
        let mut ui = Vec::new();
        let mut cursor_moved = false;
        let mut primary_press = None;
        for e in std::mem::take(&mut self.pending) {
            if let Some(r) = &mut self.recording {
                r.events.push((tick, e.clone()));
            }
            match e {
                TacticalInput::Cursor { x, y } => {
                    self.cursor = Some(Vec2::new(x, y));
                    cursor_moved = true;
                }
                TacticalInput::Viewport { width, height } => self.viewport = Vec2::new(width.max(1.0), height.max(1.0)),
                TacticalInput::Raw { event } => {
                    let was_primary_down = self.mapper.button_down("primary");
                    self.mapper.event(&event);
                    // A native redraw can contain both edges. Keep the press position and
                    // modifiers without converting the final released state into a hold.
                    if matches!(event, RawInput::Focus { focused: false }) {
                        primary_press = None;
                    } else if !was_primary_down && self.mapper.button_down("primary") {
                        primary_press.get_or_insert((self.cursor, self.mapper.button_down("add_select")));
                    }
                }
                TacticalInput::Ui { request } => ui.push(request),
                TacticalInput::Aim { point, target, ground } => {
                    let at = match (point, target, ground) {
                        (Some(p), _, _) => Some(Vec3::from(p)),
                        (None, Some(t), _) => self.aim_point(&t),
                        (None, None, Some([x, z])) => Some(Vec3::new(x, w.ground.height(x, z), z)),
                        _ => None,
                    };
                    if let Some(px) = at.and_then(|p| self.view().project(p)) {
                        self.cursor = Some(px);
                        cursor_moved = true;
                    }
                }
            }
        }
        let f = self.mapper.frame(h);
        // Toggles, hotkeys, and queued UI requests (processed before camera update so Select,
        // Recenter, and named FocusCamera take effect on the exact same tick).
        if f.pressed("toggle_walk") {
            ui.push(UiRequest::ToggleWalk);
        }
        let raw_highlight = f.holds("highlight");
        for k in 1..=9 {
            if f.pressed(&format!("select_{k}"))
                && let Some(id) = self.facts().interaction.party.get(k - 1).cloned()
            {
                ui.push(UiRequest::Select { actor: id, add: f.holds("add_select") });
            }
        }
        if f.pressed("cancel") {
            ui.push(UiRequest::CancelTargeting);
        }
        if f.pressed("end_turn") {
            ui.push(UiRequest::EndTurn);
        }
        if f.pressed("recenter") {
            ui.push(UiRequest::Recenter);
        }
        for r in ui {
            self.ui_request(r, w);
        }
        self.highlight_all = raw_highlight || self.ui_highlight;
        // Camera.
        let follow = self.follow_target();
        let cam_in = CameraInput {
            pan: Vec2::new(axis(&f, "pan_right", "pan_left"), axis(&f, "pan_forward", "pan_back")),
            rotate: axis(&f, "rotate_right", "rotate_left"),
            drag_px: if f.holds("rotate_drag") { f.look[0] / self.mapper.map.mouse.look_deg_per_px.to_radians().max(1e-6) } else { 0.0 },
            wheel_lines: f.zoom,
            cursor: self.cursor,
            viewport: self.viewport,
            recenter: f.pressed("recenter"),
        };
        let g = w.ground;
        let terrain_hit = |a: Vec3, b: Vec3| {
            let n = 32;
            (1..=n).map(|k| k as f32 / n as f32).find(|t| {
                let p = a.lerp(b, *t);
                p.y < g.height(p.x, p.z) + 0.3
            })
        };
        self.camera.update(&cam_in, follow, h, &|x, z| g.height(x, z), &terrain_hit);
        if !self.camera.attached {
            self.camera_focus = None;
        }
        let mut subjects: Vec<Vec3> = self.selection.iter().filter_map(|id| self.member(id).map(|m| m.feet())).collect();
        if let Some(id) = self.camera_focus.as_deref()
            && !self.selection.iter().any(|s| s == id)
            && let Some(pos) = self.target_pos(id)
        {
            subjects.push(pos);
        }
        self.faded = self.camera.update_fades(&subjects, &self.occluders, h);
        // Hover and pick. Resolve the click where it started, not at a later move in the packet.
        let hover_cursor = self.cursor;
        if let Some((Some(at), _)) = primary_press {
            self.cursor = Some(at);
        }
        self.update_hover(w, cursor_moved);
        // Clicks.
        if let Some((_, add)) = primary_press {
            self.primary_click(w, add);
            self.hold_from = Some(tick);
        }
        if self.cursor != hover_cursor {
            self.cursor = hover_cursor;
            self.update_hover(w, true);
        }
        if !f.holds("primary") {
            self.hold_from = None;
            self.last_hold_point = None;
        } else if let Some(t0) = self.hold_from
            && tick > t0
            && (tick - t0).is_multiple_of(self.cfg.hold_repath_ticks.max(1))
            && self.targeting.is_none()
            && let Some(p) = self.last_pick.as_ref().and_then(|p| p.ground())
            && self.last_hold_point.is_none_or(|q| q.distance(p) > 0.5)
        {
            self.last_hold_point = Some(p);
            self.order_move(p, w);
        }
        if f.pressed("secondary") {
            self.secondary_click();
        }
        // Backend results.
        let results = self.tracker.pump(tick, self.backend.as_mut());
        for r in results {
            self.apply_outcome(&r.command_id, &r.outcome, w);
        }
        // Intents (approach-then-act).
        self.update_intents(w);
        // Locomotion.
        let lp = self.cfg.locomotion.clone();
        let ctl = Controller { params: self.controller.params.clone() };
        let leaping: Vec<String> = self.leaps.iter().map(|l| l.actor.clone()).collect();
        let mut events = Vec::new();
        for m in &mut self.members {
            if leaping.contains(&m.id) {
                continue;
            }
            let (rep, kind) = m.tick(&ctl, &lp, w, h, tick, surface);
            if let Some(l) = rep.started {
                events.push(TacticalEvent::MoveStarted { actor: m.id.clone(), latency_ticks: l });
                self.latencies.push(l);
            }
            if let Some(r) = rep.finished {
                events.push(TacticalEvent::MoveFinished { actor: m.id.clone(), reached: r });
            }
            if let Some(p) = rep.footstep {
                events.push(TacticalEvent::Footstep { actor: m.id.clone(), surface: if kind.is_empty() { "terrain".into() } else { kind }, at: p.to_array(), run: m.cue.run });
            }
        }
        for e in events {
            self.bus.emit(tick, e);
        }
        self.update_leaps(w);
        // Hover path results from the worker.
        if let Some(r) = self.hover_paths.take() {
            self.set_preview(r.path, r.compute_us);
        }
        self.tick += 1;
    }

    fn selection_center(&self) -> Option<Vec3> {
        let pts: Vec<Vec3> = self.selection.iter().filter_map(|id| self.member(id).map(|m| m.feet())).collect();
        (!pts.is_empty()).then(|| pts.iter().copied().sum::<Vec3>() / pts.len() as f32)
    }

    /// World position the camera currently follows: the explicitly focused actor when set and
    /// still present in the scene, otherwise the selected party's centroid.
    fn follow_target(&self) -> Option<Vec3> {
        if let Some(id) = self.camera_focus.as_deref()
            && let Some(pos) = self.target_pos(id)
        {
            return Some(pos);
        }
        self.selection_center()
    }

    fn proxies(&self) -> Vec<ActorProxy> {
        let r = self.controller.params.radius_m + 0.08;
        let hgt = self.controller.params.height_m;
        let mut v: Vec<ActorProxy> = self.members.iter().map(|m| ActorProxy { id: m.id.clone(), feet: m.feet(), radius: r, height: hgt }).collect();
        v.extend(self.npcs.iter().cloned());
        v
    }

    /// Pick at a pixel through the shared ray path.
    pub fn pick_at(&self, px: Vec2, w: &World) -> Option<PickHit> {
        let (o, d) = self.view().ray(px);
        let proxies = self.proxies();
        let scene = PickScene { actors: &proxies, objects: &self.objects, collision: w.collision, nav: Some(&self.nav), faded: &self.faded, walkable_normal_y: self.controller.params.slope_limit_deg.to_radians().cos(), max_distance: 600.0 };
        scene.pick(o, d)
    }

    fn update_hover(&mut self, w: &World, cursor_moved: bool) {
        let Some(c) = self.cursor else {
            self.hover = None;
            return;
        };
        let hit = self.pick_at(c, w);
        self.last_pick = hit.clone();
        let tick = self.tick;
        let facts = self.facts().clone();
        let (target, kind, point) = match &hit {
            Some(PickHit::Actor { id, point, .. }) => (Some(id.clone()), if facts.in_party(id) { "party" } else { "actor" }, Some(*point)),
            Some(PickHit::Object { id, point, .. }) => (Some(id.clone()), "object", Some(*point)),
            Some(PickHit::Ground { nav, .. }) => (None, "ground", Some(*nav)),
            Some(PickHit::Blocked { point, .. }) => (None, "blocked", Some(*point)),
            None => (None, "none", None),
        };
        let changed = self.hover.as_ref().map(|h| (&h.target, h.kind.as_str())) != Some((&target, kind));
        if changed {
            self.bus.emit(tick, TacticalEvent::HoverChanged { target: target.clone() });
        }
        let since = if changed { tick } else { self.hover.as_ref().map_or(tick, |h| h.since_tick) };
        let inter = target.as_deref().and_then(|t| facts.interactable(t)).cloned();
        let delay = (self.cfg.tooltip_delay_s * self.cfg.tick_hz) as u64;
        self.hover = Some(HoverInfo {
            name: target.as_deref().and_then(|t| facts.name(t)).map(str::to_string),
            facts: inter.as_ref().map(|i| i.facts.clone()).unwrap_or_default(),
            verbs: inter.as_ref().map(|i| i.verbs.clone()).unwrap_or_default(),
            target: target.clone(),
            kind: kind.into(),
            point,
            tooltip: target.is_some() && tick >= since + delay,
            since_tick: since,
        });
        // Targeting validity follows the cursor.
        if self.targeting.is_some() {
            self.update_targeting(w);
        }
        // Path preview for ground under the cursor (throttled, off the frame thread).
        let ground = hit.as_ref().and_then(|h| h.ground());
        let leader_feet = self.leader().and_then(|l| self.member(l)).map(|m| m.feet());
        match (ground, leader_feet, &self.targeting) {
            (Some(p), Some(from), None) => {
                let due = self.last_request.is_none_or(|(px, q, t)| (cursor_moved && px.distance(c) >= self.cfg.hover_move_px && tick >= t + self.cfg.hover_every_ticks) || q.distance(p) > 2.0 || tick >= t + 60);
                if due {
                    self.serial += 1;
                    self.last_request = Some((c, p, tick));
                    self.hover_paths.request(HoverRequest { serial: self.serial, from, to: p, smooth_radius_m: self.cfg.locomotion.smooth_radius_m, fallback_m: self.cfg.fallback_m });
                    if let Some(r) = self.hover_paths.take() {
                        self.set_preview(r.path, r.compute_us);
                    }
                }
            }
            _ => {
                if ground.is_none() {
                    self.preview = Preview::default();
                    self.last_request = None;
                }
            }
        }
        self.cursor_kind = self.cursor_for(&hit, &facts);
    }

    fn set_preview(&mut self, path: Option<NavPath>, us: u64) {
        let run = path.as_ref().is_some_and(|p| self.wants_run(p.length_m));
        let budget = {
            let t = &self.facts().turn;
            (t.mode == TurnMode::TurnBased).then_some(t.movement_budget_m).flatten()
        };
        self.preview = Preview { reachable_m: path.as_ref().and(budget), path, run, compute_us: us };
    }

    fn wants_run(&self, len: f32) -> bool {
        !self.walk && len > self.cfg.locomotion.run_beyond_m
    }

    fn cursor_for(&self, hit: &Option<PickHit>, facts: &TacticalFacts) -> CursorKind {
        if let Some(t) = &self.targeting {
            return if t.valid { CursorKind::Target } else { CursorKind::TargetInvalid };
        }
        match hit {
            Some(PickHit::Actor { id, .. }) | Some(PickHit::Object { id, .. }) => {
                if facts.in_party(id) {
                    return CursorKind::Select;
                }
                let Some(i) = facts.interactable(id) else { return CursorKind::Default };
                if i.hostile {
                    return CursorKind::Attack;
                }
                match i.verbs.first().map(String::as_str) {
                    Some("talk") => CursorKind::Talk,
                    Some("examine") => CursorKind::Examine,
                    Some("attack") => CursorKind::Attack,
                    Some(_) => CursorKind::Interact,
                    None => CursorKind::Default,
                }
            }
            Some(PickHit::Ground { .. }) => match &self.preview.path {
                Some(p) if p.reached || p.length_m > 0.3 => {
                    if self.wants_run(p.length_m) {
                        CursorKind::MoveRun
                    } else {
                        CursorKind::MoveWalk
                    }
                }
                Some(_) | None if self.leader().is_some() => {
                    // No path yet (worker pending): keep the move cursor unless known blocked.
                    if self.preview.path.is_none() && self.last_request.is_some() { CursorKind::MoveWalk } else { CursorKind::NotAllowed }
                }
                _ => CursorKind::Default,
            },
            Some(PickHit::Blocked { .. }) => CursorKind::NotAllowed,
            None => CursorKind::Default,
        }
    }

    fn ui_request(&mut self, r: UiRequest, w: &World) {
        let tick = self.tick;
        match r {
            UiRequest::Select { actor, add } => {
                if !self.facts().in_party(&actor) {
                    return;
                }
                if add {
                    if let Some(i) = self.selection.iter().position(|s| *s == actor) {
                        if self.selection.len() > 1 {
                            self.selection.remove(i);
                        }
                    } else {
                        self.selection.push(actor);
                    }
                } else {
                    self.selection = vec![actor];
                }
                self.camera_focus = None;
                self.camera.attached = true;
                self.bus.emit(tick, TacticalEvent::SelectionChanged { selected: self.selection.clone() });
                self.bus.emit(tick, TacticalEvent::UiClick { what: "select".into() });
            }
            UiRequest::BeginTargeting { action } => {
                let Some(leader) = self.leader().map(str::to_string) else { return };
                let Some(a) = self.actions_of(&leader).into_iter().find(|a| a.id == action) else { return };
                self.bus.emit(tick, TacticalEvent::UiClick { what: format!("action:{action}") });
                if !a.available() {
                    return;
                }
                if a.target == TargetKind::SelfTarget {
                    self.start_intent(&leader, a, None, None, w);
                    return;
                }
                self.bus.emit(tick, TacticalEvent::TargetingStarted { actor: leader.clone(), action: a.id.clone() });
                self.targeting = Some(Targeting { actor: leader, action: a, valid: false, target: None, point: None, reason: None });
                self.update_targeting(w);
            }
            UiRequest::CancelTargeting => {
                if let Some(t) = self.targeting.take() {
                    self.bus.emit(tick, TacticalEvent::TargetingCancelled { actor: t.actor, action: t.action.id });
                } else if let Some(l) = self.leader().map(str::to_string) {
                    // Esc without targeting cancels the leader's pending intent.
                    let before = self.intents.len();
                    self.intents.retain(|i| i.actor != l || i.phase == "waiting");
                    if self.intents.len() != before {
                        if let Some(m) = self.member_mut(&l) {
                            m.stop();
                        }
                        self.bus.emit(tick, TacticalEvent::IntentCancelled { actor: l, reason: "cancel".into() });
                    }
                }
            }
            UiRequest::ChooseAction { action, target, point } => {
                let Some(leader) = self.leader().map(str::to_string) else { return };
                let Some(a) = self.actions_of(&leader).into_iter().find(|a| a.id == action) else { return };
                self.bus.emit(tick, TacticalEvent::UiClick { what: format!("action:{action}") });
                self.targeting = None;
                self.start_intent(&leader, a, target, point.map(Vec3::from), w);
            }
            UiRequest::ToggleWalk => {
                self.walk = !self.walk;
                self.bus.emit(tick, TacticalEvent::WalkToggled { walk: self.walk });
            }
            UiRequest::Highlight { on } => {
                self.ui_highlight = on;
                self.highlight_all = on;
            }
            UiRequest::EndTurn => {
                self.backend.end_turn(tick);
                let t = self.facts().turn.clone();
                self.bus.emit(tick, TacticalEvent::TurnChanged { active_actor: t.active_actor.clone(), round: t.round });
                if let Some(a) = t.active_actor {
                    self.selection = vec![a];
                    self.camera_focus = None;
                }
            }
            UiRequest::Recenter => {
                self.camera_focus = None;
                self.camera.attached = true;
            }
            UiRequest::FocusCamera { actor } => {
                if self.target_pos(&actor).is_none() {
                    return;
                }
                self.camera_focus = Some(actor.clone());
                self.camera.attached = true;
                self.bus.emit(tick, TacticalEvent::CameraFocused { actor });
            }
        }
    }

    fn update_targeting(&mut self, w: &World) {
        let Some(t) = self.targeting.as_ref() else { return };
        let actor_id = t.actor.clone();
        let action = t.action.clone();
        let facts = self.backend.facts();
        let hit = self.last_pick.clone();
        let feet = self.members.iter().find(|m| m.id == actor_id).map(|m| m.feet());

        let pick_kind = match &hit {
            Some(PickHit::Actor { .. }) => TargetPickKind::Actor,
            Some(PickHit::Object { .. }) => TargetPickKind::Object,
            Some(PickHit::Ground { .. }) => TargetPickKind::Ground,
            Some(PickHit::Blocked { .. }) => TargetPickKind::Blocked,
            None => TargetPickKind::None,
        };
        let hit_target_id = hit.as_ref().and_then(|h| h.target_id()).map(str::to_string);
        let inter = hit_target_id.as_deref().and_then(|id| facts.interactable(id));
        let target_verbs = inter.map(|i| i.verbs.clone()).unwrap_or_default();
        let target_hostile = inter.is_some_and(|i| i.hostile);

        let mut target = None;
        let mut point = None;
        let mut distance_xz_m = None;
        let mut height_delta_m = None;
        let mut arc_clear_flag = None;

        match action.target {
            TargetKind::Single => {
                if let Some(id) = hit_target_id.as_deref()
                    && id != actor_id
                {
                    target = Some(id.to_string());
                }
                point = hit.as_ref().and_then(|h| match h {
                    PickHit::Actor { point, .. } | PickHit::Object { point, .. } => Some(*point),
                    _ => None,
                });
                if let (Some(p), Some(feet)) = (point.map(Vec3::from), feet) {
                    distance_xz_m = Some(dist_xz(p, feet));
                    height_delta_m = Some((p.y - feet.y).abs());
                }
            }
            TargetKind::GroundPoint => {
                if let (Some(p), Some(feet)) = (hit.as_ref().and_then(|h| h.ground()), feet) {
                    point = Some(p.to_array());
                    distance_xz_m = Some(dist_xz(p, feet));
                    height_delta_m = Some((p.y - feet.y).abs());
                    arc_clear_flag = Some(arc_clear(w, feet, p, self.cfg.jump_apex_m));
                }
            }
            TargetKind::Cone | TargetKind::Circle => {
                if let Some(p) = hit.as_ref().and_then(|h| match h {
                    PickHit::Ground { nav, .. } => Some(Vec3::from(*nav)),
                    PickHit::Actor { point, .. } | PickHit::Object { point, .. } => Some(Vec3::from(*point)),
                    _ => None,
                }) {
                    point = Some(p.to_array());
                    if let Some(feet) = feet {
                        distance_xz_m = Some(dist_xz(p, feet));
                        height_delta_m = Some((p.y - feet.y).abs());
                    }
                }
            }
            TargetKind::SelfTarget => {}
        }

        let probe = TargetLegalityProbe {
            actor_id,
            action: ActionSummary::from_def(&action),
            interact_range_m: self.cfg.interact_range_m,
            max_height_delta_m: DEFAULT_MAX_GROUND_HEIGHT_DELTA_M,
            pick_kind,
            target_id: hit_target_id,
            target_verbs,
            target_hostile,
            has_point: point.is_some(),
            distance_xz_m,
            height_delta_m,
            arc_clear: arc_clear_flag,
        };

        let verdict = self
            .action_policy
            .as_deref()
            .and_then(|policy| policy.check_target_legality(&probe))
            .and_then(|v| validate_target_legality(&probe, v))
            .unwrap_or_else(|| default_target_legality(&probe));

        if let Some(t) = self.targeting.as_mut() {
            t.target = target;
            t.point = point;
            t.valid = verdict.valid;
            t.reason = verdict.reason;
        }
    }

    fn primary_click(&mut self, w: &World, add: bool) {
        let tick = self.tick;
        let hit = self.last_pick.clone();
        if let Some(t) = self.targeting.clone() {
            if t.valid {
                self.targeting = None;
                self.bus.emit(tick, TacticalEvent::UiClick { what: "confirm_target".into() });
                self.start_intent(&t.actor, t.action, t.target, t.point.map(Vec3::from), w);
            }
            return;
        }
        match hit {
            Some(PickHit::Actor { id, .. }) if self.facts().in_party(&id) => {
                self.ui_request(UiRequest::Select { actor: id, add }, w);
            }
            Some(PickHit::Actor { id, .. }) | Some(PickHit::Object { id, .. }) => {
                // Default verb: the first one the leader has an action for.
                let Some(leader) = self.leader().map(str::to_string) else { return };
                let verbs = self.facts().interactable(&id).map(|i| i.verbs.clone()).unwrap_or_default();
                let acts = self.actions_of(&leader);
                let pick = verbs.iter().find_map(|v| acts.iter().find(|a| a.answers(std::slice::from_ref(v))).cloned());
                self.bus.emit(tick, TacticalEvent::UiClick { what: format!("target:{id}") });
                match pick {
                    Some(a) => self.start_intent(&leader, a, Some(id), None, w),
                    None => {
                        // Nothing to do with it: walk next to it.
                        let p = self.target_pos(&id);
                        if let Some(p) = p {
                            self.order_move(p, w);
                        }
                    }
                }
            }
            Some(PickHit::Ground { nav, .. }) => {
                self.bus.emit(tick, TacticalEvent::UiClick { what: "move".into() });
                self.order_move(Vec3::from(nav), w);
            }
            _ => {}
        }
    }

    fn secondary_click(&mut self) {
        let tick = self.tick;
        if let Some(t) = self.targeting.take() {
            self.bus.emit(tick, TacticalEvent::TargetingCancelled { actor: t.actor, action: t.action.id });
            return;
        }
        let Some(id) = self.last_pick.as_ref().and_then(|h| h.target_id()).map(str::to_string) else { return };
        let Some(leader) = self.leader().map(str::to_string) else { return };
        let actions: Vec<String> = self.context_actions(&id).into_iter().map(|a| a.id).collect();
        let screen = self.cursor.unwrap_or_default().to_array();
        self.bus.emit(tick, TacticalEvent::ContextMenu { actor: leader, target: id, actions, screen });
    }

    /// Order the selection to `dest`: the leader to the point, the others to formation slots.
    pub fn order_move(&mut self, dest: Vec3, _w: &World) {
        let tick = self.tick;
        let facts = self.facts().clone();
        let turn_based = facts.turn.mode == TurnMode::TurnBased;
        let movers: Vec<String> = self.selection.iter().filter(|id| !turn_based || facts.turn.active_actor.as_deref() == Some(id.as_str())).cloned().collect();
        if movers.is_empty() {
            return;
        }
        // Clear intents of the movers (a move cancels approach-then-act).
        let cancelled: Vec<String> = self.intents.iter().filter(|i| movers.contains(&i.actor) && i.phase == "approach").map(|i| i.actor.clone()).collect();
        self.intents.retain(|i| !(movers.contains(&i.actor) && i.phase == "approach"));
        for a in cancelled {
            self.bus.emit(tick, TacticalEvent::IntentCancelled { actor: a, reason: "new order".into() });
        }
        let leader_feet = self.member(&movers[0]).map(|m| m.feet()).unwrap_or(dest);
        let dir = Vec2::new(dest.x - leader_feet.x, dest.z - leader_feet.z);
        let slots = formation(&self.nav, dest, dir, movers.len(), &self.cfg.locomotion);
        let mut first_cmd = None;
        let mut run_any = false;
        for (id, slot) in movers.iter().zip(slots) {
            let Some(from) = self.member(id).map(|m| m.feet()) else { continue };
            let Ok(path) = self.nav.find_path(from, slot, self.cfg.fallback_m) else { continue };
            let path = smooth(&self.nav, &path, self.cfg.locomotion.smooth_radius_m);
            let run = self.wants_run(path.length_m);
            run_any |= run;
            let gait = if run { "run" } else { "walk" };
            let cid = self.tracker.issue(id, TacticalInputKind::Move { path: path.points.iter().map(|p| p.to_array()).collect(), gait: gait.into() }, tick, self.backend.as_mut());
            first_cmd.get_or_insert(cid.clone());
            // Real time: predict at once. Turn-based: wait for acceptance.
            if let Some(m) = self.member_mut(id) {
                m.command(path, run, tick, turn_based, Some(cid));
            }
        }
        self.bus.emit(tick, TacticalEvent::MoveOrdered { actors: movers, to: dest.to_array(), run: run_any, command_id: first_cmd });
    }

    /// Visual centre of an actor or object (for scripted aims).
    fn aim_point(&self, id: &str) -> Option<Vec3> {
        if let Some(o) = self.objects.iter().find(|o| o.id == id) {
            return Some((o.lo + o.hi) * 0.5);
        }
        let h = self.npcs.iter().find(|a| a.id == id).map_or(self.controller.params.height_m, |a| a.height);
        self.target_pos(id).map(|p| p + Vec3::Y * h * 0.5)
    }

    pub fn target_pos(&self, id: &str) -> Option<Vec3> {
        if let Some(m) = self.member(id) {
            return Some(m.feet());
        }
        if let Some(a) = self.npcs.iter().find(|a| a.id == id) {
            return Some(a.feet);
        }
        self.objects.iter().find(|o| o.id == id).map(|o| Vec3::new((o.lo.x + o.hi.x) * 0.5, o.lo.y, (o.lo.z + o.hi.z) * 0.5))
    }

    /// Horizontal distance from `feet` to a target's surface (capsule or box).
    fn reach_distance(&self, feet: Vec3, target: Option<&str>, point: Option<Vec3>) -> Option<(f32, Vec3)> {
        if let Some(id) = target {
            if let Some(a) = self.members.iter().map(|m| (m.id.as_str(), m.feet(), self.controller.params.radius_m)).chain(self.npcs.iter().map(|a| (a.id.as_str(), a.feet, a.radius))).find(|x| x.0 == id) {
                return Some(((dist_xz(feet, a.1) - a.2).max(0.0), a.1));
            }
            if let Some(o) = self.objects.iter().find(|o| o.id == id) {
                let c = Vec3::new(feet.x.clamp(o.lo.x, o.hi.x), feet.y.clamp(o.lo.y, o.hi.y), feet.z.clamp(o.lo.z, o.hi.z));
                return Some((dist_xz(feet, c), c));
            }
            return None;
        }
        point.map(|p| (dist_xz(feet, p), p))
    }

    fn start_intent(&mut self, actor: &str, action: ActionDef, target: Option<String>, point: Option<Vec3>, w: &World) {
        let tick = self.tick;
        // Gait actions (`effect_hook: gait:walk|gait:run`) are local presentation choices.
        if let Some(g) = action.effect_hook.as_deref().and_then(|h| h.strip_prefix("gait:")) {
            self.walk = g == "walk";
            self.bus.emit(tick, TacticalEvent::WalkToggled { walk: self.walk });
            return;
        }
        // A new intent replaces the actor's previous one.
        self.intents.retain(|i| i.actor != actor || i.phase == "waiting");
        let label = target.clone().unwrap_or_else(|| point.map_or("self".into(), |p| format!("{:.1},{:.1}", p.x, p.z)));
        self.bus.emit(tick, TacticalEvent::ApproachStarted { actor: actor.into(), action: action.id.clone(), target: label });
        self.intents.push(Intent { actor: actor.into(), action, target, point: point.map(|p| p.to_array()), phase: "approach".into(), command_id: None, planned: false });
        self.update_intents(w);
    }

    fn update_intents(&mut self, w: &World) {
        let tick = self.tick;
        let mut k = 0;
        while k < self.intents.len() {
            let it = self.intents[k].clone();
            if it.phase != "approach" {
                k += 1;
                continue;
            }
            let Some(feet) = self.member(&it.actor).map(|m| m.feet()) else {
                self.intents.remove(k);
                continue;
            };
            let range = if it.action.range_m > 0.0 { it.action.range_m } else { self.cfg.interact_range_m };
            let point = it.point.map(Vec3::from);
            let ground_point = it.action.target == TargetKind::GroundPoint;
            let self_target = it.action.target == TargetKind::SelfTarget;
            let reach = if self_target { Some((0.0, feet)) } else { self.reach_distance(feet, it.target.as_deref(), point) };
            let Some((d, tpos)) = reach else {
                self.intents.remove(k);
                self.bus.emit(tick, TacticalEvent::IntentCancelled { actor: it.actor, reason: "target gone".into() });
                continue;
            };
            let los = self_target || line_of_sight(w, feet, tpos);
            if (d <= range && los) || ground_point {
                if ground_point && d > range + 0.05 {
                    self.intents.remove(k);
                    self.bus.emit(tick, TacticalEvent::IntentCancelled { actor: it.actor, reason: "out of range".into() });
                    continue;
                }
                // In range: stop, face, act.
                if let Some(m) = self.member_mut(&it.actor) {
                    m.stop();
                    let to = Vec2::new(tpos.x - feet.x, tpos.z - feet.z);
                    if to.length() > 0.05 {
                        m.state.yaw = to.x.atan2(to.y);
                    }
                }
                let cid = self.tracker.issue(&it.actor, TacticalInputKind::Action { action_id: it.action.id.clone(), target: it.target.clone(), point: it.point }, tick, self.backend.as_mut());
                self.bus.emit(tick, TacticalEvent::ActionSent { actor: it.actor.clone(), action: it.action.id.clone(), target: it.target.clone(), point: it.point, command_id: cid.clone() });
                let turn_based = self.facts().turn.mode == TurnMode::TurnBased;
                if turn_based {
                    self.intents[k].phase = "waiting".into();
                    self.intents[k].command_id = Some(cid);
                    k += 1;
                } else {
                    // Real time: play at once (prediction); a rejection is reported when it lands.
                    self.play_action(&it.actor, &it.action, point);
                    self.intents[k].phase = "waiting".into();
                    self.intents[k].command_id = Some(cid);
                    self.intents[k].planned = true;
                    k += 1;
                }
                continue;
            }
            // Out of range: path toward the target (once), then keep checking each tick.
            let moving = self.member(&it.actor).is_some_and(|m| m.order.is_some());
            if !it.planned || !moving {
                if it.planned && !moving {
                    self.intents.remove(k);
                    self.bus.emit(tick, TacticalEvent::IntentCancelled { actor: it.actor, reason: "cannot reach".into() });
                    continue;
                }
                match self.nav.find_path(feet, tpos, self.cfg.fallback_m.max(range + 1.0)) {
                    Ok(p) => {
                        let p = smooth(&self.nav, &p, self.cfg.locomotion.smooth_radius_m);
                        let run = self.wants_run(p.length_m);
                        let cid = self.tracker.issue(&it.actor, TacticalInputKind::Move { path: p.points.iter().map(|q| q.to_array()).collect(), gait: if run { "run".into() } else { "walk".into() } }, tick, self.backend.as_mut());
                        let tb = self.facts().turn.mode == TurnMode::TurnBased;
                        if let Some(m) = self.member_mut(&it.actor) {
                            m.command(p, run, tick, tb, Some(cid));
                        }
                        self.intents[k].planned = true;
                    }
                    Err(_) => {
                        self.intents.remove(k);
                        self.bus.emit(tick, TacticalEvent::IntentCancelled { actor: it.actor, reason: "no path".into() });
                        continue;
                    }
                }
            }
            k += 1;
        }
    }

    fn play_action(&mut self, actor: &str, a: &ActionDef, point: Option<Vec3>) {
        let tick = self.tick;
        let anim = a.anim.as_ref().map(|x| match x {
            ActionAnim::Clip(c) => c.clone(),
            ActionAnim::Event { motion_event } => format!("event:{motion_event}"),
        });
        self.bus.emit(tick, TacticalEvent::ActionPlayed { actor: actor.into(), action: a.id.clone(), anim, sound: a.sound.clone(), effect_hook: a.effect_hook.clone() });
        let from = self.member(actor).map(|m| m.feet());
        if a.target == TargetKind::GroundPoint
            && let Some(p) = point
            && let Some(from) = from
        {
            let ticks = (self.cfg.jump_s * self.cfg.tick_hz).round().max(1.0) as u64;
            self.leaps.push(Leap { actor: actor.into(), from, to: p, t0: tick, ticks, apex: self.cfg.jump_apex_m });
        }
    }

    fn update_leaps(&mut self, w: &World) {
        let tick = self.tick;
        let mut done = Vec::new();
        for (i, l) in self.leaps.iter().enumerate() {
            let u = ((tick - l.t0) as f32 / l.ticks as f32).min(1.0);
            let p = l.from.lerp(l.to, u) + Vec3::Y * (4.0 * l.apex * u * (1.0 - u));
            if let Some(m) = self.members.iter_mut().find(|m| m.id == l.actor) {
                m.state.pos = p;
                m.state.vel = Vec2::ZERO;
                let d = Vec2::new(l.to.x - l.from.x, l.to.z - l.from.z);
                if d.length() > 0.05 {
                    m.state.yaw = d.x.atan2(d.y);
                }
                if u >= 1.0 {
                    // Land on the floor under the target.
                    if let Some((y, _)) = w.collision.floor_below(l.to.x, l.to.z, l.to.y + 1.0, 3.0) {
                        m.state.pos.y = y;
                    }
                    m.state.grounded = true;
                    m.state.vy = 0.0;
                    done.push(i);
                }
            }
        }
        for i in done.into_iter().rev() {
            let l = self.leaps.remove(i);
            self.bus.emit(tick, TacticalEvent::MoveFinished { actor: l.actor, reached: true });
        }
    }

    fn apply_outcome(&mut self, id: &str, o: &Outcome, w: &World) {
        let tick = self.tick;
        let (status, msg) = match o {
            Outcome::Accepted => ("accepted", None),
            Outcome::Clipped { reason, .. } => ("clipped", Some(reason.clone())),
            Outcome::Rejected { code, message } => ("rejected", Some(format!("{code}: {message}"))),
        };
        self.bus.emit(tick, TacticalEvent::CommandResult { command_id: id.into(), status: status.into(), message: msg });
        // A move?
        if let Some(m) = self.members.iter_mut().find(|m| m.order.as_ref().and_then(|o| o.command_id.as_deref()) == Some(id)) {
            let actor = m.id.clone();
            match o {
                Outcome::Accepted => {
                    if let Some(ord) = m.order.as_mut() {
                        ord.awaiting = false;
                    }
                }
                Outcome::Clipped { path, .. } => {
                    let granted: Vec<Vec3> = path.iter().map(|p| Vec3::from(*p)).collect();
                    let end = granted.last().copied().unwrap_or(m.feet());
                    let (predicted_end, run, awaiting) = {
                        let ord = m.order.as_ref().unwrap();
                        (ord.path.end().unwrap_or(end), ord.run, ord.awaiting)
                    };
                    let err = predicted_end.distance(end);
                    // Re-plan from where the body is now to the granted end.
                    let new_path = if awaiting { NavPath::from_points(granted, false) } else { NavPath::from_points(vec![m.feet(), end], false) };
                    let issued = m.order.as_ref().unwrap().issued_tick;
                    m.order = None;
                    m.command(new_path, run, issued, false, Some(id.into()));
                    self.bus.emit(tick, TacticalEvent::Reconciled { actor, error_m: err });
                }
                Outcome::Rejected { .. } => {
                    let moved = m.order.as_ref().and_then(|o| o.path.points.first().copied()).map_or(0.0, |s| s.distance(m.feet()));
                    m.stop();
                    self.bus.emit(tick, TacticalEvent::Reconciled { actor, error_m: moved });
                }
            }
            return;
        }
        // An action?
        if let Some(k) = self.intents.iter().position(|i| i.command_id.as_deref() == Some(id)) {
            let it = self.intents.remove(k);
            match o {
                Outcome::Rejected { .. } => {
                    self.bus.emit(tick, TacticalEvent::IntentCancelled { actor: it.actor, reason: "rejected".into() });
                }
                _ => {
                    if !it.planned || self.facts().turn.mode == TurnMode::TurnBased {
                        self.play_action(&it.actor, &it.action, it.point.map(Vec3::from));
                    }
                }
            }
        }
        // Authoritative positions (when the backend reports them).
        for m in &mut self.members {
            if let Some(p) = self.backend.position(&m.id)
                && m.order.is_none()
                && p.distance(m.state.pos) > 1.5
            {
                let err = p.distance(m.state.pos);
                m.state.pos = p;
                self.bus.emit(tick, TacticalEvent::Reconciled { actor: m.id.clone(), error_m: err });
            }
        }
        let _ = w;
    }

    /// Ground indicators for this frame: selection rings, the hover path (split at the
    /// movement budget), the destination marker, the targeting range ring and area template,
    /// the jump arc. `drape` gives the surface height near a point.
    pub fn overlays(&self, drape: &dyn Fn(Vec3) -> f32) -> Vec<OverlayMesh> {
        let p = &self.cfg.palette;
        let r = self.controller.params.radius_m + 0.18;
        let mut out = Vec::new();
        for id in &self.selection {
            if let Some(m) = self.member(id) {
                out.push(ind::ring(&format!("ring:{id}"), m.feet(), r, p.ring_width_m * 1.6, p.selected_ring, drape, p.lift_m));
            }
        }
        if let Some(h) = &self.hover
            && let Some(t) = &h.target
            && !self.selection.contains(t)
            && let Some(pos) = self.target_pos(t)
        {
            let rr = self.npcs.iter().find(|a| &a.id == t).map_or(r, |a| a.radius + 0.18);
            out.push(ind::ring(&format!("hover:{t}"), pos, rr, p.ring_width_m, p.hover_ring, drape, p.lift_m));
        }
        // Active orders: the path still to walk, thin.
        for m in &self.members {
            if let Some(o) = &m.order {
                let (s, _) = o.path.project(m.feet());
                let rest = o.path.truncated(o.path.length_m);
                let pts: Vec<Vec3> = std::iter::once(m.feet()).chain(rest.points.iter().copied().filter(|q| o.path.project(*q).0 > s + 0.05)).collect();
                if pts.len() >= 2 {
                    let c = if o.run { p.path_run } else { p.path_walk };
                    out.push(ind::ribbon(&format!("order:{}", m.id), &pts, p.path_width_m * 0.6, [c[0], c[1], c[2], c[3] * 0.55], OverlayStyle::Ribbon, drape, p.lift_m, s));
                }
                if let Some(e) = o.path.end() {
                    out.push(ind::ring(&format!("dest:{}", m.id), e, 0.28, p.ring_width_m, p.marker, drape, p.lift_m));
                }
            }
        }
        if let Some(t) = &self.targeting {
            let feet = self.member(&t.actor).map(|m| m.feet());
            let range = if t.action.range_m > 0.0 { t.action.range_m } else { self.cfg.interact_range_m };
            if let Some(f) = feet {
                out.push(ind::ring("range", f, range, p.ring_width_m, p.range, drape, p.lift_m));
            }
            let col = if t.valid { p.area_valid } else { p.area_invalid };
            match (t.action.target, t.point.map(Vec3::from), feet) {
                (TargetKind::Circle, Some(q), _) => {
                    let rad = t.action.area.map_or(2.0, |a| a.radius_m.max(0.2));
                    out.push(ind::disc("area", q, rad, col, drape, p.lift_m));
                }
                (TargetKind::Cone, Some(q), Some(f)) => {
                    let a = t.action.area.unwrap_or_default();
                    let dir = Vec2::new(q.x - f.x, q.z - f.z);
                    out.push(ind::sector("area", f, dir, a.angle_deg.max(10.0), a.length_m.max(1.0), col, drape, p.lift_m));
                }
                (TargetKind::GroundPoint, Some(q), Some(f)) => {
                    let c = if t.valid { p.arc_valid } else { p.arc_invalid };
                    let (m, _) = ind::jump_arc("arc", f + Vec3::Y * 0.1, q + Vec3::Y * 0.05, self.cfg.jump_apex_m, 0.12, c);
                    out.push(m);
                    out.push(ind::ring("arc:land", q, 0.35, p.ring_width_m, c, drape, p.lift_m));
                }
                (TargetKind::Single, Some(q), _) => {
                    out.push(ind::ring("target", Vec3::new(q[0], q[1], q[2]), 0.6, p.ring_width_m * 1.4, col, drape, p.lift_m));
                }
                _ => {}
            }
        } else if let Some(path) = &self.preview.path
            && self.hover.as_ref().is_some_and(|h| h.kind == "ground")
        {
            let c = if self.preview.run { p.path_run } else { p.path_walk };
            match self.preview.reachable_m {
                Some(b) if b < path.length_m => {
                    let inside = path.truncated(b);
                    out.push(ind::ribbon("path", &inside.points, p.path_width_m, c, OverlayStyle::Ribbon, drape, p.lift_m, 0.0));
                    let mut rest = vec![*inside.points.last().unwrap()];
                    let mut s = 0.0;
                    for w in path.points.windows(2) {
                        let l = w[0].distance(w[1]);
                        if s + l > b {
                            rest.push(w[1]);
                        }
                        s += l;
                    }
                    out.push(ind::ribbon("path:beyond", &rest, p.path_width_m, p.path_beyond, OverlayStyle::Dashed, drape, p.lift_m, b));
                }
                _ => out.push(ind::ribbon("path", &path.points, p.path_width_m, if path.reached { c } else { p.path_blocked }, OverlayStyle::Ribbon, drape, p.lift_m, 0.0)),
            }
            if let Some(e) = path.end() {
                out.push(ind::ring("path:end", e, 0.3, p.ring_width_m * 1.3, if path.reached { p.marker } else { p.path_blocked }, drape, p.lift_m));
            }
        }
        out.retain(|m| !m.is_empty());
        out
    }

    /// Shapes to outline this frame: (selected, hovered, highlighted).
    pub fn outline_targets(&self) -> (Vec<usize>, Vec<usize>, Vec<usize>) {
        let shapes = |id: &str| self.actor_shapes.iter().find(|(a, _)| a == id).map(|(_, s)| s.clone()).unwrap_or_default();
        let sel: Vec<usize> = self.selection.iter().flat_map(|id| shapes(id)).collect();
        let hov: Vec<usize> = self.hover.as_ref().and_then(|h| h.target.as_deref()).filter(|t| !self.selection.iter().any(|s| s == t)).map(shapes).unwrap_or_default();
        let hi: Vec<usize> = if self.highlight_all {
            let f = self.facts();
            self.actor_shapes.iter().filter(|(a, _)| f.interactable(a).is_some() && !self.selection.contains(a)).flat_map(|(_, s)| s.clone()).collect()
        } else {
            Vec::new()
        };
        (sel, hov, hi)
    }
}

fn axis(f: &crate::play::input::InputFrame, pos: &str, neg: &str) -> f32 {
    (f.holds(pos) as i32 - f.holds(neg) as i32) as f32
}

/// Chest-to-chest line of sight against solid colliders (with a little give at the target).
pub fn line_of_sight(w: &World, from: Vec3, to: Vec3) -> bool {
    let a = from + Vec3::Y * 1.3;
    let b = to + Vec3::Y * 1.0;
    let d = b - a;
    let len = d.length();
    if len < 0.3 {
        return true;
    }
    match w.collision.raycast(a, b, 0.05) {
        Some(t) => t * len >= len - 0.8,
        None => true,
    }
}

/// The jump arc does not pass through solid geometry.
pub fn arc_clear(w: &World, a: Vec3, b: Vec3, apex: f32) -> bool {
    let n = 12;
    let at = |u: f32| a.lerp(b, u) + Vec3::Y * (0.9 + 4.0 * apex * u * (1.0 - u));
    (0..n).all(|k| {
        let (p, q) = (at(k as f32 / n as f32), at((k + 1) as f32 / n as f32));
        w.collision.raycast(p, q, 0.2).is_none()
    })
}
