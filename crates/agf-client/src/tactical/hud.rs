//! Real tactical HUD input/render host wiring `ui::tactical` (`TacticalUi` + `TacticalSimBridge`)
//! directly into `TacticalSession` for both native windows (`egui_winit`) and offscreen capture /
//! scripted replay (`egui::RawInput`).
//!
//! **Single input & render seam (T2):**
//! - Both native windows and offscreen runs feed `egui::RawInput` into [`TacticalHudHost::begin_frame`].
//! - Real `egui` hit-testing runs first (`tactical_frame`), translating HUD clicks, context menus,
//!   and HUD-owned hotkeys into `TacticalInput::Ui` requests on `TacticalSim`.
//! - Only unconsumed world pointer/keyboard events are forwarded as `TacticalInput::Cursor` /
//!   `TacticalInput::Raw` (with logical-to-physical DPI scaling), preventing double-firing across
//!   HUD widgets, targeting clicks, right-click menus, overlapping hotkeys, and TRPG free-text input.
//! - The real `TacticalSim` / `TacticalSession` steps on the **same tick**, and the refreshed
//!   [`TacticalNavSnapshot`] is returned immediately.
//!
//! **Outbound free-text seam (T4):** player free text is delivered verbatim through
//! [`FreeTextSink`] (with [`JsonlFreeTextSink`] for local JSONL logging, or buffered locally when
//! no sink is attached). Formal external backend DTOs and native IME window verification belong to
//! separate tickets.
use super::{BundleGround, TacticalSession, default_tactical_file, draw, draw_with_ui};
pub use agf_core::tactical::free_text::{
    FreeTextSink, FreeTextSubmission, JsonlFreeTextSink, MemoryFreeTextSink, read_jsonl_log,
};
use crate::{
    egui::{self, Event, Key, Modifiers, MouseWheelUnit, PointerButton, Pos2, Rect, Vec2 as EguiVec2},
    ui::tactical::{
        TacticalFrameReport, TacticalUi,
        bindings::{KeyBindingsConfig, KeyTrigger, parse_trigger},
        bridge::{NarrativeEntry, PortraitImage, TacticalNavSnapshot, UiSoundEvent},
        i18n::{Locale, StringTable},
        nav_adapter::{TacticalSimBridge, project_snapshot_scaled},
        portraits::render_actor_portrait_offscreen,
        tactical_frame,
    },
};
use agf_core::{
    Mode, Placement, Scene, Shape,
    play::controller::World,
    play::input::RawInput,
    tactical::{
        events::TacticalEvent,
        pick::PickHit,
        sim::{TacticalInput, TacticalSim},
    },
};
use agf_render::{Graphics, Renderer};
use anyhow::{Context, Result};
use glam::{Mat4, Vec2, Vec3};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};

/// Result of one unified HUD + `TacticalSim` frame.
#[derive(Clone, Debug)]
pub struct TacticalHudStepReport {
    pub frame: TacticalFrameReport,
    pub tick_after: u64,
    pub forwarded_world_inputs: Vec<TacticalInput>,
    pub sim_events_emitted: Vec<(u64, TacticalEvent)>,
    pub snapshot_after: TacticalNavSnapshot,
}

/// Intermediate state held between [`TacticalHudHost::begin_frame`] and
/// [`TacticalHudHost::finish_frame`] so callers can step either `TacticalSession` or a raw
/// `TacticalSim` on the exact same tick without borrow conflicts.
pub struct PendingHudFrame {
    frame: TacticalFrameReport,
    forwarded_world_inputs: Vec<TacticalInput>,
    bus_len_before: usize,
    scale: f32,
}

/// Unified stateful HUD host & input router shared by native window and offscreen capture paths.
pub struct TacticalHudHost {
    pub ctx: egui::Context,
    pub ui: TacticalUi,
    pending_textures: egui::TexturesDelta,
    portraits: BTreeMap<String, PortraitImage>,
    pub narrative_log: Vec<NarrativeEntry>,
    /// Verbatim free-text messages not yet delivered to an outbound [`FreeTextSink`]
    /// (buffered when no sink is attached or after a sink delivery failure).
    pub pending_free_text: Vec<String>,
    /// Structured undelivered submissions retaining their original `submission_id` for retry.
    pub undelivered_free_text: Vec<FreeTextSubmission>,
    /// Most recent error returned by the attached [`FreeTextSink`], cleared on successful delivery.
    pub last_free_text_error: Option<String>,
    free_text_sink: Option<Box<dyn FreeTextSink>>,
    free_text_seq: u64,
    pub ui_sounds: Vec<UiSoundEvent>,
    world_buttons_held: BTreeSet<&'static str>,
    world_keys_held: BTreeSet<String>,
    last_logical_pointer: Option<Pos2>,
    last_physical_size: [u32; 2],
    keyboard_was_captured: bool,
    context_menu_was_open: bool,
    hud_pointer_captured_left: bool,
}

impl TacticalHudHost {
    pub fn new(strings: StringTable, bindings: KeyBindingsConfig, locale: Locale) -> Self {
        let ctx = crate::ui_context();
        // Pointer positions and world-label projection use the same OS/capture DPI.
        ctx.options_mut(|options| options.zoom_with_keyboard = false);
        Self {
            ctx,
            ui: TacticalUi::new(strings, bindings, locale),
            pending_textures: egui::TexturesDelta::default(),
            portraits: BTreeMap::new(),
            narrative_log: Vec::new(),
            pending_free_text: Vec::new(),
            undelivered_free_text: Vec::new(),
            last_free_text_error: None,
            free_text_sink: None,
            free_text_seq: 0,
            ui_sounds: Vec::new(),
            world_buttons_held: BTreeSet::new(),
            world_keys_held: BTreeSet::new(),
            last_logical_pointer: None,
            last_physical_size: [0, 0],
            keyboard_was_captured: false,
            context_menu_was_open: false,
            hud_pointer_captured_left: false,
        }
    }

    pub fn default_demo(locale: Locale) -> Self {
        Self::new(StringTable::default(), KeyBindingsConfig::default(), locale)
    }

    pub fn with_free_text_sink(mut self, sink: Box<dyn FreeTextSink>) -> Self {
        self.free_text_sink = Some(sink);
        self
    }

    pub fn set_free_text_sink(&mut self, sink: Box<dyn FreeTextSink>) {
        self.free_text_sink = Some(sink);
    }

    pub fn clear_free_text_sink(&mut self) {
        self.free_text_sink = None;
    }

    pub fn last_free_text_error(&self) -> Option<&str> {
        self.last_free_text_error.as_deref()
    }

    /// Retry all buffered undelivered free-text submissions in FIFO order, reusing each
    /// submission's original `submission_id` and verbatim `text`.
    pub fn retry_pending_free_text(&mut self) -> Result<usize> {
        let Some(sink) = self.free_text_sink.as_deref_mut() else {
            return Ok(0);
        };
        let mut delivered = 0usize;
        while let Some(sub) = self.undelivered_free_text.first() {
            match sink.submit(sub) {
                Ok(()) => {
                    let done = self.undelivered_free_text.remove(0);
                    if let Some(entry) = self
                        .narrative_log
                        .iter_mut()
                        .find(|e| e.message_id == done.submission_id)
                    {
                        entry.is_draft = false;
                    }
                    delivered += 1;
                }
                Err(err) => {
                    self.pending_free_text = self
                        .undelivered_free_text
                        .iter()
                        .map(|s| s.text.clone())
                        .collect();
                    self.last_free_text_error = Some(format!("{err:#}"));
                    return Err(err);
                }
            }
        }
        self.pending_free_text.clear();
        self.last_free_text_error = None;
        Ok(delivered)
    }

    pub fn insert_portrait(&mut self, actor_id: impl Into<String>, img: PortraitImage) {
        self.portraits.insert(actor_id.into(), img);
    }

    pub fn push_narrative(
        &mut self,
        message_id: impl Into<String>,
        text: impl Into<String>,
        is_draft: bool,
    ) {
        self.narrative_log.push(NarrativeEntry {
            message_id: message_id.into(),
            text: text.into(),
            is_draft,
        });
    }

    /// Re-queue a dropped headless frame's texture delta so font & portrait uploads are never lost
    /// before the next GPU render call.
    pub fn retain_unused_output(&mut self, output: egui::FullOutput) {
        self.pending_textures.append(output.textures_delta);
    }

    /// Data-driven check: returns `true` if `key` is bound to a HUD action in
    /// `self.ui.bindings`, so the router will NEVER also forward it as a raw key to `TacticalSim`.
    pub fn is_hud_owned_key(&self, key: Key) -> bool {
        let b = &self.ui.bindings.bindings;
        let matches = |spec: &str| matches!(parse_trigger(spec), Some(KeyTrigger::Key(k)) if k == key);
        b.party_select.iter().any(|s| matches(s))
            || b.hotbar_slots.iter().any(|s| matches(s))
            || matches(&b.walk_run_toggle)
            || matches(&b.controls_card_toggle)
            || matches(&b.cancel)
            || matches(&b.end_turn)
            || matches(&b.focus_free_text)
    }

    /// Phase 1 of a unified frame: run real `egui` hit-testing & widgets against `sim`, then route
    /// ONLY unconsumed world inputs into `sim`'s pending queue (with DPI scaling).
    pub fn begin_frame(
        &mut self,
        sim: &mut TacticalSim,
        pick_world: &World<'_>,
        input: egui::RawInput,
        physical: [u32; 2],
        scale: f32,
    ) -> (egui::FullOutput, PendingHudFrame) {
        let scale = scale.max(0.5);
        let phys = [physical[0].max(1), physical[1].max(1)];
        let mut forwarded = Vec::new();
        if phys != self.last_physical_size {
            self.last_physical_size = phys;
            sim.viewport = Vec2::new(phys[0] as f32, phys[1] as f32);
            let ev = TacticalInput::Viewport {
                width: phys[0] as f32,
                height: phys[1] as f32,
            };
            sim.push(ev.clone());
            forwarded.push(ev);
        }

        let raw_events = input.events.clone();
        let targeting_before = sim.targeting.is_some();
        let context_menu_before = self.ui.context_menu.is_some();
        let bus_len_before = sim.bus.log.len();

        let portraits = std::mem::take(&mut self.portraits);
        let mut bridge = TacticalSimBridge::new_with_state(
            sim,
            &self.ui.strings,
            self.ui.locale,
            scale,
            &self.narrative_log,
            portraits,
        )
        .with_pick_world(pick_world)
        .with_free_text_seq(&mut self.free_text_seq);
        if let Some(sink) = self.free_text_sink.as_deref_mut() {
            bridge = bridge.with_free_text_sink(sink);
        }
        let (mut output, report) =
            tactical_frame(&self.ctx, input, &mut self.ui, &mut bridge, phys, scale);

        self.narrative_log = bridge.narrative_log().to_vec();
        self.pending_free_text.extend(bridge.pending_free_text.drain(..));
        self.undelivered_free_text
            .extend(bridge.undelivered_free_text.drain(..));
        if let Some(status) = bridge.free_text_delivery_status.take() {
            self.last_free_text_error = status.err();
        }
        self.ui_sounds.extend(bridge.ui_sounds.drain(..));
        self.portraits = bridge.take_remaining_portraits();

        self.pending_textures.append(output.textures_delta);
        output.textures_delta = std::mem::take(&mut self.pending_textures);

        let hud_blocks_world_pointer = report.context_menu_open
            || report.context_menu_closed
            || context_menu_before
            || self.context_menu_was_open
            || targeting_before
            || report.ui_consumed_world_click;
        let hud_blocks_world_keyboard =
            report.free_text_focused || self.ctx.egui_wants_keyboard_input();
        let over_hud = |pos: Pos2| report.hud_rects.iter().any(|r| r.contains(pos));

        if hud_blocks_world_keyboard && !self.keyboard_was_captured {
            for code in std::mem::take(&mut self.world_keys_held) {
                let ev = TacticalInput::Raw {
                    event: RawInput::Key { code, down: false },
                };
                sim.push(ev.clone());
                forwarded.push(ev);
            }
        }

        for ev in &raw_events {
            match ev {
                Event::WindowFocused(focused) => {
                    let ti = TacticalInput::Raw {
                        event: RawInput::Focus { focused: *focused },
                    };
                    sim.push(ti.clone());
                    forwarded.push(ti);
                    if !focused {
                        self.world_buttons_held.clear();
                        self.world_keys_held.clear();
                        self.hud_pointer_captured_left = false;
                        self.last_logical_pointer = None;
                    }
                }
                Event::PointerMoved(pos) => {
                    let prev = self.last_logical_pointer.replace(*pos);
                    if self.world_buttons_held.contains("Middle")
                        && let Some(p0) = prev
                    {
                        let ti = TacticalInput::Raw {
                            event: RawInput::MouseMotion {
                                dx: (pos.x - p0.x) * scale,
                                dy: (pos.y - p0.y) * scale,
                            },
                        };
                        sim.push(ti.clone());
                        forwarded.push(ti);
                    }
                    if !over_hud(*pos) && !report.context_menu_open {
                        let ti = TacticalInput::Cursor {
                            x: pos.x * scale,
                            y: pos.y * scale,
                        };
                        sim.push(ti.clone());
                        forwarded.push(ti);
                    }
                }
                Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    ..
                } => match button {
                    // Right-click is owned by TacticalUi (cancel targeting / context menu).
                    PointerButton::Secondary => {}
                    PointerButton::Primary => {
                        if *pressed {
                            if hud_blocks_world_pointer || over_hud(*pos) {
                                self.hud_pointer_captured_left = true;
                            } else {
                                self.hud_pointer_captured_left = false;
                                let cur = TacticalInput::Cursor {
                                    x: pos.x * scale,
                                    y: pos.y * scale,
                                };
                                sim.push(cur.clone());
                                forwarded.push(cur);
                                let btn = TacticalInput::Raw {
                                    event: RawInput::MouseButton {
                                        button: "Left".into(),
                                        down: true,
                                    },
                                };
                                sim.push(btn.clone());
                                forwarded.push(btn);
                                self.world_buttons_held.insert("Left");
                            }
                        } else if self.hud_pointer_captured_left {
                            self.hud_pointer_captured_left = false;
                        } else if self.world_buttons_held.remove("Left") {
                            let btn = TacticalInput::Raw {
                                event: RawInput::MouseButton {
                                    button: "Left".into(),
                                    down: false,
                                },
                            };
                            sim.push(btn.clone());
                            forwarded.push(btn);
                        }
                    }
                    PointerButton::Middle => {
                        if *pressed {
                            if !over_hud(*pos) && !report.context_menu_open {
                                let btn = TacticalInput::Raw {
                                    event: RawInput::MouseButton {
                                        button: "Middle".into(),
                                        down: true,
                                    },
                                };
                                sim.push(btn.clone());
                                forwarded.push(btn);
                                self.world_buttons_held.insert("Middle");
                            }
                        } else if self.world_buttons_held.remove("Middle") {
                            let btn = TacticalInput::Raw {
                                event: RawInput::MouseButton {
                                    button: "Middle".into(),
                                    down: false,
                                },
                            };
                            sim.push(btn.clone());
                            forwarded.push(btn);
                        }
                    }
                    _ => {}
                },
                Event::MouseWheel { unit, delta, .. } => {
                    if !report.pointer_over_hud && !report.context_menu_open {
                        let lines = match unit {
                            MouseWheelUnit::Line => delta.y,
                            MouseWheelUnit::Point => delta.y / 40.0,
                            MouseWheelUnit::Page => delta.y * 3.0,
                        };
                        if lines.abs() > 1e-5 {
                            let ti = TacticalInput::Raw {
                                event: RawInput::Wheel { lines },
                            };
                            sim.push(ti.clone());
                            forwarded.push(ti);
                        }
                    }
                }
                Event::ModifiersChanged(mods) => {
                    if !hud_blocks_world_keyboard {
                        let shift_held = self.world_keys_held.contains("ShiftLeft");
                        if mods.shift && !shift_held {
                            self.world_keys_held.insert("ShiftLeft".into());
                            let ti = TacticalInput::Raw {
                                event: RawInput::Key {
                                    code: "ShiftLeft".into(),
                                    down: true,
                                },
                            };
                            sim.push(ti.clone());
                            forwarded.push(ti);
                        } else if !mods.shift && shift_held {
                            self.world_keys_held.remove("ShiftLeft");
                            let ti = TacticalInput::Raw {
                                event: RawInput::Key {
                                    code: "ShiftLeft".into(),
                                    down: false,
                                },
                            };
                            sim.push(ti.clone());
                            forwarded.push(ti);
                        }
                    }
                }
                Event::Key {
                    key,
                    physical_key,
                    pressed,
                    repeat,
                    ..
                } => {
                    if *repeat {
                        continue;
                    }
                    let logical_key = *key;
                    let phys_key = physical_key.unwrap_or(logical_key);
                    if self.is_hud_owned_key(logical_key) || self.is_hud_owned_key(phys_key) {
                        continue;
                    }
                    if let Some(code) = egui_key_to_input_code(phys_key) {
                        if *pressed {
                            if !hud_blocks_world_keyboard {
                                self.world_keys_held.insert(code.to_owned());
                                let ti = TacticalInput::Raw {
                                    event: RawInput::Key {
                                        code: code.to_owned(),
                                        down: true,
                                    },
                                };
                                sim.push(ti.clone());
                                forwarded.push(ti);
                            }
                        } else if self.world_keys_held.remove(code) {
                            let ti = TacticalInput::Raw {
                                event: RawInput::Key {
                                    code: code.to_owned(),
                                    down: false,
                                },
                            };
                            sim.push(ti.clone());
                            forwarded.push(ti);
                        }
                    }
                }
                _ => {}
            }
        }

