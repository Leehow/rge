//! The tactical event bus (interaction contract §10.9 and the UI lane's interface): named
//! events the simulation emits each tick for the UI, the audio lane and tests. Events are data;
//! listeners drain them. Sounds are only named here (`ui:click`, `footstep:stone`,
//! `sfx:sword_swing`); the audio lane maps names to sounds.
use serde::{Deserialize, Serialize};

/// One event, stamped with the simulation tick that produced it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TacticalEvent {
    /// A UI-level click was consumed (select, move order, action choice).
    UiClick { what: String },
    /// The hovered target changed (`None`: nothing or ground).
    HoverChanged { target: Option<String> },
    SelectionChanged { selected: Vec<String> },
    /// A move order was given (local prediction starts at once in real time).
    MoveOrdered { actors: Vec<String>, to: [f32; 3], run: bool, command_id: Option<String> },
    /// A character started moving (first tick with speed > 0 after an order). `latency_ticks`
    /// counts ticks from the click.
    MoveStarted { actor: String, latency_ticks: u64 },
    MoveFinished { actor: String, reached: bool },
    /// Footfall from the locomotion: `surface` is the collider kind or label family
    /// (`terrain`, `stone`, `wood`...). Sound name: `footstep:<surface>`.
    Footstep { actor: String, surface: String, at: [f32; 3], run: bool },
    TargetingStarted { actor: String, action: String },
    TargetingCancelled { actor: String, action: String },
    /// An approach-then-act intent began (path to range first).
    ApproachStarted { actor: String, action: String, target: String },
    /// The action was sent to the backend (or the demo authority).
    ActionSent { actor: String, action: String, target: Option<String>, point: Option<[f32; 3]>, command_id: String },
    /// The action plays: animation and sound hooks.
    ActionPlayed { actor: String, action: String, anim: Option<String>, sound: Option<String>, effect_hook: Option<String> },
    /// A command result arrived (`accepted`, `clipped`, `rejected`).
    CommandResult { command_id: String, status: String, message: Option<String> },
    /// The right-click context menu asks the UI to show these actions for the target.
    ContextMenu { actor: String, target: String, actions: Vec<String>, screen: [f32; 2] },
    /// The local prediction was corrected by the backend (metres of correction).
    Reconciled { actor: String, error_m: f32 },
    IntentCancelled { actor: String, reason: String },
    WalkToggled { walk: bool },
    TurnChanged { active_actor: Option<String>, round: u32 },
    /// Camera focused on a named actor or world target by id.
    CameraFocused { actor: String },
}
impl TacticalEvent {
    /// The sound event name this event triggers, if any (audio lane hook).
    pub fn sound(&self) -> Option<String> {
        match self {
            Self::UiClick { .. } => Some("ui:click".into()),
            Self::Footstep { surface, .. } => Some(format!("footstep:{surface}")),
            Self::ActionPlayed { sound, .. } => sound.clone(),
            _ => None,
        }
    }
}

/// Events in emission order, with the tick each was emitted on.
#[derive(Clone, Debug, Default)]
pub struct EventBus {
    events: Vec<(u64, TacticalEvent)>,
    /// Every event since the start (tests and the replay report read it).
    pub log: Vec<(u64, TacticalEvent)>,
    pub keep_log: bool,
}
impl EventBus {
    pub fn emit(&mut self, tick: u64, e: TacticalEvent) {
        if self.keep_log {
            self.log.push((tick, e.clone()));
        }
        self.events.push((tick, e));
    }
    /// Take the events emitted since the last drain.
    pub fn drain(&mut self) -> Vec<(u64, TacticalEvent)> {
        std::mem::take(&mut self.events)
    }
    pub fn pending(&self) -> &[(u64, TacticalEvent)] {
        &self.events
    }
}
