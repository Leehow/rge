//! Offscreen GPU replay capture sheet generator for `tactical-ui`.
//!
//! Runs scripted `egui::RawInput` events through the exact same `tactical_frame` +
//! `agf_render::Renderer::draw` pipeline as the player window, renders real offscreen 3D
//! party portraits, stitches a labeled 3x2 contact sheet PNG, and writes a 1440p DPI-scaled
//! Chinese readability capture plus structured JSON evidence.
use super::{
    TacticalUi,
    bindings::KeyBindingsConfig,
    bridge::{DemoNavStub, GroundHoverInfo, PortraitImage, TacticalNavBridge},
    i18n::{Locale, StringTable},
    portraits::render_actor_portrait_offscreen,
    tactical_frame,
};
use crate::{
    egui::{self, Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2},
    outdoor_world::{self, TimeOfDay},
    scene_gate::GateCamera,
};
use agf_assets::Project;
use agf_core::{Mode, Placement, Scene, Shape};
use agf_render::{Graphics, Renderer};
use anyhow::{Context, Result};
use glam::{Mat4, Vec3};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

const TILE_SIZE: [u32; 2] = [1280, 720];
const PORTRAIT_SIZE: [u32; 2] = [192, 192];

/// Render 3 distinct offscreen 3D actor portraits using the real `agf-render::Renderer`
/// and the shipped `archive-guard` character mesh (with distinct palettes and portrait angles).
fn render_demo_portraits(instance: &wgpu::Instance) -> Result<Vec<(String, PortraitImage)>> {
    let gpu = Graphics::connect(instance, None).context("GPU_UNAVAILABLE (portraits)")?;
    let mut pr = Renderer::with_samples(gpu, PORTRAIT_SIZE, None, 4)
        .or_else(|_| {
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
    // Camera sits at negative Z when yaw ~ 0, so place key & rim lights on the camera (-Z) side.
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

    let proj_path = agf_assets::tools_root().join("examples/archive-room/project.agf.json");
    let guard_mesh = Project::load(&proj_path)
        .ok()
        .and_then(|p| p.meshes.get("archive-guard").cloned());

    let specs: &[(&str, [f32; 4], [f64; 4], f32)] = &[
        // Vanguard Lin: warm burnished bronze / crimson accent, slate-amber studio backdrop
        ("hero_vanguard", [1.0, 0.88, 0.76, 1.0], [0.16, 0.14, 0.13, 1.0], 0.24),
        // Scout Su: emerald / silver tint, deep forest-slate backdrop
        ("hero_scout", [0.78, 0.98, 0.88, 1.0], [0.11, 0.17, 0.16, 1.0], -0.28),
        // Scholar Shen: sapphire / gold tint, midnight indigo backdrop
        ("hero_scholar", [0.82, 0.88, 1.00, 1.0], [0.13, 0.15, 0.22, 1.0], 0.12),
    ];

    let mut out = Vec::with_capacity(specs.len());
    for &(actor_id, tint, backdrop, yaw) in specs {
        let (scene, focus, dist) = if let Some(mesh) = &guard_mesh {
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
                        mesh: Some(Arc::clone(mesh)),
                        model,
                        ..Default::default()
                    },
                    min: lo,
                    max: hi,
                    color: tint,
                    object: Some(actor_id.to_owned()),
                    cell: None,
                }]),
            };
            // Frame upper torso + head clearly in the portrait thumbnail
            (s, [0.0, height * 0.68, 0.0], height * 1.12)
        } else {
            // Geometric bust fallback if archive-guard mesh is unavailable
            let s = Scene {
                visibility: None,
                bounds: [-2.0, -2.0, 2.0, 2.0],
                shapes: Arc::from([
                    Shape {
                        placement: Placement::default(),
                        min: [-0.36, 0.0, -0.22],
                        max: [0.36, 0.65, 0.22],
                        color: tint,
                        object: Some(actor_id.to_owned()),
                        cell: None,
                    },
                    Shape {
                        placement: Placement::default(),
                        min: [-0.20, 0.65, -0.20],
                        max: [0.20, 1.05, 0.20],
                        color: [0.92, 0.82, 0.72, 1.0],
                        object: Some(actor_id.to_owned()),
                        cell: None,
                    },
                ]),
            };
            (s, [0.0, 0.74, 0.0], 1.55)
        };

        let img = render_actor_portrait_offscreen(&mut pr, &scene, focus, dist, yaw, backdrop)?;
        out.push((actor_id.to_owned(), img));
    }
    Ok(out)
}

