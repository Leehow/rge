//! Concrete adapter binding `TacticalUi` directly to NAV's published `agf_core::tactical`
//! interfaces (`TacticalSim::ui_state`, `actions_of`, `context_actions`, `TacticalInput::Ui`,
//! and `EventBus`), without modifying any NAV-owned files.
use super::{
    bridge::{
        ActionArea, ActionCost, ActionTargetKind, ContextActionItem, DefaultVerb, FactEntry,
        GroundHoverInfo, HoveredTargetInfo, InteractableInView, NarrativeEntry, PartyMemberInfo,
        PortraitImage, StatusBarSpec, TacticalActionSpec, TacticalNavBridge, TacticalNavSnapshot,
        TargetingState, TurnHudState, TurnMode, UiSoundEvent,
    },
    i18n::{Locale, StringTable},
};
use crate::egui::Pos2;
use agf_core::play::controller::World;
use agf_core::tactical::{
    data::{ActionDef, TargetKind, TurnMode as NavTurnMode},
    events::TacticalEvent,
    free_text::{FreeTextSink, FreeTextSubmission},
    pick::PickHit,
    sim::{CursorKind as NavCursor, TacticalInput, TacticalSim, UiRequest},
};
use glam::{Vec2, Vec3};
use std::collections::BTreeMap;

/// Live adapter between `TacticalUi` and `agf_core::tactical::sim::TacticalSim`.
pub struct TacticalSimBridge<'a> {
    pub sim: &'a mut TacticalSim,
    snapshot: TacticalNavSnapshot,
    portraits: BTreeMap<String, PortraitImage>,
    scale: f32,
    pick_world: Option<&'a World<'a>>,
    free_text_sink: Option<&'a mut (dyn FreeTextSink + 'static)>,
    free_text_seq: Option<&'a mut u64>,
    local_free_text_seq: u64,
    /// Verbatim free-text messages not yet delivered to an outbound [`FreeTextSink`]
    /// (buffered when no sink is attached or when sink delivery returns an error).
    pub pending_free_text: Vec<String>,
    /// Structured undelivered submissions with stable `submission_id` values for retry reuse.
    pub undelivered_free_text: Vec<FreeTextSubmission>,
    /// Delivery status of the most recent free-text submission in this bridge frame (`None` if
    /// no submission occurred during this frame).
    pub free_text_delivery_status: Option<Result<(), String>>,
    /// Sound hook events emitted by UI widgets (also mirrored onto `sim.bus` as `UiClick`).
    pub ui_sounds: Vec<UiSoundEvent>,
}

impl<'a> TacticalSimBridge<'a> {
    pub fn new(sim: &'a mut TacticalSim, strings: &StringTable, locale: Locale) -> Self {
        Self::new_scaled(sim, strings, locale, 1.0)
    }

    pub fn new_scaled(
        sim: &'a mut TacticalSim,
        strings: &StringTable,
        locale: Locale,
        scale: f32,
    ) -> Self {
        let scale = scale.max(0.5);
        let snapshot = project_snapshot_scaled(sim, strings, locale, scale, &[]);
        Self {
            sim,
            snapshot,
            portraits: BTreeMap::new(),
            scale,
            pick_world: None,
            free_text_sink: None,
            free_text_seq: None,
            local_free_text_seq: 0,
            pending_free_text: Vec::new(),
            undelivered_free_text: Vec::new(),
            free_text_delivery_status: None,
            ui_sounds: Vec::new(),
        }
    }

    pub fn new_with_state(
        sim: &'a mut TacticalSim,
        strings: &StringTable,
        locale: Locale,
        scale: f32,
        existing_log: &[NarrativeEntry],
        portraits: BTreeMap<String, PortraitImage>,
    ) -> Self {
        let scale = scale.max(0.5);
        let snapshot = project_snapshot_scaled(sim, strings, locale, scale, existing_log);
        Self {
            sim,
            snapshot,
            portraits,
            scale,
            pick_world: None,
            free_text_sink: None,
            free_text_seq: None,
            local_free_text_seq: 0,
            pending_free_text: Vec::new(),
            undelivered_free_text: Vec::new(),
            free_text_delivery_status: None,
            ui_sounds: Vec::new(),
        }
    }

    pub(crate) fn with_pick_world(mut self, world: &'a World<'a>) -> Self {
        self.pick_world = Some(world);
        self
    }