        self.keyboard_was_captured = hud_blocks_world_keyboard;
        self.context_menu_was_open = report.context_menu_open;

        (
            output,
            PendingHudFrame {
                frame: report,
                forwarded_world_inputs: forwarded,
                bus_len_before,
                scale,
            },
        )
    }

    /// Phase 2 of a unified frame: build the post-tick report & refreshed UI snapshot after
    /// `TacticalSim` has stepped on this tick.
    pub fn finish_frame(
        &self,
        sim: &TacticalSim,
        pending: PendingHudFrame,
    ) -> TacticalHudStepReport {
        let sim_events_emitted = if pending.bus_len_before <= sim.bus.log.len() {
            sim.bus.log[pending.bus_len_before..].to_vec()
        } else {
            Vec::new()
        };
        let snapshot_after = project_snapshot_scaled(
            sim,
            &self.ui.strings,
            self.ui.locale,
            pending.scale,
            &self.narrative_log,
        );
        TacticalHudStepReport {
            frame: pending.frame,
            tick_after: sim.tick,
            forwarded_world_inputs: pending.forwarded_world_inputs,
            sim_events_emitted,
            snapshot_after,
        }
    }

    fn begin_session_frame(
        &mut self,
        session: &mut TacticalSession,
        input: egui::RawInput,
        physical: [u32; 2],
        scale: f32,
    ) -> (egui::FullOutput, PendingHudFrame) {
        let ground = BundleGround(&session.play.bundle);
        let world = World {
            ground: &ground,
            collision: &session.play.collision,
            bounds: None,
        };
        self.begin_frame(&mut session.sim, &world, input, physical, scale)
    }

    /// Run one full fixed tick on a real [`TacticalSession`] through the unified HUD input seam.
    pub fn step_session(
        &mut self,
        session: &mut TacticalSession,
        input: egui::RawInput,
        physical: [u32; 2],
        scale: f32,
    ) -> (egui::FullOutput, TacticalHudStepReport) {
        let (output, pending) = self.begin_session_frame(session, input, physical, scale);
        let h = session.sim.tick_s();
        session.step();
        session.present(h);
        let report = self.finish_frame(&session.sim, pending);
        (output, report)
    }

    /// Advance a real [`TacticalSession`] by real elapsed `dt` (for native interactive windows)
    /// through the exact same unified HUD input seam.
    pub fn step_session_with_dt(
        &mut self,
        session: &mut TacticalSession,
        input: egui::RawInput,
        physical: [u32; 2],
        scale: f32,
        dt: f32,
    ) -> (egui::FullOutput, TacticalHudStepReport) {
        let (output, pending) = self.begin_session_frame(session, input, physical, scale);
        let h = session.sim.tick_s();
        let ticks = ((dt.clamp(0.0, 0.1) / h).round() as u32).clamp(1, 8);
        for _ in 0..ticks {
            session.step();
        }
        session.present(h * ticks as f32);
        let report = self.finish_frame(&session.sim, pending);
        (output, report)
    }
}

/// Map non-HUD `egui::Key` values to `agf-input-map/0.1` physical key codes (camera pan/rotate/recenter).
pub fn egui_key_to_input_code(key: Key) -> Option<&'static str> {
    Some(match key {
        Key::W => "KeyW",
        Key::A => "KeyA",
        Key::S => "KeyS",
        Key::D => "KeyD",
        Key::Q => "KeyQ",
        Key::E => "KeyE",
        Key::F => "KeyF",
        Key::R => "KeyR",
        Key::Z => "KeyZ",
        Key::X => "KeyX",
        Key::C => "KeyC",
        Key::V => "KeyV",
        Key::B => "KeyB",
        Key::N => "KeyN",
        Key::ArrowUp => "ArrowUp",
        Key::ArrowDown => "ArrowDown",
        Key::ArrowLeft => "ArrowLeft",
        Key::ArrowRight => "ArrowRight",
        Key::Home => "Home",
        Key::Escape => "Escape",
        Key::Enter => "Enter",
        Key::Space => "Space",
        Key::Tab => "Tab",
        Key::Num1 => "Digit1",
        Key::Num2 => "Digit2",
        Key::Num3 => "Digit3",
        Key::Num4 => "Digit4",
        Key::Num5 => "Digit5",
        Key::Num6 => "Digit6",
        Key::Num7 => "Digit7",
        Key::Num8 => "Digit8",
        Key::Num9 => "Digit9",
        _ => return None,
    })
}

// =============================================================================
// Offscreen 3D portrait hook for real TacticalSession party members
// =============================================================================

const PORTRAIT_SIZE: [u32; 2] = [192, 192];

/// Render offscreen 3D portraits for the real party actors in `session` via `agf-render::Renderer`.
pub fn render_party_portraits(
    instance: &wgpu::Instance,
    session: &TacticalSession,
) -> Result<Vec<(String, PortraitImage)>> {
    let gpu = Graphics::connect(instance, None).context("GPU_UNAVAILABLE (party portraits)")?;
    let mut pr = Renderer::with_samples(gpu, PORTRAIT_SIZE, None, 4).or_else(|_| {
        let gpu = Graphics::connect(instance, None)?;
        Renderer::new(gpu, PORTRAIT_SIZE, None)
    })?;
    pr.environment = Some(agf_render::Environment {
        azimuth: std::f32::consts::PI + 0.35,
        elevation: -0.45,
        illuminance: 6.5,
        ambient: 2.2,
        shadows: false,
    });
    let mut light_ext = agf_render::SceneLightingExt::default();
    light_ext.lights.push(agf_render::PointLight {
        pos: [0.9, 1.8, -1.9],
        color: [1.0, 0.94, 0.84],
        intensity: 10.0,
        range: 14.0,
        ..Default::default()
    });
    light_ext.lights.push(agf_render::PointLight {
        pos: [-1.2, 1.5, -1.4],
        color: [0.72, 0.86, 1.0],
        intensity: 5.5,
        range: 14.0,
        ..Default::default()
    });
    pr.set_lighting_ext(light_ext);

    let palettes: &[([f32; 4], [f64; 4], f32)] = &[
        ([1.0, 0.90, 0.80, 1.0], [0.16, 0.14, 0.13, 1.0], 0.24),
        ([0.82, 0.98, 0.88, 1.0], [0.11, 0.17, 0.16, 1.0], -0.26),
        ([0.84, 0.89, 1.00, 1.0], [0.13, 0.15, 0.22, 1.0], 0.14),
    ];

    let shapes = &session.play.bundle.world.scene.shapes;
    let actors = &session.play.bundle.world.actors;
    let mut out = Vec::new();
    for (idx, member) in session.sim.members.iter().enumerate() {
        let (tint, backdrop, yaw) = palettes[idx % palettes.len()];
        let mesh = actors
            .iter()
            .find(|a| a.id == member.id)
            .and_then(|a| shapes.get(a.shape_index))
            .and_then(|sh| sh.placement.mesh.clone());

        let (scene, focus, dist) = if let Some(mesh) = mesh {
            let [lo, hi] = mesh.bounds;
            let height = (hi[1] - lo[1]).max(0.5);
            let cx = (lo[0] + hi[0]) * 0.5;
            let cz = (lo[2] + hi[2]) * 0.5;
            let model = Mat4::from_translation(Vec3::new(-cx, -lo[1], -cz));
            let s = Scene {
                visibility: None,
                bounds: [-2.0, -2.0, 2.0, 2.0],
                shapes: Arc::from([Shape {
                    placement: Placement {
                        mesh: Some(mesh),
                        model,
                        ..Default::default()
                    },
                    min: lo,
                    max: hi,
                    color: tint,
                    object: Some(member.id.clone()),
                    cell: None,
                }]),
            };
            (s, [0.0, height * 0.72, 0.0], height * 1.15)
        } else {
            let s = Scene {
                visibility: None,
                bounds: [-2.0, -2.0, 2.0, 2.0],
                shapes: Arc::from([
                    Shape {
                        placement: Placement::default(),
                        min: [-0.36, 0.0, -0.24],
                        max: [0.36, 0.96, 0.24],
                        color: tint,
                        object: Some(member.id.clone()),
                        cell: None,
                    },
                    Shape {
                        placement: Placement::default(),
                        min: [-0.20, 0.98, -0.20],
                        max: [0.20, 1.44, 0.20],
                        color: [tint[0], tint[1] * 0.94, tint[2] * 0.88, 1.0],
                        object: Some(format!("{}_head", member.id)),
                        cell: None,
                    },
                ]),
            };
            (s, [0.0, 1.05, 0.0], 1.75)
        };

        let img = render_actor_portrait_offscreen(&mut pr, &scene, focus, dist, yaw, backdrop)?;
        out.push((member.id.clone(), img));
    }
    Ok(out)
}

// =============================================================================
// Offscreen live HUD demo (`agf tactical hud-demo`)
// =============================================================================

struct HudDemoArgs {
    file: PathBuf,
    out: PathBuf,
    size: [u32; 2],
    quality: Option<String>,
    script_ground_cursor: bool,
    script_action_menu: bool,
    free_text_log: Option<PathBuf>,
}

impl HudDemoArgs {
    fn make_hud(&self) -> Result<TacticalHudHost> {
        let mut hud = TacticalHudHost::default_demo(Locale::ZhCn);
        if let Some(log_path) = &self.free_text_log {
            hud.set_free_text_sink(Box::new(JsonlFreeTextSink::open(log_path)?));
        }
        #[cfg(not(feature = "script"))]
        {
            if self.script_ground_cursor {
                anyhow::bail!("--script-ground-cursor requires the script feature");
            }
            if self.script_action_menu {
                anyhow::bail!("--script-action-menu requires the script feature");
            }
            return Ok(hud);
        }
        #[cfg(feature = "script")]
        {
            if self.script_ground_cursor {
                use crate::ui::tactical::ground_cursor_policy::GroundCursorPolicy;

                match GroundCursorPolicy::bundled() {
                    Ok(policy) => hud.ui.ground_cursor_policy = Some(policy),
                    Err(err) => eprintln!("ground cursor policy: {err:#}; using Rust"),
                }
            }
            Ok(hud)
        }
    }

    fn attach_sim_policies(&self, sim: &mut TacticalSim) -> Result<()> {
        if !self.script_action_menu {
            return Ok(());
        }
        #[cfg(feature = "script")]
        {
            use crate::ui::tactical::action_menu_policy::ActionMenuPolicy;

            match ActionMenuPolicy::bundled() {
                Ok(policy) => sim.set_action_policy(Box::new(policy)),
                Err(err) => eprintln!("action menu policy: {err:#}; using Rust"),
            }
            Ok(())
        }
        #[cfg(not(feature = "script"))]
        {
            let _ = sim;
            anyhow::bail!("--script-action-menu requires the script feature");
        }
    }
}

fn parse_hud_args(args: &[String]) -> Result<HudDemoArgs> {
    let mut a = HudDemoArgs {
        file: default_tactical_file(),
        out: PathBuf::from("tactical-hud-demo"),
        size: [1920, 1080],
        quality: None,
        script_ground_cursor: false,
        script_action_menu: false,
        free_text_log: None,
    };
    let mut it = args.iter();
    while let Some(x) = it.next() {
        let mut next = || it.next().cloned().with_context(|| format!("{x} needs a value"));
        match x.as_str() {
            "--out" => a.out = PathBuf::from(next()?),
            "--size" => {
                let v = next()?;
                let (w, h) = v.split_once('x').context("--size WxH")?;
                a.size = [w.parse()?, h.parse()?];
            }
            "--quality" => a.quality = Some(next()?),
            "--script-ground-cursor" => a.script_ground_cursor = true,
            "--script-action-menu" => a.script_action_menu = true,
            "--free-text-log" => a.free_text_log = Some(PathBuf::from(next()?)),
            f if !f.starts_with("--") => a.file = PathBuf::from(f),
            f => anyhow::bail!("unknown option {f}"),
        }
    }
    Ok(a)
}

fn make_raw_input(physical: [u32; 2], scale: f32, time_secs: f64, events: Vec<Event>) -> egui::RawInput {
    let logical = EguiVec2::new(physical[0] as f32 / scale, physical[1] as f32 / scale);
    egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, logical)),
        time: Some(time_secs),
        predicted_dt: 1.0 / 60.0,
        events,
        focused: true,
        ..Default::default()
    }
}

fn sha256_file(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path)?;
    Ok(format!("{:x}", Sha256::digest(&bytes)))
}

fn save_review_jpeg(img: &image::RgbaImage, path: &Path, max_long_edge: u32, quality: u8) -> Result<[u32; 2]> {
    let (w, h) = img.dimensions();
    let long = w.max(h);
    let resized = if long > max_long_edge {
        let s = max_long_edge as f32 / long as f32;
        let nw = ((w as f32 * s).round() as u32).max(1);
        let nh = ((h as f32 * s).round() as u32).max(1);
        image::imageops::resize(img, nw, nh, image::imageops::FilterType::Lanczos3)
    } else {
        img.clone()
    };
    let (rw, rh) = resized.dimensions();
    let rgb = image::DynamicImage::ImageRgba8(resized).to_rgb8();
    let mut out = std::fs::File::create(path)?;
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
    enc.encode_image(&rgb)?;
    Ok([rw, rh])
}

