//! Deterministic implementations of all 7 PERF-001 benchmark scenes (`PERF_DESIGN_v2.md` §4.2):
//! - `B-WORLD`: Rivervale 8 scene-gate cameras + deterministic flight orbit
//! - `B-CROWD`: Rivervale + N rigged animated actors walking along village paths (overhead + alley)
//! - `B-UI`: Pure `rge-ui` stress (2000+ nodes, 500-row scroll, 200-row rich text log, 3 blur panels)
//! - `B-SCRIPT-1K`: `agf play` + Luau 1000 entities moving + 100 `rge.ui` bindings/tick
//! - `B-SIM-1K` / `B-SIM-10K`: Deterministic `MockSocialSim` + full Path A client (`decode` -> `apply` -> `project` -> `rge-ui` -> `draw_rge_ui`)
//! - `B-NIGHT`: Accelerated 24h day/night cycle (1 day = 60s) + 200 dynamic point lights
use super::mock_sim::{MockSimConfig, MockSocialSim};
use super::{BenchHarness, BenchOptions};
use crate::outdoor_world::{self, RivervaleWorld, TimeOfDay};
use crate::scene_gate;
use agf_core::perf;
use agf_core::replay::Replica;
use agf_core::{Camera, Mode, Placement, Shape};
use agf_protocol::Envelope;
use anyhow::{Context, Result};
use glam::{Mat4, Vec3};
use rge_ui::{
    Color, DebugOverlay, NodeKind, Theme, UiDocument, UiEngine, UiEvent, UiNode,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

fn repo_path(rel: &str) -> PathBuf {
    agf_assets::tools_root().join(rel)
}

fn look_camera(eye: Vec3, target: Vec3, fov_y_rad: f32, size: [u32; 2], clip: (f32, f32)) -> Camera {
    let mut pose = outdoor_world::default_pose();
    let offset = eye - target;
    let dist = offset.length().max(0.5);
    let dir = offset / dist;
    pose.focus = agf_core::camera::Focus {
        u: target.x,
        v: target.z,
        h: target.y,
    };
    pose.distance = dist;
    pose.yaw_rad = (-dir.x).atan2(-dir.z);
    pose.pitch_rad = -dir.y.clamp(-1.0, 1.0).asin();
    pose.fov_y_rad = fov_y_rad;
    pose.near = clip.0;
    pose.far = clip.1;
    pose.camera(Mode::Diorama, size)
}

fn load_rivervale_world() -> Result<(RivervaleWorld, (f32, f32))> {
    let world_file = repo_path("examples/worlds/rivervale.world.json");
    if world_file.is_file() {
        let bundle = crate::world_builder::build_world_file(&world_file, None)?;
        let clip = crate::world_builder::clip_planes(&bundle);
        Ok((bundle.world, clip))
    } else {
        let world = outdoor_world::build_rivervale_world(TimeOfDay::Daylight)?;
        Ok((world, (0.25, 450.0)))
    }
}

// ---------------------------------------------------------------------------
// 1. B-WORLD: 8 scene-gate cameras + deterministic orbit flight path
// ---------------------------------------------------------------------------

pub fn run_b_world(opts: BenchOptions) -> Result<Value> {
    let (mut world, clip) = load_rivervale_world()?;
    let cameras = scene_gate::cameras();
    let mut harness = BenchHarness::new(opts)?;
    let tier_cfg = harness.opts.tier.apply_to_renderer(&mut harness.renderer, &mut world.clouds);
    harness.set_tier_config(tier_cfg);

    let size = harness.size;
    let viewport = [0, 0, size[0], size[1]];
    let frames_total = harness.opts.frames.max(1);
    let cam_hold = ((frames_total / 3) / cameras.len().max(1)).max(2);
    let cam_phase_frames = (cam_hold * cameras.len()).min(frames_total);

    harness.run_loop(|r, idx, is_warmup, _collect| {
        let t = (idx as f32) / 60.0;
        let (eye, target, fov) = if is_warmup {
            let c = &cameras[(idx / 2) % cameras.len()];
            (Vec3::from(c.eye), Vec3::from(c.target), c.fov_y_rad)
        } else if idx < cam_phase_frames {
            let c = &cameras[(idx / cam_hold) % cameras.len()];
            (Vec3::from(c.eye), Vec3::from(c.target), c.fov_y_rad)
        } else {
            // Smooth deterministic flight orbit over the village, bridge, and castle keep.
            let u = (idx - cam_phase_frames) as f32 / (frames_total - cam_phase_frames).max(1) as f32;
            let theta = u * std::f32::consts::TAU;
            let r_m = 44.0 + 10.0 * (theta * 2.0).sin();
            let ex = theta.cos() * r_m;
            let ez = theta.sin() * r_m + 6.0;
            let ground = outdoor_world::height_at(ex, ez).max(outdoor_world::WATER_LEVEL);
            let ey = ground + 12.0 + 4.0 * (theta * 1.5).cos();
            let tx = 4.0 * (theta * 0.5).sin();
            let tz = 2.0 + 6.0 * (theta * 0.5).cos();
            let ty = outdoor_world::height_at(tx, tz).max(outdoor_world::WATER_LEVEL) + 3.5;
            (Vec3::new(ex, ey, ez), Vec3::new(tx, ty, tz), 0.68)
        };

        world.animate(t);
        world.update_lod(eye);
        r.time_seconds = t;
        scene_gate::apply_world(r, &world);
        r.camera = Some(look_camera(eye, target, fov, size, clip));
        let ticket = r.draw(&world.scene, Mode::Diorama, viewport, false, None, None)?;
        Ok((ticket, r.last_frame_stats().clone()))
    })?;

    harness.finalize(json!({
        "world": "rivervale",
        "gate_cameras": cameras.len(),
        "cam_hold_frames": cam_hold,
        "shapes": world.scene.shapes.len(),
    }))
}

// ---------------------------------------------------------------------------
// 2. B-CROWD: Rivervale + N rigged animated actors walking along village paths
// ---------------------------------------------------------------------------

struct CrowdAgent {
    center: [f32; 2],
    radius: f32,
    speed: f32,
    phase: f32,
    scale: f32,
}

pub fn run_b_crowd(opts: BenchOptions) -> Result<Value> {
    let crowd_n = opts.crowd_n;
    let seed = opts.seed;
    let (mut world, clip) = load_rivervale_world()?;
    let knight_path = repo_path("examples/archive-room/models/Knight.glb");
    let knight_dir = knight_path
        .parent()
        .context("Knight.glb missing parent dir")?
        .canonicalize()?;
    let knight = Arc::new(agf_assets::model::load(
        &std::fs::read(&knight_path)
            .with_context(|| format!("read {}", knight_path.display()))?,
        None,
        |p| agf_assets::project::read_local(&knight_dir, p),
    )?);
    let k_lo = Vec3::from(knight.bounds[0]);
    let k_hi = Vec3::from(knight.bounds[1]);
    let k_ext = (k_hi - k_lo).max(Vec3::splat(0.01));
    let base_scale = 1.75 / k_ext.y;
    let k_pivot = Vec3::new((k_lo.x + k_hi.x) * 0.5, k_lo.y, (k_lo.z + k_hi.z) * 0.5);

    // Deterministic spawn of N animated rigged actors with distinct clip start phases
    // (authentically reproducing S-5, S-6, S-7 in PERF_DESIGN_v2 §2.2).
    // Kept in a separate Vec and appended after `world.update_lod` so scatter/forest LOD
    // truncation never drops or shifts crowd shape indices.
    let mut crowd_shapes = Vec::with_capacity(crowd_n);
    let mut agents = Vec::with_capacity(crowd_n);
    let mut rng = seed ^ 0xa076_1d64_78bd_642f;
    let mut next_f32 = || -> f32 {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        (rng & 0x00ff_ffff) as f32 / 16_777_215.0
    };
    let cols = (crowd_n as f32).sqrt().ceil().max(1.0) as usize;
    let spacing = (54.0 / cols as f32).clamp(0.85, 3.2);
    for i in 0..crowd_n {
        let gx = (i % cols) as f32 - cols as f32 * 0.5;
        let gz = (i / cols) as f32 - cols as f32 * 0.5;
        let cx = -12.0 + gx * spacing + (next_f32() - 0.5) * 0.6;
        let cz = 10.0 + gz * spacing + (next_f32() - 0.5) * 0.6;
        let radius = 1.5 + next_f32() * 3.5;
        let speed = 0.35 + next_f32() * 0.45;
        let phase = next_f32() * std::f32::consts::TAU;
        let start_s = next_f32() * 5.0;
        let x = cx + phase.cos() * radius;
        let z = cz + phase.sin() * radius;
        let y = outdoor_world::height_at(x, z).max(outdoor_world::WATER_LEVEL);
        let model = Mat4::from_translation(Vec3::new(x, y, z))
            * Mat4::from_rotation_y(-phase)
            * Mat4::from_scale(Vec3::splat(base_scale))
            * Mat4::from_translation(-k_pivot);
        crowd_shapes.push(Shape {
            placement: Placement {
                mesh: Some(Arc::clone(&knight)),
                model,
                playback: Some(agf_core::animation::Playback {
                    clip: 5,
                    speed: 1.0,
                    looping: true,
                    start: start_s,
                }),
                ..Default::default()
            },
            min: knight.bounds[0],
            max: knight.bounds[1],
            color: [1.0; 4],
            cell: None,
            object: Some(format!("crowd-{i:04}")),
        });
        agents.push(CrowdAgent {
            center: [cx, cz],
            radius,
            speed,
            phase,
            scale: base_scale,
        });
    }

    let mut harness = BenchHarness::new(opts)?;
    let tier_cfg = harness.opts.tier.apply_to_renderer(&mut harness.renderer, &mut world.clouds);
    harness.set_tier_config(tier_cfg);

    let size = harness.size;
    let viewport = [0, 0, size[0], size[1]];
    let half_frames = (harness.opts.frames / 2).max(1);
    let mut last_total_shapes = world.scene.shapes.len() + crowd_shapes.len();

    harness.run_loop(|r, idx, is_warmup, _collect| {
        let t = (idx as f32) / 60.0;
        // First half: overhead diorama view; second half: street-level village alley view.
        let (eye, target, fov) = if is_warmup || idx < half_frames {
            let drift = (t * 0.25).sin() * 4.0;
            (
                Vec3::new(-6.0 + drift, 24.0, 48.0),
                Vec3::new(-12.0, 2.0, 10.0),
                0.68,
            )
        } else {
            let g = outdoor_world::height_at(-12.6, 9.6).max(outdoor_world::WATER_LEVEL);
            let gt = outdoor_world::height_at(-21.0, 11.5).max(outdoor_world::WATER_LEVEL);
            (
                Vec3::new(-12.6, g + 1.75, 9.6),
                Vec3::new(-21.0, gt + 2.2, 11.5),
                0.78,
            )
        };
        world.update_lod(eye);

        // Update crowd transforms along walking loops and merge into a fresh Arc<[Shape]>.
        let mut render_scene = world.scene.clone();
        {
            let _perf_anim = perf::span("world.animate");
            for (sh, a) in crowd_shapes.iter_mut().zip(&agents) {
                let ang = a.phase + t * a.speed;
                let x = a.center[0] + ang.cos() * a.radius;
                let z = a.center[1] + ang.sin() * a.radius;
                let y = outdoor_world::height_at(x, z).max(outdoor_world::WATER_LEVEL);
                let yaw = -(ang + std::f32::consts::FRAC_PI_2);
                sh.placement.model = Mat4::from_translation(Vec3::new(x, y, z))
                    * Mat4::from_rotation_y(yaw)
                    * Mat4::from_scale(Vec3::splat(a.scale))
                    * Mat4::from_translation(-k_pivot);
            }
            let mut merged = Vec::with_capacity(world.scene.shapes.len() + crowd_shapes.len());
            merged.extend_from_slice(&world.scene.shapes);
            merged.extend_from_slice(&crowd_shapes);
            last_total_shapes = merged.len();
            render_scene.shapes = Arc::from(merged);
        }

        r.time_seconds = t;
        scene_gate::apply_world(r, &world);
        r.camera = Some(look_camera(eye, target, fov, size, clip));
        let ticket = r.draw(&render_scene, Mode::Diorama, viewport, false, None, None)?;
        Ok((ticket, r.last_frame_stats().clone()))
    })?;

    harness.finalize(json!({
        "world": "rivervale",
        "crowd_n": crowd_n,
        "rigged_model": "examples/archive-room/models/Knight.glb",
        "total_shapes": last_total_shapes,
    }))
}

// ---------------------------------------------------------------------------
// 3. B-UI: Pure rge-ui stress (2000+ nodes, 500-row scroll, 200-row log, 3 blur panels)
// ---------------------------------------------------------------------------

fn build_b_ui_document() -> Result<(UiDocument, Theme, usize)> {
    let theme_json = json!({
        "name": "b-ui-stress-dark",
        "tokens": {
            "bg": "#0e1218",
            "panel": "rgba(18, 22, 30, 0.86)",
            "row": "rgba(32, 38, 52, 0.72)",
            "row_hover": "rgba(56, 84, 128, 0.88)",
            "text": "#eef2f7",
            "muted": "#9aa8be",
            "accent": "#58a6ff",
            "gold": "#e8c56b"
        },
        "classes": {
            "glass_panel": {
                "background": "$panel",
                "border_width": 1.0,
                "border_color": "rgba(120, 170, 240, 0.35)",
                "radius": 10.0,
                "backdrop_blur": 12.0,
                "padding": 10.0,
                "gap": 6.0
            },
            "agent_row": {
                "height": 28.0,
                "padding": [4.0, 8.0],
                "gap": 8.0,
                "background": "$row",
                "radius": 4.0,
                "align_items": "center"
            },
            "log_line": {
                "font_size": 12.0,
                "line_height": 17.0,
                "color": "$text"
            }
        },
        "class_states": {
            "agent_row": {
                "hover": {
                    "background": "$row_hover"
                }
            }
        }
    });
    let theme: Theme = serde_json::from_value(theme_json)?;

    // 500-row scrollable list × 4 nodes/row = 2000 nodes inside list + 200 rich-text log lines + chrome ≈ 2240 nodes.
    let mut list_rows: Vec<Value> = Vec::with_capacity(500);
    for i in 0..500usize {
        let bind_idx = i % 50;
        list_rows.push(json!({
            "id": format!("agent_row_{i}"),
            "kind": "row",
            "class": "agent_row",
            "interactive": true,
            "children": [
                {
                    "id": format!("agent_badge_{i}"),
                    "kind": "box",
                    "style": { "width": 10.0, "height": 10.0, "radius": 5.0, "background": "$accent" }
                },
                {
                    "id": format!("agent_name_{i}"),
                    "kind": "text",
                    "text": format!("城镇居民 #{i:03} · 工坊"),
                    "style": { "font_size": 12.0, "color": "$text", "flex_grow": 1.0 }
                },
                {
                    "id": format!("agent_mood_{i}"),
                    "kind": "text",
                    "bind_text": format!("metric.mood_{bind_idx}"),
                    "text": "心情 85%",
                    "style": { "font_size": 11.0, "color": "$gold", "width": 84.0 }
                }
            ]
        }));
    }

    let mut log_rows: Vec<Value> = Vec::with_capacity(200);
    for i in 0..200usize {
        log_rows.push(json!({
            "id": format!("log_row_{i}"),
            "kind": "rich_text",
            "class": "log_line",
            "text": format!("[b][color=#7cc8ff]事件 #{i:03}[/color][/b]：铁匠与商人在集市交换了 [color=#e8c56b]{} 枚银币[/color]，声望 +{}。", (i * 7 + 13) % 90, (i % 5) + 1),
        }));
    }

    let mut header_kpis: Vec<Value> = Vec::with_capacity(12);
    for i in 0..12usize {
        header_kpis.push(json!({
            "id": format!("kpi_{i}"),
            "kind": "text",
            "bind_text": format!("metric.kpi_{i}"),
            "text": format!("指标{i}: 100"),
            "style": { "font_size": 12.0, "color": "$text" }
        }));
    }

    let doc_json = json!({
        "schema_version": rge_ui::UI_SCHEMA_VERSION,
        "title": "B-UI 压力基准",
        "design_size": [1920, 1080],
        "root": {
            "id": "root",
            "kind": "stack",
            "style": { "width": "100%", "height": "100%", "background": "$bg" },
            "children": [
                {
                    "id": "top_bar",
                    "kind": "row",
                    "class": "glass_panel",
                    "style": {
                        "position": "absolute",
                        "left": 16.0,
                        "top": 12.0,
                        "width": 1888.0,
                        "height": 48.0,
                        "align_items": "center",
                        "gap": 18.0
                    },
                    "children": header_kpis
                },
                {
                    "id": "left_roster_panel",
                    "kind": "column",
                    "class": "glass_panel",
                    "style": {
                        "position": "absolute",
                        "left": 16.0,
                        "top": 72.0,
                        "width": 560.0,
                        "height": 988.0
                    },
                    "children": [
                        {
                            "id": "roster_title",
                            "kind": "text",
                            "text": "活跃居民名册 (500 行 / 2000+ 节点)",
                            "style": { "font_size": 15.0, "font_weight": 700, "color": "$text" }
                        },
                        {
                            "id": "roster_scroll",
                            "kind": "scroll",
                            "scroll": { "vertical": true, "horizontal": false },
                            "style": { "width": "100%", "flex_grow": 1.0, "gap": 4.0 },
                            "children": list_rows
                        }
                    ]
                },
                {
                    "id": "right_log_panel",
                    "kind": "column",
                    "class": "glass_panel",
                    "style": {
                        "position": "absolute",
                        "right": 16.0,
                        "top": 72.0,
                        "width": 620.0,
                        "height": 988.0
                    },
                    "children": [
                        {
                            "id": "log_title",
                            "kind": "text",
                            "text": "社会模拟富文本叙事日志 (200 行)",
                            "style": { "font_size": 15.0, "font_weight": 700, "color": "$text" }
                        },
                        {
                            "id": "log_scroll",
                            "kind": "scroll",
                            "scroll": { "vertical": true, "horizontal": false },
                            "style": { "width": "100%", "flex_grow": 1.0, "gap": 4.0 },
                            "children": log_rows
                        }
                    ]
                }
            ]
        }
    });
    let doc: UiDocument = serde_json::from_value(doc_json)?;
    fn count_nodes(n: &UiNode) -> usize {
        1 + n.children.iter().map(count_nodes).sum::<usize>()
    }
    let total_nodes = count_nodes(&doc.root);
    Ok((doc, theme, total_nodes))
}

pub fn run_b_ui(opts: BenchOptions) -> Result<Value> {
    let (doc, theme, total_nodes) = build_b_ui_document()?;
    let mut engine = UiEngine::new(doc, theme, PathBuf::from("."))?;
    let mut harness = BenchHarness::new(opts)?;
    let mut dummy_clouds = agf_render::CloudLayer::default();
    let tier_cfg = harness
        .opts
        .tier
        .apply_to_renderer(&mut harness.renderer, &mut dummy_clouds);
    harness.set_tier_config(tier_cfg);

    let size = harness.size;
    let logical = [size[0] as f32, size[1] as f32];
    let empty_vp = HashMap::new();
    let mut binding_cursor = 0usize;

    // Initial layout so hit-testing/scroll events have valid rects from frame 0.
    let _ = engine.render_frame(logical, 1.0, DebugOverlay::default());

    harness.run_loop(|r, idx, _is_warmup, collect| {
        engine.tick(1.0 / 60.0);
        // Scripted hover sweep across roster rows.
        let hover_y = 120.0 + ((idx * 19) % 860) as f32;
        let _ = engine.handle_event(UiEvent::PointerMove {
            pos: [220.0, hover_y],
        });
        // Scripted scroll over both the 500-row roster and 200-row log.
        let scroll_dir = if (idx / 30) % 2 == 0 { -28.0 } else { 28.0 };
        let _ = engine.handle_event(UiEvent::Wheel {
            pos: [220.0, 420.0],
            delta: [0.0, scroll_dir],
        });
        let _ = engine.handle_event(UiEvent::Wheel {
            pos: [logical[0] - 240.0, 420.0],
            delta: [0.0, scroll_dir],
        });
        // Mutate ~50 bindings per second (~1 per frame at 60 Hz; 50 updates every 60 frames).
        let updates_this_frame = if idx % 6 == 0 { 5 } else { 0 };
        for _ in 0..updates_this_frame {
            let k = binding_cursor % 50;
            engine.set_data(
                format!("metric.mood_{k}"),
                format!("心情 {}%", 50 + ((idx + binding_cursor * 3) % 50)),
            );
            if k < 12 {
                engine.set_data(
                    format!("metric.kpi_{k}"),
                    format!("指标{k}: {}", 100 + ((idx * 7 + k) % 900)),
                );
            }
            binding_cursor += 1;
        }

        engine.collect_stats = collect;
        let display = engine.render_frame(logical, 1.0, DebugOverlay::default());
        if collect {
            let u = engine.last_frame_stats();
            perf::record_span_ms("ui.layout", u.layout_ms);
            perf::record_span_ms("ui.paint", u.paint_ms);
        }
        let ticket = r.draw_rge_ui(
            None,
            &display,
            &engine.theme,
            &engine.base_dir,
            &engine.text,
            Color::rgba(0.05, 0.06, 0.08, 1.0),
            &empty_vp,
            None,
            false,
        )?;
        let mut stats = r.last_frame_stats().clone();
        if collect {
            let u = engine.last_frame_stats();
            stats.apply_ui_cpu(
                u.nodes_total,
                u.nodes_layout,
                u.paint_area_px,
                u.primitives,
                u.text_cache_hits,
                u.text_cache_misses,
            );
        }
        Ok((ticket, stats))
    })?;

    harness.finalize(json!({
        "ui_nodes_authored": total_nodes,
        "list_rows": 500,
        "rich_log_rows": 200,
        "blur_panels": 3,
        "binding_updates_per_sec": 50,
    }))
}

// ---------------------------------------------------------------------------
// 4. B-SIM-1K / B-SIM-10K: Deterministic MockSocialSim + Path A client pipeline
// ---------------------------------------------------------------------------

fn sync_sim_ui_bindings(engine: &mut UiEngine, view: &Value, drafts_count: usize, revision: u64) {
    engine.set_data("scene.title", "社会模拟压测 · 东塔档案室");
    engine.set_data("status.badge", format!("已连接 · 视图 {revision}"));
    engine.set_data("mode.label", "当前视图：3D 立体");
    if let Some(scroll) = engine.doc.root.find_mut("log_scroll") {
        scroll.children.clear();
        if let Some(items) = view["ui"]["log"].as_array() {
            for (i, item) in items.iter().enumerate() {
                if let Some(text) = item["text"].as_str() {
                    scroll.children.push(UiNode {
                        id: format!("log_auth_{i}"),
                        kind: NodeKind::RichText,
                        text: Some(text.to_owned()),
                        ..Default::default()
                    });
                }
            }
        }
        for d in 0..drafts_count {
            scroll.children.push(UiNode {
                id: format!("log_draft_{d}"),
                kind: NodeKind::RichText,
                text: Some("流式叙事生成中…".to_owned()),
                ..Default::default()
            });
        }
    }
}

pub fn run_b_sim(opts: BenchOptions, entity_count: usize) -> Result<Value> {
    let project_path = repo_path("examples/archive-room/project.agf.json");
    let ui_path = repo_path("examples/ui-showcase/live_hall.ui.json");
    let project = agf_assets::Project::load(&project_path)
        .with_context(|| format!("load {}", project_path.display()))?;
    let mut ui_engine = UiEngine::load_files(&ui_path, None)
        .with_context(|| format!("load {}", ui_path.display()))?;
    let scene_id = project.config["default_scene_id"]
        .as_str()
        .unwrap_or("east-archive")
        .to_owned();

    let sim_hz = opts.sim_hz;
    let sim_move_pct = opts.sim_move_pct;
    let mut sim = MockSocialSim::new(MockSimConfig {
        entity_count,
        patch_hz: sim_hz,
        move_pct: sim_move_pct,
        seed: opts.seed,
        scene_id,
        ..Default::default()
    });
    let mut replica = Replica::default();
    for raw in sim.initial_messages() {
        let env = Envelope::decode(&raw)?;
        replica.apply(env)?;
    }

    // Hold a shared Arc<Value> clone across frames just like `watch::Sender` + `LiveUiController`
    // so P-1 (`Arc::make_mut` deep-cloning the entire view JSON) is measured authentically!
    let mut held_view = replica.shared_view();
    let (mut scene, _) = crate::projection::project(&project, &held_view, Mode::Diorama, 0.0)?;
    sync_sim_ui_bindings(&mut ui_engine, &held_view, 0, replica.revision.unwrap_or(0));

    let mut harness = BenchHarness::new(opts)?;
    let mut dummy_clouds = agf_render::CloudLayer::default();
    let tier_cfg = harness
        .opts
        .tier
        .apply_to_renderer(&mut harness.renderer, &mut dummy_clouds);
    harness.set_tier_config(tier_cfg);

    let size = harness.size;
    let logical = [size[0] as f32, size[1] as f32];
    let empty_vp = HashMap::new();
    let frame_dt_s = 1.0_f64 / 60.0;
    let tick_period_s = 1.0_f64 / f64::from(sim_hz.max(0.5));
    let mut sim_accum_s = 0.0_f64;
    let mut sim_tick = 0_u64;

    harness.run_loop(|r, idx, _is_warmup, collect| {
        sim_accum_s += frame_dt_s;
        let mut view_updated = false;
        let now_ms = ((idx as f64) * frame_dt_s * 1000.0) as u64;
        while sim_accum_s >= tick_period_s {
            sim_accum_s -= tick_period_s;
            let raw_msgs = sim.tick_messages(sim_tick);
            sim_tick += 1;
            for raw in raw_msgs {
                perf::record_protocol_message(raw.len() as u64);
                let env = {
                    let _g = perf::span("protocol.decode");
                    Envelope::decode(&raw)?
                };
                replica.apply_at(env, now_ms)?;
            }
            view_updated = true;
        }

        if view_updated {
            // Keep previous `held_view` alive during `replica.apply_at` above (refcount >= 2),
            // then swap to the new shared view, exactly mirroring `live/mod.rs` watch channel.
            held_view = replica.shared_view();
            {
                let _g = perf::span("project.delta");
                let (projected, _) = crate::projection::with_cues(
                    &project,
                    &held_view,
                    Mode::Diorama,
                    now_ms as f64,
                    replica.transient.active.iter(),
                    now_ms,
                )?;
                scene = projected;
            }
            sync_sim_ui_bindings(
                &mut ui_engine,
                &held_view,
                replica.transient.drafts.len(),
                replica.revision.unwrap_or(0),
            );
        }

        ui_engine.collect_stats = collect;
        ui_engine.tick(frame_dt_s as f32);
        let display = ui_engine.render_frame(logical, 1.0, DebugOverlay::default());
        if collect {
            let u = ui_engine.last_frame_stats();
            perf::record_span_ms("ui.layout", u.layout_ms);
            perf::record_span_ms("ui.paint", u.paint_ms);
        }

        if let Some((env, clear)) = crate::projection::environment(&project, &held_view) {
            r.environment = Some(env);
            r.clear_rgba = clear;
        }
        r.time_seconds = (idx as f32) / 60.0;
        r.camera = Some(
            crate::projection::pose(&project, &held_view, Mode::Diorama, None)
                .map(|p| p.camera(Mode::Diorama, size))
                .unwrap_or_else(|| Camera::fit(scene.bounds, size, Mode::Diorama)),
        );
        let ticket = r.draw_rge_ui(
            Some((&scene, Mode::Diorama)),
            &display,
            &ui_engine.theme,
            &ui_engine.base_dir,
            &ui_engine.text,
            Color::rgba(0.05, 0.06, 0.08, 1.0),
            &empty_vp,
            None,
            false,
        )?;
        let mut stats = r.last_frame_stats().clone();
        if collect {
            let u = ui_engine.last_frame_stats();
            stats.apply_ui_cpu(
                u.nodes_total,
                u.nodes_layout,
                u.paint_area_px,
                u.primitives,
                u.text_cache_hits,
                u.text_cache_misses,
            );
        }
        Ok((ticket, stats))
    })?;

    harness.finalize(json!({
        "project": "examples/archive-room/project.agf.json",
        "ui": "examples/ui-showcase/live_hall.ui.json",
        "entities": entity_count,
        "sim_hz": sim_hz,
        "sim_move_pct": sim_move_pct,
        "sim_ticks_executed": sim_tick,
        "final_revision": replica.revision,
    }))
}

// ---------------------------------------------------------------------------
// 5. B-SCRIPT-1K: agf play + Luau 1000 moving entities + 100 rge.ui values/tick
// ---------------------------------------------------------------------------

#[cfg(feature = "script")]
pub fn run_b_script_1k(opts: BenchOptions) -> Result<Value> {
    use crate::play::config::PlayConfig;
    use crate::play::script_bridge::ScriptBridge;
    use crate::play::session::Session;
    use agf_assets::mesh_gen::{build_glb, preset_gothic_pillar};

    let tmp = std::env::temp_dir().join(format!(
        "agf-bench-script-1k-{}-{}",
        std::process::id(),
        opts.seed
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp)?;

    let pillar = build_glb(&preset_gothic_pillar(1.6))?;
    std::fs::write(tmp.join("hero.glb"), &pillar.glb_bytes)?;
    std::fs::copy(
        repo_path("examples/play/castle-demo.input.json"),
        tmp.join("input.json"),
    )?;
    let world_json = json!({
        "schema": "agf-world/0.1",
        "id": "bench-script-1k",
        "terrain": { "size_m": 256, "resolution": 65, "seed": opts.seed },
        "actors": [
            {
                "id": "hero",
                "model": "hero.glb",
                "position": [0.0, 0.0, 0.0],
                "size_m": 1.8,
                "pivot": "base"
            }
        ],
        "cameras": [
            {
                "name": "overview",
                "eye": [0.0, 32.0, 46.0],
                "target": [0.0, 1.0, 0.0],
                "fov_deg": 48.0,
                "time_of_day": 13.0
            }
        ]
    });
    std::fs::write(tmp.join("world.json"), serde_json::to_vec(&world_json)?)?;
    let play_json = json!({
        "schema": "agf-play/0.1",
        "world": "world.json",
        "input_map": "input.json",
        "hero": { "actor": "hero", "spawn": [0.0, 0.0] },
        "camera_modes": { "cinematic": ["overview"] }
    });
    let play_cfg: PlayConfig = serde_json::from_value(play_json)?;

    // Deterministic Luau stress script: 1000 moving entities + 100 rge.ui bindings updated every tick.
    let luau_src = r#"--!strict
local rge = require("@rge")

local N_ENTITIES = 1000
local N_UI_KEYS = 100
local ids: { string } = {}
local base_x: { number } = {}
local base_z: { number } = {}
local phases: { number } = {}

local M = {
	state = { spawned = false },
	on_init = function(st: any)
		local mesh = rge.geom.preset_mesh("pillar", 1.1)
		local cols = 32
		for i = 1, N_ENTITIES do
			local gx = ((i - 1) % cols) - 16
			local gz = math.floor((i - 1) / cols) - 16
			local x = gx * 1.4
			local z = gz * 1.4
			local id = "script_agent_" .. tostring(i)
			rge.entity.spawn({
				id = id,
				model = mesh.handle,
				position = { x, 0.0, z },
				rotation_deg = { 0.0, 0.0, 0.0 },
				scale = 1.0,
				state = "walk",
			})
			ids[i] = id
			base_x[i] = x
			base_z[i] = z
			phases[i] = i * 0.137
		end
		for k = 1, N_UI_KEYS do
			rge.ui.set_data("sim_metric_" .. tostring(k), 0)
		end
		st.spawned = true
	end,
	on_frame = function(_dt_s: number, time_s: number, _st: any)
		local tick = rge.time.tick()
		for i = 1, N_ENTITIES do
			local a = phases[i] + time_s * 1.2
			local x = base_x[i] + math.cos(a) * 0.65
			local z = base_z[i] + math.sin(a) * 0.65
			rge.entity.set_transform(ids[i], { x, 0.0, z }, { (a * 57.2958) % 360.0, 0.0, 0.0 })
		end
		for k = 1, N_UI_KEYS do
			rge.ui.set_data("sim_metric_" .. tostring(k), tick * 100 + k)
		end
	end,
}

return M
"#;
    let script_path = tmp.join("b_script_1k.luau");
    std::fs::write(&script_path, luau_src)?;

    let mut session = Session::load(play_cfg, &tmp, None, &|_| {})?;
    let mut bridge = ScriptBridge::new(&mut session, &[script_path], opts.seed)?;

    let mut harness = BenchHarness::new(opts)?;
    let tier_cfg = harness
        .opts
        .tier
        .apply_to_renderer(&mut harness.renderer, &mut session.bundle.world.clouds);
    harness.set_tier_config(tier_cfg);

    let size = harness.size;
    let viewport = [0, 0, size[0], size[1]];
    let clip = session.clip;
    let mut ticks_run = 0u64;

    harness.run_loop(|r, idx, _is_warmup, _collect| {
        // Advance 1 fixed simulation tick per frame so script.tick + script.sync run every frame.
        session.advance_ticks(1);
        bridge.step(&mut session, 1.0 / 60.0, [0.0, 0.0], size, false)?;
        ticks_run += 1;

        let t = (idx as f32) / 60.0;
        r.time_seconds = t;
        scene_gate::apply_world(r, &session.bundle.world);
        let eye = Vec3::new((t * 0.3).sin() * 28.0, 26.0, 42.0);
        r.camera = Some(look_camera(eye, Vec3::new(0.0, 1.0, 0.0), 0.72, size, clip));
        let ticket = r.draw(
            &session.bundle.world.scene,
            Mode::Diorama,
            viewport,
            false,
            None,
            None,
        )?;
        Ok((ticket, r.last_frame_stats().clone()))
    })?;

    let _ = std::fs::remove_dir_all(&tmp);
    harness.finalize(json!({
        "script_entities": 1000,
        "ui_bindings_per_tick": 100,
        "ticks_run": ticks_run,
        "ui_data_keys_synced": session.script_ui.data.len(),
        "shapes": session.bundle.world.scene.shapes.len(),
    }))
}

#[cfg(not(feature = "script"))]
pub fn run_b_script_1k(_opts: BenchOptions) -> Result<Value> {
    anyhow::bail!("B-SCRIPT-1K requires the `script` Cargo feature (rebuild with `--features script`)")
}

// ---------------------------------------------------------------------------
// 6. B-NIGHT: Accelerated 24h day/night cycle (1 day = 60s) + 200 point lights
// ---------------------------------------------------------------------------

pub fn run_b_night(opts: BenchOptions) -> Result<Value> {
    let night_lights = opts.night_lights;
    let seed = opts.seed;
    let night_world = repo_path("examples/worlds/showcase-v6-night.world.json");
    let (mut world, clip) = if night_world.is_file() {
        let bundle = crate::world_builder::build_world_file(&night_world, None)?;
        let clip = crate::world_builder::clip_planes(&bundle);
        (bundle.world, clip)
    } else {
        let (mut w, c) = load_rivervale_world()?;
        w.set_hour(21.5);
        (w, c)
    };

    // Inject N deterministic warm dynamic point lights into `village_lantern_spots` so
    // `advance_day_cycle` -> `apply_lighting_state` preserves and modulates all 200+ lights
    // across dusk -> midnight -> dawn instead of overwriting `all_lights`.
    let mut rng = seed ^ 0x517c_c1b7_2722_0a95;
    let mut next_f32 = || -> f32 {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        (rng & 0x00ff_ffff) as f32 / 16_777_215.0
    };
    for i in 0..night_lights {
        let angle = (i as f32) * 2.399_963; // golden-angle spiral
        let r_m = 4.0 + (i as f32 / night_lights.max(1) as f32).sqrt() * 48.0;
        let x = -4.0 + angle.cos() * r_m;
        let z = 6.0 + angle.sin() * r_m;
        let y = outdoor_world::height_at(x, z).max(outdoor_world::WATER_LEVEL) + 2.2 + next_f32() * 1.5;
        let warm = 0.8 + next_f32() * 0.2;
        let range = 9.0 + next_f32() * 7.0;
        let intensity = 6.5 + next_f32() * 5.0;
        world.village_lantern_spots.push((
            [x, y, z],
            [1.0, 0.62 * warm, 0.28 * warm],
            range,
            intensity,
        ));
    }

    // Accelerated 24h cycle: 1 full day = 60 seconds (PERF_DESIGN_v2 §4.2), starting at twilight (19.5h).
    world.set_day_cycle(60.0);
    world.set_hour(19.5);

    let mut harness = BenchHarness::new(opts)?;
    let tier_cfg = harness.opts.tier.apply_to_renderer(&mut harness.renderer, &mut world.clouds);
    harness.set_tier_config(tier_cfg);

    let size = harness.size;
    let viewport = [0, 0, size[0], size[1]];
    let frames_total = harness.opts.frames.max(1);
    // Advance across dusk -> midnight -> dawn (e.g., 60s day_length => 0.4h per real second;
    // step 0.25s per frame so 60 frames traverse 6 hours of the 60s accelerated day/night cycle).
    let step_dt_s = 0.25_f32;
    let start_hour = world.hour;

    harness.run_loop(|r, idx, _is_warmup, _collect| {
        let t = (idx as f32) * step_dt_s;
        world.advance_day_cycle(step_dt_s);
        let u = idx as f32 / frames_total as f32;
        let theta = u * std::f32::consts::TAU * 0.5;
        let eye = Vec3::new(-6.2 + theta.sin() * 18.0, 12.8, 48.0 - theta.cos() * 8.0);
        let target = Vec3::new(2.0, 5.0, 2.0);
        world.animate(t);
        world.update_lod(eye);
        r.time_seconds = t;
        scene_gate::apply_world(r, &world);
        r.camera = Some(look_camera(eye, target, 0.68, size, clip));
        let ticket = r.draw(&world.scene, Mode::Diorama, viewport, false, None, None)?;
        Ok((ticket, r.last_frame_stats().clone()))
    })?;

    harness.finalize(json!({
        "world": if night_world.is_file() { "examples/worlds/showcase-v6-night.world.json" } else { "rivervale" },
        "day_length_s": 60.0,
        "start_hour": start_hour,
        "end_hour": world.hour,
        "dynamic_lights_authored": world.all_lights.len(),
        "gpu_light_cap": agf_render::MAX_DYNAMIC_LIGHTS,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b_ui_document_constructs_over_2000_nodes_and_renders_cpu() {
        let (doc, theme, total_nodes) = build_b_ui_document().unwrap();
        assert!(
            total_nodes >= 2000,
            "B-UI must have >= 2000 nodes (got {total_nodes})"
        );
        let mut engine = UiEngine::new(doc, theme, PathBuf::from(".")).unwrap();
        engine.collect_stats = true;
        let dl = engine.render_frame([1920.0, 1080.0], 1.0, DebugOverlay::default());
        assert!(!dl.commands.is_empty());
        assert!(engine.last_frame_stats().nodes_total >= 2000);
        assert!(engine.last_frame_stats().nodes_layout >= 2000);
        assert!(engine.last_frame_stats().primitives > 100);
    }

    #[test]
    fn parse_bench_args_accepts_all_scenes_and_tiers() {
        for s in super::super::BenchScene::ALL {
            for t in ["T0", "T1", "T2", "T3", "T4"] {
                let args: Vec<String> = vec![
                    "--scene".into(),
                    s.as_str().into(),
                    "--tier".into(),
                    t.into(),
                    "--frames".into(),
                    "10".into(),
                    "--repeat".into(),
                    "3".into(),
                    "--ab-overhead".into(),
                    "2".into(),
                ];
                let parsed = super::super::parse_args(&args).unwrap();
                assert_eq!(parsed.scene, *s);
                assert_eq!(parsed.frames, 10);
                assert_eq!(parsed.repeat, 3);
                assert_eq!(parsed.ab_overhead, 2);
            }
        }
    }
}