fn sha256_file(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path)?;
    Ok(format!("sha256:{:x}", Sha256::digest(&bytes)))
}

struct ReplayStepCapture {
    id: &'static str,
    title: &'static str,
    image: image::RgbaImage,
    file: PathBuf,
    sha256: String,
    cursor: String,
    tooltip_visible: bool,
    context_menu_open: bool,
    controls_card_open: bool,
    highlight_active: bool,
}

fn make_input(size: [u32; 2], scale: f32, time: f64, events: Vec<Event>) -> egui::RawInput {
    let logical = Vec2::new(size[0] as f32 / scale, size[1] as f32 / scale);
    egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, logical)),
        time: Some(time),
        predicted_dt: 1.0 / 60.0,
        events,
        focused: true,
        ..Default::default()
    }
}

/// Run the full offscreen tactical UI replay capture sheet and 1440p DPI readability test.
pub fn run(out_dir: &Path) -> Result<Value> {
    std::fs::create_dir_all(out_dir)?;

    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let portraits = render_demo_portraits(&instance)?;

    // Build castle-approach 3D outdoor world backdrop
    let world = outdoor_world::build_rivervale_world(TimeOfDay::GoldenHour)?;
    let castle_cam = GateCamera {
        name: "tactical_castle_approach",
        time: TimeOfDay::GoldenHour,
        hour: None,
        eye: [10.0, 14.5, 11.0],
        target: [32.0, 8.8, -16.5],
        fov_y_rad: 0.64,
        hero: true,
        exposure_bias_ev: 0.0,
        lut: None,
        lut_strength: 1.0,
        composition: None,
        dof: None,
        rig: None,
        light_rig: None,
    };

    let gpu = Graphics::connect(&instance, None).context("GPU_UNAVAILABLE (sheet)")?;
    let mut renderer = Renderer::with_samples(gpu, TILE_SIZE, None, 4)
        .or_else(|_| {
            let gpu = Graphics::connect(&instance, None)?;
            Renderer::new(gpu, TILE_SIZE, None)
        })?;
    renderer.set_outdoor(Some(Arc::clone(&world.outdoor)));
    renderer.environment = Some(world.environment);
    renderer.clear_rgba = [0.03, 0.04, 0.06, 1.0];
    renderer.set_lighting_ext(world.lighting_ext.clone());
    renderer.set_post_fx(world.post_fx);
    renderer.set_vfx(Vec::new());
    renderer.camera = Some(castle_cam.pose().camera(Mode::Diorama, TILE_SIZE));

    let strings = StringTable::default();
    let bindings = KeyBindingsConfig::default();
    let mut ui_state = TacticalUi::new(strings.clone(), bindings.clone(), Locale::ZhCn);
    let mut nav = DemoNavStub::castle_approach(&strings, Locale::ZhCn);
    for (id, img) in portraits {
        nav.portraits.insert(id, img);
    }

    let ctx = crate::ui_context();
    let mut clock = 0.0f64;
    let mut pending_textures = egui::TexturesDelta::default();

    let run_ui_frame = |ctx: &egui::Context,
                        ui_state: &mut TacticalUi,
                        nav: &mut DemoNavStub,
                        size: [u32; 2],
                        scale: f32,
                        t: f64,
                        events: Vec<Event>|
     -> (egui::FullOutput, super::TacticalFrameReport) {
        tactical_frame(
            ctx,
            make_input(size, scale, t, events),
            ui_state,
            nav,
            size,
            scale,
        )
    };

    let step_headless = |ctx: &egui::Context,
                             ui_state: &mut TacticalUi,
                             nav: &mut DemoNavStub,
                             pending: &mut egui::TexturesDelta,
                             size: [u32; 2],
                             scale: f32,
                             t: f64,
                             events: Vec<Event>|
     -> super::TacticalFrameReport {
        let (out, rep) = run_ui_frame(ctx, ui_state, nav, size, scale, t, events);
        pending.append(out.textures_delta);
        rep
    };

    let render_tile = |renderer: &mut Renderer,
                       ctx: &egui::Context,
                       mut output: egui::FullOutput,
                       pending: &mut egui::TexturesDelta,
                       id: &'static str,
                       title: &'static str,
                       rep: &super::TacticalFrameReport|
     -> Result<ReplayStepCapture> {
        pending.append(output.textures_delta);
        output.textures_delta = std::mem::take(pending);
        let ticket = renderer.draw(
            &world.scene,
            Mode::Diorama,
            [0, 0, TILE_SIZE[0], TILE_SIZE[1]],
            false,
            Some((ctx, output)),
            None,
        )?;
        renderer.gpu.wait(ticket)?;
        let cap = renderer.capture()?;
        let file = out_dir.join(format!("{id}.png"));
        cap.save(&file)?;
        let sha256 = sha256_file(&file)?;
        let image = image::RgbaImage::from_raw(cap.size[0], cap.size[1], cap.pixels)
            .context("tile rgba buffer")?;
        Ok(ReplayStepCapture {
            id,
            title,
            image,
            file,
            sha256,
            cursor: rep.cursor.tag().to_owned(),
            tooltip_visible: rep.tooltip_visible,
            context_menu_open: rep.context_menu_open,
            controls_card_open: rep.controls_card_open,
            highlight_active: rep.highlight_active,
        })
    };

    let mut tiles = Vec::new();

    // Two warm-up frames so portraits upload and Area rects settle before tile 1
    let _ = step_headless(&ctx, &mut ui_state, &mut nav, &mut pending_textures, TILE_SIZE, 1.0, clock, vec![]);
    clock += 0.05;
    let _ = step_headless(&ctx, &mut ui_state, &mut nav, &mut pending_textures, TILE_SIZE, 1.0, clock, vec![]);
    clock += 0.05;

    // -------------------------------------------------------------------------
    // Tile 1: Initial Chinese HUD — Portraits + Hotbar + Turn Banner + Controls Card + Free Text
    // -------------------------------------------------------------------------
    let p_ground = Pos2::new(620.0, 410.0);
    let (out1, rep1) = run_ui_frame(
        &ctx,
        &mut ui_state,
        &mut nav,
        TILE_SIZE,
        1.0,
        clock,
        vec![Event::PointerMoved(p_ground)],
    );
    tiles.push(render_tile(
        &mut renderer,
        &ctx,
        out1,
        &mut pending_textures,
        "01_controls_portraits_zh",
        "1. Controls Card + Portraits + Hotbar (zh-CN)",
        &rep1,
    )?);

    // -------------------------------------------------------------------------
    // Tile 2: Close Controls Card (F1), hover Wyvern for >0.3s -> Tooltip + Attack Cursor
    // -------------------------------------------------------------------------
    clock += 0.05;
    let _ = step_headless(
        &ctx,
        &mut ui_state,
        &mut nav,
        &mut pending_textures,
        TILE_SIZE,
        1.0,
        clock,
        vec![Event::Key {
            key: Key::F1,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    nav.state.hovered_target = Some(DemoNavStub::sample_wyvern_hover(&strings, Locale::ZhCn));
    let p_wyvern = Pos2::new(720.0, 275.0);
    clock += 0.05;
    let _ = step_headless(
        &ctx,
        &mut ui_state,
        &mut nav,
        &mut pending_textures,
        TILE_SIZE,
        1.0,
        clock,
        vec![Event::PointerMoved(p_wyvern)],
    );
    // Dwell +0.35 s (> 0.3 s requirement) + 1 settle frame so tooltip Area is fully measured
    clock += 0.35;
    let _ = step_headless(
        &ctx,
        &mut ui_state,
        &mut nav,
        &mut pending_textures,
        TILE_SIZE,
        1.0,
        clock,
        vec![Event::PointerMoved(p_wyvern)],
    );
    clock += 0.02;
    let (out2, rep2) = run_ui_frame(
        &ctx,
        &mut ui_state,
        &mut nav,
        TILE_SIZE,
        1.0,
        clock,
        vec![Event::PointerMoved(p_wyvern)],
    );
    tiles.push(render_tile(
        &mut renderer,
        &ctx,
        out2,
        &mut pending_textures,
        "02_tooltip_attack_cursor",
        "2. Hover Tooltip (>=0.3s) + Attack Cursor",
        &rep2,
    )?);

    // -------------------------------------------------------------------------
    // Tile 3: Right-click Castle Gate -> Context Menu with backend-filtered target actions
    // -------------------------------------------------------------------------
    nav.state.hovered_target = Some(DemoNavStub::sample_gate_hover(&strings, Locale::ZhCn));
    let p_gate = Pos2::new(560.0, 310.0);
    clock += 0.05;
    let _ = step_headless(
        &ctx,
        &mut ui_state,
        &mut nav,
        &mut pending_textures,
        TILE_SIZE,
        1.0,
        clock,
        vec![
            Event::PointerMoved(p_gate),
            Event::PointerButton {
                pos: p_gate,
                button: PointerButton::Secondary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    clock += 0.05;
    let _ = step_headless(
        &ctx,
        &mut ui_state,
        &mut nav,
        &mut pending_textures,
        TILE_SIZE,
        1.0,
        clock,
        vec![
            Event::PointerMoved(p_gate),
            Event::PointerButton {
                pos: p_gate,
                button: PointerButton::Secondary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    clock += 0.05;
    let _ = step_headless(
        &ctx,
        &mut ui_state,
        &mut nav,
        &mut pending_textures,
        TILE_SIZE,
        1.0,
        clock,
        vec![Event::PointerMoved(p_gate + Vec2::new(60.0, 62.0))],
    );
    clock += 0.05;
    let (out3, rep3) = run_ui_frame(
        &ctx,
        &mut ui_state,
        &mut nav,
        TILE_SIZE,
        1.0,
        clock,
        vec![Event::PointerMoved(p_gate + Vec2::new(60.0, 62.0))],
    );
    tiles.push(render_tile(
        &mut renderer,
        &ctx,
        out3,
        &mut pending_textures,
        "03_context_menu",
        "3. Right-Click Context Menu",
        &rep3,
    )?);

    // -------------------------------------------------------------------------
    // Tile 4: Esc closes context menu, press C (Arc Sweep) -> Targeting Mode + Targeting Cursor
    // -------------------------------------------------------------------------
    clock += 0.05;
    let _ = step_headless(
        &ctx,
        &mut ui_state,
        &mut nav,
        &mut pending_textures,
        TILE_SIZE,
        1.0,
        clock,
        vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    nav.state.hovered_target = None;
    nav.state.ground_hover = Some(GroundHoverInfo {
        world_pos: [24.0, 4.1, -10.2],
        distance_m: 3.8,
        reachable: true,
        exceeds_turn_budget: false,
    });
    clock += 0.05;
    let _ = step_headless(
        &ctx,
        &mut ui_state,
        &mut nav,
        &mut pending_textures,
        TILE_SIZE,
        1.0,
        clock,
        vec![Event::Key {
            key: Key::C,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    let p_target = Pos2::new(690.0, 355.0);
    clock += 0.05;
    let (out4, rep4) = run_ui_frame(
        &ctx,
        &mut ui_state,
        &mut nav,
        TILE_SIZE,
        1.0,
        clock,
        vec![Event::PointerMoved(p_target)],
    );
    tiles.push(render_tile(
        &mut renderer,
        &ctx,
        out4,
        &mut pending_textures,
        "04_targeting_cursor",
        "4. Hotbar Targeting Mode + Targeting Cursor",
        &rep4,
    )?);

    // -------------------------------------------------------------------------
    // Tile 5: Esc cancels targeting, Shift+2 multi-select, R toggles walk, Hold Alt highlights
    // -------------------------------------------------------------------------
    clock += 0.05;
    let _ = step_headless(
        &ctx,
        &mut ui_state,
        &mut nav,
        &mut pending_textures,
        TILE_SIZE,
        1.0,
        clock,
        vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    clock += 0.05;
    let _ = step_headless(
        &ctx,
        &mut ui_state,
        &mut nav,
        &mut pending_textures,
        TILE_SIZE,
        1.0,
        clock,
        vec![
            Event::ModifiersChanged(Modifiers::SHIFT),
            Event::Key {
                key: Key::Num2,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::SHIFT,
            },
        ],
    );
    clock += 0.05;
    let _ = step_headless(
        &ctx,
        &mut ui_state,
        &mut nav,
        &mut pending_textures,
        TILE_SIZE,
        1.0,
        clock,
        vec![
            Event::ModifiersChanged(Modifiers::NONE),
            Event::Key {
                key: Key::R,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    let p_walk = Pos2::new(760.0, 420.0);
    clock += 0.05;
    let alt_input = make_input(
        TILE_SIZE,
        1.0,
        clock,
        vec![
            Event::ModifiersChanged(Modifiers::ALT),
            Event::PointerMoved(p_walk),
        ],
    );
    let (out5, rep5) = tactical_frame(&ctx, alt_input, &mut ui_state, &mut nav, TILE_SIZE, 1.0);
    tiles.push(render_tile(
        &mut renderer,
        &ctx,
        out5,
        &mut pending_textures,
        "05_highlight_multiselect_walk",
        "5. Hold-Alt Highlight + Multi-Select + Walk Cursor",
        &rep5,
    )?);

    // -------------------------------------------------------------------------
    // Tile 6: Verbatim Free-Text submission + Blocked (Not-Allowed) Cursor + en-US toggle
    // -------------------------------------------------------------------------
    nav.submit_free_text("盾卫举盾掩护，趁飞龙转身时沿石墙阴影靠近城门。");
    nav.state.ground_hover = Some(GroundHoverInfo {
        world_pos: [40.0, 18.0, -28.0],
        distance_m: 19.5,
        reachable: false,
        exceeds_turn_budget: true,
    });
    ui_state.free_text.expanded = true;
    ui_state.locale = Locale::EnUs;
    let p_blocked = Pos2::new(820.0, 290.0);
    clock += 0.05;
    let (out6, rep6) = run_ui_frame(
        &ctx,
        &mut ui_state,
        &mut nav,
        TILE_SIZE,
        1.0,
        clock,
        vec![
            Event::ModifiersChanged(Modifiers::NONE),
            Event::PointerMoved(p_blocked),
        ],
    );
    tiles.push(render_tile(
        &mut renderer,
        &ctx,
        out6,
        &mut pending_textures,
        "06_freetext_blocked_en",
        "6. Verbatim Free-Text + Not-Allowed Cursor (en-US)",
        &rep6,
    )?);

    // -------------------------------------------------------------------------
    // Stitch 3x2 contact sheet PNG
    // -------------------------------------------------------------------------
    let cols = 3u32;
    let rows = 2u32;
    let tw = 800u32;
    let th = 450u32;
    let gap = 10u32;
    let sheet_w = cols * tw + (cols + 1) * gap;
    let sheet_h = rows * th + (rows + 1) * gap;
    let mut sheet =
        image::RgbaImage::from_pixel(sheet_w, sheet_h, image::Rgba([14, 16, 21, 255]));
    for (idx, tile) in tiles.iter().enumerate() {
        let resized = image::imageops::resize(
            &tile.image,
            tw,
            th,
            image::imageops::FilterType::Lanczos3,
        );
        let cx = (idx as u32) % cols;
        let cy = (idx as u32) / cols;
        let ox = gap + cx * (tw + gap);
        let oy = gap + cy * (th + gap);
        image::imageops::overlay(&mut sheet, &resized, i64::from(ox), i64::from(oy));
    }
    let sheet_path = out_dir.join("tactical_ui_sheet.png");
    sheet.save(&sheet_path)?;
    let sheet_sha = sha256_file(&sheet_path)?;

    // -------------------------------------------------------------------------
    // Bonus 1440p (2560x1440) DPI-scaled (1.5x) Chinese readability capture
    // -------------------------------------------------------------------------
    let size_1440p = [2560u32, 1440u32];
    let scale_1440p = 1.5f32;
    renderer.resize(size_1440p)?;
    renderer.camera = Some(castle_cam.pose().camera(Mode::Diorama, size_1440p));
    ui_state.locale = Locale::ZhCn;
    ui_state.show_controls_card = true;
    ui_state.free_text.expanded = false;
    nav.state.hovered_target = Some(DemoNavStub::sample_wyvern_hover(&strings, Locale::ZhCn));
    let p_1440 = Pos2::new(820.0, 420.0);
    clock += 0.05;
    let _ = step_headless(
        &ctx,
        &mut ui_state,
        &mut nav,
        &mut pending_textures,
        size_1440p,
        scale_1440p,
        clock,
        vec![Event::PointerMoved(p_1440)],
    );
    clock += 0.05;
    let _ = step_headless(
        &ctx,
        &mut ui_state,
        &mut nav,
        &mut pending_textures,
        size_1440p,
        scale_1440p,
        clock,
        vec![Event::PointerMoved(p_1440)],
    );
    clock += 0.35;
    let _ = step_headless(
        &ctx,
        &mut ui_state,
        &mut nav,
        &mut pending_textures,
        size_1440p,
        scale_1440p,
        clock,
        vec![Event::PointerMoved(p_1440)],
    );
    clock += 0.02;
    let (mut out_1440, rep_1440) = run_ui_frame(
        &ctx,
        &mut ui_state,
        &mut nav,
        size_1440p,
        scale_1440p,
        clock,
        vec![Event::PointerMoved(p_1440)],
    );
    pending_textures.append(out_1440.textures_delta);
    out_1440.textures_delta = std::mem::take(&mut pending_textures);
    let ticket_1440 = renderer.draw(
        &world.scene,
        Mode::Diorama,
        [0, 0, size_1440p[0], size_1440p[1]],
        false,
        Some((&ctx, out_1440)),
        None,
    )?;
    renderer.gpu.wait(ticket_1440)?;
    let cap_1440 = renderer.capture()?;
    let path_1440 = out_dir.join("tactical_ui_1440p_zh.png");
    cap_1440.save(&path_1440)?;
    let sha_1440 = sha256_file(&path_1440)?;

    let adapter = renderer.gpu.adapter.get_info();
    let tile_reports: Vec<Value> = tiles
        .iter()
        .map(|t| {
            json!({
                "id": t.id,
                "title": t.title,
                "file": t.file.file_name().and_then(|s| s.to_str()),
                "sha256": t.sha256,
                "cursor": t.cursor,
                "tooltip_visible": t.tooltip_visible,
                "context_menu_open": t.context_menu_open,
                "controls_card_open": t.controls_card_open,
                "highlight_active": t.highlight_active,
            })
        })
        .collect();

    let report = json!({
        "schema_version": "agf-tactical-ui-evidence/0.1",
        "gpu": adapter.name,
        "backend": format!("{:?}", adapter.backend),
        "tile_size": TILE_SIZE,
        "portrait_size": PORTRAIT_SIZE,
        "portraits_rendered_offscreen": ui_state.portraits.len(),
        "contact_sheet": {
            "file": "tactical_ui_sheet.png",
            "size": [sheet_w, sheet_h],
            "sha256": sheet_sha,
        },
        "readability_1440p": {
            "file": "tactical_ui_1440p_zh.png",
            "physical_size": size_1440p,
            "dpi_scale": scale_1440p,
            "tooltip_visible": rep_1440.tooltip_visible,
            "controls_card_open": rep_1440.controls_card_open,
            "sha256": sha_1440,
        },
        "tiles": tile_reports,
        "recorded_nav_calls": nav.calls,
        "recorded_sound_events": nav.sounds,
    });
    std::fs::write(
        out_dir.join("report.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    Ok(report)
}