/// Offscreen real `TacticalSession` + `TacticalHudHost` local demo: exercises real `egui`
/// hit-testing, world picking, same-tick `TacticalSim` updates, zero double-firing, and 1440p DPI
/// scaling on `castle-tactical.tactical.json`.
pub fn run_hud_demo(args: &[String]) -> Result<Value> {
    let a = parse_hud_args(args)?;
    let mut hud = a.make_hud()?;
    std::fs::create_dir_all(&a.out)?;
    let t0 = Instant::now();
    let mut session = TacticalSession::load(&a.file, false, &|m| eprintln!("agf tactical hud-demo: {m}"))?;
    a.attach_sim_policies(&mut session.sim)?;
    let play_file = a.file.parent().unwrap_or(Path::new(".")).join(&session.desc.play);
    let mut popts = vec![play_file.display().to_string()];
    if let Some(q) = &a.quality {
        popts.extend(["--quality".into(), q.clone()]);
    }
    let opts = crate::play::parse(&popts)?;

    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect_for_timing(&instance, None).context("GPU_UNAVAILABLE")?;
    let adapter_info = gpu.adapter.get_info();
    let samples = opts
        .cfg
        .quality
        .presets
        .get(&opts.quality_name())
        .map_or(4, |q| q.samples);
    let mut renderer = Renderer::with_samples(gpu, a.size, None, samples)?;
    let _ = crate::play::app::prepare_renderer(&mut renderer, &mut session.play, &opts)?;

    session.sim.push(TacticalInput::Viewport {
        width: a.size[0] as f32,
        height: a.size[1] as f32,
    });
    session.play.bundle.world.scatter_eye_reset();
    session.step();
    session.present(session.sim.tick_s());

    if let Ok(portraits) = render_party_portraits(&instance, &session) {
        for (id, img) in portraits {
            hud.insert_portrait(id, img);
        }
    }
    hud.push_narrative("init-1", "抵达城堡外道。点选角色、地面或目标以验证本地战术交互闭环。", false);

    let mut clock = 0.0f64;
    let step_discard = |hud: &mut TacticalHudHost,
                            session: &mut TacticalSession,
                            phys: [u32; 2],
                            scale: f32,
                            clock: &mut f64,
                            events: Vec<Event>|
     -> TacticalHudStepReport {
        *clock += 0.05;
        let (out, rep) = hud.step_session(session, make_raw_input(phys, scale, *clock, events), phys, scale);
        hud.retain_unused_output(out);
        rep
    };

    // Warm up HUD layout (two settle frames so egui Area rects and portraits upload cleanly).
    let _ = step_discard(&mut hud, &mut session, a.size, 1.0, &mut clock, vec![]);
    let warm = step_discard(&mut hud, &mut session, a.size, 1.0, &mut clock, vec![]);

    // Capture 1: Same camera WITH real wired HUD (`TacticalSession` + `TacticalHudHost`).
    clock += 0.05;
    let (out1, rep1) = hud.step_session(
        &mut session,
        make_raw_input(a.size, 1.0, clock, vec![]),
        a.size,
        1.0,
    );
    // Draw the world-only baseline from the identical post-tick session and camera.
    let comparison_camera = session.pose().camera(Mode::Diorama, a.size);
    let comparison_tick = session.sim.tick;
    for _ in 0..2 {
        let tk = draw(&mut renderer, &session)?;
        renderer.gpu.wait(tk)?;
    }
    let cap_before = renderer.capture()?;
    let img_before = image::RgbaImage::from_raw(cap_before.size[0], cap_before.size[1], cap_before.pixels)
        .context("before capture rgba")?;
    let tk1 = draw_with_ui(&mut renderer, &session, Some((&hud.ctx, out1)), None)?;
    renderer.gpu.wait(tk1)?;
    let cap1 = renderer.capture()?;
    let img_hud_init = image::RgbaImage::from_raw(cap1.size[0], cap1.size[1], cap1.pixels)
        .context("hud init rgba")?;

    // Close controls card with F1 so the full 3D tactical viewport is unobstructed for gameplay steps.
    let _ = step_discard(
        &mut hud,
        &mut session,
        a.size,
        1.0,
        &mut clock,
        vec![Event::Key {
            key: Key::F1,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    let _ = step_discard(
        &mut hud,
        &mut session,
        a.size,
        1.0,
        &mut clock,
        vec![Event::Key {
            key: Key::F1,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );

    // Step 2: Real egui HUD portrait click (`companion`) -> verify NO world click leak & same-tick snapshot update!
    let companion_portrait = warm
        .frame
        .portrait_centers
        .iter()
        .find(|(id, _)| id == "companion")
        .map(|(_, p)| *p)
        .context("companion portrait center missing")?;
    let p2_down = step_discard(
        &mut hud,
        &mut session,
        a.size,
        1.0,
        &mut clock,
        vec![
            Event::PointerMoved(companion_portrait),
            Event::PointerButton {
                pos: companion_portrait,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    let portrait_click_tick = session.sim.tick;
    clock += 0.05;
    let (out2, p2_up) = hud.step_session(
        &mut session,
        make_raw_input(
            a.size,
            1.0,
            clock,
            vec![
                Event::PointerMoved(companion_portrait),
                Event::PointerButton {
                    pos: companion_portrait,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                },
            ],
        ),
        a.size,
        1.0,
    );
    let portrait_click_leaked_mouse = p2_down
        .forwarded_world_inputs
        .iter()
        .chain(&p2_up.forwarded_world_inputs)
        .any(|i| matches!(i, TacticalInput::Raw { event: RawInput::MouseButton { .. } }));
    let portrait_selection_ticks: Vec<_> = p2_down
        .sim_events_emitted
        .iter()
        .chain(&p2_up.sim_events_emitted)
        .filter_map(|(tick, e)| matches!(e, TacticalEvent::SelectionChanged { .. }).then_some(*tick))
        .collect();
    anyhow::ensure!(p2_up.frame.pointer_over_hud, "portrait click must hit HUD");
    anyhow::ensure!(!portrait_click_leaked_mouse, "portrait click leaked MouseButton to world");
    anyhow::ensure!(
        portrait_selection_ticks == [portrait_click_tick],
        "expected exactly one SelectionChanged at portrait release tick {portrait_click_tick}, got {portrait_selection_ticks:?}"
    );
    anyhow::ensure!(
        p2_up.snapshot_after.selected_actor_ids == vec!["companion"],
        "snapshot did not switch to companion on same tick: {:?}",
        p2_up.snapshot_after.selected_actor_ids
    );
    let tk2 = draw_with_ui(&mut renderer, &session, Some((&hud.ctx, out2)), None)?;
    renderer.gpu.wait(tk2)?;
    let cap2 = renderer.capture()?;
    let img_portrait_click = image::RgbaImage::from_raw(cap2.size[0], cap2.size[1], cap2.pixels)
        .context("portrait click rgba")?;

    // Step 3: Real 3D world ground click (projected reachable ground point -> physical pick -> same-tick move).
    let leader_feet = session.sim.member("companion").map(|m| m.feet()).unwrap_or(Vec3::ZERO);
    let move_goal = session
        .nav
        .sample(leader_feet + Vec3::new(-4.5, 0.0, 5.5), 3.0)
        .unwrap_or(leader_feet + Vec3::new(-3.0, 0.0, 4.0));
    let ground_phys = session
        .sim
        .view()
        .project(move_goal)
        .context("move_goal must project inside viewport")?;
    let ground_pos = Pos2::new(ground_phys.x, ground_phys.y);
    let hover_rep = step_discard(
        &mut hud,
        &mut session,
        a.size,
        1.0,
        &mut clock,
        vec![Event::PointerMoved(ground_pos)],
    );
    // A native redraw can deliver press and release together. Exercise that same batch offscreen.
    let click_tick = session.sim.tick;
    let world_click = step_discard(
        &mut hud,
        &mut session,
        a.size,
        1.0,
        &mut clock,
        vec![
            Event::PointerMoved(ground_pos),
            Event::PointerButton {
                pos: ground_pos,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            Event::PointerButton {
                pos: ground_pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    let world_move_ticks: Vec<_> = world_click
        .sim_events_emitted
        .iter()
        .filter_map(|(tick, e)| matches!(e, TacticalEvent::MoveOrdered { .. }).then_some(*tick))
        .collect();
    let world_click_was_ground = matches!(session.sim.last_pick, Some(PickHit::Ground { .. }));
    anyhow::ensure!(!hover_rep.frame.pointer_over_hud && !world_click.frame.pointer_over_hud, "world ground point overlapped HUD");
    anyhow::ensure!(world_click_was_ground, "world click did not pick ground: {:?}", session.sim.last_pick);
    anyhow::ensure!(world_move_ticks == [click_tick], "expected exactly one MoveOrdered at click tick {click_tick}, got {world_move_ticks:?}");
    // Advance 18 ticks so movement and path ribbon are clearly visible.
    for _ in 0..18 {
        let _ = step_discard(&mut hud, &mut session, a.size, 1.0, &mut clock, vec![Event::PointerMoved(ground_pos)]);
    }
    clock += 0.05;
    let (out3, _rep3) = hud.step_session(
        &mut session,
        make_raw_input(a.size, 1.0, clock, vec![Event::PointerMoved(ground_pos)]),
        a.size,
        1.0,
    );
    let tk3 = draw_with_ui(&mut renderer, &session, Some((&hud.ctx, out3)), None)?;
    renderer.gpu.wait(tk3)?;
    let cap3 = renderer.capture()?;
    let img_world_move = image::RgbaImage::from_raw(cap3.size[0], cap3.size[1], cap3.pixels)
        .context("world move rgba")?;

    // Step 4: Hold-Alt highlight across 4 consecutive ticks (proves ZERO flicker + aligned nameplates).
    let mut alt_held_ticks = 0u32;
    let mut out4 = None;
    let mut rep4 = None;
    for k in 0..4 {
        clock += 0.05;
        let (o, r) = hud.step_session(
            &mut session,
            make_raw_input(
                a.size,
                1.0,
                clock,
                vec![
                    Event::ModifiersChanged(Modifiers::ALT),
                    Event::PointerMoved(ground_pos),
                ],
            ),
            a.size,
            1.0,
        );
        if session.sim.highlight_all && r.frame.highlight_active {
            alt_held_ticks += 1;
        }
        if k == 3 {
            out4 = Some(o);
            rep4 = Some(r);
        } else {
            hud.retain_unused_output(o);
        }
    }
    anyhow::ensure!(alt_held_ticks == 4, "Alt highlight flickered ({alt_held_ticks}/4 ticks active)");
    let rep4 = rep4.unwrap();
    let tk4 = draw_with_ui(&mut renderer, &session, Some((&hud.ctx, out4.unwrap())), None)?;
    renderer.gpu.wait(tk4)?;
    let cap4 = renderer.capture()?;
    let img_highlight = image::RgbaImage::from_raw(cap4.size[0], cap4.size[1], cap4.pixels)
        .context("highlight rgba")?;

    // Release Alt and click hotbar `jump` slot (targeting mode via real egui click).
    let _ = step_discard(
        &mut hud,
        &mut session,
        a.size,
        1.0,
        &mut clock,
        vec![Event::ModifiersChanged(Modifiers::NONE)],
    );
    let jump_slot = rep4
        .frame
        .hotbar_slot_centers
        .iter()
        .find(|(id, _)| id == "jump")
        .map(|(_, p)| *p)
        .context("jump hotbar slot missing")?;
    let _ = step_discard(
        &mut hud,
        &mut session,
        a.size,
        1.0,
        &mut clock,
        vec![
            Event::PointerMoved(jump_slot),
            Event::PointerButton {
                pos: jump_slot,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    let _ = step_discard(
        &mut hud,
        &mut session,
        a.size,
        1.0,
        &mut clock,
        vec![
            Event::PointerMoved(jump_slot),
            Event::PointerButton {
                pos: jump_slot,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    let targeting_active = session.sim.targeting.as_ref().is_some_and(|t| t.action.id == "jump");
    anyhow::ensure!(targeting_active, "clicking jump hotbar slot did not enter jump targeting");

    // Step 5: 1440p DPI capture (`2560x1440`, `scale = 1.5`) — verify logical->physical world pick
    // alignment and logical interactable projection at 1.5x DPI!
    let size_1440 = [2560u32, 1440u32];
    let scale_1440 = 1.5f32;
    renderer.resize(size_1440)?;
    // Cancel targeting first via Esc (owned by HUD -> 1 cancel event, no double fire)
    let esc_rep = step_discard(
        &mut hud,
        &mut session,
        size_1440,
        scale_1440,
        &mut clock,
        vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    let _ = step_discard(
        &mut hud,
        &mut session,
        size_1440,
        scale_1440,
        &mut clock,
        vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    anyhow::ensure!(session.sim.targeting.is_none(), "Esc did not cancel targeting at 1440p");
    let cancel_count = esc_rep
        .sim_events_emitted
        .iter()
        .filter(|(_, e)| matches!(e, TacticalEvent::TargetingCancelled { .. }))
        .count();
    anyhow::ensure!(cancel_count == 1, "expected 1 TargetingCancelled, got {cancel_count}");

    // Project a ground point at 2560x1440, convert to logical (px / 1.5), hover with Alt held.
    let dpi_feet = session.sim.member("companion").map(|m| m.feet()).unwrap_or(Vec3::ZERO);
    let dpi_goal = session
        .nav
        .sample(dpi_feet + Vec3::new(3.0, 0.0, 3.0), 3.0)
        .unwrap_or(dpi_feet + Vec3::new(2.0, 0.0, 2.0));
    let dpi_phys = session
        .sim
        .view()
        .project(dpi_goal)
        .context("1440p goal must project inside 2560x1440 viewport")?;
    let dpi_logical = Pos2::new(dpi_phys.x / scale_1440, dpi_phys.y / scale_1440);
    let _ = step_discard(
        &mut hud,
        &mut session,
        size_1440,
        scale_1440,
        &mut clock,
        vec![
            Event::ModifiersChanged(Modifiers::ALT),
            Event::PointerMoved(dpi_logical),
        ],
    );
    clock += 0.05;
    let (out5, rep5) = hud.step_session(
        &mut session,
        make_raw_input(
            size_1440,
            scale_1440,
            clock,
            vec![
                Event::ModifiersChanged(Modifiers::ALT),
                Event::PointerMoved(dpi_logical),
            ],
        ),
        size_1440,
        scale_1440,
    );
    let dpi_pick_ok = matches!(session.sim.last_pick, Some(PickHit::Ground { .. }));
    let logical_w = size_1440[0] as f32 / scale_1440;
    let logical_h = size_1440[1] as f32 / scale_1440;
    let dpi_pixels_per_point = out5.pixels_per_point;
    let dpi_labels_in_logical = rep5
        .snapshot_after
        .interactables_in_view
        .iter()
        .all(|i| i.screen_pos[0] >= 0.0 && i.screen_pos[0] <= logical_w && i.screen_pos[1] >= 0.0 && i.screen_pos[1] <= logical_h);
    anyhow::ensure!(dpi_pick_ok, "1440p DPI logical->physical pick failed: {:?}", session.sim.last_pick);
    anyhow::ensure!(dpi_pixels_per_point == scale_1440, "1440p egui output scale: expected {scale_1440}, got {dpi_pixels_per_point}");
    anyhow::ensure!(!rep5.snapshot_after.interactables_in_view.is_empty(), "1440p fixture has no visible interactable label anchors");
    anyhow::ensure!(dpi_labels_in_logical, "1440p DPI projected interactables exceeded logical rect");
    let tk5 = draw_with_ui(&mut renderer, &session, Some((&hud.ctx, out5)), None)?;
    renderer.gpu.wait(tk5)?;
    let cap5 = renderer.capture()?;
    let img_1440p = image::RgbaImage::from_raw(cap5.size[0], cap5.size[1], cap5.pixels)
        .context("1440p rgba")?;

    // Release GPU slot BEFORE resizing / JPEG encoding.
    drop(renderer);
    agf_render::gpu_ticket::release();

    // Save review JPEGs (long edge <= 2000 px, q=88).
    let files = [
        ("00-before-world-only.jpg", &img_before),
        ("01-hud-wired-initial.jpg", &img_hud_init),
        ("02-hud-portrait-click.jpg", &img_portrait_click),
        ("03-world-ground-click-move.jpg", &img_world_move),
        ("04-alt-highlight.jpg", &img_highlight),
        ("05-dpi-1440p-zh.jpg", &img_1440p),
    ];
    let mut saved = Vec::new();
    for (name, img) in &files {
        let p = a.out.join(name);
        let dims = save_review_jpeg(img, &p, 2000, 88)?;
        saved.push(json!({
            "file": name,
            "size": dims,
            "sha256": sha256_file(&p)?,
        }));
    }

    // Build side-by-side comparison sheet (same camera: before world-only vs after HUD wired),
    // long edge <= 2000 px, q=88.
    let tw = 960u32;
    let th = 540u32;
    let gap = 12u32;
    let mut comp = image::RgbaImage::from_pixel(
        tw * 2 + gap * 3,
        th + gap * 2,
        image::Rgba([16, 18, 24, 255]),
    );
    let left_small = image::imageops::resize(&img_before, tw, th, image::imageops::FilterType::Lanczos3);
    let right_small = image::imageops::resize(&img_hud_init, tw, th, image::imageops::FilterType::Lanczos3);
    image::imageops::overlay(&mut comp, &left_small, i64::from(gap), i64::from(gap));
    image::imageops::overlay(&mut comp, &right_small, i64::from(tw + gap * 2), i64::from(gap));
    let comp_path = a.out.join("comparison-t2-hud-wiring.jpg");
    let comp_dims = save_review_jpeg(&comp, &comp_path, 2000, 88)?;

    let build = agf_core::build_stamp::json();
    let report = json!({
        "kind": "tactical-hud-demo",
        "scope": "local_demo_only",
        "formal_backend_claimed": false,
        "ime_window_tested": false,
        "wall_s": t0.elapsed().as_secs_f64(),
        "adapter": {
            "name": adapter_info.name,
            "backend": format!("{:?}", adapter_info.backend),
        },
        "build": build,
        "checks": {
            "portrait_click_over_hud": p2_up.frame.pointer_over_hud,
            "portrait_click_leaked_mouse": portrait_click_leaked_mouse,
            "portrait_selection_events": portrait_selection_ticks.len(),
            "portrait_click_tick": portrait_click_tick,
            "portrait_selection_ticks": portrait_selection_ticks,
            "portrait_selected_after": p2_up.snapshot_after.selected_actor_ids,
            "world_ground_click_picked_ground": world_click_was_ground,
            "world_ground_click_move_orders": world_move_ticks.len(),
            "world_ground_click_tick": click_tick,
            "world_ground_click_move_ticks": world_move_ticks,
            "world_ground_click_batched_edges": true,
            "world_move_latencies_ticks": session.sim.latencies,
            "alt_highlight_consecutive_ticks": alt_held_ticks,
            "hotbar_jump_targeting_entered": targeting_active,
            "esc_cancel_events": cancel_count,
            "dpi_1440p_size": size_1440,
            "dpi_1440p_scale": scale_1440,
            "dpi_1440p_pixels_per_point": dpi_pixels_per_point,
            "dpi_1440p_logical_pick_ground": dpi_pick_ok,
            "dpi_1440p_labels_in_logical_rect": dpi_labels_in_logical,
            "dpi_1440p_interactables_in_view": rep5.snapshot_after.interactables_in_view.len(),
            "hud_initial_controls_open": rep1.frame.controls_card_open,
            "commands_resent": session.sim.tracker.resends,
        },
        "comparison_sheet": {
            "file": "comparison-t2-hud-wiring.jpg",
            "size": comp_dims,
            "sha256": sha256_file(&comp_path)?,
            "left": "00-before-world-only.jpg",
            "right": "01-hud-wired-initial.jpg",
            "shared_view": {
                "tick": comparison_tick,
                "viewport_px": a.size,
                "eye": comparison_camera.eye,
                "view_projection": comparison_camera.matrix(),
            },
        },
        "captures": saved,
        "diagnostics": session.diagnostics,
    });
    std::fs::write(a.out.join("report.json"), serde_json::to_vec_pretty(&report)?)?;
    Ok(json!({
        "kind": "tactical-hud-demo",
        "ok": true,
        "captures": saved.len(),
        "comparison_sheet": "comparison-t2-hud-wiring.jpg",
        "checks": report["checks"],
    }))
}

// =============================================================================
// Native window host (`agf tactical play`) — shares TacticalHudHost 1:1
// =============================================================================

struct TacticalWindowGfx {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
    egui: egui_winit::State,
}

struct TacticalWindowApp {
    args: HudDemoArgs,
    gfx: Option<TacticalWindowGfx>,
    session: Option<TacticalSession>,
    hud: TacticalHudHost,
    last: Instant,
    ime_allowed: bool,
    error: Option<anyhow::Error>,
}

impl ApplicationHandler for TacticalWindowApp {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let res: Result<()> = (|| {
            let mut session =
                TacticalSession::load(&self.args.file, true, &|m| eprintln!("agf tactical play: {m}"))?;
            self.args.attach_sim_policies(&mut session.sim)?;
            let play_file = self.args.file.parent().unwrap_or(Path::new(".")).join(&session.desc.play);
            let mut popts = vec![play_file.display().to_string()];
            if let Some(q) = &self.args.quality {
                popts.extend(["--quality".into(), q.clone()]);
            }
            let opts = crate::play::parse(&popts)?;
            let window = Arc::new(events.create_window(
                Window::default_attributes()
                    .with_title("AGF Tactical Demo")
                    .with_inner_size(PhysicalSize::new(self.args.size[0], self.args.size[1]))
                    .with_active(true),
            )?);
            window.set_ime_allowed(false);
            let instance = agf_render::instance(
                wgpu::InstanceDescriptor::new_with_display_handle(Box::new(
                    events.owned_display_handle(),
                )),
            );
            let surface = instance.create_surface(window.clone())?;
            let gpu = Graphics::connect_for_timing(&instance, Some(&surface))
                .or_else(|_| Graphics::connect(&instance, Some(&surface)))?;
            let phys = window.inner_size();
            let config = surface
                .get_default_config(&gpu.adapter, phys.width.max(1), phys.height.max(1))
                .context("no SDR surface configuration")?;
            surface.configure(&gpu.device, &config);
            let samples = opts
                .cfg
                .quality
                .presets
                .get(&opts.quality_name())
                .map_or(4, |q| q.samples);
            let mut renderer = Renderer::with_samples(
                gpu,
                [config.width, config.height],
                Some(config.format),
                samples,
            )?;
            let _ = crate::play::app::prepare_renderer(&mut renderer, &mut session.play, &opts)?;
            if let Ok(portraits) = render_party_portraits(&instance, &session) {
                for (id, img) in portraits {
                    self.hud.insert_portrait(id, img);
                }
            }
            let egui = egui_winit::State::new(
                self.hud.ctx.clone(),
                egui::ViewportId::ROOT,
                &*window,
                Some(window.scale_factor() as f32),
                window.theme(),
                None,
            );
            window.request_redraw();
            self.session = Some(session);
            self.gfx = Some(TacticalWindowGfx {
                window,
                surface,
                config,
                renderer,
                egui,
            });
            self.last = Instant::now();
            Ok(())
        })();
        if let Err(e) = res {
            self.error = Some(e);
            events.exit();
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(gfx) = self.gfx.as_mut() else { return };
        if gfx.window.id() != id {
            return;
        }
        let _ = gfx.egui.on_window_event(&gfx.window, &event);
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                let dt = (now - self.last).as_secs_f32();
                self.last = now;
                let phys = gfx.window.inner_size();
                if phys.width == 0 || phys.height == 0 {
                    return;
                }
                let size = [phys.width, phys.height];
                if size != gfx.renderer.size {
                    gfx.config.width = size[0];
                    gfx.config.height = size[1];
                    gfx.surface.configure(&gfx.renderer.gpu.device, &gfx.config);
                    if let Err(e) = gfx.renderer.resize(size) {
                        self.error = Some(e);
                        events.exit();
                        return;
                    }
                }
                let scale = gfx.window.scale_factor() as f32;
                let raw = gfx.egui.take_egui_input(&gfx.window);
                let Some(session) = self.session.as_mut() else { return };
                let (output, rep) = self.hud.step_session_with_dt(session, raw, size, scale, dt);
                if rep.frame.free_text_focused != self.ime_allowed {
                    self.ime_allowed = rep.frame.free_text_focused;
                    gfx.window.set_ime_allowed(self.ime_allowed);
                }
                gfx.egui
                    .handle_platform_output(&gfx.window, output.platform_output.clone());
                let frame = match gfx.surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(f)
                    | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
                    wgpu::CurrentSurfaceTexture::Outdated => {
                        gfx.surface.configure(&gfx.renderer.gpu.device, &gfx.config);
                        self.hud.retain_unused_output(output);
                        return;
                    }
                    _ => {
                        self.hud.retain_unused_output(output);
                        return;
                    }
                };
                let target = frame.texture.create_view(&Default::default());
                if let Err(e) =
                    draw_with_ui(&mut gfx.renderer, session, Some((&self.hud.ctx, output)), Some(&target))
                {
                    self.error = Some(e);
                    events.exit();
                    return;
                }
                gfx.window.pre_present_notify();
                gfx.renderer.gpu.queue.present(frame);
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
        events.set_control_flow(ControlFlow::Poll);
    }
}

/// Interactive native window for local tactical demo (shares [`TacticalHudHost`] 1:1 with offscreen).
pub fn run_window(args: &[String]) -> Result<Value> {
    let a = parse_hud_args(args)?;
    let hud = a.make_hud()?;
    let event_loop = EventLoop::new()?;
    let mut app = TacticalWindowApp {
        args: a,
        gfx: None,
        session: None,
        hud,
        last: Instant::now(),
        ime_allowed: false,
        error: None,
    };
    event_loop.run_app(&mut app)?;
    if let Some(e) = app.error {
        return Err(e);
    }
    Ok(json!({ "kind": "tactical-play", "ok": true }))
}

// =============================================================================
// CPU unit tests: real egui hit-test, world picking, zero double-firing, DPI
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tactical::bridge::TacticalNavBridge;
    use agf_core::{
        play::{
            collision::{CollisionWorld, FnGround},
            controller::ControllerParams,
            input::InputMap,
        },
        tactical::{
            commands::DemoBackend,
            data::TacticalFacts,
            nav::{NavMesh, NavParams},
            pick::ActorProxy,
            sim::TacticalConfig,
        },
    };

    const DRAGON_FEET: Vec3 = Vec3::new(-4.0, 0.0, 0.0);

    struct TestRig {
        ground: FnGround<fn(f32, f32) -> f32>,
        collision: CollisionWorld,
        sim: TacticalSim,
        hud: TacticalHudHost,
        clock: f64,
        physical: [u32; 2],
        scale: f32,
    }

    impl TestRig {
        fn new(physical: [u32; 2], scale: f32) -> Self {
            let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/play");
            let play_json: Value = serde_json::from_slice(
                &std::fs::read(base.join("castle-tactical.tactical.json")).unwrap(),
            )
            .unwrap();
            let facts: TacticalFacts = serde_json::from_value(play_json["facts"].clone()).unwrap();
            let map = InputMap::from_json(
                &std::fs::read(base.join("castle-tactical.input.json")).unwrap(),
            )
            .unwrap();

            let region = [-16.0, -16.0, 16.0, 16.0];
            let ground: FnGround<fn(f32, f32) -> f32> = FnGround(|_, _| 0.0, None);
            let collision = CollisionWorld::from_ground(&ground, region, 0.5, 0.2);
            let nav = Arc::new(
                NavMesh::bake(
                    &collision,
                    &NavParams {
                        region,
                        tile_cells: 64,
                        ..Default::default()
                    },
                    Vec::new(),
                    None,
                )
                .expect("bake test navmesh"),
            );
            let backend = Box::new(DemoBackend::new(facts, 1));
            let mut sim = TacticalSim::new(
                TacticalConfig::default(),
                ControllerParams::default(),
                map,
                backend,
                nav,
                &[
                    ("hero".into(), Vec3::new(0.0, 0.0, 0.0), 0.0),
                    ("companion".into(), Vec3::new(2.5, 0.0, 0.0), 0.0),
                ],
                false,
            );
            sim.viewport = Vec2::new(physical[0] as f32, physical[1] as f32);
            sim.npcs.push(ActorProxy {
                id: "dragon".into(),
                // Keep the actor pick in the world viewport, above the bottom HUD.
                feet: DRAGON_FEET,
                radius: 1.4,
                height: 3.0,
            });
            let mut hud = TacticalHudHost::default_demo(Locale::ZhCn);
            // Dismiss controls card in test rig unless explicitly tested so center world is clear.
            hud.ui.show_controls_card = false;
            let mut rig = Self {
                ground,
                collision,
                sim,
                hud,
                clock: 0.0,
                physical,
                scale,
            };
            // Warm up two frames so egui Area rects settle and camera pose is synced.
            rig.frame(vec![]);
            rig.frame(vec![]);
            rig
        }

        fn frame(&mut self, events: Vec<Event>) -> TacticalHudStepReport {
            self.clock += 0.05;
            let raw = make_raw_input(self.physical, self.scale, self.clock, events);
            self.frame_raw(raw)
        }

        fn frame_raw(&mut self, raw: egui::RawInput) -> TacticalHudStepReport {
            let w = World {
                ground: &self.ground,
                collision: &self.collision,
                bounds: None,
            };
            let (out, pending) =
                self.hud
                    .begin_frame(&mut self.sim, &w, raw, self.physical, self.scale);
            // This input-only fixture has no painter to upload or free textures.
            out.drop_without_applying_deltas();
            let surface = |_: Vec3| "terrain".to_owned();
            self.sim.step(&w, &surface);
            self.hud.finish_frame(&self.sim, pending)
        }

        fn click(&mut self, pos: Pos2, button: PointerButton) -> (TacticalHudStepReport, TacticalHudStepReport) {
            let down = self.frame(vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ]);
            let up = self.frame(vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                },
            ]);
            (down, up)
        }

        fn key_tap(&mut self, key: Key, modifiers: Modifiers) -> (TacticalHudStepReport, TacticalHudStepReport) {
            let down = self.frame(vec![
                Event::ModifiersChanged(modifiers),
                Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed: true,
                    repeat: false,
                    modifiers,
                },
            ]);
            let up = self.frame(vec![
                Event::ModifiersChanged(Modifiers::NONE),
                Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed: false,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                },
            ]);
            (down, up)
        }

        fn world_to_logical(&self, p: Vec3) -> Pos2 {
            let px = self.sim.view().project(p).expect("point must project inside viewport");
            Pos2::new(px.x / self.scale, px.y / self.scale)
        }
    }

    #[test]
    fn hud_portrait_click_does_not_leak_to_world_and_updates_snapshot_same_tick() {
        let mut rig = TestRig::new([1280, 720], 1.0);
        let init = rig.frame(vec![]);
        let companion_pos = init
            .frame
            .portrait_centers
            .iter()
            .find(|(id, _)| id == "companion")
            .expect("companion portrait center")
            .1;

        let (down, up) = rig.click(companion_pos, PointerButton::Primary);
        assert!(down.frame.pointer_over_hud && up.frame.pointer_over_hud);
        assert!(
            !down
                .forwarded_world_inputs
                .iter()
                .chain(&up.forwarded_world_inputs)
                .any(|i| matches!(i, TacticalInput::Raw { event: RawInput::MouseButton { .. } })),
            "HUD click must never forward MouseButton to TacticalSim"
        );
        let sel_ticks: Vec<_> = down
            .sim_events_emitted
            .iter()
            .chain(&up.sim_events_emitted)
            .filter_map(|(tick, e)| matches!(e, TacticalEvent::SelectionChanged { .. }).then_some(*tick))
            .collect();
        let move_events = down
            .sim_events_emitted
            .iter()
            .chain(&up.sim_events_emitted)
            .filter(|(_, e)| matches!(e, TacticalEvent::MoveOrdered { .. }))
            .count();
        assert_eq!(sel_ticks, [down.tick_after], "one SelectionChanged at release tick");
        assert_eq!(move_events, 0, "no ground move order through portrait");
        assert_eq!(rig.sim.selection, vec!["companion"]);
        assert_eq!(up.snapshot_after.selected_actor_ids, vec!["companion"]);
    }

    #[test]
    fn world_ground_click_picks_and_orders_move_same_tick_zero_latency() {
        let mut rig = TestRig::new([1280, 720], 1.0);
        let dest = Vec3::new(1.5, 0.0, 3.0);
        let logical = rig.world_to_logical(dest);
        let (down, _up) = rig.click(logical, PointerButton::Primary);
        assert!(!down.frame.pointer_over_hud);
        assert!(matches!(rig.sim.last_pick, Some(PickHit::Ground { .. })));
        let orders = down
            .sim_events_emitted
            .iter()
            .filter(|(_, e)| matches!(e, TacticalEvent::MoveOrdered { .. }))
            .count();
        assert_eq!(orders, 1, "world ground click fires exactly one MoveOrdered on same tick");
        assert!(
            rig.sim.members[0].order.is_some(),
            "leader received move order on same tick"
        );
        // Step one more tick and confirm MoveStarted latency is 0 ticks.
        let next = rig.frame(vec![]);
        let started = down
            .sim_events_emitted
            .iter()
            .chain(&next.sim_events_emitted)
            .find_map(|(_, e)| match e {
                TacticalEvent::MoveStarted { latency_ticks, .. } => Some(*latency_ticks),
                _ => None,
            });
        assert_eq!(started, Some(0));
    }

    #[test]
    fn batched_world_click_uses_press_position_and_does_not_remain_held() {
        let mut rig = TestRig::new([2560, 1440], 1.5);
        let ground = rig.world_to_logical(Vec3::new(1.5, 0.0, 3.0));
        let later = rig.world_to_logical(Vec3::new(-3.0, 0.0, 3.0));
        let edge = |pressed| Event::PointerButton {
            pos: ground,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let tick = rig.sim.tick;
        let rep = rig.frame(vec![
            Event::PointerMoved(ground),
            edge(true),
            edge(false),
            Event::PointerMoved(later),
        ]);
        let orders: Vec<_> = rep
            .sim_events_emitted
            .iter()
            .filter_map(|(tick, e)| match e {
                TacticalEvent::MoveOrdered { to, .. } => Some((*tick, *to)),
                _ => None,
            })
            .collect();
        assert_eq!(orders.len(), 1);
        assert_eq!(orders[0].0, tick);
        assert!(Vec3::from(orders[0].1).distance(Vec3::new(1.5, 0.0, 3.0)) < 0.75);
        assert_eq!(rig.sim.cursor, Some(Vec2::new(later.x * 1.5, later.y * 1.5)));
        for _ in 0..=rig.sim.cfg.hold_repath_ticks {
            assert!(!rig.frame(vec![]).sim_events_emitted.iter()
                .any(|(_, e)| matches!(e, TacticalEvent::MoveOrdered { .. })));
        }
    }

    #[test]
    fn batched_hud_press_cannot_become_a_world_click_after_pointer_moves() {
        let mut rig = TestRig::new([1280, 720], 1.0);
        let hud = rig.frame(vec![]).frame.portrait_centers[1].1;
        let ground = rig.world_to_logical(Vec3::new(1.5, 0.0, 3.0));
        let rep = rig.frame(vec![
            Event::PointerMoved(hud),
            Event::PointerButton { pos: hud, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
            Event::PointerMoved(ground),
            Event::PointerButton { pos: ground, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
        ]);
        assert!(!rep.frame.pointer_over_hud, "packet ends on the world");
        assert!(!rep.forwarded_world_inputs.iter().any(|i| matches!(i,
            TacticalInput::Raw { event: RawInput::MouseButton { .. } }
        )));
        assert!(!rep.sim_events_emitted.iter().any(|(_, e)| matches!(e, TacticalEvent::MoveOrdered { .. })));
    }

    #[test]
    fn hud_hotkeys_do_not_double_fire_and_avoid_nav_binding_collisions() {
        let mut rig = TestRig::new([1280, 720], 1.0);

        // Shift+2 adds companion ONCE (double-fire would add and immediately remove it!).
        let (s2_down, _) = rig.key_tap(Key::Num2, Modifiers::SHIFT);
        let sel_count = s2_down
            .sim_events_emitted
            .iter()
            .filter(|(_, e)| matches!(e, TacticalEvent::SelectionChanged { .. }))
            .count();
        assert_eq!(sel_count, 1, "Shift+2 must emit SelectionChanged exactly once");
        assert_eq!(rig.sim.selection, vec!["hero", "companion"]);

        // Key R toggles walk mode ONCE.
        let (r_down, _) = rig.key_tap(Key::R, Modifiers::NONE);
        let walk_count = r_down
            .sim_events_emitted
            .iter()
            .filter(|(_, e)| matches!(e, TacticalEvent::WalkToggled { .. }))
            .count();
        assert_eq!(walk_count, 1);
        assert!(rig.sim.walk);

        // Key Z is bound to hotbar slot 0 in HUD bindings, NOT NAV's old toggle_walk!
        let walk_before_z = rig.sim.walk;
        let (z_down, _) = rig.key_tap(Key::Z, Modifiers::NONE);
        assert_eq!(
            rig.sim.walk, walk_before_z,
            "HUD Key Z must NOT leak to NAV's raw KeyZ walk toggle"
        );
        assert!(
            !z_down
                .forwarded_world_inputs
                .iter()
                .any(|i| matches!(i, TacticalInput::Raw { event: RawInput::Key { code, .. } } if code == "KeyZ"))
        );

        // Hold Alt across 4 ticks: highlight_all must stay true with ZERO flicker, then clear on release.
        for _ in 0..4 {
            let rep = rig.frame(vec![Event::ModifiersChanged(Modifiers::ALT)]);
            assert!(rig.sim.highlight_all && rep.frame.highlight_active);
        }
        let rel = rig.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        assert!(!rig.sim.highlight_all && !rel.frame.highlight_active);

        // Enter focuses free-text dock, MUST NOT leak to NAV's raw Enter end_turn!
        let (ent_down, _) = rig.key_tap(Key::Enter, Modifiers::NONE);
        let turn_count = ent_down
            .sim_events_emitted
            .iter()
            .filter(|(_, e)| matches!(e, TacticalEvent::TurnChanged { .. }))
            .count();
        assert_eq!(turn_count, 0, "Enter must focus free text, not end turn");
    }

    #[test]
    fn targeting_confirm_and_cancel_do_not_double_fire_world_click() {
        let mut rig = TestRig::new([1280, 720], 1.0);
        // Hotbar slot 2 (`C`) is `jump` (`ground_point`, range 4.5 m).
        let _ = rig.key_tap(Key::C, Modifiers::NONE);
        assert_eq!(
            rig.sim.targeting.as_ref().map(|t| t.action.id.as_str()),
            Some("jump")
        );

        // Hover valid ground point within 4.5 m of hero (0,0,0) so targeting becomes valid.
        // Aim at the same unobstructed ground used by the world-click test.
        let jump_pt = Vec3::new(1.5, 0.0, 3.0);
        let logical = rig.world_to_logical(jump_pt);
        let _ = rig.frame(vec![Event::PointerMoved(logical)]);
        assert!(
            rig.sim.targeting.as_ref().is_some_and(|t| t.valid),
            "fixture must aim at valid ground: pick={:?}, targeting={:?}",
            rig.sim.last_pick,
            rig.sim.targeting,
        );

        // Left-click to confirm targeting: HUD emits ChooseAction; MUST NOT also forward raw Left
        // click to primary_click (which would issue a MoveOrdered that cancels the jump!).
        let (down, up) = rig.click(logical, PointerButton::Primary);
        let moves = down
            .sim_events_emitted
            .iter()
            .chain(&up.sim_events_emitted)
            .filter(|(_, e)| matches!(e, TacticalEvent::MoveOrdered { .. }))
            .count();
        assert_eq!(moves, 0, "confirming targeting must NOT also fire world MoveOrdered");
        assert!(rig.sim.targeting.is_none());

        // Re-enter targeting and right-click to cancel: must cancel ONCE and NOT open context menu.
        let _ = rig.key_tap(Key::C, Modifiers::NONE);
        assert!(rig.sim.targeting.is_some());
        let (r_down, r_up) = rig.click(logical, PointerButton::Secondary);
        let cancels = r_down
            .sim_events_emitted
            .iter()
            .chain(&r_up.sim_events_emitted)
            .filter(|(_, e)| matches!(e, TacticalEvent::TargetingCancelled { .. }))
            .count();
        assert_eq!(cancels, 1);
        assert!(!r_up.frame.context_menu_open);
    }

    #[test]
    fn context_menu_open_invoke_and_outside_dismiss_do_not_leak_world_click() {
        let mut rig = TestRig::new([1280, 720], 1.0);
        let dragon_pos = rig.world_to_logical(DRAGON_FEET + Vec3::Y * 1.5);
        let hover = rig.frame(vec![Event::PointerMoved(dragon_pos)]);
        assert_eq!(
            hover.snapshot_after.hovered_target.as_ref().map(|h| h.object_id.as_str()),
            Some("dragon")
        );

        // Right-click dragon -> opens context menu ONCE (no raw Right forwarded to NAV secondary_click).
        let (rd, ru) = rig.click(dragon_pos, PointerButton::Secondary);
        assert!(ru.frame.context_menu_open);
        assert!(!rd.forwarded_world_inputs.iter().chain(&ru.forwarded_world_inputs).any(|i| matches!(i,
            TacticalInput::Raw { event: RawInput::MouseButton { .. } }
        )));
        assert!(!rig.frame(vec![]).frame.context_item_centers.is_empty());

        // Click outside the menu on open ground -> dismisses menu and MUST NOT issue a world move!
        let outside = rig.world_to_logical(Vec3::new(3.0, 0.0, 3.0));
        let (od, ou) = rig.click(outside, PointerButton::Primary);
        assert!(!ou.frame.context_menu_open);
        let leaked_moves = od
            .sim_events_emitted
            .iter()
            .chain(&ou.sim_events_emitted)
            .filter(|(_, e)| matches!(e, TacticalEvent::MoveOrdered { .. }))
            .count();
        assert_eq!(leaked_moves, 0, "dismissing context menu must not leak ground move order");

        // Re-open context menu on dragon and click `examine` item -> starts examine without ground move.
        let _ = rig.frame(vec![Event::PointerMoved(dragon_pos)]);
        let (_, ru2) = rig.click(dragon_pos, PointerButton::Secondary);
        assert!(ru2.frame.context_menu_open);
        let examine_btn = rig.frame(vec![])
            .frame
            .context_item_centers
            .iter()
            .find(|(id, _)| id == "examine")
            .expect("examine item in dragon context menu")
            .1;
        let (id, iu) = rig.click(examine_btn, PointerButton::Primary);
        let leaked_moves2 = id
            .sim_events_emitted
            .iter()
            .chain(&iu.sim_events_emitted)
            .filter(|(_, e)| matches!(e, TacticalEvent::MoveOrdered { .. }))
            .count();
        assert_eq!(leaked_moves2, 0);
        assert!(
            iu.sim_events_emitted
                .iter()
                .any(|(_, e)| matches!(e, TacticalEvent::UiClick { what } if what == "action:examine"))
        );
    }

    fn right_click_packet(pos: Pos2) -> Vec<Event> {
        let edge = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        vec![Event::PointerMoved(pos), edge(true), edge(false)]
    }

    fn add_occluder_in_front_of_dragon(rig: &mut TestRig, dragon: Pos2) {
        let px = Vec2::new(dragon.x, dragon.y) * rig.scale;
        let (origin, ray) = rig.sim.view().ray(px);
        let old_hit = rig.sim.last_pick.as_ref().expect("known dragon pick");
        let PickHit::Actor { id, distance, .. } = old_hit else {
            panic!("expected actor before placing the blocker: {old_hit:?}");
        };
        assert_eq!(id, "dragon");
        let center = origin + ray * (*distance * 0.45);
        rig.collision.add_box(
            center - Vec3::splat(0.8),
            center + Vec3::splat(0.8),
            "t3-blocker",
        );
        let world = World {
            ground: &rig.ground,
            collision: &rig.collision,
            bounds: None,
        };
        assert_ne!(
            rig.sim
                .pick_at(px, &world)
                .as_ref()
                .and_then(PickHit::target_id),
            Some("dragon"),
            "fixture collider must actually occlude the dragon in the shared picker",
        );
    }

    #[test]
    fn stale_hover_cannot_open_a_context_menu_in_the_live_hud() {
        let mut rig = TestRig::new([1280, 720], 1.0);
        let dragon = rig.world_to_logical(DRAGON_FEET + Vec3::Y * 1.5);
        let ground = rig.world_to_logical(Vec3::new(1.5, 0.0, 3.0));

        let hover = rig.frame(vec![Event::PointerMoved(dragon)]);
        assert_eq!(
            hover
                .snapshot_after
                .hovered_target
                .as_ref()
                .map(|h| h.object_id.as_str()),
            Some("dragon"),
        );
        let stale = rig.frame(right_click_packet(ground));
        assert!(!stale.frame.pointer_over_hud);
        assert!(!stale.frame.context_menu_open && !stale.frame.ui_consumed_world_click);
        assert!(stale.snapshot_after.ground_hover.is_some());
        assert!(rig.hud.ui.context_menu.is_none());
        assert!(
            !rig.hud
                .ui_sounds
                .iter()
                .any(|s| s.source_id == "world:context_menu:dragon")
        );

        rig.frame(vec![Event::PointerMoved(dragon)]);
        add_occluder_in_front_of_dragon(&mut rig, dragon);
        let covered = rig.frame(right_click_packet(dragon));
        assert!(!covered.frame.context_menu_open && !covered.frame.ui_consumed_world_click);
        assert!(covered.snapshot_after.hovered_target.is_none());
        assert!(
            !rig.hud
                .ui_sounds
                .iter()
                .any(|s| s.source_id == "world:context_menu:dragon")
        );
    }

    #[cfg(feature = "script")]
    #[test]
    fn ground_cursor_policy_matches_rust_through_the_live_hud() {
        use crate::ui::tactical::{
            cursor::TacticalCursorKind::{Default, MoveRun, MoveWalk},
            ground_cursor_policy::GroundCursorPolicy,
        };

        let mut rust = TestRig::new([1280, 720], 1.0);
        let mut luau = TestRig::new([1280, 720], 1.0);
        luau.hud.ui.ground_cursor_policy = Some(GroundCursorPolicy::bundled().unwrap());
        let near = rust.world_to_logical(Vec3::new(1.5, 0.0, 3.0));
        let far = rust.world_to_logical(Vec3::new(4.0, 0.0, 8.0));
        let dragon = rust.world_to_logical(DRAGON_FEET + Vec3::Y * 1.5);
        let mut frames = 0;
        let mut calls = 0;
        let mut step =
            |rust: &mut TestRig, luau: &mut TestRig, events: Vec<Event>, invoke: bool| {
                let a = rust.frame(events.clone());
                let b = luau.frame(events);
                let target = |rig: &TestRig| {
                    rig.hud
                        .ui
                        .context_menu
                        .as_ref()
                        .map(|m| m.target_id.clone())
                };
                assert_eq!(a.tick_after, b.tick_after);
                assert_eq!(a.frame.cursor, b.frame.cursor);
                assert_eq!(
                    a.snapshot_after.selected_actor_ids,
                    b.snapshot_after.selected_actor_ids
                );
                assert_eq!(target(rust), target(luau));
                assert_eq!(
                    a.frame.ui_consumed_world_click,
                    b.frame.ui_consumed_world_click
                );
                assert_eq!(a.forwarded_world_inputs, b.forwarded_world_inputs);
                assert_eq!(a.sim_events_emitted, b.sim_events_emitted);
                assert_eq!(rust.hud.ui_sounds, luau.hud.ui_sounds);
                if invoke {
                    calls += 1;
                }
                assert_eq!(
                    luau.hud
                        .ui
                        .ground_cursor_policy
                        .as_ref()
                        .unwrap()
                        .calls
                        .get(),
                    calls
                );
                frames += 1;
                a
            };

        let init = step(&mut rust, &mut luau, vec![], false);
        let hud_point = init.frame.portrait_centers[1].1;
        step(&mut rust, &mut luau, vec![Event::PointerMoved(near)], false);
        let a = step(&mut rust, &mut luau, vec![], true);
        let MoveWalk {
            distance_m: Some(near_m),
        } = a.frame.cursor
        else {
            panic!("expected reachable near ground: {:?}", a.frame.cursor);
        };
        step(&mut rust, &mut luau, vec![Event::PointerMoved(far)], false);
        let b = step(&mut rust, &mut luau, vec![], true);
        let MoveRun {
            distance_m: Some(far_m),
        } = b.frame.cursor
        else {
            panic!("expected reachable far ground: {:?}", b.frame.cursor);
        };
        let r = |pressed| Event::Key {
            key: Key::R,
            physical_key: Some(Key::R),
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        step(&mut rust, &mut luau, vec![r(true)], true);
        let walked = step(&mut rust, &mut luau, vec![r(false)], true);
        assert_eq!(
            walked.frame.cursor,
            MoveWalk {
                distance_m: Some(far_m)
            }
        );
        assert!(walked.snapshot_after.walk_mode);
        let covered = step(
            &mut rust,
            &mut luau,
            vec![Event::PointerMoved(hud_point)],
            false,
        );
        assert!(covered.frame.pointer_over_hud);
        assert_eq!(covered.frame.cursor, Default);

        step(
            &mut rust,
            &mut luau,
            vec![Event::PointerMoved(dragon)],
            false,
        );
        let stale = step(&mut rust, &mut luau, right_click_packet(near), false);
        assert!(!stale.frame.context_menu_open);
        assert_eq!(stale.frame.cursor, Default);
        step(
            &mut rust,
            &mut luau,
            vec![Event::PointerMoved(dragon)],
            false,
        );
        add_occluder_in_front_of_dragon(&mut rust, dragon);
        add_occluder_in_front_of_dragon(&mut luau, dragon);
        let blocked = step(&mut rust, &mut luau, right_click_packet(dragon), false);
        assert_eq!(blocked.frame.cursor, Default);
        assert!(!blocked.frame.context_menu_open);

        // Restore the original collision world and verify the actual menu target.
        for rig in [&mut rust, &mut luau] {
            rig.collision =
                CollisionWorld::from_ground(&rig.ground, [-16.0, -16.0, 16.0, 16.0], 0.5, 0.2);
        }
        step(
            &mut rust,
            &mut luau,
            vec![Event::PointerMoved(dragon)],
            false,
        );
        let menu = step(&mut rust, &mut luau, right_click_packet(dragon), false);
        assert!(menu.frame.context_menu_open && menu.frame.ui_consumed_world_click);
        assert_eq!(
            rust.hud.ui.context_menu.as_ref().unwrap().target_id,
            "dragon"
        );
        assert_eq!(
            rust.hud
                .ui_sounds
                .iter()
                .filter(|s| s.source_id == "world:context_menu:dragon")
                .count(),
            1
        );
        let primary_edge = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let escape = Event::Key {
            key: Key::Escape,
            physical_key: Some(Key::Escape),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let dismissed = step(&mut rust, &mut luau, vec![escape], false);
        assert!(!dismissed.frame.context_menu_open);
        step(
            &mut rust,
            &mut luau,
            vec![
                Event::PointerMoved(hud_point),
                primary_edge(hud_point, true),
            ],
            false,
        );
        let selected = step(
            &mut rust,
            &mut luau,
            vec![primary_edge(hud_point, false)],
            false,
        );
        assert_eq!(selected.snapshot_after.selected_actor_ids, ["companion"]);
        eprintln!(
            "T3 replay: {frames} equal frames; {calls} Luau calls; near={near_m:.3} m far={far_m:.3} m"
        );
    }

    #[cfg(feature = "script")]
    #[test]
    fn ground_cursor_policy_override_is_live_and_rejects_invalid_styles() {
        use crate::ui::tactical::{
            cursor::TacticalCursorKind::{MoveRun, MoveWalk},
            ground_cursor_policy::GroundCursorPolicy,
        };

        let mut rig = TestRig::new([1280, 720], 1.0);
        let near = rig.world_to_logical(Vec3::new(1.5, 0.0, 3.0));
        rig.frame(vec![Event::PointerMoved(near)]);
        let rust = rig.frame(vec![]).frame.cursor;
        let MoveWalk { distance_m } = rust else {
            panic!("expected near ground to walk: {rust:?}");
        };

        for (body, expected) in [
            (
                "assert(#hover.selected_actor_ids >= 1 and hover.target_id == nil); return 'run'",
                MoveRun { distance_m },
            ),
            ("return 'attack'", rust),
            ("error('policy fault')", rust),
        ] {
            let source = format!("return {{ ground_style = function(hover) {body} end }}");
            rig.hud.ui.ground_cursor_policy = Some(GroundCursorPolicy::load(&source).unwrap());
            assert_eq!(rig.frame(vec![]).frame.cursor, expected);
            assert_eq!(
                rig.hud
                    .ui
                    .ground_cursor_policy
                    .as_ref()
                    .unwrap()
                    .calls
                    .get(),
                1
            );
        }
    }

    #[test]
    fn free_text_focus_suppresses_camera_keys_and_preserves_verbatim_cjk() {
        let mut rig = TestRig::new([1280, 720], 1.0);
        let init = rig.frame(vec![]);
        let input_pos = init.frame.free_text_input_center.expect("free text input");
        let send_pos = init.frame.free_text_send_center.expect("free text send");

        let _ = rig.click(input_pos, PointerButton::Primary);
        // Isolate keyboard panning from follow smoothing. WASD can still pan a detached camera.
        rig.sim.camera.attached = false;
        let cam_before = rig.sim.camera.target;
        let sel_before = rig.sim.selection.clone();

        // While free-text box is focused, WASD/Q/E/2 must NOT move camera or switch selection.
        let verbatim = "  请先观察城门，再绕到北侧！ (test 123) ";
        let rep = rig.frame(vec![
            Event::Key {
                key: Key::W,
                physical_key: Some(Key::W),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
            Event::Key {
                key: Key::Num2,
                physical_key: Some(Key::Num2),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
            Event::Text(verbatim.to_owned()),
        ]);
        assert!(rep.frame.free_text_focused);
        assert_eq!(rig.sim.camera.target, cam_before, "camera must not pan while typing");
        assert_eq!(rig.sim.selection, sel_before, "selection must not change while typing");
        assert!(!rep.forwarded_world_inputs.iter().any(|i| matches!(i, TacticalInput::Raw { event: RawInput::Key { .. } })));

        // Submit verbatim via send button -> exact bytes preserved in local demo buffer.
        let _ = rig.click(send_pos, PointerButton::Primary);
        assert_eq!(rig.hud.pending_free_text, vec![verbatim]);
    }

    #[test]
    fn dpi_1440p_scaling_aligns_world_picking_and_projected_highlight_labels() {
        for scale in [1.25f32, 1.5f32] {
            let mut rig = TestRig::new([2560, 1440], scale);
            // Project dragon center (physical 2560x1440) -> logical (px / scale).
            let dragon_logical = rig.world_to_logical(DRAGON_FEET + Vec3::Y * 1.5);
            let rep = rig.frame(vec![
                Event::ModifiersChanged(Modifiers::ALT),
                Event::PointerMoved(dragon_logical),
            ]);
            assert_eq!(
                rep.snapshot_after.hovered_target.as_ref().map(|h| h.object_id.as_str()),
                Some("dragon"),
                "1440p scale={scale} logical->physical raycast must pick dragon"
            );
            let logical_w = 2560.0 / scale;
            let logical_h = 1440.0 / scale;
            assert!(
                !rep.snapshot_after.interactables_in_view.is_empty(),
                "dragon must appear in interactables_in_view"
            );
            let dragon_label = rep.snapshot_after.interactables_in_view.iter()
                .find(|item| item.object_id == "dragon")
                .expect("dragon label anchor");
            let expected = rig.world_to_logical(DRAGON_FEET + Vec3::Y * 3.0);
            assert!((dragon_label.screen_pos[0] - expected.x).abs() < 0.01);
            assert!((dragon_label.screen_pos[1] - expected.y).abs() < 0.01);
            for item in &rep.snapshot_after.interactables_in_view {
                assert!(
                    item.screen_pos[0] >= 0.0
                        && item.screen_pos[0] <= logical_w
                        && item.screen_pos[1] >= 0.0
                        && item.screen_pos[1] <= logical_h,
                    "1440p scale={scale} projected label {:?} out of logical rect [{logical_w}, {logical_h}]",
                    item.screen_pos
                );
            }
        }
    }

    #[test]
    fn highlight_snapshot_omits_anchors_outside_the_camera_viewport() {
        let mut rig = TestRig::new([2560, 1440], 1.5);
        let view = rig.sim.view();
        let forward = (view.target - view.eye).normalize();
        let right = forward.cross(Vec3::Y).normalize();
        let offscreen = view.target + right * 1000.0;
        let projected = view.project(offscreen).expect("offscreen point is still in front");
        assert!(projected.x < 0.0 || projected.x > view.viewport.x);
        rig.sim.npcs.push(ActorProxy {
            id: "offscreen-npc".into(),
            feet: offscreen - Vec3::Y,
            radius: 0.5,
            height: 1.0,
        });
        rig.sim.objects.push(agf_core::tactical::pick::ObjectProxy {
            id: "offscreen-object".into(),
            lo: offscreen - Vec3::ONE,
            hi: offscreen + Vec3::new(1.0, 0.0, 1.0),
        });
        let rep = rig.frame(vec![]);
        let anchors = &rep.snapshot_after.interactables_in_view;
        assert!(anchors.iter().any(|item| item.object_id == "dragon"));
        assert!(!anchors.iter().any(|item| item.object_id.starts_with("offscreen-")));
    }

    #[test]
    fn first_frame_after_dpi_change_uses_new_logical_viewport() {
        let mut rig = TestRig::new([1920, 1080], 1.0);
        let physical = [2560, 1440];
        let scale = 1.5;
        let raw = make_raw_input(physical, scale, rig.clock + 0.05, vec![]);
        let world = World { ground: &rig.ground, collision: &rig.collision, bounds: None };
        let (out, _) = rig.hud.begin_frame(&mut rig.sim, &world, raw, physical, scale);
        let pixels_per_point = out.pixels_per_point;
        out.drop_without_applying_deltas();
        assert_eq!(pixels_per_point, scale);
        let rect = rig.hud.ctx.content_rect();
        assert!((rect.width() - 2560.0 / scale).abs() < 1.0);
        assert!((rect.height() - 1440.0 / scale).abs() < 1.0);
    }

    #[test]
    fn native_winit_style_and_offscreen_egui_raw_inputs_match_bit_for_bit() {
        let mut offscreen = TestRig::new([2560, 1440], 1.5);
        let mut native = TestRig::new([2560, 1440], 1.5);

        let dest = Vec3::new(1.5, 0.0, 3.0);
        let logical = offscreen.world_to_logical(dest);
        let companion_btn = offscreen
            .frame(vec![])
            .frame
            .portrait_centers
            .iter()
            .find(|(id, _)| id == "companion")
            .unwrap()
            .1;
        let _ = native.frame(vec![]);

        let steps: Vec<Vec<Event>> = vec![
            vec![
                Event::PointerMoved(companion_btn),
                Event::PointerButton {
                    pos: companion_btn,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
            vec![
                Event::PointerMoved(companion_btn),
                Event::PointerButton {
                    pos: companion_btn,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                },
            ],
            vec![
                Event::PointerMoved(logical),
                Event::PointerButton {
                    pos: logical,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
                // Native redraws need not separate a fast press and release.
                Event::PointerButton {
                    pos: logical,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                },
            ],
        ];

        for (idx, evs) in steps.into_iter().enumerate() {
            let t = 0.2 + idx as f64 * 0.05;
            // Offscreen raw input has no OS scale; the shared frame sets it from capture config.
            let r_off = offscreen.frame_raw(make_raw_input([2560, 1440], 1.5, t, evs.clone()));
            // Native egui_winit-style raw input (native_pixels_per_point = Some(1.5)).
            let mut native_raw = make_raw_input([2560, 1440], 1.5, t, evs);
            native_raw
                .viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .native_pixels_per_point = Some(1.5);
            let r_nat = native.frame_raw(native_raw);

            assert_eq!(r_off.tick_after, r_nat.tick_after);
            assert_eq!(r_off.forwarded_world_inputs, r_nat.forwarded_world_inputs);
            assert_eq!(r_off.sim_events_emitted, r_nat.sim_events_emitted);
            assert_eq!(r_off.snapshot_after.selected_actor_ids, r_nat.snapshot_after.selected_actor_ids);
            assert_eq!(offscreen.sim.members[1].feet(), native.sim.members[1].feet());
        }
    }

    #[test]
    fn double_click_portrait_focuses_named_actor_camera() {
        let mut rig = TestRig::new([1280, 720], 1.0);
        let hero_feet = rig.sim.member("hero").unwrap().feet();
        let comp_feet = rig.sim.member("companion").unwrap().feet();

        // Part 1: Direct named focus via bridge pushes UiRequest::FocusCamera (not Recenter)
        // and follows `companion` across sim ticks even while `hero` remains selected.
        rig.sim.camera.target = Vec3::new(10.0, 0.0, 10.0);
        rig.sim.camera.attached = false;
        assert_eq!(rig.sim.selection, vec!["hero"]);
        {
            let mut bridge = TacticalSimBridge::new(&mut rig.sim, &StringTable::default(), Locale::ZhCn);
            bridge.focus_camera_on("companion");
            // Single input path: bridge queues UiRequest rather than mutating camera directly.
            assert_eq!(bridge.sim.camera.target, Vec3::new(10.0, 0.0, 10.0));
        }
        let step1 = rig.frame(vec![]);
        assert_eq!(rig.sim.selection, vec!["hero"]);
        assert_eq!(rig.sim.camera_focus.as_deref(), Some("companion"));
        assert!(rig.sim.camera.attached);
        assert!(
            step1.sim_events_emitted.iter().any(|(_, e)| {
                matches!(e, TacticalEvent::CameraFocused { actor } if actor == "companion")
            }),
            "expected CameraFocused event for companion: {:?}",
            step1.sim_events_emitted
        );
        for _ in 0..160 {
            rig.frame(vec![]);
        }
        assert!(
            rig.sim.camera.target.distance(comp_feet) < 0.05,
            "camera target {:?} should converge to companion {:?}, not slide back to hero {:?}",
            rig.sim.camera.target,
            comp_feet,
            hero_feet
        );

        // Unknown actor_id must not alter focus or emit CameraFocused.
        {
            let mut bridge = TacticalSimBridge::new(&mut rig.sim, &StringTable::default(), Locale::ZhCn);
            bridge.focus_camera_on("missing_actor");
        }
        let unknown_rep = rig.frame(vec![]);
        assert_eq!(rig.sim.camera_focus.as_deref(), Some("companion"));
        assert!(
            !unknown_rep
                .sim_events_emitted
                .iter()
                .any(|(_, e)| matches!(e, TacticalEvent::CameraFocused { .. }))
        );

        // Recenter clears named focus and returns camera to the selected `hero`.
        rig.sim.push(TacticalInput::Ui {
            request: agf_core::tactical::sim::UiRequest::Recenter,
        });
        for _ in 0..160 {
            rig.frame(vec![]);
        }
        assert_eq!(rig.sim.camera_focus, None);
        assert!(
            rig.sim.camera.target.distance(hero_feet) < 0.05,
            "Recenter must return camera target {:?} to selected hero {:?}",
            rig.sim.camera.target,
            hero_feet
        );

        // Part 2: Real live-HUD double-click on the `companion` portrait focuses `companion`.
        let init = rig.frame(vec![]);
        let companion_pos = init
            .frame
            .portrait_centers
            .iter()
            .find(|(id, _)| id == "companion")
            .expect("companion portrait center")
            .1;
        rig.sim.camera.target = Vec3::new(10.0, 0.0, 10.0);
        rig.sim.camera.attached = false;
        let (d1, u1) = rig.click(companion_pos, PointerButton::Primary);
        let (d2, u2) = rig.click(companion_pos, PointerButton::Primary);
        let focused_on_companion = d1
            .sim_events_emitted
            .iter()
            .chain(&u1.sim_events_emitted)
            .chain(&d2.sim_events_emitted)
            .chain(&u2.sim_events_emitted)
            .any(|(_, e)| matches!(e, TacticalEvent::CameraFocused { actor } if actor == "companion"));
        assert!(focused_on_companion, "double-clicking companion portrait must emit CameraFocused");
        assert_eq!(rig.sim.selection, vec!["companion"]);
        assert_eq!(rig.sim.camera_focus.as_deref(), Some("companion"));
        for _ in 0..160 {
            rig.frame(vec![]);
        }
        assert!(
            rig.sim.camera.target.distance(comp_feet) < 0.05,
            "portrait double-click camera target {:?} should converge to companion {:?}",
            rig.sim.camera.target,
            comp_feet
        );
    }

    #[test]
    fn free_text_jsonl_sink_receives_verbatim_submissions_from_live_hud() {
        let dir = std::env::temp_dir().join(format!(
            "agf-hud-free-text-jsonl-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let log_path = dir.join("nested").join("free_text.jsonl");

        let mut rig = TestRig::new([1280, 720], 1.0);
        rig.hud
            .set_free_text_sink(Box::new(JsonlFreeTextSink::open(&log_path).expect("open jsonl sink")));

        let init = rig.frame(vec![]);
        let input_pos = init.frame.free_text_input_center.expect("free text input");
        let send_pos = init.frame.free_text_send_center.expect("free text send");
        let companion_pos = init
            .frame
            .portrait_centers
            .iter()
            .find(|(id, _)| id == "companion")
            .expect("companion portrait")
            .1;

        // First submission while `hero` is selected (preserves leading/trailing spaces, CJK, quotes).
        let first_text = "  请先观察城门，\"不要惊动\"飞龙！  ";
        let _ = rig.click(input_pos, PointerButton::Primary);
        let _ = rig.frame(vec![Event::Text(first_text.to_owned())]);
        let _ = rig.click(send_pos, PointerButton::Primary);
        assert!(rig.hud.pending_free_text.is_empty());
        assert!(rig.hud.undelivered_free_text.is_empty());
        assert_eq!(rig.hud.last_free_text_error(), None);
        assert_eq!(rig.hud.narrative_log.len(), 1);
        assert_eq!(rig.hud.narrative_log[0].message_id, "ft-000001");
        assert_eq!(rig.hud.narrative_log[0].text, first_text);
        assert!(!rig.hud.narrative_log[0].is_draft);

        // Switch selection to `companion` and submit a second verbatim message.
        let _ = rig.click(companion_pos, PointerButton::Primary);
        assert_eq!(rig.sim.selection, vec!["companion"]);
        let after_sel = rig.frame(vec![]);
        let input_pos2 = after_sel
            .frame
            .free_text_input_center
            .expect("free text input after log grows");
        let send_pos2 = after_sel
            .frame
            .free_text_send_center
            .expect("free text send after log grows");
        let second_text = " 斥候沿北侧石墙潜行 (step=2) ";
        let _ = rig.click(input_pos2, PointerButton::Primary);
        let _ = rig.frame(vec![Event::Text(second_text.to_owned())]);
        let _ = rig.click(send_pos2, PointerButton::Primary);
        assert!(rig.hud.pending_free_text.is_empty());
        assert_eq!(rig.hud.narrative_log.len(), 2);
        assert_eq!(rig.hud.narrative_log[1].message_id, "ft-000002");
        assert!(!rig.hud.narrative_log[1].is_draft);

        let records = read_jsonl_log(&log_path).expect("read jsonl log");
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].submission_id, "ft-000001");
        assert_eq!(records[0].selected_actor_ids, vec!["hero"]);
        assert_eq!(records[0].text, first_text);
        assert_eq!(records[1].submission_id, "ft-000002");
        assert_eq!(records[1].selected_actor_ids, vec!["companion"]);
        assert_eq!(records[1].text, second_text);
        assert!(records[1].tick > records[0].tick);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn free_text_sink_failure_buffers_and_retries_with_same_submission_id() {
        use std::sync::{Arc, Mutex};

        struct FlakySink {
            fail_remaining: usize,
            delivered: Arc<Mutex<Vec<FreeTextSubmission>>>,
        }
        impl FreeTextSink for FlakySink {
            fn submit(&mut self, submission: &FreeTextSubmission) -> Result<()> {
                if self.fail_remaining > 0 {
                    self.fail_remaining -= 1;
                    anyhow::bail!("simulated sink offline");
                }
                self.delivered.lock().unwrap().push(submission.clone());
                Ok(())
            }
        }

        let delivered = Arc::new(Mutex::new(Vec::new()));
        let mut rig = TestRig::new([1280, 720], 1.0);
        rig.hud.set_free_text_sink(Box::new(FlakySink {
            fail_remaining: 1,
            delivered: Arc::clone(&delivered),
        }));

        let init = rig.frame(vec![]);
        let input_pos = init.frame.free_text_input_center.expect("free text input");
        let send_pos = init.frame.free_text_send_center.expect("free text send");

        let verbatim = "  待重试的原文：保持原样！  ";
        let _ = rig.click(input_pos, PointerButton::Primary);
        let _ = rig.frame(vec![Event::Text(verbatim.to_owned())]);
        let _ = rig.click(send_pos, PointerButton::Primary);

        assert!(delivered.lock().unwrap().is_empty());
        assert_eq!(rig.hud.pending_free_text, vec![verbatim]);
        assert_eq!(rig.hud.undelivered_free_text.len(), 1);
        assert_eq!(rig.hud.undelivered_free_text[0].submission_id, "ft-000001");
        assert_eq!(rig.hud.undelivered_free_text[0].text, verbatim);
        assert!(
            rig.hud
                .last_free_text_error()
                .is_some_and(|e| e.contains("simulated sink offline"))
        );
        assert_eq!(rig.hud.narrative_log.len(), 1);
        assert!(rig.hud.narrative_log[0].is_draft);

        // Idle frame must not clear the unrecovered delivery error.
        let _ = rig.frame(vec![]);
        assert!(rig.hud.last_free_text_error().is_some());

        // Retrying reuses the exact same submission_id and verbatim text.
        let flushed = rig.hud.retry_pending_free_text().expect("retry succeeds");
        assert_eq!(flushed, 1);
        assert!(rig.hud.pending_free_text.is_empty());
        assert!(rig.hud.undelivered_free_text.is_empty());
        assert_eq!(rig.hud.last_free_text_error(), None);
        assert!(!rig.hud.narrative_log[0].is_draft);

        let sent = delivered.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].submission_id, "ft-000001");
        assert_eq!(sent[0].text, verbatim);
    }

    #[cfg(feature = "script")]
    #[test]
    fn action_menu_policy_replays_byte_identical_to_rust_through_live_hud() {
        use crate::ui::tactical::{
            action_menu_policy::ActionMenuPolicy,
            cursor::TacticalCursorKind,
        };
        use agf_core::tactical::pick::ObjectProxy;

        let gate_lo = Vec3::new(-1.8, 0.0, 4.2);
        let gate_hi = Vec3::new(-0.2, 2.0, 5.2);
        let gate_center = (gate_lo + gate_hi) * 0.5;
        let setup_gate = |rig: &mut TestRig| {
            rig.sim.objects.push(ObjectProxy {
                id: "castle_gate".into(),
                lo: gate_lo,
                hi: gate_hi,
            });
        };

        let mut rust = TestRig::new([1280, 720], 1.0);
        let mut luau = TestRig::new([1280, 720], 1.0);
        setup_gate(&mut rust);
        setup_gate(&mut luau);

        let (policy, counters) = ActionMenuPolicy::bundled_with_counters().unwrap();
        luau.sim.set_action_policy(Box::new(policy));

        let dragon = rust.world_to_logical(DRAGON_FEET + Vec3::Y * 1.5);
        let gate = rust.world_to_logical(gate_center);
        let companion = rust.world_to_logical(Vec3::new(2.5, 0.9, 0.0));
        let hero_self = rust.world_to_logical(Vec3::new(0.0, 0.9, 0.0));
        let jump_valid = rust.world_to_logical(Vec3::new(1.5, 0.0, 3.0));
        let jump_far = rust.world_to_logical(Vec3::new(4.0, 0.0, 8.0));

        let mut rust_trace: Vec<Value> = Vec::new();
        let mut luau_trace: Vec<Value> = Vec::new();
        let mut frames = 0usize;

        let snapshot_frame = |rig: &TestRig, rep: &TacticalHudStepReport| {
            let menu = rig.hud.ui.context_menu.as_ref().map(|m| {
                json!({
                    "target_id": m.target_id,
                    "actions": m.actions.iter().map(|a| json!({
                        "id": a.id,
                        "available": a.available,
                        "verb": a.verb,
                    })).collect::<Vec<_>>(),
                })
            });
            let members: Vec<_> = rig
                .sim
                .members
                .iter()
                .map(|m| json!({"id": m.id, "feet": m.feet().to_array()}))
                .collect();
            json!({
                "tick": rep.tick_after,
                "cursor": rep.frame.cursor.tag(),
                "context_menu_open": rep.frame.context_menu_open,
                "menu": menu,
                "ui_consumed_world_click": rep.frame.ui_consumed_world_click,
                "forwarded_world_inputs": rep.forwarded_world_inputs,
                "sim_events_emitted": rep.sim_events_emitted,
                "ui_state": rig.sim.ui_state(),
                "ui_sounds": rig.hud.ui_sounds,
                "members": members,
            })
        };

        let mut step = |rust: &mut TestRig, luau: &mut TestRig, events: Vec<Event>| {
            let a = rust.frame(events.clone());
            let b = luau.frame(events);
            let ja = snapshot_frame(rust, &a);
            let jb = snapshot_frame(luau, &b);
            assert_eq!(ja, jb, "frame {frames} diverged between Rust and Luau");
            rust_trace.push(ja);
            luau_trace.push(jb);
            frames += 1;
            a
        };

        let key_event = |key: Key, pressed: bool| Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };

        // 1. Dragon context menu composition (`swing`, `examine`) + invoke `examine`.
        let hover_dragon = step(&mut rust, &mut luau, vec![Event::PointerMoved(dragon)]);
        assert_eq!(
            hover_dragon
                .snapshot_after
                .hovered_target
                .as_ref()
                .map(|h| h.valid_actions.iter().map(|a| a.id.as_str()).collect::<Vec<_>>()),
            Some(vec!["swing", "examine"])
        );
        let opened_dragon = step(&mut rust, &mut luau, right_click_packet(dragon));
        assert!(opened_dragon.frame.context_menu_open);
        let dragon_menu = step(&mut rust, &mut luau, vec![]);
        let examine_btn = dragon_menu
            .frame
            .context_item_centers
            .iter()
            .find(|(id, _)| id == "examine")
            .expect("examine item")
            .1;
        step(&mut rust, &mut luau, vec![Event::PointerMoved(examine_btn)]);
        step(
            &mut rust,
            &mut luau,
            vec![
                Event::PointerMoved(examine_btn),
                Event::PointerButton {
                    pos: examine_btn,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        let invoked = step(
            &mut rust,
            &mut luau,
            vec![
                Event::PointerMoved(examine_btn),
                Event::PointerButton {
                    pos: examine_btn,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        assert!(invoked
            .sim_events_emitted
            .iter()
            .any(|(_, e)| matches!(e, TacticalEvent::ActionSent { action, target, .. } if action == "examine" && target.as_deref() == Some("dragon"))));

        // 2. Castle gate context menu (`interact`, `examine`) + Esc close.
        let hover_gate = step(&mut rust, &mut luau, vec![Event::PointerMoved(gate)]);
        assert_eq!(
            hover_gate
                .snapshot_after
                .hovered_target
                .as_ref()
                .map(|h| h.valid_actions.iter().map(|a| a.id.as_str()).collect::<Vec<_>>()),
            Some(vec!["interact", "examine"])
        );
        let opened_gate = step(&mut rust, &mut luau, right_click_packet(gate));
        assert!(opened_gate.frame.context_menu_open);
        let closed_gate = step(&mut rust, &mut luau, vec![key_event(Key::Escape, true)]);
        assert!(!closed_gate.frame.context_menu_open);
        step(&mut rust, &mut luau, vec![key_event(Key::Escape, false)]);

        // 3. Party member (`companion`) has no interactable verbs -> empty candidate list.
        let hover_comp = step(&mut rust, &mut luau, vec![Event::PointerMoved(companion)]);
        assert_eq!(
            hover_comp
                .snapshot_after
                .hovered_target
                .as_ref()
                .map(|h| h.valid_actions.len()),
            Some(0)
        );

        // 4. `swing` (`Single`) target legality: valid dragon, invalid castle_gate, invalid self, invalid ground.
        step(&mut rust, &mut luau, vec![key_event(Key::V, true)]);
        step(&mut rust, &mut luau, vec![key_event(Key::V, false)]);
        step(&mut rust, &mut luau, vec![Event::PointerMoved(dragon)]);
        let swing_dragon = step(&mut rust, &mut luau, vec![]);
        assert!(rust.sim.targeting.as_ref().is_some_and(|t| t.valid && t.reason.is_none()));
        assert!(matches!(swing_dragon.frame.cursor, TacticalCursorKind::Targeting { valid: true, .. }));

        step(&mut rust, &mut luau, vec![Event::PointerMoved(gate)]);
        let swing_gate = step(&mut rust, &mut luau, vec![]);
        assert_eq!(
            rust.sim.targeting.as_ref().and_then(|t| t.reason.as_deref()),
            Some("not a valid target")
        );
        assert!(matches!(swing_gate.frame.cursor, TacticalCursorKind::Targeting { valid: false, .. }));

        step(&mut rust, &mut luau, vec![Event::PointerMoved(hero_self)]);
        assert!(rust.sim.targeting.as_ref().is_some_and(|t| !t.valid && t.target.is_none() && t.reason.is_none()));

        step(&mut rust, &mut luau, vec![Event::PointerMoved(jump_valid)]);
        assert!(rust.sim.targeting.as_ref().is_some_and(|t| !t.valid && t.target.is_none()));

        // Cancel `swing` targeting via Esc.
        step(&mut rust, &mut luau, vec![key_event(Key::Escape, true)]);
        step(&mut rust, &mut luau, vec![key_event(Key::Escape, false)]);
        assert!(rust.sim.targeting.is_none());

        // 5. `jump` (`GroundPoint`) target legality: valid, out of range, blocked by collision beam, then confirm leap.
        step(&mut rust, &mut luau, vec![key_event(Key::C, true)]);
        step(&mut rust, &mut luau, vec![key_event(Key::C, false)]);
        step(&mut rust, &mut luau, vec![Event::PointerMoved(jump_valid)]);
        assert!(rust.sim.targeting.as_ref().is_some_and(|t| t.valid && t.reason.is_none()));

        step(&mut rust, &mut luau, vec![Event::PointerMoved(jump_far)]);
        assert!(rust
            .sim
            .targeting
            .as_ref()
            .is_some_and(|t| !t.valid && t.reason.as_deref().is_some_and(|r| r.starts_with("out of range ("))));

        // Overhead collision beam at arc apex blocks `arc_clear` while keeping ground pick visible.
        for rig in [&mut rust, &mut luau] {
            rig.collision
                .add_box(Vec3::new(0.55, 1.7, 1.3), Vec3::new(0.95, 2.5, 1.7), "jump_beam");
        }
        step(&mut rust, &mut luau, vec![Event::PointerMoved(jump_valid)]);
        assert!(matches!(rust.sim.last_pick, Some(PickHit::Ground { .. })));
        assert_eq!(
            rust.sim.targeting.as_ref().and_then(|t| t.reason.as_deref()),
            Some("blocked")
        );

        // Clear obstacle and confirm valid jump through live HUD.
        for rig in [&mut rust, &mut luau] {
            rig.collision =
                CollisionWorld::from_ground(&rig.ground, [-16.0, -16.0, 16.0, 16.0], 0.5, 0.2);
        }
        step(&mut rust, &mut luau, vec![Event::PointerMoved(jump_valid)]);
        assert!(rust.sim.targeting.as_ref().is_some_and(|t| t.valid));
        step(
            &mut rust,
            &mut luau,
            vec![
                Event::PointerMoved(jump_valid),
                Event::PointerButton {
                    pos: jump_valid,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        let confirmed_jump = step(
            &mut rust,
            &mut luau,
            vec![
                Event::PointerMoved(jump_valid),
                Event::PointerButton {
                    pos: jump_valid,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        assert!(rust.sim.targeting.is_none(), "jump confirmation must exit targeting");
        assert!(
            confirmed_jump
                .sim_events_emitted
                .iter()
                .any(|(_, e)| matches!(e, TacticalEvent::ActionSent { action, .. } if action == "jump")),
            "expected ActionSent for jump confirmation: {:?}",
            confirmed_jump.sim_events_emitted
        );
        for _ in 0..10 {
            step(&mut rust, &mut luau, vec![]);
        }

        let rust_bytes = serde_json::to_vec(&rust_trace).unwrap();
        let luau_bytes = serde_json::to_vec(&luau_trace).unwrap();
        assert_eq!(rust_bytes, luau_bytes, "full live HUD trace must be byte-identical");
        let menu_calls = counters.menu_calls.get();
        let legality_calls = counters.legality_calls.get();
        assert!(menu_calls > 0, "expected Luau compose_context_menu calls");
        assert!(legality_calls > 0, "expected Luau check_target_legality calls");
        eprintln!(
            "T5 live HUD replay: {frames} equal frames; menu_calls={menu_calls}; legality_calls={legality_calls}; bytes={}",
            luau_bytes.len()
        );
    }

    #[cfg(feature = "script")]
    #[test]
    fn action_menu_policy_recording_replay_is_byte_identical_across_all_target_kinds() {
        use crate::ui::tactical::action_menu_policy::ActionMenuPolicy;
        use agf_core::tactical::{
            data::{ActionDef, Area, Cost, TargetKind},
            pick::ObjectProxy,
            sim::{TacticalRecording, UiRequest},
        };

        let make_sim = |use_luau: bool| {
            let mut rig = TestRig::new([1280, 720], 1.0);
            rig.sim.objects.push(ObjectProxy {
                id: "castle_gate".into(),
                lo: Vec3::new(-1.8, 0.0, 4.2),
                hi: Vec3::new(-0.2, 2.0, 5.2),
            });
            // Add Cone and Circle actions to `hero` via a fresh DemoBackend so every TargetKind is covered.
            let mut facts = rig.sim.facts().clone();
            if let Some(hero) = facts.actors.iter_mut().find(|a| a.id == "hero") {
                hero.actions.push(ActionDef {
                    id: "sweep_cone".into(),
                    name: "Sweep".into(),
                    icon: None,
                    range_m: 4.5,
                    target: TargetKind::Cone,
                    area: Some(Area { radius_m: 0.0, angle_deg: 60.0, length_m: 4.5 }),
                    cost: Cost { label: "1".into(), available: true, reason: None },
                    anim: None,
                    sound: None,
                    effect_hook: None,
                    verbs: vec![],
                });
                hero.actions.push(ActionDef {
                    id: "frost_circle".into(),
                    name: "Frost".into(),
                    icon: None,
                    range_m: 10.0,
                    target: TargetKind::Circle,
                    area: Some(Area { radius_m: 2.5, angle_deg: 0.0, length_m: 0.0 }),
                    cost: Cost { label: "1".into(), available: true, reason: None },
                    anim: None,
                    sound: None,
                    effect_hook: None,
                    verbs: vec![],
                });
            }
            rig.sim.backend = Box::new(DemoBackend::new(facts, 1));
            let counters = if use_luau {
                let (policy, c) = ActionMenuPolicy::bundled_with_counters().unwrap();
                rig.sim.set_action_policy(Box::new(policy));
                Some(c)
            } else {
                None
            };
            (rig, counters)
        };

        let rec = TacticalRecording {
            schema: agf_core::tactical::sim::REPLAY_SCHEMA.into(),
            tick_hz: 120.0,
            viewport: [1280.0, 720.0],
            events: vec![
                // Secondary click on dragon -> ContextMenu event
                (2, TacticalInput::Aim { point: None, target: Some("dragon".into()), ground: None }),
                (3, TacticalInput::Raw { event: RawInput::MouseButton { button: "Right".into(), down: true } }),
                (4, TacticalInput::Raw { event: RawInput::MouseButton { button: "Right".into(), down: false } }),
                // Secondary click on castle_gate -> ContextMenu event
                (6, TacticalInput::Aim { point: None, target: Some("castle_gate".into()), ground: None }),
                (7, TacticalInput::Raw { event: RawInput::MouseButton { button: "Right".into(), down: true } }),
                (8, TacticalInput::Raw { event: RawInput::MouseButton { button: "Right".into(), down: false } }),
                // Single targeting: valid dragon, invalid gate, self hero
                (10, TacticalInput::Ui { request: UiRequest::BeginTargeting { action: "swing".into() } }),
                (11, TacticalInput::Aim { point: None, target: Some("dragon".into()), ground: None }),
                (12, TacticalInput::Aim { point: None, target: Some("castle_gate".into()), ground: None }),
                (13, TacticalInput::Aim { point: None, target: Some("hero".into()), ground: None }),
                (14, TacticalInput::Ui { request: UiRequest::CancelTargeting }),
                // GroundPoint targeting: in-range, out-of-range, then confirm in-range leap
                (16, TacticalInput::Ui { request: UiRequest::BeginTargeting { action: "jump".into() } }),
                (17, TacticalInput::Aim { point: Some([4.0, 0.0, 8.0]), target: None, ground: None }),
                (18, TacticalInput::Aim { point: Some([1.5, 0.0, 3.0]), target: None, ground: None }),
                (19, TacticalInput::Raw { event: RawInput::MouseButton { button: "Left".into(), down: true } }),
                (20, TacticalInput::Raw { event: RawInput::MouseButton { button: "Left".into(), down: false } }),
                // Cone targeting: ground point and sky miss
                (30, TacticalInput::Ui { request: UiRequest::BeginTargeting { action: "sweep_cone".into() } }),
                (31, TacticalInput::Aim { point: Some([2.0, 0.0, 2.0]), target: None, ground: None }),
                (32, TacticalInput::Cursor { x: 10.0, y: 10.0 }),
                (33, TacticalInput::Ui { request: UiRequest::CancelTargeting }),
                // Circle targeting: ground point
                (35, TacticalInput::Ui { request: UiRequest::BeginTargeting { action: "frost_circle".into() } }),
                (36, TacticalInput::Aim { point: Some([2.0, 0.0, 2.0]), target: None, ground: None }),
                (37, TacticalInput::Ui { request: UiRequest::CancelTargeting }),
                // SelfTarget action (`walk`) executes immediately
                (39, TacticalInput::Ui { request: UiRequest::BeginTargeting { action: "walk".into() } }),
            ],
            tail_ticks: 5,
            captures: vec![],
        };
        rec.validate().unwrap();
        let rec_encoded = serde_json::to_string(&rec).unwrap();
        let rec: TacticalRecording = serde_json::from_str(&rec_encoded).unwrap();

        let run_rec = |use_luau: bool| {
            let (mut rig, counters) = make_sim(use_luau);
            let w = World { ground: &rig.ground, collision: &rig.collision, bounds: None };
            let surface = |_: Vec3| "terrain".to_owned();
            let mut trace = Vec::new();
            let start = rig.sim.tick;
            for step_idx in 0..=rec.length_ticks() {
                let due: Vec<_> = rec.at(step_idx).cloned().collect();
                for ev in due {
                    rig.sim.push(ev);
                }
                rig.sim.step(&w, &surface);
                trace.push(json!({
                    "step": step_idx,
                    "tick": rig.sim.tick - start,
                    "ui": rig.sim.ui_state(),
                    "members": rig.sim.members.iter().map(|m| json!({"id": m.id, "feet": m.feet().to_array()})).collect::<Vec<_>>(),
                }));
            }
            let bytes = serde_json::to_vec(&json!({
                "trace": trace,
                "events": rig.sim.bus.log,
            }))
            .unwrap();
            (bytes, counters)
        };

        let (rust_bytes, _) = run_rec(false);
        let (luau_bytes, counters) = run_rec(true);
        assert_eq!(rust_bytes, luau_bytes, "TacticalRecording replay must be byte-identical");
        let c = counters.unwrap();
        assert!(c.menu_calls.get() >= 2, "expected context menu calls: {}", c.menu_calls.get());
        assert!(c.legality_calls.get() >= 10, "expected legality calls: {}", c.legality_calls.get());
        eprintln!(
            "T5 recording replay: byte-identical ({} bytes); menu_calls={}; legality_calls={}",
            luau_bytes.len(),
            c.menu_calls.get(),
            c.legality_calls.get()
        );
    }

    #[cfg(feature = "script")]
    #[test]
    fn action_menu_policy_override_is_live_and_negative_controls_reject_invalid_decisions() {
        use crate::ui::tactical::{
            action_menu_policy::ActionMenuPolicy,
            cursor::TacticalCursorKind,
        };
        use agf_core::tactical::pick::ObjectProxy;

        let mut rig = TestRig::new([1280, 720], 1.0);
        let gate_lo = Vec3::new(-1.8, 0.0, 4.2);
        let gate_hi = Vec3::new(-0.2, 2.0, 5.2);
        rig.sim.objects.push(ObjectProxy {
            id: "castle_gate".into(),
            lo: gate_lo,
            hi: gate_hi,
        });

        let dragon = rig.world_to_logical(DRAGON_FEET + Vec3::Y * 1.5);
        let hero_self = rig.world_to_logical(Vec3::new(0.0, 0.9, 0.0));
        let jump_valid = rig.world_to_logical(Vec3::new(1.5, 0.0, 3.0));

        let rust_dragon_ids: Vec<_> = rig
            .sim
            .context_actions("dragon")
            .into_iter()
            .map(|a| a.id)
            .collect();
        assert_eq!(rust_dragon_ids, vec!["swing", "examine"]);

        // --- Positive control 1: custom Luau policy visibly reorders/narrows context menu ---
        let override_menu = r#"
            return {
                compose_context_menu = function(req)
                    assert(req.actor_id == "hero")
                    if req.target_id == "dragon" then
                        return { kind = "actions", action_ids = { "examine", "swing" } }
                    end
                    return { kind = "empty" }
                end,
                check_target_legality = function(probe)
                    return { status = "invalid" }
                end,
            }
        "#;
        let (policy, counters) = ActionMenuPolicy::load_with_counters(override_menu).unwrap();
        rig.sim.set_action_policy(Box::new(policy));
        let _ = rig.frame(vec![Event::PointerMoved(dragon)]);
        let opened = rig.frame(right_click_packet(dragon));
        assert!(opened.frame.context_menu_open);
        let menu_ids: Vec<_> = rig
            .hud
            .ui
            .context_menu
            .as_ref()
            .unwrap()
            .actions
            .iter()
            .map(|a| a.id.as_str())
            .collect();
        assert_eq!(menu_ids, vec!["examine", "swing"]);
        assert!(rig.sim.context_actions("castle_gate").is_empty());
        assert!(counters.menu_calls.get() >= 2);
        // Close menu.
        let _ = rig.key_tap(Key::Escape, Modifiers::NONE);
        assert!(rig.hud.ui.context_menu.is_none());

        // --- Negative controls for compose_context_menu: forged, duplicate, self-target, empty-actions,
        //     bad shape, runtime error, infinite loop, and isolation side-effect attempt ---
        for (label, menu_body) in [
            ("forged_id", r#"return { kind = "actions", action_ids = { "forged_nuke" } }"#),
            ("duplicate_id", r#"return { kind = "actions", action_ids = { "swing", "swing" } }"#),
            ("self_target_action", r#"return { kind = "actions", action_ids = { "walk" } }"#),
            ("empty_actions_array", r#"return { kind = "actions", action_ids = {} }"#),
            ("wrong_type", r#"return "swing""#),
            ("unknown_tag", r#"return { kind = "hack", action_ids = { "swing" } }"#),
            ("runtime_error", r#"error("menu policy fault")"#),
            ("infinite_loop", r#"while true do end"#),
        ] {
            let src = format!(
                "return {{ compose_context_menu = function(req) {menu_body} end, check_target_legality = function(p) return {{ status = 'invalid' }} end }}"
            );
            let (p, c) = ActionMenuPolicy::load_with_counters(&src).unwrap();
            rig.sim.set_action_policy(Box::new(p));
            let got: Vec<_> = rig
                .sim
                .context_actions("dragon")
                .into_iter()
                .map(|a| a.id)
                .collect();
            assert_eq!(got, rust_dragon_ids, "negative control `{label}` must fall back to Rust");
            assert_eq!(c.menu_calls.get(), 1, "negative control `{label}` must invoke Luau once");
        }

        // Isolation negative control: calling rge.* side-effect APIs inside policy VM cannot mutate live sim.
        let isolation_src = r#"
            local rge = require("@rge")
            return {
                compose_context_menu = function(req)
                    rge.emit("forged_action", { target = req.target_id })
                    rge.audio.play("sfx:forged")
                    return { kind = "actions", action_ids = { "examine" } }
                end,
                check_target_legality = function(p)
                    return { status = "invalid" }
                end,
            }
        "#;
        let bus_before = rig.sim.bus.log.len();
        let intents_before = rig.sim.intents.len();
        let sounds_before = rig.hud.ui_sounds.len();
        let (iso_policy, iso_counters) = ActionMenuPolicy::load_with_counters(isolation_src).unwrap();
        rig.sim.set_action_policy(Box::new(iso_policy));
        let iso_ids: Vec<_> = rig
            .sim
            .context_actions("dragon")
            .into_iter()
            .map(|a| a.id)
            .collect();
        assert_eq!(iso_ids, vec!["examine"]);
        assert_eq!(iso_counters.menu_calls.get(), 1);
        assert_eq!(rig.sim.bus.log.len(), bus_before);
        assert_eq!(rig.sim.intents.len(), intents_before);
        assert_eq!(rig.hud.ui_sounds.len(), sounds_before);

        // --- Positive control 2: custom Luau target-legality override blocks `swing` on dragon
        //     and caps `jump` range to 2.0 m ---
        let override_legality = r#"
            return {
                compose_context_menu = function(req)
                    return { kind = "empty" }
                end,
                check_target_legality = function(probe)
                    if probe.action.id == "swing" and probe.target_id == "dragon" then
                        return { status = "invalid_reason", reason = "truce active" }
                    end
                    if probe.action.id == "jump" and probe.distance_xz_m ~= nil and probe.distance_xz_m > 2.0 then
                        return { status = "invalid_reason", reason = "custom range cap" }
                    end
                    return { status = "valid" }
                end,
            }
        "#;
        let (leg_policy, leg_counters) = ActionMenuPolicy::load_with_counters(override_legality).unwrap();
        rig.sim.set_action_policy(Box::new(leg_policy));

        // `swing` on dragon rejected by Luau -> TargetInvalid, clicking must NOT start intent.
        let _ = rig.key_tap(Key::V, Modifiers::NONE);
        let rep_swing = rig.frame(vec![Event::PointerMoved(dragon)]);
        assert!(rig
            .sim
            .targeting
            .as_ref()
            .is_some_and(|t| !t.valid && t.reason.as_deref() == Some("truce active")));
        let rep_swing_cursor = rig.frame(vec![]);
        assert!(matches!(
            rep_swing_cursor.frame.cursor,
            TacticalCursorKind::Targeting { valid: false, .. }
        ));
        let (cd, cu) = rig.click(dragon, PointerButton::Primary);
        assert!(!cd
            .sim_events_emitted
            .iter()
            .chain(&cu.sim_events_emitted)
            .any(|(_, e)| matches!(e, TacticalEvent::ApproachStarted { .. } | TacticalEvent::ActionSent { .. })));
        let _ = rep_swing;
        let _ = rig.key_tap(Key::Escape, Modifiers::NONE);

        // `jump` to 3.35 m rejected by Luau 2.0 m cap -> TargetInvalid, clicking must NOT leap.
        let _ = rig.key_tap(Key::C, Modifiers::NONE);
        let _ = rig.frame(vec![Event::PointerMoved(jump_valid)]);
        assert!(rig
            .sim
            .targeting
            .as_ref()
            .is_some_and(|t| !t.valid && t.reason.as_deref() == Some("custom range cap")));
        let hero_before = rig.sim.member("hero").unwrap().feet();
        let (jd, ju) = rig.click(jump_valid, PointerButton::Primary);
        assert!(!jd
            .sim_events_emitted
            .iter()
            .chain(&ju.sim_events_emitted)
            .any(|(_, e)| matches!(
                e,
                TacticalEvent::ApproachStarted { .. }
                    | TacticalEvent::ActionSent { .. }
                    | TacticalEvent::ActionPlayed { .. }
                    | TacticalEvent::MoveOrdered { .. }
            )));
        assert!(rig.sim.intents.is_empty());
        assert!(rig.sim.member("hero").unwrap().order.is_none());
        assert!(
            rig.sim.member("hero").unwrap().feet().distance(hero_before) < 1e-3,
            "hero must stay in place when custom range cap rejects jump"
        );
        assert!(leg_counters.legality_calls.get() >= 2);
        let _ = rig.key_tap(Key::Escape, Modifiers::NONE);

        // --- Negative controls for check_target_legality: collision bypass, missing/self target bypass,
        //     non-ground bypass, malformed verdicts, runtime error, infinite loop ---
        let always_valid = r#"
            return {
                compose_context_menu = function(req) return { kind = "empty" } end,
                check_target_legality = function(probe) return { status = "valid" } end,
            }
        "#;

        // 1. Collision bypass: solid overhead beam blocks jump arc; rogue Luau returns valid -> Rust rejects!
        rig.collision
            .add_box(Vec3::new(0.55, 1.7, 1.3), Vec3::new(0.95, 2.5, 1.7), "jump_beam");
        let (p_col, c_col) = ActionMenuPolicy::load_with_counters(always_valid).unwrap();
        rig.sim.set_action_policy(Box::new(p_col));
        let _ = rig.key_tap(Key::C, Modifiers::NONE);
        let _ = rig.frame(vec![Event::PointerMoved(jump_valid)]);
        assert!(matches!(rig.sim.last_pick, Some(PickHit::Ground { .. })));
        assert!(rig
            .sim
            .targeting
            .as_ref()
            .is_some_and(|t| !t.valid && t.reason.as_deref() == Some("blocked")));
        assert!(c_col.legality_calls.get() >= 1);
        let (bd, bu) = rig.click(jump_valid, PointerButton::Primary);
        assert!(!bd
            .sim_events_emitted
            .iter()
            .chain(&bu.sim_events_emitted)
            .any(|(_, e)| matches!(e, TacticalEvent::ApproachStarted { .. } | TacticalEvent::ActionSent { .. })));

        // 2. Non-ground bypass: during `jump` (`GroundPoint`), hovering `dragon` (Actor); rogue Luau returns valid -> Rust rejects!
        let _ = rig.frame(vec![Event::PointerMoved(dragon)]);
        assert!(rig.sim.targeting.as_ref().is_some_and(|t| !t.valid));
        let _ = rig.key_tap(Key::Escape, Modifiers::NONE);

        // Restore flat ground collision.
        rig.collision =
            CollisionWorld::from_ground(&rig.ground, [-16.0, -16.0, 16.0, 16.0], 0.5, 0.2);

        // 3. Missing-target & self-target bypass during `swing` (`Single`): rogue Luau returns valid -> Rust rejects!
        let (p_single, c_single) = ActionMenuPolicy::load_with_counters(always_valid).unwrap();
        rig.sim.set_action_policy(Box::new(p_single));
        let _ = rig.key_tap(Key::V, Modifiers::NONE);
        let _ = rig.frame(vec![Event::PointerMoved(jump_valid)]);
        assert!(rig.sim.targeting.as_ref().is_some_and(|t| !t.valid && t.target.is_none()));
        let _ = rig.frame(vec![Event::PointerMoved(hero_self)]);
        assert!(rig.sim.targeting.as_ref().is_some_and(|t| !t.valid && t.target.is_none()));
        assert!(c_single.legality_calls.get() >= 2);

        // 4. Malformed / blank reason / runtime error / infinite loop fall back to Rust (`swing` on `dragon` is valid).
        for (label, leg_body) in [
            ("blank_reason", r#"return { status = "invalid_reason", reason = "   " }"#),
            ("unknown_status", r#"return { status = "hacked" }"#),
            ("wrong_type", r#"return true"#),
            ("runtime_error", r#"error("legality fault")"#),
            ("infinite_loop", r#"while true do end"#),
        ] {
            let src = format!(
                "return {{ compose_context_menu = function(req) return {{ kind = 'empty' }} end, check_target_legality = function(p) {leg_body} end }}"
            );
            let (p, c) = ActionMenuPolicy::load_with_counters(&src).unwrap();
            rig.sim.set_action_policy(Box::new(p));
            let _ = rig.frame(vec![Event::PointerMoved(dragon)]);
            assert!(
                rig.sim.targeting.as_ref().is_some_and(|t| t.valid && t.reason.is_none()),
                "negative control `{label}` must fall back to Rust valid verdict on dragon"
            );
            assert!(c.legality_calls.get() >= 1, "negative control `{label}` must invoke Luau");
        }
    }
}
