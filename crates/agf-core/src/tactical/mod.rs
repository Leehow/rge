//! Tactical point-and-click party control (`agf-interaction/0.1`, docs/research/
//! interaction-contract.md): interaction mode as data, the `tactical_orbit` camera, CPU
//! picking, navigation (navmesh bake, pathfinding, smoothing, hover queries off the frame
//! thread), party locomotion through the character controller, approach-then-act intents,
//! commands with `command_id` retry semantics, ground indicators and the event bus. Pure CPU
//! and fixed-tick: windows, replays and tests drive it through one input path.
pub mod action_policy;
pub mod camera;
pub mod commands;
pub mod data;
pub mod events;
pub mod free_text;
pub mod indicators;
pub mod nav;
pub mod party;
pub mod pick;
pub mod sim;

pub use action_policy::{
    ActionSummary, ContextMenuRequest, DEFAULT_MAX_GROUND_HEIGHT_DELTA_M, TacticalActionPolicy,
    TargetLegalityProbe, TargetLegalityVerdict, TargetPickKind,
};
pub use data::{ActionDef, InteractionConfig, InteractionMode, TacticalFacts, TargetKind, TurnMode};
pub use events::{EventBus, TacticalEvent};
pub use free_text::{FreeTextSink, FreeTextSubmission, JsonlFreeTextSink, MemoryFreeTextSink, read_jsonl_log};
pub use sim::{CursorKind, HoverInfo, TacticalInput, TacticalSim, TacticalUiState, Targeting, UiRequest};

#[cfg(test)]
mod tests;