    pub fn with_free_text_sink(mut self, sink: &'a mut (dyn FreeTextSink + 'static)) -> Self {
        self.free_text_sink = Some(sink);
        self
    }

    pub(crate) fn with_free_text_seq(mut self, seq: &'a mut u64) -> Self {
        self.free_text_seq = Some(seq);
        self
    }

    fn next_free_text_id(&mut self) -> String {
        let seq = match &mut self.free_text_seq {
            Some(counter) => {
                **counter += 1;
                **counter
            }
            None => {
                self.local_free_text_seq += 1;
                self.local_free_text_seq
            }
        };
        format!("ft-{seq:06}")
    }

    pub fn insert_portrait(&mut self, actor_id: impl Into<String>, img: PortraitImage) {
        self.portraits.insert(actor_id.into(), img);
    }

    pub fn take_remaining_portraits(&mut self) -> BTreeMap<String, PortraitImage> {
        std::mem::take(&mut self.portraits)
    }

    pub fn narrative_log(&self) -> &[NarrativeEntry] {
        &self.snapshot.narrative_log
    }

    /// Refresh the UI snapshot from NAV's `TacticalSim::ui_state()`, `actions_of()`,
    /// and `context_actions()`. Call once per frame before `tactical_frame`.
    pub fn sync_from_sim(&mut self, strings: &StringTable, locale: Locale) {
        self.sync_from_sim_scaled(strings, locale, self.scale);
    }

    /// DPI-aware snapshot refresh: divides physical-pixel projections by `scale` into logical
    /// `egui` coordinates so 1440p / high-DPI highlight labels align with 3D world targets.
    pub fn sync_from_sim_scaled(&mut self, strings: &StringTable, locale: Locale, scale: f32) {
        self.scale = scale.max(0.5);
        let log = self.snapshot.narrative_log.clone();
        self.snapshot = project_snapshot_scaled(self.sim, strings, locale, self.scale, &log);
    }

    pub fn push_narrative(&mut self, message_id: impl Into<String>, text: impl Into<String>, is_draft: bool) {
        self.snapshot.narrative_log.push(NarrativeEntry {
            message_id: message_id.into(),
            text: text.into(),
            is_draft,
        });
    }
}

fn map_target_kind(k: TargetKind) -> ActionTargetKind {
    match k {
        TargetKind::Single => ActionTargetKind::Single,
        TargetKind::SelfTarget => ActionTargetKind::SelfOnly,
        TargetKind::GroundPoint => ActionTargetKind::GroundPoint,
        TargetKind::Cone => ActionTargetKind::Cone,
        TargetKind::Circle => ActionTargetKind::Circle,
    }
}

fn map_action(a: &ActionDef, strings: &StringTable, locale: Locale) -> TacticalActionSpec {
    let area = a.area.and_then(|ar| {
        if ar.radius_m > 0.0 {
            Some(ActionArea::Circle {
                radius_m: ar.radius_m,
            })
        } else if ar.length_m > 0.0 {
            Some(ActionArea::Cone {
                angle_deg: ar.angle_deg,
                length_m: ar.length_m,
            })
        } else {
            None
        }
    });
    let cost_label = if a.cost.label.is_empty() {
        strings.get(locale, "demo.cost.free").to_owned()
    } else {
        strings.resolve_maybe_key(locale, &a.cost.label).to_owned()
    };
    TacticalActionSpec {
        id: a.id.clone(),
        name: strings.resolve_maybe_key(locale, &a.name).to_owned(),
        icon: a
            .icon
            .clone()
            .unwrap_or_else(|| format!("pack:icon/{}", a.id)),
        range_m: a.range_m,
        target: map_target_kind(a.target),
        area,
        cost: ActionCost {
            label: cost_label,
            available: a.cost.available,
            disabled_reason: a
                .cost
                .reason
                .as_deref()
                .map(|r| strings.resolve_maybe_key(locale, r).to_owned()),
        },
        anim: a.anim.as_ref().map(|an| match an {
            agf_core::tactical::data::ActionAnim::Clip(c) => c.clone(),
            agf_core::tactical::data::ActionAnim::Event { motion_event } => motion_event.clone(),
        }),
        sound: a.sound.clone(),
        effect_hook: a.effect_hook.clone(),
    }
}

fn map_verb(cursor: NavCursor, verbs: &[String]) -> DefaultVerb {
    match cursor {
        NavCursor::Attack => DefaultVerb::Attack,
        NavCursor::Talk => DefaultVerb::Talk,
        NavCursor::Interact => DefaultVerb::Interact,
        NavCursor::Examine => DefaultVerb::Examine,
        NavCursor::NotAllowed => DefaultVerb::Blocked,
        NavCursor::MoveRun | NavCursor::MoveWalk => DefaultVerb::Move,
        _ => match verbs.first().map(String::as_str) {
            Some("attack") => DefaultVerb::Attack,
            Some("talk") => DefaultVerb::Talk,
            Some("interact" | "open") => DefaultVerb::Interact,
            Some("examine") => DefaultVerb::Examine,
            _ => DefaultVerb::Move,
        },
    }
}

