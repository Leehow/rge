use agf_core::{Mode, Scene, Shape};
use agf_render::{Graphics, Renderer, SmaaPreset};
use rge_ui::{Color, DebugOverlay, Theme, UiDocument, UiEngine};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

#[test]
fn smaa_resident_off_high_off_matches_cold() -> anyhow::Result<()> {
    let size = [161, 113];
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let new_renderer = || Renderer::new(Graphics::connect(&instance, None)?, size, None);
    // The isometric cube has slanted, high-contrast edges at single-sample resolution.
    let scene = Scene {
        visibility: None,
        bounds: [0., 0., 4., 4.],
        shapes: Arc::from([Shape {
            placement: Default::default(),
            min: [1., 0., 1.],
            max: [3., 1., 3.],
            color: [1., 1., 1., 1.],
            object: Some("cube".into()),
            cell: None,
        }]),
    };
    let doc = serde_json::from_value(serde_json::json!({
        "schema_version": "rge-ui/0.1",
        "root": {
            "id": "vp", "kind": "viewport", "viewport_scene": "main",
            "style": { "width": "100%", "height": "100%" }
        }
    }))?;
    let theme = serde_json::from_value(serde_json::json!({ "name": "smaa-parity" }))?;
    let mut ui = UiEngine::new(doc, theme, PathBuf::from("."))?;
    let (display, report) = ui.frame(size.map(|n| n as f32), 1.0, DebugOverlay::default());
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);

    for (path, ui_viewport) in [("direct", false), ("UI viewport", true)] {
        let capture = |r: &mut Renderer| -> anyhow::Result<Vec<u8>> {
            if ui_viewport {
                r.draw_rge_ui(
                    Some((&scene, Mode::Diorama)),
                    &display,
                    &ui.theme,
                    &ui.base_dir,
                    &ui.text,
                    Color::rgba(0., 0., 0., 1.),
                    &HashMap::new(),
                    None,
                    false,
                )?;
            } else {
                r.draw(
                    &scene,
                    Mode::Diorama,
                    [0, 0, size[0], size[1]],
                    false,
                    None,
                    None,
                )?;
            }
            Ok(r.capture()?.pixels)
        };
        let mut resident = new_renderer()?;
        let mut render_request = |preset| {
            if !ui_viewport {
                resident.reset_resident_request_state();
            }
            // Keep the UI cache warm to test invalidation on a live preset change.
            resident.set_smaa(preset);
            capture(&mut resident)
        };
        let initial_off = render_request(SmaaPreset::Off)?;
        let high = render_request(SmaaPreset::High)?;
        let restored_off = render_request(SmaaPreset::Off)?;
        let backend = resident.gpu.backend_tag();
        drop(resident);

        let mut cold = new_renderer()?;
        assert_eq!(cold.smaa(), SmaaPreset::Off);
        let cold_off = capture(&mut cold)?;
        let changed_pixels = |pixels: &[u8]| {
            assert_eq!(pixels.len(), cold_off.len());
            pixels
                .chunks_exact(4)
                .zip(cold_off.chunks_exact(4))
                .filter(|(a, b)| a != b)
                .count()
        };
        assert_eq!(cold_off.len(), (size[0] * size[1] * 4) as usize);
        let (initial, enabled, restored) = (
            changed_pixels(&initial_off),
            changed_pixels(&high),
            changed_pixels(&restored_off),
        );
        println!(
            "{backend} {path}: pixel differences vs cold Off: first Off={initial}, High={enabled}, restored Off={restored}"
        );
        assert!(
            enabled > 0,
            "{path}: High must actually process visible edges"
        );
        assert_eq!(initial, 0, "{path}: first Off differs from cold Off");
        assert_eq!(restored, 0, "{path}: restored Off differs from cold Off");
    }
    Ok(())
}

