//! Data-driven key bindings and interaction parameters for `tactical_click`.
use crate::egui;
use anyhow::{Context, Result};
use serde::Deserialize;
use std::path::Path;

pub const DEFAULT_BINDINGS_JSON: &str =
    include_str!("../../../../../examples/tactical-ui/bindings.json");

#[derive(Clone, Debug, Deserialize)]
pub struct KeyBindingsConfig {
    #[allow(dead_code)]
    pub schema_version: String,
    #[serde(default = "default_run_threshold")]
    pub run_distance_threshold_m: f32,
    #[serde(default = "default_tooltip_delay")]
    pub tooltip_delay_secs: f64,
    #[serde(default = "default_show_controls")]
    pub show_controls_on_start: bool,
    pub bindings: BindingMap,
}

#[derive(Clone, Debug, Deserialize)]
pub struct BindingMap {
    pub party_select: Vec<String>,
    pub hotbar_slots: Vec<String>,
    pub walk_run_toggle: String,
    pub highlight_interactables: String,
    pub controls_card_toggle: String,
    pub cancel: String,
    pub end_turn: String,
    pub camera_pan: String,
    pub camera_rotate: String,
    pub camera_recenter: String,
    pub focus_free_text: String,
}

fn default_run_threshold() -> f32 {
    6.0
}

fn default_tooltip_delay() -> f64 {
    0.3
}

fn default_show_controls() -> bool {
    true
}

impl Default for KeyBindingsConfig {
    fn default() -> Self {
        Self::from_json_str(DEFAULT_BINDINGS_JSON)
            .expect("bundled tactical bindings.json must parse")
    }
}

impl KeyBindingsConfig {
    pub fn from_json_str(src: &str) -> Result<Self> {
        serde_json::from_str(src).context("parse tactical UI bindings.json")
    }

    pub fn from_file(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("read bindings config {}", path.display()))?;
        Self::from_json_str(&text)
    }

    pub fn party_key(&self, index: usize) -> Option<&str> {
        self.bindings.party_select.get(index).map(String::as_str)
    }

    pub fn hotbar_key(&self, index: usize) -> Option<&str> {
        self.bindings.hotbar_slots.get(index).map(String::as_str)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyTrigger {
    Key(egui::Key),
    Alt,
    Shift,
    Ctrl,
}

pub fn parse_trigger(name: &str) -> Option<KeyTrigger> {
    match name.trim().to_ascii_lowercase().as_str() {
        "alt" | "lalt" | "ralt" => Some(KeyTrigger::Alt),
        "shift" | "lshift" | "rshift" => Some(KeyTrigger::Shift),
        "ctrl" | "control" => Some(KeyTrigger::Ctrl),
        "escape" | "esc" => Some(KeyTrigger::Key(egui::Key::Escape)),
        "space" => Some(KeyTrigger::Key(egui::Key::Space)),
        "enter" | "return" => Some(KeyTrigger::Key(egui::Key::Enter)),
        "tab" => Some(KeyTrigger::Key(egui::Key::Tab)),
        "home" => Some(KeyTrigger::Key(egui::Key::Home)),
        "f1" => Some(KeyTrigger::Key(egui::Key::F1)),
        "f2" => Some(KeyTrigger::Key(egui::Key::F2)),
        "f3" => Some(KeyTrigger::Key(egui::Key::F3)),
        "f4" => Some(KeyTrigger::Key(egui::Key::F4)),
        "1" => Some(KeyTrigger::Key(egui::Key::Num1)),
        "2" => Some(KeyTrigger::Key(egui::Key::Num2)),
        "3" => Some(KeyTrigger::Key(egui::Key::Num3)),
        "4" => Some(KeyTrigger::Key(egui::Key::Num4)),
        "5" => Some(KeyTrigger::Key(egui::Key::Num5)),
        "6" => Some(KeyTrigger::Key(egui::Key::Num6)),
        "7" => Some(KeyTrigger::Key(egui::Key::Num7)),
        "8" => Some(KeyTrigger::Key(egui::Key::Num8)),
        "9" => Some(KeyTrigger::Key(egui::Key::Num9)),
        "a" => Some(KeyTrigger::Key(egui::Key::A)),
        "b" => Some(KeyTrigger::Key(egui::Key::B)),
        "c" => Some(KeyTrigger::Key(egui::Key::C)),
        "d" => Some(KeyTrigger::Key(egui::Key::D)),
        "e" => Some(KeyTrigger::Key(egui::Key::E)),
        "f" => Some(KeyTrigger::Key(egui::Key::F)),
        "g" => Some(KeyTrigger::Key(egui::Key::G)),
        "h" => Some(KeyTrigger::Key(egui::Key::H)),
        "i" => Some(KeyTrigger::Key(egui::Key::I)),
        "j" => Some(KeyTrigger::Key(egui::Key::J)),
        "k" => Some(KeyTrigger::Key(egui::Key::K)),
        "l" => Some(KeyTrigger::Key(egui::Key::L)),
        "m" => Some(KeyTrigger::Key(egui::Key::M)),
        "n" => Some(KeyTrigger::Key(egui::Key::N)),
        "o" => Some(KeyTrigger::Key(egui::Key::O)),
        "p" => Some(KeyTrigger::Key(egui::Key::P)),
        "q" => Some(KeyTrigger::Key(egui::Key::Q)),
        "r" => Some(KeyTrigger::Key(egui::Key::R)),
        "s" => Some(KeyTrigger::Key(egui::Key::S)),
        "t" => Some(KeyTrigger::Key(egui::Key::T)),
        "u" => Some(KeyTrigger::Key(egui::Key::U)),
        "v" => Some(KeyTrigger::Key(egui::Key::V)),
        "w" => Some(KeyTrigger::Key(egui::Key::W)),
        "x" => Some(KeyTrigger::Key(egui::Key::X)),
        "y" => Some(KeyTrigger::Key(egui::Key::Y)),
        "z" => Some(KeyTrigger::Key(egui::Key::Z)),
        _ => None,
    }
}

pub fn trigger_pressed(input: &egui::InputState, binding: &str) -> bool {
    match parse_trigger(binding) {
        Some(KeyTrigger::Key(k)) => input.key_pressed(k),
        Some(KeyTrigger::Alt) => input.modifiers.alt,
        Some(KeyTrigger::Shift) => input.modifiers.shift,
        Some(KeyTrigger::Ctrl) => input.modifiers.ctrl,
        None => false,
    }
}

pub fn trigger_held(input: &egui::InputState, binding: &str) -> bool {
    match parse_trigger(binding) {
        Some(KeyTrigger::Key(k)) => input.key_down(k),
        Some(KeyTrigger::Alt) => input.modifiers.alt,
        Some(KeyTrigger::Shift) => input.modifiers.shift,
        Some(KeyTrigger::Ctrl) => input.modifiers.ctrl,
        None => false,
    }
}