pub fn project_snapshot_scaled(
    sim: &TacticalSim,
    strings: &StringTable,
    locale: Locale,
    scale: f32,
    existing_log: &[NarrativeEntry],
) -> TacticalNavSnapshot {
    let inv_scale = 1.0 / scale.max(0.5);
    let st = sim.ui_state();
    let leader_pos = sim
        .leader()
        .and_then(|id| sim.member(id))
        .map(|m| m.feet());

    let party: Vec<PartyMemberInfo> = st
        .party
        .iter()
        .map(|p| {
            let status_bars = p
                .status
                .iter()
                .enumerate()
                .map(|(idx, (lbl, frac))| {
                    let color_rgba = if idx == 0 {
                        [198, 66, 66, 255]
                    } else {
                        [68, 158, 204, 255]
                    };
                    StatusBarSpec {
                        id: format!("stat_{idx}"),
                        label: strings.resolve_maybe_key(locale, lbl).to_owned(),
                        current: (frac.clamp(0.0, 1.0) * 100.0).round(),
                        max: 100.0,
                        color_rgba,
                    }
                })
                .collect();
            PartyMemberInfo {
                actor_id: p.id.clone(),
                name: strings.resolve_maybe_key(locale, &p.name).to_owned(),
                subtitle: None,
                prefab_id: format!("actor.{}", p.id),
                portrait_key: format!("portrait:{}", p.id),
                status_bars,
                is_active_turn: st.active_actor.as_deref() == Some(p.id.as_str()),
            }
        })
        .collect();

    let actions: Vec<TacticalActionSpec> = sim
        .leader()
        .map(|leader| {
            sim.actions_of(leader)
                .iter()
                .map(|a| map_action(a, strings, locale))
                .collect()
        })
        .unwrap_or_default();

    let hovered_target = st.hover.as_ref().and_then(|h| {
        let tid = h.target.as_ref()?;
        let valid_actions: Vec<ContextActionItem> = sim
            .context_actions(tid)
            .iter()
            .map(|a| {
                let verb = match a.verbs.first().map(String::as_str).unwrap_or(a.id.as_str()) {
                    "attack" | "swing" => DefaultVerb::Attack,
                    "talk" => DefaultVerb::Talk,
                    "examine" => DefaultVerb::Examine,
                    _ => DefaultVerb::Interact,
                };
                ContextActionItem {
                    id: a.id.clone(),
                    label: strings.resolve_maybe_key(locale, &a.name).to_owned(),
                    icon: a
                        .icon
                        .clone()
                        .unwrap_or_else(|| format!("pack:icon/{}", a.id)),
                    cost_label: (!a.cost.label.is_empty())
                        .then(|| strings.resolve_maybe_key(locale, &a.cost.label).to_owned()),
                    range_m: (a.range_m > 0.0).then_some(a.range_m),
                    available: a.cost.available,
                    disabled_reason: a
                        .cost
                        .reason
                        .as_deref()
                        .map(|r| strings.resolve_maybe_key(locale, r).to_owned()),
                    verb,
                }
            })
            .collect();
        let distance_m = match (leader_pos, h.point) {
            (Some(a), Some(b)) => Some((Vec3::from(b) - a).length()),
            _ => st.preview_length_m,
        };
        let facts = h
            .facts
            .iter()
            .map(|f| FactEntry {
                label: String::new(),
                value: strings.resolve_maybe_key(locale, f).to_owned(),
            })
            .collect();
        Some(HoveredTargetInfo {
            object_id: tid.clone(),
            name: h
                .name
                .as_deref()
                .map(|n| strings.resolve_maybe_key(locale, n).to_owned())
                .unwrap_or_else(|| tid.clone()),
            subtitle: None,
            facts,
            default_verb: map_verb(st.cursor, &h.verbs),
            valid_actions,
            distance_m,
            reachable: st.cursor != NavCursor::NotAllowed,
        })
    });

    let ground_hover = st.hover.as_ref().and_then(|h| {
        if h.target.is_some() || !matches!(h.kind.as_str(), "ground" | "blocked") {
            return None;
        }
        let wp = h.point?;
        let dist = st.preview_length_m.unwrap_or_else(|| {
            leader_pos
                .map(|a| (Vec3::from(wp) - a).length())
                .unwrap_or(0.0)
        });
        let exceeds_turn_budget = st.movement_budget_m.is_some_and(|b| dist > b);
        Some(GroundHoverInfo {
            world_pos: wp,
            distance_m: dist,
            reachable: h.kind != "blocked" && st.cursor != NavCursor::NotAllowed,
            exceeds_turn_budget,
        })
    });

    let targeting = st.targeting.as_ref().map(|t| {
        let mapped = map_action(&t.action, strings, locale);
        let dist = match (leader_pos, t.point) {
            (Some(a), Some(b)) => Some((Vec3::from(b) - a).length()),
            _ => None,
        };
        TargetingState {
            action_id: mapped.id,
            action_name: mapped.name,
            target_kind: mapped.target,
            range_m: mapped.range_m,
            area: mapped.area,
            cursor_valid: t.valid,
            distance_m: dist,
            invalid_reason: t
                .reason
                .as_deref()
                .map(|r| strings.resolve_maybe_key(locale, r).to_owned()),
        }
    });

    // Project interactables (NPCs + objects) to screen space for hold-to-highlight overlay
    let view = sim.view();
    // View::project also returns points beyond the viewport edges. Clip in physical
    // pixels before converting to HUD points so offscreen anchors don't inflate the label count.
    let project_label = |point| {
        view.project(point).filter(|px| {
            (0.0..=view.viewport.x).contains(&px.x) && (0.0..=view.viewport.y).contains(&px.y)
        })
    };
    let facts = sim.facts();
    let mut interactables_in_view = Vec::new();
    for npc in &sim.npcs {
        let top = npc.feet + Vec3::Y * npc.height;
        if let Some(px) = project_label(top) {
            let name = facts
                .name(&npc.id)
                .map(|n| strings.resolve_maybe_key(locale, n).to_owned())
                .unwrap_or_else(|| npc.id.clone());
            let verb_hint = facts
                .interactable(&npc.id)
                .and_then(|i| i.verbs.first())
                .map(|v| strings.resolve_maybe_key(locale, v).to_owned())
                .unwrap_or_default();
            interactables_in_view.push(InteractableInView {
                object_id: npc.id.clone(),
                name,
                verb_hint,
                screen_pos: [px.x * inv_scale, px.y * inv_scale],
            });
        }
    }
    for obj in &sim.objects {
        let top = Vec3::new(
            (obj.lo.x + obj.hi.x) * 0.5,
            obj.hi.y,
            (obj.lo.z + obj.hi.z) * 0.5,
        );
        if let Some(px) = project_label(top) {
            let name = facts
                .name(&obj.id)
                .map(|n| strings.resolve_maybe_key(locale, n).to_owned())
                .unwrap_or_else(|| obj.id.clone());
            let verb_hint = facts
                .interactable(&obj.id)
                .and_then(|i| i.verbs.first())
                .map(|v| strings.resolve_maybe_key(locale, v).to_owned())
                .unwrap_or_default();
            interactables_in_view.push(InteractableInView {
                object_id: obj.id.clone(),
                name,
                verb_hint,
                screen_pos: [px.x * inv_scale, px.y * inv_scale],
            });
        }
    }

    let turn_mode = match st.turn_mode {
        NavTurnMode::Realtime => TurnMode::Realtime,
        NavTurnMode::TurnBased => TurnMode::TurnBased,
    };
    let active_actor_name = st.active_actor.as_deref().map(|id| {
        facts
            .name(id)
            .map(|n| strings.resolve_maybe_key(locale, n).to_owned())
            .unwrap_or_else(|| id.to_owned())
    });
    let movement_budget = st.movement_budget_m.map(|rem| super::bridge::MovementBudget {
        used_m: 0.0,
        max_m: rem,
    });

    TacticalNavSnapshot {
        party,
        selected_actor_ids: st.selected,
        actions,
        hovered_target,
        ground_hover,
        targeting,
        walk_mode: st.walk,
        highlight_interactables: st.highlight_all,
        interactables_in_view,
        turn: TurnHudState {
            mode: turn_mode,
            round: st.round,
            active_actor_id: st.active_actor,
            active_actor_name,
            turn_order: Vec::new(),
            movement_budget,
            can_end_turn: turn_mode == TurnMode::TurnBased,
            waiting_backend: false,
        },
        input_enabled: true,
        status_text: None,
        narrative_log: existing_log.to_vec(),
    }
}

