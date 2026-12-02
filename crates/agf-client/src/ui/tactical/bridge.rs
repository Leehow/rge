//! Contract interfaces between TACTICAL-UI (`ag/tactical-ui`) and NAV (`claude/tactical-nav`).
//!
//! All rules, costs, ranges, availability, and turn order come from backend data (`agf/0.1` +
//! `agf-interaction/0.1`). The UI displays them and routes player intent through `TacticalNavBridge`.
use super::i18n::{Locale, StringTable};
use crate::egui::Pos2;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnMode {
    #[default]
    Realtime,
    TurnBased,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionTargetKind {
    #[default]
    Single,
    #[serde(rename = "self")]
    SelfOnly,
    GroundPoint,
    Cone,
    Circle,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ActionArea {
    Circle { radius_m: f32 },
    Cone { angle_deg: f32, length_m: f32 },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionCost {
    pub label: String,
    pub available: bool,
    #[serde(default)]
    pub disabled_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TacticalActionSpec {
    pub id: String,
    pub name: String,
    pub icon: String,
    #[serde(default)]
    pub range_m: f32,
    #[serde(default)]
    pub target: ActionTargetKind,
    #[serde(default)]
    pub area: Option<ActionArea>,
    pub cost: ActionCost,
    #[serde(default)]
    pub anim: Option<String>,
    #[serde(default)]
    pub sound: Option<String>,
    #[serde(default)]
    pub effect_hook: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatusBarSpec {
    pub id: String,
    pub label: String,
    pub current: f32,
    pub max: f32,
    pub color_rgba: [u8; 4],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartyMemberInfo {
    pub actor_id: String,
    pub name: String,
    pub subtitle: Option<String>,
    pub prefab_id: String,
    pub portrait_key: String,
    pub status_bars: Vec<StatusBarSpec>,
    pub is_active_turn: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactEntry {
    pub label: String,
    pub value: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefaultVerb {
    #[default]
    Move,
    Talk,
    Attack,
    Interact,
    Examine,
    Blocked,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContextActionItem {
    pub id: String,
    pub label: String,
    pub icon: String,
    pub cost_label: Option<String>,
    pub range_m: Option<f32>,
    pub available: bool,
    pub disabled_reason: Option<String>,
    pub verb: DefaultVerb,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HoveredTargetInfo {
    pub object_id: String,
    pub name: String,
    pub subtitle: Option<String>,
    pub facts: Vec<FactEntry>,
    pub default_verb: DefaultVerb,
    pub valid_actions: Vec<ContextActionItem>,
    pub distance_m: Option<f32>,
    pub reachable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GroundHoverInfo {
    pub world_pos: [f32; 3],
    pub distance_m: f32,
    pub reachable: bool,
    pub exceeds_turn_budget: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TargetingState {
    pub action_id: String,
    pub action_name: String,
    pub target_kind: ActionTargetKind,
    pub range_m: f32,
    pub area: Option<ActionArea>,
    pub cursor_valid: bool,
    pub distance_m: Option<f32>,
    pub invalid_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InteractableInView {
    pub object_id: String,
    pub name: String,
    pub verb_hint: String,
    pub screen_pos: [f32; 2],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnOrderEntry {
    pub actor_id: String,
    pub name: String,
    pub is_party: bool,
    pub is_active: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MovementBudget {
    pub used_m: f32,
    pub max_m: f32,
}

impl MovementBudget {
    pub fn remaining_m(self) -> f32 {
        (self.max_m - self.used_m).max(0.0)
    }

    pub fn ratio(self) -> f32 {
        if self.max_m <= 0.001 {
            0.0
        } else {
            (self.remaining_m() / self.max_m).clamp(0.0, 1.0)
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TurnHudState {
    pub mode: TurnMode,
    pub round: u32,
    pub active_actor_id: Option<String>,
    pub active_actor_name: Option<String>,
    pub turn_order: Vec<TurnOrderEntry>,
    pub movement_budget: Option<MovementBudget>,
    pub can_end_turn: bool,
    pub waiting_backend: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NarrativeEntry {
    pub message_id: String,
    pub text: String,
    pub is_draft: bool,
}

#[derive(Clone, Debug)]
pub struct PortraitImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Named UI sound hook events emitted to the NAV/audio event bus (A-1 supplies sounds).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiSoundEvent {
    pub event: String,
    pub source_id: String,
    pub detail: Option<String>,
}

impl UiSoundEvent {
    pub const HOVER: &'static str = "ui:hover";
    pub const CLICK: &'static str = "ui:click";
    pub const SELECT: &'static str = "ui:select";
    pub const CONFIRM: &'static str = "ui:confirm";
    pub const CANCEL: &'static str = "ui:cancel";
    pub const MENU_OPEN: &'static str = "ui:menu_open";
    pub const TURN_END: &'static str = "ui:turn_end";
    pub const ERROR: &'static str = "ui:error";

    pub fn new(event: &str, source_id: impl Into<String>) -> Self {
        Self {
            event: event.to_owned(),
            source_id: source_id.into(),
            detail: None,
        }
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}

/// Read-only per-frame projection from NAV + backend view into TACTICAL-UI.
#[derive(Clone, Debug, Default)]
pub struct TacticalNavSnapshot {
    pub party: Vec<PartyMemberInfo>,
    pub selected_actor_ids: Vec<String>,
    pub actions: Vec<TacticalActionSpec>,
    pub hovered_target: Option<HoveredTargetInfo>,
    pub ground_hover: Option<GroundHoverInfo>,
    pub targeting: Option<TargetingState>,
    pub walk_mode: bool,
    pub highlight_interactables: bool,
    pub interactables_in_view: Vec<InteractableInView>,
    pub turn: TurnHudState,
    pub input_enabled: bool,
    pub status_text: Option<String>,
    pub narrative_log: Vec<NarrativeEntry>,
}

impl TacticalNavSnapshot {
    pub fn primary_selected(&self) -> Option<&PartyMemberInfo> {
        let id = self.selected_actor_ids.first()?;
        self.party.iter().find(|p| &p.actor_id == id)
    }

    /// Parse additive `agf-interaction/0.1` §6 fields (`party[]`, `actors[].actions[]`,
    /// `actors[].interactable`, `turn`, `ui.log`, `ui.input_enabled`) from a live `agf/0.1` view.
    pub fn apply_agf_view(&mut self, view: &Value) {
        if view.is_null() {
            return;
        }
        if let Some(enabled) = view.pointer("/ui/input_enabled").and_then(Value::as_bool) {
            self.input_enabled = enabled;
        }
        if let Some(status) = view.pointer("/ui/status_text").and_then(Value::as_str) {
            self.status_text = (!status.is_empty()).then(|| status.to_owned());
        }
        if let Some(log) = view.pointer("/ui/log").and_then(Value::as_array) {
            self.narrative_log = log
                .iter()
                .filter_map(|item| {
                    Some(NarrativeEntry {
                        message_id: item["message_id"].as_str()?.to_owned(),
                        text: item["text"].as_str()?.to_owned(),
                        is_draft: false,
                    })
                })
                .collect();
        }
        if let Some(turn) = view.get("turn").filter(|v| v.is_object()) {
            self.turn.mode = match turn["mode"].as_str() {
                Some("turn_based") => TurnMode::TurnBased,
                _ => TurnMode::Realtime,
            };
            if let Some(r) = turn["round"].as_u64() {
                self.turn.round = r as u32;
            }
            self.turn.active_actor_id = turn["active_actor"].as_str().map(str::to_owned);
            self.turn.active_actor_name = turn["active_actor_name"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| self.turn.active_actor_id.clone());
            if let Some(budget) = turn.get("movement_budget").filter(|v| v.is_object()) {
                let max_m = budget["max_m"].as_f64().unwrap_or(0.0) as f32;
                let used_m = budget["used_m"].as_f64().unwrap_or(0.0) as f32;
                self.turn.movement_budget = Some(MovementBudget { used_m, max_m });
            }
            if let Some(can_end) = turn["can_end_turn"].as_bool() {
                self.turn.can_end_turn = can_end;
            }
        }
        if let Some(party_ids) = view.get("party").and_then(Value::as_array) {
            let entities = view
                .get("entities")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let mut next_party = Vec::new();
            for pid in party_ids.iter().filter_map(Value::as_str) {
                let ent = entities.iter().find(|e| {
                    e["object_id"].as_str() == Some(pid) || e["id"].as_str() == Some(pid)
                });
                let name = ent
                    .and_then(|e| e["label"].as_str())
                    .unwrap_or(pid)
                    .to_owned();
                let prefab_id = ent
                    .and_then(|e| e["prefab"].as_str())
                    .unwrap_or("actor.default")
                    .to_owned();
                let status_bars = ent
                    .and_then(|e| e.get("status_bars"))
                    .and_then(Value::as_array)
                    .map(|bars| {
                        bars.iter()
                            .filter_map(|b| serde_json::from_value::<StatusBarSpec>(b.clone()).ok())
                            .collect()
                    })
                    .unwrap_or_default();
                let is_active_turn = self.turn.active_actor_id.as_deref() == Some(pid);
                next_party.push(PartyMemberInfo {
                    actor_id: pid.to_owned(),
                    name,
                    subtitle: ent.and_then(|e| e["state"].as_str()).map(str::to_owned),
                    prefab_id,
                    portrait_key: format!("portrait:{pid}"),
                    status_bars,
                    is_active_turn,
                });
            }
            if !next_party.is_empty() {
                self.party = next_party;
                if self.selected_actor_ids.is_empty() {
                    self.selected_actor_ids
                        .push(self.party[0].actor_id.clone());
                }
            }
        }
        if let Some(primary) = self.selected_actor_ids.first().cloned()
            && let Some(actors) = view.get("actors").and_then(Value::as_array)
            && let Some(actor) = actors.iter().find(|a| a["id"].as_str() == Some(&primary))
            && let Some(actions) = actor.get("actions").and_then(Value::as_array)
        {
            self.actions = actions
                .iter()
                .filter_map(|a| serde_json::from_value::<TacticalActionSpec>(a.clone()).ok())
                .collect();
        }
    }
}

/// Interface published by NAV (`claude/tactical-nav`) and consumed by TACTICAL-UI.
pub trait TacticalNavBridge {
    fn snapshot(&self) -> &TacticalNavSnapshot;

    /// Whether the last published hover still describes the pick at this logical position.
    /// Authored UI replay stubs have no world picker; live hosts supply one.
    fn hover_is_current(&self, _pos: Pos2) -> bool {
        true
    }

    /// Optional offscreen portrait hook supplied by NAV or the renderer.
    fn take_portrait(&mut self, _actor_id: &str) -> Option<PortraitImage> {
        None
    }

    fn select_party_member(&mut self, actor_id: &str, additive_shift: bool);
    fn focus_camera_on(&mut self, actor_id: &str);
    fn set_walk_mode(&mut self, walk: bool);
    fn enter_targeting(&mut self, action_id: &str);
    fn confirm_targeting(&mut self);
    fn cancel_targeting(&mut self);
    fn invoke_context_action(&mut self, target_object_id: &str, action_id: &str);
    fn set_highlight_interactables(&mut self, active: bool);
    fn request_end_turn(&mut self);
    fn submit_free_text(&mut self, verbatim_text: &str);
    fn emit_sound(&mut self, event: UiSoundEvent);
}

/// Recorded command emitted by UI into the NAV stub (for scripted replay assertions).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecordedNavCall {
    SelectParty { actor_id: String, additive: bool },
    FocusCamera { actor_id: String },
    SetWalkMode(bool),
    EnterTargeting { action_id: String },
    ConfirmTargeting,
    CancelTargeting,
    ContextAction { target_id: String, action_id: String },
    SetHighlightInteractables(bool),
    EndTurn,
    FreeTextVerbatim(String),
}

/// Contract-aligned castle-approach demo stub (`agf-interaction/0.1` §7) used until
/// `claude/tactical-nav` merges its concrete implementation, and for deterministic UI tests.
pub struct DemoNavStub {
    pub state: TacticalNavSnapshot,
    pub calls: Vec<RecordedNavCall>,
    pub sounds: Vec<UiSoundEvent>,
    pub portraits: std::collections::BTreeMap<String, PortraitImage>,
    actions_by_actor: std::collections::BTreeMap<String, Vec<TacticalActionSpec>>,
}

impl DemoNavStub {
    pub fn castle_approach(strings: &StringTable, locale: Locale) -> Self {
        let t = |k: &str| strings.get(locale, k).to_owned();
        let vanguard_actions = vec![
            TacticalActionSpec {
                id: "attack_swing".into(),
                name: t("demo.action.swing"),
                icon: "pack:icon/sword_swing".into(),
                range_m: 2.0,
                target: ActionTargetKind::Single,
                area: None,
                cost: ActionCost {
                    label: t("demo.cost.ap1"),
                    available: true,
                    disabled_reason: None,
                },
                anim: Some("attack_swing".into()),
                sound: Some("sfx:sword_swing".into()),
                effect_hook: Some("slash_arc".into()),
            },
            TacticalActionSpec {
                id: "jump".into(),
                name: t("demo.action.jump"),
                icon: "pack:icon/jump".into(),
                range_m: 6.0,
                target: ActionTargetKind::GroundPoint,
                area: None,
                cost: ActionCost {
                    label: t("demo.cost.bonus1"),
                    available: true,
                    disabled_reason: None,
                },
                anim: Some("jump_arc".into()),
                sound: Some("sfx:jump".into()),
                effect_hook: Some("jump_arc_preview".into()),
            },
            TacticalActionSpec {
                id: "sweep_cone".into(),
                name: t("demo.action.sweep"),
                icon: "pack:icon/arc_sweep".into(),
                range_m: 4.5,
                target: ActionTargetKind::Cone,
                area: Some(ActionArea::Cone {
                    angle_deg: 60.0,
                    length_m: 4.5,
                }),
                cost: ActionCost {
                    label: t("demo.cost.ap1"),
                    available: true,
                    disabled_reason: None,
                },
                anim: Some("attack_sweep".into()),
                sound: Some("sfx:sword_swing".into()),
                effect_hook: Some("cone_template".into()),
            },
            TacticalActionSpec {
                id: "frost_circle".into(),
                name: t("demo.action.frost"),
                icon: "pack:icon/frost_ring".into(),
                range_m: 12.0,
                target: ActionTargetKind::Circle,
                area: Some(ActionArea::Circle { radius_m: 3.0 }),
                cost: ActionCost {
                    label: t("demo.cost.focus4"),
                    available: false,
                    disabled_reason: Some(t("demo.disabled.focus")),
                },
                anim: Some("cast_ring".into()),
                sound: Some("sfx:spell_cast".into()),
                effect_hook: Some("circle_template".into()),
            },
            TacticalActionSpec {
                id: "interact".into(),
                name: t("demo.action.interact"),
                icon: "pack:icon/interact".into(),
                range_m: 2.5,
                target: ActionTargetKind::Single,
                area: None,
                cost: ActionCost {
                    label: t("demo.cost.free"),
                    available: true,
                    disabled_reason: None,
                },
                anim: Some("interact".into()),
                sound: Some("sfx:interact".into()),
                effect_hook: None,
            },
            TacticalActionSpec {
                id: "examine".into(),
                name: t("demo.action.examine"),
                icon: "pack:icon/examine".into(),
                range_m: 24.0,
                target: ActionTargetKind::Single,
                area: None,
                cost: ActionCost {
                    label: t("demo.cost.free"),
                    available: true,
                    disabled_reason: None,
                },
                anim: None,
                sound: None,
                effect_hook: None,
            },
        ];

        let scout_actions = vec![
            vanguard_actions[1].clone(),
            vanguard_actions[0].clone(),
            vanguard_actions[4].clone(),
            vanguard_actions[5].clone(),
        ];
        let mut scholar_frost = vanguard_actions[3].clone();
        scholar_frost.cost.available = true;
        scholar_frost.cost.disabled_reason = None;
        let scholar_actions = vec![
            scholar_frost,
            vanguard_actions[2].clone(),
            vanguard_actions[4].clone(),
            vanguard_actions[5].clone(),
        ];

        let mut actions_by_actor = std::collections::BTreeMap::new();
        actions_by_actor.insert("hero_vanguard".to_owned(), vanguard_actions.clone());
        actions_by_actor.insert("hero_scout".to_owned(), scout_actions);
        actions_by_actor.insert("hero_scholar".to_owned(), scholar_actions);

        let party = vec![
            PartyMemberInfo {
                actor_id: "hero_vanguard".into(),
                name: t("demo.actor.vanguard"),
                subtitle: None,
                prefab_id: "actor.vanguard".into(),
                portrait_key: "portrait:hero_vanguard".into(),
                status_bars: vec![
                    StatusBarSpec {
                        id: "hp".into(),
                        label: t("demo.stat.hp"),
                        current: 38.0,
                        max: 42.0,
                        color_rgba: [198, 66, 66, 255],
                    },
                    StatusBarSpec {
                        id: "stamina".into(),
                        label: t("demo.stat.stamina"),
                        current: 16.0,
                        max: 20.0,
                        color_rgba: [74, 178, 128, 255],
                    },
                ],
                is_active_turn: true,
            },
            PartyMemberInfo {
                actor_id: "hero_scout".into(),
                name: t("demo.actor.scout"),
                subtitle: None,
                prefab_id: "actor.scout".into(),
                portrait_key: "portrait:hero_scout".into(),
                status_bars: vec![
                    StatusBarSpec {
                        id: "hp".into(),
                        label: t("demo.stat.hp"),
                        current: 26.0,
                        max: 28.0,
                        color_rgba: [198, 66, 66, 255],
                    },
                    StatusBarSpec {
                        id: "stamina".into(),
                        label: t("demo.stat.stamina"),
                        current: 20.0,
                        max: 20.0,
                        color_rgba: [74, 178, 128, 255],
                    },
                ],
                is_active_turn: false,
            },
            PartyMemberInfo {
                actor_id: "hero_scholar".into(),
                name: t("demo.actor.scholar"),
                subtitle: None,
                prefab_id: "actor.scholar".into(),
                portrait_key: "portrait:hero_scholar".into(),
                status_bars: vec![
                    StatusBarSpec {
                        id: "hp".into(),
                        label: t("demo.stat.hp"),
                        current: 21.0,
                        max: 24.0,
                        color_rgba: [198, 66, 66, 255],
                    },
                    StatusBarSpec {
                        id: "focus".into(),
                        label: t("demo.stat.focus"),
                        current: 14.0,
                        max: 16.0,
                        color_rgba: [68, 158, 204, 255],
                    },
                ],
                is_active_turn: false,
            },
        ];

        let state = TacticalNavSnapshot {
            party,
            selected_actor_ids: vec!["hero_vanguard".into()],
            actions: vanguard_actions,
            hovered_target: None,
            ground_hover: Some(GroundHoverInfo {
                world_pos: [12.4, 1.2, -6.8],
                distance_m: 7.4,
                reachable: true,
                exceeds_turn_budget: false,
            }),
            targeting: None,
            walk_mode: false,
            highlight_interactables: false,
            interactables_in_view: vec![
                InteractableInView {
                    object_id: "castle_gate".into(),
                    name: t("demo.target.gate"),
                    verb_hint: t("demo.action.interact"),
                    screen_pos: [640.0, 290.0],
                },
                InteractableInView {
                    object_id: "dragon_drake".into(),
                    name: t("demo.target.wyvern"),
                    verb_hint: t("demo.action.examine"),
                    screen_pos: [890.0, 210.0],
                },
                InteractableInView {
                    object_id: "villager_elder".into(),
                    name: t("demo.target.elder"),
                    verb_hint: t("demo.action.talk"),
                    screen_pos: [450.0, 390.0],
                },
                InteractableInView {
                    object_id: "supply_crate".into(),
                    name: t("demo.target.crate"),
                    verb_hint: t("demo.action.interact"),
                    screen_pos: [560.0, 440.0],
                },
            ],
            turn: TurnHudState {
                mode: TurnMode::TurnBased,
                round: 2,
                active_actor_id: Some("hero_vanguard".into()),
                active_actor_name: Some(t("demo.actor.vanguard")),
                turn_order: vec![
                    TurnOrderEntry {
                        actor_id: "hero_vanguard".into(),
                        name: t("demo.actor.vanguard"),
                        is_party: true,
                        is_active: true,
                    },
                    TurnOrderEntry {
                        actor_id: "dragon_drake".into(),
                        name: t("demo.target.wyvern"),
                        is_party: false,
                        is_active: false,
                    },
                    TurnOrderEntry {
                        actor_id: "hero_scout".into(),
                        name: t("demo.actor.scout"),
                        is_party: true,
                        is_active: false,
                    },
                    TurnOrderEntry {
                        actor_id: "hero_scholar".into(),
                        name: t("demo.actor.scholar"),
                        is_party: true,
                        is_active: false,
                    },
                ],
                movement_budget: Some(MovementBudget {
                    used_m: 2.5,
                    max_m: 9.0,
                }),
                can_end_turn: true,
                waiting_backend: false,
            },
            input_enabled: true,
            status_text: None,
            narrative_log: vec![NarrativeEntry {
                message_id: "msg-001".into(),
                text: t("demo.log.arrival"),
                is_draft: false,
            }],
        };

        Self {
            state,
            calls: Vec::new(),
            sounds: Vec::new(),
            portraits: std::collections::BTreeMap::new(),
            actions_by_actor,
        }
    }

    /// Build sample hovered target info for the crag wyvern (dragon) on the castle ridge.
    pub fn sample_wyvern_hover(strings: &StringTable, locale: Locale) -> HoveredTargetInfo {
        let t = |k: &str| strings.get(locale, k).to_owned();
        HoveredTargetInfo {
            object_id: "dragon_drake".into(),
            name: t("demo.target.wyvern"),
            subtitle: Some(t("demo.target.wyvern_sub")),
            facts: vec![
                FactEntry {
                    label: t("demo.fact.hp"),
                    value: t("demo.fact.val_wyvern_hp"),
                },
                FactEntry {
                    label: t("demo.fact.attitude"),
                    value: t("demo.fact.val_hostile"),
                },
                FactEntry {
                    label: t("demo.fact.armor"),
                    value: t("demo.fact.val_scales"),
                },
            ],
            default_verb: DefaultVerb::Attack,
            valid_actions: vec![
                ContextActionItem {
                    id: "attack_swing".into(),
                    label: t("demo.action.swing"),
                    icon: "pack:icon/sword_swing".into(),
                    cost_label: Some(t("demo.cost.ap1")),
                    range_m: Some(2.0),
                    available: true,
                    disabled_reason: None,
                    verb: DefaultVerb::Attack,
                },
                ContextActionItem {
                    id: "examine".into(),
                    label: t("demo.action.examine"),
                    icon: "pack:icon/examine".into(),
                    cost_label: Some(t("demo.cost.free")),
                    range_m: Some(24.0),
                    available: true,
                    disabled_reason: None,
                    verb: DefaultVerb::Examine,
                },
                ContextActionItem {
                    id: "approach".into(),
                    label: t("demo.action.approach"),
                    icon: "pack:icon/walk".into(),
                    cost_label: None,
                    range_m: None,
                    available: true,
                    disabled_reason: None,
                    verb: DefaultVerb::Move,
                },
            ],
            distance_m: Some(11.4),
            reachable: true,
        }
    }

    /// Build sample hovered target info for the castle gate (interactable).
    pub fn sample_gate_hover(strings: &StringTable, locale: Locale) -> HoveredTargetInfo {
        let t = |k: &str| strings.get(locale, k).to_owned();
        HoveredTargetInfo {
            object_id: "castle_gate".into(),
            name: t("demo.target.gate"),
            subtitle: Some(t("demo.target.gate_sub")),
            facts: vec![FactEntry {
                label: t("demo.fact.status"),
                value: t("demo.fact.val_gate_closed"),
            }],
            default_verb: DefaultVerb::Interact,
            valid_actions: vec![
                ContextActionItem {
                    id: "interact".into(),
                    label: t("demo.action.interact"),
                    icon: "pack:icon/interact".into(),
                    cost_label: Some(t("demo.cost.free")),
                    range_m: Some(2.5),
                    available: true,
                    disabled_reason: None,
                    verb: DefaultVerb::Interact,
                },
                ContextActionItem {
                    id: "examine".into(),
                    label: t("demo.action.examine"),
                    icon: "pack:icon/examine".into(),
                    cost_label: Some(t("demo.cost.free")),
                    range_m: Some(24.0),
                    available: true,
                    disabled_reason: None,
                    verb: DefaultVerb::Examine,
                },
            ],
            distance_m: Some(4.8),
            reachable: true,
        }
    }

    /// Build sample hovered target info for the village elder (talkable).
    pub fn sample_elder_hover(strings: &StringTable, locale: Locale) -> HoveredTargetInfo {
        let t = |k: &str| strings.get(locale, k).to_owned();
        HoveredTargetInfo {
            object_id: "villager_elder".into(),
            name: t("demo.target.elder"),
            subtitle: Some(t("demo.target.elder_sub")),
            facts: vec![
                FactEntry {
                    label: t("demo.fact.attitude"),
                    value: t("demo.fact.val_friendly"),
                },
                FactEntry {
                    label: t("demo.fact.hint"),
                    value: t("demo.fact.val_elder_hint"),
                },
            ],
            default_verb: DefaultVerb::Talk,
            valid_actions: vec![
                ContextActionItem {
                    id: "talk".into(),
                    label: t("demo.action.talk"),
                    icon: "pack:icon/talk".into(),
                    cost_label: Some(t("demo.cost.free")),
                    range_m: Some(4.0),
                    available: true,
                    disabled_reason: None,
                    verb: DefaultVerb::Talk,
                },
                ContextActionItem {
                    id: "examine".into(),
                    label: t("demo.action.examine"),
                    icon: "pack:icon/examine".into(),
                    cost_label: Some(t("demo.cost.free")),
                    range_m: Some(24.0),
                    available: true,
                    disabled_reason: None,
                    verb: DefaultVerb::Examine,
                },
            ],
            distance_m: Some(3.2),
            reachable: true,
        }
    }
}

impl TacticalNavBridge for DemoNavStub {
    fn snapshot(&self) -> &TacticalNavSnapshot {
        &self.state
    }

    fn take_portrait(&mut self, actor_id: &str) -> Option<PortraitImage> {
        self.portraits.remove(actor_id)
    }

    fn select_party_member(&mut self, actor_id: &str, additive_shift: bool) {
        self.calls.push(RecordedNavCall::SelectParty {
            actor_id: actor_id.to_owned(),
            additive: additive_shift,
        });
        if additive_shift {
            if let Some(pos) = self
                .state
                .selected_actor_ids
                .iter()
                .position(|id| id == actor_id)
            {
                if self.state.selected_actor_ids.len() > 1 {
                    self.state.selected_actor_ids.remove(pos);
                }
            } else {
                self.state.selected_actor_ids.push(actor_id.to_owned());
            }
        } else {
            self.state.selected_actor_ids = vec![actor_id.to_owned()];
        }
        if let Some(primary) = self.state.selected_actor_ids.first()
            && let Some(actions) = self.actions_by_actor.get(primary)
        {
            self.state.actions = actions.clone();
        }
        self.state.targeting = None;
    }

    fn focus_camera_on(&mut self, actor_id: &str) {
        self.calls.push(RecordedNavCall::FocusCamera {
            actor_id: actor_id.to_owned(),
        });
    }

    fn set_walk_mode(&mut self, walk: bool) {
        self.state.walk_mode = walk;
        self.calls.push(RecordedNavCall::SetWalkMode(walk));
    }

    fn enter_targeting(&mut self, action_id: &str) {
        self.calls.push(RecordedNavCall::EnterTargeting {
            action_id: action_id.to_owned(),
        });
        if let Some(act) = self.state.actions.iter().find(|a| a.id == action_id) {
            if !act.cost.available {
                return;
            }
            let dist = self
                .state
                .ground_hover
                .map(|g| g.distance_m)
                .or_else(|| self.state.hovered_target.as_ref().and_then(|h| h.distance_m));
            let valid = dist.is_none_or(|d| d <= act.range_m || act.range_m <= 0.0);
            self.state.targeting = Some(TargetingState {
                action_id: act.id.clone(),
                action_name: act.name.clone(),
                target_kind: act.target,
                range_m: act.range_m,
                area: act.area,
                cursor_valid: valid,
                distance_m: dist,
                invalid_reason: None,
            });
        }
    }

    fn confirm_targeting(&mut self) {
        self.calls.push(RecordedNavCall::ConfirmTargeting);
        self.state.targeting = None;
    }

    fn cancel_targeting(&mut self) {
        self.calls.push(RecordedNavCall::CancelTargeting);
        self.state.targeting = None;
    }

    fn invoke_context_action(&mut self, target_object_id: &str, action_id: &str) {
        self.calls.push(RecordedNavCall::ContextAction {
            target_id: target_object_id.to_owned(),
            action_id: action_id.to_owned(),
        });
    }

    fn set_highlight_interactables(&mut self, active: bool) {
        if self.state.highlight_interactables != active {
            self.state.highlight_interactables = active;
            self.calls
                .push(RecordedNavCall::SetHighlightInteractables(active));
        }
    }

    fn request_end_turn(&mut self) {
        self.calls.push(RecordedNavCall::EndTurn);
        if self.state.turn.can_end_turn {
            self.state.turn.round = self.state.turn.round.saturating_add(1);
            if let Some(budget) = self.state.turn.movement_budget.as_mut() {
                budget.used_m = 0.0;
            }
        }
    }

    fn submit_free_text(&mut self, verbatim_text: &str) {
        self.calls
            .push(RecordedNavCall::FreeTextVerbatim(verbatim_text.to_owned()));
        self.state.narrative_log.push(NarrativeEntry {
            message_id: format!("local-{}", self.state.narrative_log.len() + 1),
            text: verbatim_text.to_owned(),
            is_draft: false,
        });
    }

    fn emit_sound(&mut self, event: UiSoundEvent) {
        self.sounds.push(event);
    }
}
