//! Interaction data (`agf-interaction/0.1`, interaction contract §1, §5, §6): the interaction
//! mode, the party, the backend's action descriptions, interactable verbs and the turn state.
//! Everything here is data the backend (or the local demo authority) supplies; the engine
//! renders it and never computes availability, costs or effects.
use serde::{Deserialize, Serialize};

pub const INTERACTION_SCHEMA: &str = "agf-interaction/0.1";

/// How the player drives the characters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InteractionMode {
    /// Point and click: select characters, click the ground to move, choose actions.
    #[default]
    TacticalClick,
    /// The existing direct third-person controller (`agf play`).
    ThirdPerson,
}

/// Who paces the game. The backend decides; the engine only shows hooks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnMode {
    #[default]
    Realtime,
    TurnBased,
}

/// `interaction` block of a world, play file or snapshot (§1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct InteractionConfig {
    pub mode: InteractionMode,
    pub allow_switch: bool,
    /// Controllable actor ids, in portrait order (hotkeys 1..N).
    pub party: Vec<String>,
    pub turn_mode: TurnMode,
}
impl Default for InteractionConfig {
    fn default() -> Self {
        Self { mode: InteractionMode::TacticalClick, allow_switch: true, party: Vec::new(), turn_mode: TurnMode::Realtime }
    }
}

/// What an action targets (§5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    /// One actor or interactable.
    #[default]
    Single,
    /// The acting character itself (no targeting step).
    #[serde(rename = "self")]
    SelfTarget,
    /// A point on walkable ground (jump, thrown items).
    GroundPoint,
    /// A cone in front of the actor, aimed at the cursor.
    Cone,
    /// A circle placed at the cursor.
    Circle,
}

/// Area template drawn while targeting (§5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Area {
    pub radius_m: f32,
    pub angle_deg: f32,
    pub length_m: f32,
}

/// Backend-supplied cost label and availability (the engine shows it, never computes it).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Cost {
    pub label: String,
    pub available: bool,
    /// Why it is unavailable (tooltip text from the backend).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Animation for an action: a clip name or a motion event.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ActionAnim {
    Clip(String),
    Event { motion_event: String },
}

/// One action of an actor (§5). `range_m` 0 means melee reach of the default interact
/// distance.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionDef {
    pub id: String,
    /// Display name (already localised by the backend, or a string-table key `str:...`).
    pub name: String,
    /// `pack:icon/...` reference, resolved by the UI lane.
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub range_m: f32,
    #[serde(default)]
    pub target: TargetKind,
    #[serde(default)]
    pub area: Option<Area>,
    #[serde(default)]
    pub cost: Cost,
    #[serde(default)]
    pub anim: Option<ActionAnim>,
    /// Named sound event (`sfx:...`); the audio lane maps it to a sound.
    #[serde(default)]
    pub sound: Option<String>,
    #[serde(default)]
    pub effect_hook: Option<String>,
    /// Verbs this action answers on a target's context menu (`attack`, `examine`...). Empty:
    /// the action id is the verb.
    #[serde(default)]
    pub verbs: Vec<String>,
}
impl ActionDef {
    pub fn available(&self) -> bool {
        self.cost.available
    }
    /// Does this action apply to a target with these verbs?
    pub fn answers(&self, verbs: &[String]) -> bool {
        if self.verbs.is_empty() {
            verbs.iter().any(|v| v == &self.id)
        } else {
            self.verbs.iter().any(|v| verbs.contains(v))
        }
    }
    pub fn needs_target(&self) -> bool {
        self.target != TargetKind::SelfTarget
    }
}

/// Verbs a target offers (`actors[].interactable`, §6). The first verb is the default
/// (left-click) one.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Interactable {
    pub verbs: Vec<String>,
    /// Short facts for the tooltip, already localised by the backend.
    pub facts: Vec<String>,
    /// Hostile targets get the attack cursor.
    pub hostile: bool,
}

/// Turn state (§5, §6): `active` actor, movement budget, all decided by the backend.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TurnState {
    pub mode: TurnMode,
    pub active_actor: Option<String>,
    /// Metres left this turn (turn-based only).
    pub movement_budget_m: Option<f32>,
    pub round: u32,
}

/// One actor as the tactical layer sees it: from the snapshot (`actors[]`) or demo data.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ActorInfo {
    pub id: String,
    pub name: String,
    pub actions: Vec<ActionDef>,
    pub interactable: Option<Interactable>,
    /// Backend status bars for portraits (`label`, value 0..1).
    pub status: Vec<(String, f32)>,
}

/// A static interactable that is not an actor (a gate, a lever): bounds for picking plus its
/// verbs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct InteractableObject {
    pub id: String,
    pub name: String,
    /// World AABB `[[x0, y0, z0], [x1, y1, z1]]`.
    pub bounds: [[f32; 3]; 2],
    pub interactable: Interactable,
}

/// Everything the tactical layer needs from the backend at a revision (§6).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TacticalFacts {
    pub interaction: InteractionConfig,
    pub actors: Vec<ActorInfo>,
    pub objects: Vec<InteractableObject>,
    pub turn: TurnState,
}
impl TacticalFacts {
    pub fn actor(&self, id: &str) -> Option<&ActorInfo> {
        self.actors.iter().find(|a| a.id == id)
    }
    pub fn object(&self, id: &str) -> Option<&InteractableObject> {
        self.objects.iter().find(|a| a.id == id)
    }
    /// Verbs and facts of a target (actor or object).
    pub fn interactable(&self, id: &str) -> Option<&Interactable> {
        self.actor(id).and_then(|a| a.interactable.as_ref()).or_else(|| self.object(id).map(|o| &o.interactable))
    }
    pub fn name(&self, id: &str) -> Option<&str> {
        self.actor(id).map(|a| a.name.as_str()).or_else(|| self.object(id).map(|o| o.name.as_str()))
    }
    pub fn in_party(&self, id: &str) -> bool {
        self.interaction.party.iter().any(|p| p == id)
    }
}