#[test]
fn ui_gpu_sdf_quad_shadow_glyph_custom_shader_and_viewport() {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None).expect("GPU adapter required");
    let mut renderer = Renderer::new(gpu, [640, 360], None).unwrap();

    let mut theme: Theme = serde_json::from_value(serde_json::json!({
        "name": "gpu-test",
        "tokens": { "accent": "#e04030", "gold": "#d4af37" }
    }))
    .unwrap();
    theme.images.clear();

    let doc: UiDocument = serde_json::from_value(serde_json::json!({
        "schema_version": "rge-ui/0.1",
        "root": {
            "id": "root",
            "kind": "stack",
            "style": { "width": "100%", "height": "100%" },
            "children": [
                {
                    "id": "vp",
                    "kind": "viewport",
                    "viewport_scene": "main",
                    "style": { "width": "100%", "height": "100%" }
                },
                {
                    "id": "card",
                    "kind": "column",
                    "style": {
                        "position": "absolute",
                        "left": 40,
                        "top": 40,
                        "width": 240,
                        "height": 120,
                        "padding": 16,
                        "radius": 14,
                        "background": "$accent",
                        "border_width": 2,
                        "border_color": "$gold",
                        "shadow": { "color": "rgba(0,0,0,0.65)", "offset": [0, 8], "blur": 16 }
                    },
                    "children": [
                        {
                            "id": "title",
                            "kind": "text",
                            "text": "RGE 界面引擎",
                            "style": { "color": "#ffffff", "font_size": 24 }
                        }
                    ]
                },
                {
                    "id": "fx",
                    "kind": "box",
                    "style": {
                        "position": "absolute",
                        "left": 340,
                        "top": 40,
                        "width": 120,
                        "height": 120,
                        "radius": 16,
                        "shader": "glow_test"
                    }
                },
                {
                    "id": "glass_ring",
                    "kind": "box",
                    "style": {
                        "position": "absolute",
                        "left": 480,
                        "top": 40,
                        "width": 110,
                        "height": 110,
                        "radius": 16,
                        "backdrop_blur": 12,
                        "background": "rgba(255, 255, 255, 0.14)",
                        "border_width": 1,
                        "border_color": "#ffffff55"
                    },
                    "layers": [
                        {
                            "kind": "arc",
                            "start_deg": -90,
                            "sweep_deg": 270,
                            "thickness": 6,
                            "color": "#ecc878",
                            "gradient_to": "#c93b2e"
                        },
                        {
                            "kind": "path",
                            "points": [[0.2, 0.8], [0.5, 0.3], [0.8, 0.6]],
                            "thickness": 2.5,
                            "color": "#55e0ff"
                        }
                    ]
                }
            ]
        }
    }))
    .unwrap();

    // Compile valid custom UI shader, then ensure broken shader is rejected while keeping old one
    let good_wgsl = r#"
fn ui_fragment(uv: vec2f, local_px: vec2f, size_px: vec2f) -> vec4f {
    return vec4f(0.1, 0.85, 0.35, 1.0);
}
"#;
    let d = renderer.gpu.device.clone();
    renderer
        .ui_renderer_mut()
        .compile_custom_shader(&d, "glow_test", good_wgsl)
        .expect("valid custom UI shader should compile");

    let bad_err = renderer
        .ui_renderer_mut()
        .compile_custom_shader(&d, "glow_test", "fn ui_fragment(broken) -> vec4f { ??? }");
    assert!(bad_err.is_err(), "invalid custom UI shader must be rejected");

    let scene = Scene {
        visibility: None,
        bounds: [0., 0., 4., 4.],
        shapes: Arc::from([Shape {
            placement: Default::default(),
            min: [1., 0., 1.],
            max: [3., 1., 3.],
            color: [0.2, 0.4, 0.8, 1.],
            object: Some("cube".into()),
            cell: None,
        }]),
    };

    let mut ui = UiEngine::new(doc, theme, PathBuf::from(".")).unwrap();
    let (display, report) = ui.frame([640., 360.], 1.0, DebugOverlay::default());
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);

    let sub = renderer
        .draw_rge_ui(
            Some((&scene, Mode::Diorama)),
            &display,
            &ui.theme,
            &ui.base_dir,
            &ui.text,
            Color::rgba(0.05, 0.06, 0.08, 1.),
            &HashMap::new(),
            None,
            false,
        )
        .unwrap();
    renderer.gpu.wait(sub).unwrap();
    let cap = renderer.capture().unwrap();
    let px = |x: u32, y: u32| -> [u8; 4] {
        let i = ((y * cap.size[0] + x) * 4) as usize;
        [
            cap.pixels[i],
            cap.pixels[i + 1],
            cap.pixels[i + 2],
            cap.pixels[i + 3],
        ]
    };

    // Inside accent red card (away from text) should be close to #e04030 = (224, 64, 48)
    let card_px = px(220, 130);
    assert!(
        card_px[0] > 200 && card_px[1] < 90 && card_px[2] < 80,
        "expected red card fill, got {card_px:?}"
    );
    // Inside custom shader box should be green (~26, 217, 89)
    let fx_px = px(400, 100);
    assert!(
        fx_px[1] > 190 && fx_px[0] < 50 && fx_px[2] > 60 && fx_px[2] < 130,
        "expected custom shader green, got {fx_px:?}"
    );
}

