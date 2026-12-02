//! Native presentation benchmarks. The measured intervals end after queue presentation.
use super::{Mode, Native, Player, Scene, Shape, egui};
use agf_core::{Placement, mesh::Mesh};
use anyhow::{Context, Result, ensure};
use glam::Vec3;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoop},
    window::WindowId,
};
#[path = "bench_session.rs"]
mod session;
const SIZE: [u32; 2] = [1920, 1080];
fn fixture(name: &str) -> PathBuf {
    agf_assets::tools_root().join(name)
}
fn shape(
    asset: Option<Arc<Mesh>>,
    min: [f32; 3],
    max: [f32; 3],
    color: [f32; 4],
    id: Option<String>,
) -> Shape {
    Shape {
        placement: Placement {
            mesh: asset,
            ..Default::default()
        },
        min,
        max,
        color,
        cell: None,
        object: id,
    }
}
struct Board {
    scene: Scene,
    selected: Option<String>,
    drawn_selection: Option<String>,
    logs: Vec<String>,
    tris: usize,
    static_count: usize,
    actors: usize,
}
impl Board {
    fn load(mode: Mode) -> Result<Self> {
        let mut shapes = Vec::new();
        let (bounds, statics, actors) = if mode == Mode::Map {
            let mut deps = std::collections::BTreeMap::new();
            let mut pixels = Vec::with_capacity(32 * 16 * 4);
            for _ in 0..16 {
                for x in 0..32 {
                    pixels.extend(if x < 16 {
                        [91, 115, 75, 255]
                    } else {
                        [102, 125, 83, 255]
                    });
                }
            }
            let mut png = Vec::new();
            {
                let mut enc = png::Encoder::new(&mut png, 32, 16);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                enc.write_header()?.write_image_data(&pixels)?;
            }
            deps.insert("floor.png".to_owned(), png);
            let data: Vec<_> = (0..10000).map(|n| 1 + (n % 100 + n / 100) % 2).collect();
            let doc = json!({"orientation":"orthogonal","width":100,"height":100,"tilewidth":16,"tileheight":16,"tilesets":[{"firstgid":1,"image":"floor.png","tilewidth":16,"tileheight":16,"tilecount":2,"columns":2}],"layers":[{"type":"tilelayer","width":100,"height":100,"data":data}]});
            let map = agf_assets::tiled::TileMap::load(&serde_json::to_vec(&doc)?, &deps)?;
            for ch in map.chunks() {
                let [x, y, w, h] = ch.rect;
                shapes.push(shape(
                    Some(ch.mesh),
                    [x as f32, 0., y as f32],
                    [(x + w) as f32, 0., (y + h) as f32],
                    [1.; 4],
                    None,
                ));
            }
            let img = Arc::new(agf_assets::model::image(&fs::read(fixture(
                "tests/bench/token.png",
            ))?)?);
            let token = Arc::new(agf_assets::model::sprite(
                img.clone(),
                [0, 0, img.width, img.height],
                false,
            )?);
            for i in 0..1000 {
                let x = 1. + (i % 40) as f32 * 2.48;
                let z = 1. + (i / 40) as f32 * 4.;
                shapes.push(shape(
                    Some(token.clone()),
                    [x - 0.45, 0., z - 0.45],
                    [x + 0.45, 0., z + 0.45],
                    [1.; 4],
                    Some(format!("token-{i}")),
                ));
            }
            ([0., 0., 100., 100.], 10000, 1000)
        } else {
            let house = Arc::new(agf_assets::model::load(
                &fs::read(fixture("tests/bench/house.glb"))?,
                None,
                |_| anyhow::bail!("unexpected house dependency"),
            )?);
            let path = fixture("examples/archive-room/models/Knight.glb");
            let dir = path.parent().unwrap().canonicalize()?;
            let knight = Arc::new(agf_assets::model::load(&fs::read(&path)?, None, |p| {
                agf_assets::project::read_local(&dir, p)
            })?);
            shapes.push(shape(
                None,
                [0., -0.1, 0.],
                [60., 0., 40.],
                [0.25, 0.32, 0.18, 1.],
                None,
            ));
            for i in 0..200 {
                let x = (i % 20) as f32 * 3.;
                let z = (i / 20) as f32 * 4.;
                shapes.push(shape(
                    Some(house.clone()),
                    [x, 0., z],
                    [x + 1.6, 1.6, z + 2.],
                    [1.; 4],
                    Some(format!("house-{i}")),
                ));
            }
            let ext = Vec3::from(knight.bounds[1]) - Vec3::from(knight.bounds[0]);
            let extent = ext / ext.y * 1.8;
            for i in 0..20 {
                let pos = Vec3::new((i % 10) as f32 * 5.5 + 2., 0., (i / 10) as f32 * 16. + 11.);
                let mut s = shape(
                    Some(knight.clone()),
                    pos.to_array(),
                    (pos + extent).to_array(),
                    [1.; 4],
                    Some(format!("knight-{i}")),
                );
                s.placement.playback = Some(agf_core::animation::Playback {
                    clip: 5,
                    speed: 1.,
                    looping: true,
                    start: 0.,
                });
                shapes.push(s);
            }
            ([0., 0., 60., 40.], 200, 20)
        };
        let tris = shapes
            .iter()
            .map(|s| {
                s.placement
                    .mesh
                    .as_ref()
                    .map_or(12, |m| m.parts.iter().map(|p| p.indices.len() / 3).sum())
            })
            .sum();
        ensure!(
            mode == Mode::Map || tris <= 250000,
            "bench fixture exceeds triangle budget"
        );
        Ok(Self {
            scene: Scene {
                visibility: None,
                bounds,
                shapes: shapes.into(),
            },
            selected: None,
            drawn_selection: None,
            logs: (0..200)
                .map(|i| format!("第 {} 条场景记录", i + 1))
                .collect(),
            tris,
            static_count: statics,
            actors,
        })
    }
}
impl Player for Board {
    fn selected_objects(&self) -> &[String] {
        self.selected.as_slice()
    }
    fn scene(&self) -> &Scene {
        &self.scene
    }
    fn panel(&mut self, ui: &mut egui::Ui) {
        self.drawn_selection = self.selected.clone();
        ui.heading("地图");
        ui.label(format!("对象 {}", self.actors));
        if let Some(sel) = &self.selected {
            ui.label(sel);
        }
        ui.separator();
        let height = ui.text_style_height(&egui::TextStyle::Body);
        egui::ScrollArea::vertical()
            .id_salt("bench-log")
            .max_height(ui.available_height().max(100.))
            .show_rows(ui, height, self.logs.len(), |ui, range| {
                for i in range {
                    ui.label(&self.logs[i]);
                }
            });
    }
    fn pick(&mut self, s: &Shape) {
        self.selected = s.object.clone()
    }
    fn environment(&self) -> Option<(agf_render::Environment, [f64; 4])> {
        Some((Default::default(), [0.015, 0.02, 0.03, 1.]))
    }
}
struct Bench {
    session: Option<(session::Session, fs::File)>,
    board: Board,
    mode: Mode,
    case: String,
    out: PathBuf,
    native: Option<Native>,
    start: Instant,
    last: Option<Instant>,
    raw: BufWriter<fs::File>,
    samples: Vec<f64>,
    gpu_raw: BufWriter<fs::File>,
    gpu_samples: Vec<f64>,
    gpu_supported: bool,
    first_measured: Option<u64>,
    result: Option<Result<Value>>,
}
impl Bench {
    fn frame(&mut self) -> Result<bool> {
        let n = self.native.as_mut().context("missing benchmark surface")?;
        if let Some((s, file)) = &mut self.session {
            s.tick(
                self.start.elapsed(),
                &mut self.board,
                &mut self.mode,
                session::Surface {
                    frame: n.renderer.frame_id,
                    viewport: n.last_viewport,
                    scale: n.ctx.pixels_per_point(),
                    resources: n.renderer.resource_counts(),
                    input: &mut n.extra_input,
                },
                file,
            )?;
        }
        n.renderer.time_seconds = self.start.elapsed().as_secs_f32();
        let previous = n.renderer.frame_id;
        n.frame(&mut self.board, &mut self.mode, None, None)?;
        let now = Instant::now();
        if n.renderer.frame_id != previous
            && let Some((s, _)) = &mut self.session
        {
            s.observe(&self.board, now);
        }

        if n.renderer.frame_id == previous {
            ensure!(
                self.last.unwrap_or(self.start).elapsed() < Duration::from_secs(15),
                "window occluded or stalled for 15 seconds"
            );
            return Ok(false);
        }
        let size = n.window.inner_size();
        ensure!(
            [size.width, size.height] == SIZE,
            "benchmark physical resolution changed: {size:?}"
        );
        let age = (now - self.start).as_secs_f64();
        if age >= 10. {
            self.first_measured.get_or_insert(n.renderer.frame_id);
        }
        for (frame, ms) in n.renderer.take_world_timings()? {
            if self.first_measured.is_some_and(|first| frame >= first) {
                serde_json::to_writer(
                    &mut self.gpu_raw,
                    &json!({"frame":frame,"world_pass_gpu_ms":ms}),
                )?;
                writeln!(self.gpu_raw)?;
                self.gpu_samples.push(ms);
            }
        }
        let last = self.last.replace(now);
        if let Some(last) = last
            && age >= 10.
        {
            let interval = (now - last).as_secs_f64() * 1000.;
            self.samples.push(interval);
            let row = json!({"frame":n.renderer.frame_id,"elapsed_s":age,"application_present_interval_ms":interval,"surface_acquire_ms":n.timings[0],"player_ui_ms":n.timings[1],"world_ui_submit_ms":n.timings[2],"culled":n.renderer.culled});
            serde_json::to_writer(&mut self.raw, &row)?;
            writeln!(self.raw)?;
        }
        let duration = if self.session.is_some() { 1810. } else { 70. };
        if age < duration {
            return Ok(false);
        }
        self.raw.flush()?;
        self.gpu_raw.flush()?;
        self.gpu_samples.sort_by(f64::total_cmp);
        let gpu_pct = |q: usize| {
            self.gpu_samples
                .get((self.gpu_samples.len() * q).div_ceil(100).saturating_sub(1))
                .copied()
        };
        ensure!(!self.samples.is_empty(), "no present samples");
        self.samples.sort_by(f64::total_cmp);
        let pct = |q: usize| self.samples[(self.samples.len() * q).div_ceil(100) - 1];
        let info = n.renderer.gpu.adapter.get_info();
        n.renderer.capture()?.save(&self.out.join("final.png"))?;
        let mut r = json!({"case":self.case,"warmup_seconds":10,"sample_seconds":age-10.,"n":self.samples.len(),"gpu":info.name,"backend":format!("{:?}",info.backend),"driver":info.driver,
            "viewport":SIZE,"scale_factor":n.window.scale_factor(),"vsync":format!("{:?}",n.config.present_mode),"render_profile":"standard_v1","samples":n.renderer.samples,"execution_path":"optimized","seed":42,
            "terrain_cells_or_static_objects":self.board.static_count,"actors":self.board.actors,"triangles":self.board.tris,"p50_ms":pct(50),"p95_ms":pct(95),"p99_ms":pct(99),
            "passed":pct(95)<=16.7 && pct(99)<=33.3,"timing":"application interval after queue.present","gpu_timestamp_ms":if self.gpu_supported {json!({"scope":"world_render_pass","sample_every_frames":30,"n":self.gpu_samples.len(),"p50":gpu_pct(50),"p95":gpu_pct(95),"p99":gpu_pct(99)})} else {Value::Null},"artifacts":["samples.jsonl","final.png","bench.json"]});
        r["monitor"] = n.window.current_monitor().map_or(Value::Null, |display| {
            let pos = display.position();
            let size = display.size();
            json!({"name":display.name(),"desktop_origin":[pos.x,pos.y],
                   "display_size":[size.width,size.height],"scale_factor":display.scale_factor(),
                   "refresh_rate_millihz":display.refresh_rate_millihertz()})
        });
        if let Some((s, _)) = &self.session {
            let stability = s.summary();
            r["passed"] = json!(session::meets_budget(&stability));
            r["stability"] = stability;
            r["ram_qualification"] = json!("RSS 原始曲线需结合资源计数审阅");
            r["artifacts"]
                .as_array_mut()
                .unwrap()
                .push(json!("cycles.jsonl"));
        }
        r["gpu_timestamp_unavailable_reason"] = if !self.gpu_supported {
            json!("device does not expose TIMESTAMP_QUERY")
        } else if self.gpu_samples.is_empty() {
            json!("no completed world-pass measurements")
        } else {
            Value::Null
        };
        if let Some(artifacts) = r["artifacts"].as_array_mut() {
            artifacts.push(json!("gpu-samples.jsonl"));
        }
        fs::write(self.out.join("bench.json"), serde_json::to_vec_pretty(&r)?)?;
        self.result = Some(Ok(r));
        Ok(true)
    }
}
impl ApplicationHandler for Bench {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.native.is_some() {
            return;
        }
        match Native::new(el, &format!("AGF · {}", self.case), 4, false, true) {
            Ok(mut n) => {
                self.gpu_supported = n.renderer.enable_world_timing();
                n.scripted_input = self.session.is_some();
                let _ = n
                    .window
                    .request_inner_size(PhysicalSize::new(SIZE[0], SIZE[1]));
                n.window.request_redraw();
                self.start = Instant::now();
                self.native = Some(n);
            }
            Err(e) => {
                self.result = Some(Err(e));
                el.exit();
            }
        }
    }
    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(n) = &mut self.native else { return };
        if n.window.id() != id {
            return;
        }
        let _ = n.input.on_window_event(&n.window, &event);
        match event {
            WindowEvent::RedrawRequested => match self.frame() {
                Ok(true) => el.exit(),
                Ok(false) => {}
                Err(e) => {
                    self.result = Some(Err(e));
                    el.exit();
                }
            },
            WindowEvent::CloseRequested => el.exit(),
            _ => {}
        }
    }
    fn about_to_wait(&mut self, _: &ActiveEventLoop) {
        if let Some(n) = &self.native {
            n.window.request_redraw();
        }
    }
}
pub fn run(case: &str, out: &Path) -> Result<Value> {
    ensure!(!cfg!(debug_assertions), "bench requires a release build");
    let mode = match case {
        "bench_2d_small" | "bench_session" => Mode::Map,
        "bench_3d_small" => Mode::Diorama,
        _ => anyhow::bail!("unsupported benchmark {case}"),
    };
    let board = Board::load(mode)?;
    fs::create_dir(out)?;
    let raw = BufWriter::new(fs::File::create(out.join("samples.jsonl"))?);
    let session = if case == "bench_session" {
        Some((
            session::Session::new("surface_present_call")?,
            fs::File::create(out.join("cycles.jsonl"))?,
        ))
    } else {
        None
    };
    let mut app = Bench {
        session,
        board,
        mode,
        case: case.into(),
        out: out.into(),
        native: None,
        start: Instant::now(),
        last: None,
        raw,
        samples: Vec::new(),
        gpu_supported: false,
        gpu_samples: Vec::new(),
        first_measured: None,
        gpu_raw: BufWriter::new(fs::File::create(out.join("gpu-samples.jsonl"))?),
        result: None,
    };
    EventLoop::new()?.run_app(&mut app)?;
    app.result
        .context("benchmark window closed before completion")?
}

