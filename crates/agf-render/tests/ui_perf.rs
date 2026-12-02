use agf_core::Mode;
use agf_render::{Graphics, Renderer};
use rge_ui::{Color, DebugOverlay, UiEngine, UiEvent};
use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

#[test]
fn benchmark_showcase_frame_latency() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../..");
    let ui_path = root.join("examples/ui-showcase/tactical.ui.json");
    let mut engine = UiEngine::load_files(&ui_path, None).unwrap();

    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None).unwrap();
    let mut renderer = Renderer::with_samples(gpu, [2560, 1440], None, 4).unwrap();

    let project = agf_assets::Project::load(&root.join("examples/archive-room/project.agf.json")).unwrap();
    let raw: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("examples/archive-room/initial-view.json")).unwrap(),
    )
    .unwrap();
    let view = raw.pointer("/payload/view").unwrap().clone();
    let (scene, _) = (|| {
        // Minimal 3D cube fallback if projection isn't in agf-render; test pure UI + static scene
        Ok::<_, anyhow::Error>((
            agf_core::Scene {
                visibility: None,
                bounds: [0., 0., 8., 8.],
                shapes: std::sync::Arc::from([agf_core::Shape {
                    placement: Default::default(),
                    min: [2., 0., 2.],
                    max: [6., 1., 6.],
                    color: [0.3, 0.35, 0.4, 1.],
                    object: None,
                    cell: None,
                }]),
            },
            0.0,
        ))
    })()
    .unwrap();
    let _ = (project, view);

    // Cold frame
    let t0 = Instant::now();
    let (display, _) = engine.frame([1280., 720.], 2.0, DebugOverlay::default());
    let cold_ui_ms = t0.elapsed().as_secs_f64() * 1000.;
    let t1 = Instant::now();
    let sub = renderer
        .draw_rge_ui(
            Some((&scene, Mode::Diorama)),
            &display,
            &engine.theme,
            &engine.base_dir,
            &engine.text,
            Color::rgba(0.05, 0.06, 0.08, 1.),
            &HashMap::new(),
            None,
            false,
        )
        .unwrap();
    renderer.gpu.wait(sub).unwrap();
    let cold_gpu_ms = t1.elapsed().as_secs_f64() * 1000.;

    // 10 steady-state interactive frames (pointer moving across buttons)
    let mut ui_times = Vec::new();
    let mut gpu_times = Vec::new();
    for i in 0..10 {
        let x = 520. + (i as f32) * 35.;
        let _ = engine.handle_event(UiEvent::PointerMove { pos: [x, 675.] });
        engine.tick(1.0 / 60.0);

        let a = Instant::now();
        let (display, _) = engine.frame([1280., 720.], 2.0, DebugOverlay::default());
        ui_times.push(a.elapsed().as_secs_f64() * 1000.);

        let b = Instant::now();
        let sub = renderer
            .draw_rge_ui(
                Some((&scene, Mode::Diorama)),
                &display,
                &engine.theme,
                &engine.base_dir,
                &engine.text,
                Color::rgba(0.05, 0.06, 0.08, 1.),
                &HashMap::new(),
                None,
                false,
            )
            .unwrap();
        renderer.gpu.wait(sub).unwrap();
        gpu_times.push(b.elapsed().as_secs_f64() * 1000.);
    }
    let avg_ui = ui_times.iter().sum::<f64>() / ui_times.len() as f64;
    let avg_gpu = gpu_times.iter().sum::<f64>() / gpu_times.len() as f64;
    eprintln!(
        "PROFILE: cold_ui={cold_ui_ms:.2}ms cold_gpu={cold_gpu_ms:.2}ms | steady_ui_avg={avg_ui:.2}ms steady_gpu_avg={avg_gpu:.2}ms total_avg={:.2}ms",
        avg_ui + avg_gpu
    );
    // Regression guard: steady-state UI layout+paint must stay fast even in debug builds!
    assert!(
        avg_ui < 10.0,
        "steady-state UI CPU frame time regressed to {avg_ui:.2}ms (expected < 10ms)"
    );
}