#[test]
fn s07_resident_agx_look_aba_matches_fresh() -> anyhow::Result<()> {
    use agf_render::{AgxLook, PostFx};
    use serde_json::json;

    let size = [128, 96];
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let mut resident = Renderer::new(gpu, size, None)?;
    let theme: Theme = serde_json::from_value(json!({"name": "s07"}))?;
    let doc: UiDocument = serde_json::from_value(json!({
        "schema_version": "rge-ui/0.1",
        "root": {
            "id": "vp", "kind": "viewport", "viewport_scene": "main",
            "style": {"width": "100%", "height": "100%"}
        }
    }))?;
    let mut ui = UiEngine::new(doc, theme, PathBuf::from("."))?;
    let (display, report) = ui.frame(size.map(|v| v as f32), 1.0, DebugOverlay::default());
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    let scene = Scene {
        visibility: None,
        bounds: [0., 0., 4., 4.],
        shapes: Arc::from([Shape {
            placement: Default::default(),
            min: [1., 0., 1.],
            max: [3., 1., 3.],
            color: [0.2, 0.4, 0.8, 1.],
            object: None,
            cell: None,
        }]),
    };
    let render = |renderer: &mut Renderer, look: Option<AgxLook>| -> anyhow::Result<Vec<u8>> {
        renderer.set_post_fx(PostFx {
            enabled: true,
            agx: true,
            look,
            exposure: 1.0,
            bloom_intensity: 0.0,
            vignette: 0.0,
            ..PostFx::default()
        });
        let ticket = renderer.draw_rge_ui(
            Some((&scene, Mode::Diorama)),
            &display,
            &ui.theme,
            &ui.base_dir,
            &ui.text,
            Color::rgba(0.0, 0.0, 0.0, 1.0),
            &HashMap::new(),
            None,
            false,
        )?;
        renderer.gpu.wait(ticket)?;
        Ok(renderer.capture()?.pixels)
    };
    let a1 = render(&mut resident, None)?;
    let b1 = render(&mut resident, Some(AgxLook::BASE))?;
    let b2 = render(&mut resident, Some(AgxLook::GOLDEN))?;
    let a2 = render(&mut resident, None)?;
    assert!(a1 != b1 && b1 != b2, "camera pixels did not change with look");
    assert!(a1 == a2, "disabling the look did not restore legacy pixels");
    let fresh = || Renderer::new(Graphics::connect(&instance, None)?, size, None);
    let fresh_b = render(&mut fresh()?, Some(AgxLook::GOLDEN))?;
    let fresh_a = render(&mut fresh()?, None)?;
    assert!(b2 == fresh_b, "resident golden look differs from fresh");
    assert!(a2 == fresh_a, "restored resident legacy differs from fresh");
    Ok(())
}