/// A visible native window can be occluded by another app. This separate qualification
/// runs exactly the same player router and scene passes, and reports GPU completion only.
pub fn offscreen_session(out: &Path) -> Result<Value> {
    ensure!(!cfg!(debug_assertions), "bench requires a release build");
    let mut board = Board::load(Mode::Map)?;
    let mut mode = Mode::Map;
    let mut harness = session::Session::new("gpu_completion")?;
    fs::create_dir(out)?;
    let mut cycles = fs::File::create(out.join("cycles.jsonl"))?;
    let mut raw = BufWriter::new(fs::File::create(out.join("samples.jsonl"))?);
    let gpu = agf_render::Graphics::connect(
        &agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle()),
        None,
    )?;
    let mut renderer = agf_render::Renderer::with_samples(gpu, SIZE, None, 4)?;
    let ctx = crate::ui_context();
    let mut viewport = [0, 0, SIZE[0], SIZE[1]];
    let start = Instant::now();
    // Fixed 60 Hz input clock, with wall time used for duration, latency and RSS.
    let period = Duration::from_nanos(16_666_667);
    let mut deadline = start;
    loop {
        let elapsed = start.elapsed();
        let mut events = Vec::new();
        harness.tick(
            elapsed,
            &mut board,
            &mut mode,
            session::Surface {
                frame: renderer.frame_id,
                viewport,
                scale: ctx.pixels_per_point(),
                input: &mut events,
                resources: renderer.resource_counts(),
            },
            &mut cycles,
        )?;
        let input = egui::RawInput {
            time: Some(renderer.frame_id as f64 / 60.),
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(SIZE[0] as f32, SIZE[1] as f32),
            )),
            events,
            focused: true,
            ..Default::default()
        };
        let (output, vp) = crate::player_frame(&ctx, input, &mut board, &mut mode, SIZE);
        viewport = vp;
        renderer.time_seconds = elapsed.as_secs_f32();
        renderer.environment = Some(Default::default());
        renderer.camera = Some(board.camera(mode, [vp[2], vp[3]]));
        let work = Instant::now();
        let ticket = renderer.draw(&board.scene, mode, vp, false, Some((&ctx, output)), None)?;
        renderer.gpu.wait(ticket)?;
        let end = Instant::now();
        harness.observe(&board, end);
        if elapsed.as_secs() >= 10 {
            serde_json::to_writer(
                &mut raw,
                &json!({"frame":renderer.frame_id,"elapsed_s":elapsed.as_secs_f64(),"draw_to_gpu_completion_ms":(end-work).as_secs_f64()*1000.}),
            )?;
            writeln!(raw)?;
        }
        if elapsed >= Duration::from_secs(1810) {
            break;
        }
        deadline = (deadline + period).max(end);
        if let Some(delay) = deadline.checked_duration_since(Instant::now()) {
            std::thread::sleep(delay)
        }
    }
    raw.flush()?;
    renderer.capture()?.save(&out.join("final.png"))?;
    let s = harness.summary();
    let info = renderer.gpu.adapter.get_info();
    let result = json!({"case":"bench_session","surface":"offscreen","gpu":info.name,"backend":format!("{:?}",info.backend),"viewport":SIZE,"render_profile":"standard_v1","execution_path":"optimized","samples":4,
        "warmup_seconds":10,"sample_seconds":start.elapsed().as_secs_f64()-10.,"frames":renderer.frame_id,"stability":s,"timing":"CPU submit through confirmed GPU completion","ram_qualification":"RSS 原始曲线需结合资源计数审阅",
        "passed":session::meets_budget(&s),"artifacts":["cycles.jsonl","samples.jsonl","bench.json","final.png"]});
    fs::write(out.join("bench.json"), serde_json::to_vec_pretty(&result)?)?;
    Ok(result)
}