/// Tactical facts from an `agf/0.1` view with the `agf-interaction/0.1` fields (docs/03 §8.1):
/// `view.interaction`, `view.turn`, `entities[].interactable`, `entities[].actions[].tactical`.
/// Entities are keyed by `object_id` (the backend's reference), falling back to `id`.
pub fn facts_from_view(view: &serde_json::Value) -> TacticalFacts {
    let mut f = TacticalFacts::default();
    if let Some(i) = view.get("interaction") {
        f.interaction = serde_json::from_value(i.clone()).unwrap_or_default();
    }
    if let Some(t) = view.get("turn") {
        f.turn = serde_json::from_value(t.clone()).unwrap_or_default();
    }
    for e in view.get("entities").and_then(|e| e.as_array()).into_iter().flatten() {
        let id = e.get("object_id").or_else(|| e.get("id")).and_then(|v| v.as_str()).unwrap_or_default().to_string();
        let name = e.get("label").and_then(|v| v.as_str()).unwrap_or(&id).to_string();
        let interactable = e.get("interactable").and_then(|i| serde_json::from_value::<Interactable>(i.clone()).ok());
        let actions: Vec<ActionDef> = e
            .get("actions")
            .and_then(|a| a.as_array())
            .into_iter()
            .flatten()
            .filter_map(|a| {
                let t = a.get("tactical")?;
                let mut v = t.clone();
                let o = v.as_object_mut()?;
                o.insert("id".into(), a.get("action_id")?.clone());
                if !o.contains_key("name") {
                    o.insert("name".into(), a.get("label").cloned().unwrap_or_default());
                }
                let enabled = a.get("enabled").and_then(|x| x.as_bool()).unwrap_or(true);
                let cost = o.entry("cost").or_insert_with(|| serde_json::json!({"label": "", "available": enabled}));
                if let Some(c) = cost.as_object_mut() {
                    if !enabled {
                        c.insert("available".into(), false.into());
                    }
                    if let Some(r) = a.get("disabled_reason") {
                        c.entry("reason").or_insert(r.clone());
                    }
                }
                serde_json::from_value(v).ok()
            })
            .collect();
        if interactable.is_some() || !actions.is_empty() || f.in_party(&id) {
            f.actors.push(ActorInfo { id, name, actions, interactable, status: Vec::new() });
        }
    }
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contract_example_parses() {
        let a: ActionDef = serde_json::from_str(
            r#"{"id": "swing", "name": "Swing", "icon": "pack:icon/sword_swing", "range_m": 2.0,
               "target": "single", "area": {"radius_m": 3}, "cost": {"label": "1 action", "available": true},
               "anim": "attack_swing", "sound": "sfx:sword_swing", "effect_hook": "hit", "verbs": ["attack"]}"#,
        )
        .unwrap();
        assert_eq!(a.target, TargetKind::Single);
        assert!(a.answers(&["attack".into()]));
        let s: ActionDef = serde_json::from_str(r#"{"id": "rest", "name": "Rest", "target": "self", "anim": {"motion_event": "sit"}}"#).unwrap();
        assert!(!s.needs_target());
        assert_eq!(s.anim, Some(ActionAnim::Event { motion_event: "sit".into() }));
        let c: InteractionConfig = serde_json::from_str(r#"{"mode": "tactical_click", "party": ["hero"], "turn_mode": "turn_based"}"#).unwrap();
        assert_eq!(c.turn_mode, TurnMode::TurnBased);
    }
    #[test]
    fn view_fields_convert() {
        let view = serde_json::json!({
            "scene_id": "castle", "ui": {"log": [], "inspection": null, "inventory": [], "actions": [], "status_text": "", "input_enabled": true},
            "visibility": {"mode": "all"}, "overlays": [],
            "interaction": {"mode": "tactical_click", "party": ["hero"], "turn_mode": "turn_based"},
            "turn": {"mode": "turn_based", "active_actor": "hero", "movement_budget_m": 6.0, "round": 2},
            "entities": [
                {"id": "e-hero", "object_id": "hero", "prefab": "fighter", "pose": {"u": 1, "v": 2, "h": 0, "yaw_rad": 0}, "state": "default", "pickable": true,
                 "actions": [{"action_id": "swing", "label": "Swing", "target_kind": "object", "enabled": true, "fields": [],
                              "tactical": {"target": "single", "range_m": 2.0, "verbs": ["attack"], "sound": "sfx:sword_swing"}}]},
                {"id": "e-dragon", "object_id": "dragon", "prefab": "wyvern", "pose": {"u": 9, "v": 2, "h": 0, "yaw_rad": 0}, "state": "default", "pickable": true,
                 "actions": [], "interactable": {"verbs": ["examine", "attack"], "facts": ["Perched"]}}
            ]
        });
        let f = facts_from_view(&view);
        assert_eq!(f.turn.movement_budget_m, Some(6.0));
        assert_eq!(f.actor("hero").unwrap().actions[0].range_m, 2.0);
        assert!(f.actor("hero").unwrap().actions[0].available());
        assert_eq!(f.interactable("dragon").unwrap().verbs[0], "examine");
    }
}