impl TacticalNavBridge for TacticalSimBridge<'_> {
    fn snapshot(&self) -> &TacticalNavSnapshot {
        &self.snapshot
    }

    fn hover_is_current(&self, pos: Pos2) -> bool {
        let Some(world) = self.pick_world else {
            return true;
        };
        let px = Vec2::new(pos.x, pos.y) * self.scale;
        if let Some(target) = &self.snapshot.hovered_target {
            return self
                .sim
                .pick_at(px, world)
                .as_ref()
                .and_then(PickHit::target_id)
                == Some(target.object_id.as_str());
        }
        if let Some(ground) = &self.snapshot.ground_hover
            && ground.reachable
            && self.sim.cursor == Some(px)
        {
            // Recheck the same snapped position against the current collision world.
            return self
                .sim
                .pick_at(px, world)
                .and_then(|hit| hit.ground())
                .is_some_and(|point| point.abs_diff_eq(Vec3::from(ground.world_pos), 0.001));
        }
        false
    }

    fn take_portrait(&mut self, actor_id: &str) -> Option<PortraitImage> {
        self.portraits.remove(actor_id)
    }

    fn select_party_member(&mut self, actor_id: &str, additive_shift: bool) {
        self.sim.push(TacticalInput::Ui {
            request: UiRequest::Select {
                actor: actor_id.to_owned(),
                add: additive_shift,
            },
        });
    }

    fn focus_camera_on(&mut self, actor_id: &str) {
        self.sim.push(TacticalInput::Ui {
            request: UiRequest::FocusCamera {
                actor: actor_id.to_owned(),
            },
        });
    }

    fn set_walk_mode(&mut self, walk: bool) {
        if self.snapshot.walk_mode != walk {
            self.sim.push(TacticalInput::Ui {
                request: UiRequest::ToggleWalk,
            });
            self.snapshot.walk_mode = walk;
        }
    }

    fn enter_targeting(&mut self, action_id: &str) {
        self.sim.push(TacticalInput::Ui {
            request: UiRequest::BeginTargeting {
                action: action_id.to_owned(),
            },
        });
    }

    fn confirm_targeting(&mut self) {
        if let Some(t) = self.sim.targeting.clone() {
            self.sim.push(TacticalInput::Ui {
                request: UiRequest::ChooseAction {
                    action: t.action.id,
                    target: t.target,
                    point: t.point,
                },
            });
        }
    }

    fn cancel_targeting(&mut self) {
        self.sim.push(TacticalInput::Ui {
            request: UiRequest::CancelTargeting,
        });
    }

    fn invoke_context_action(&mut self, target_object_id: &str, action_id: &str) {
        self.sim.push(TacticalInput::Ui {
            request: UiRequest::ChooseAction {
                action: action_id.to_owned(),
                target: Some(target_object_id.to_owned()),
                point: None,
            },
        });
    }

    fn set_highlight_interactables(&mut self, active: bool) {
        if self.snapshot.highlight_interactables != active {
            self.snapshot.highlight_interactables = active;
            self.sim.push(TacticalInput::Ui {
                request: UiRequest::Highlight { on: active },
            });
        }
    }

    fn request_end_turn(&mut self) {
        self.sim.push(TacticalInput::Ui {
            request: UiRequest::EndTurn,
        });
    }

    fn submit_free_text(&mut self, verbatim_text: &str) {
        let submission = FreeTextSubmission {
            submission_id: self.next_free_text_id(),
            tick: self.sim.tick,
            selected_actor_ids: self.sim.selection.clone(),
            text: verbatim_text.to_owned(),
        };
        let is_draft = match &mut self.free_text_sink {
            Some(sink) => match sink.submit(&submission) {
                Ok(()) => {
                    self.free_text_delivery_status = Some(Ok(()));
                    false
                }
                Err(err) => {
                    self.free_text_delivery_status = Some(Err(format!("{err:#}")));
                    self.pending_free_text.push(submission.text.clone());
                    self.undelivered_free_text.push(submission.clone());
                    true
                }
            },
            None => {
                self.pending_free_text.push(submission.text.clone());
                self.undelivered_free_text.push(submission.clone());
                true
            }
        };
        self.snapshot.narrative_log.push(NarrativeEntry {
            message_id: submission.submission_id,
            text: submission.text,
            is_draft,
        });
    }

    fn emit_sound(&mut self, event: UiSoundEvent) {
        let tick = self.sim.tick;
        self.sim.bus.emit(
            tick,
            TacticalEvent::UiClick {
                what: format!("{}:{}", event.event, event.source_id),
            },
        );
        self.ui_sounds.push(event);
    }
}
