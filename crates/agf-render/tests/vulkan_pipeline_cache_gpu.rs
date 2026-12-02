//! GPU verification test for opt-in Vulkan `wgpu::PipelineCache` (ARCH-VK).
//!
//! Marked `#[ignore]` so `--no-gpu` CPU runs never touch the GPU. Run on leehowpc with Vulkan:
//!   cargo test -p agf-render --release --test vulkan_pipeline_cache_gpu -- --ignored --nocapture
//!
//! Verifies:
//! 1. Cold cache miss creates and persists an `AGFPC01` cache file on disk (`saved_bytes > 0`).
//! 2. Warm cache hit reloads that file (`state == "warm_hit"`, `loaded_bytes > 0`) and produces
//!    pixel-identical output on the same Vulkan adapter.
//! 3. Corrupt cache bytes on disk are detected before driver load, discarded, and rebuilt cleanly
//!    (`state == "corrupt_discarded"`).
//! 4. Key-mismatched cache bytes on disk are detected, discarded, and rebuilt cleanly
//!    (`state == "mismatch_discarded"`).
use agf_core::{Mode, Scene};
use agf_render::{Graphics, Renderer, pipeline_cache};
use anyhow::Result;
use std::time::Instant;

fn run_one_frame(size: [u32; 2]) -> Result<(agf_render::pipeline_cache::PipelineCacheStatus, Vec<u8>, f64, f64)> {
    let t_total = Instant::now();
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    assert_eq!(
        gpu.backend_tag(),
        "vulkan",
        "run this test with WGPU_BACKEND=vulkan"
    );
    let t_pipe = Instant::now();
    let mut renderer = Renderer::new(gpu, size, None)?;
    let pipe_ms = t_pipe.elapsed().as_secs_f64() * 1000.0;

    let scene = Scene::empty();
    let ticket = renderer.draw(&scene, Mode::Diorama, [0, 0, size[0], size[1]], false, None, None)?;
    renderer.gpu.wait(ticket)?;
    let cap = renderer.capture()?;
    renderer.gpu.save_pipeline_cache();
    let status = renderer.gpu.pipeline_cache_status();
    let total_ms = t_total.elapsed().as_secs_f64() * 1000.0;
    Ok((status, cap.pixels, pipe_ms, total_ms))
}

#[test]
#[ignore = "GPU test: run with WGPU_BACKEND=vulkan on a Vulkan GPU host"]
fn vulkan_pipeline_cache_cold_warm_corrupt_and_mismatch_recovery() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("agf-vk-pcache-gpu-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;

    // SAFETY: single-threaded test binary invocation (--test-threads=1 / single test in file).
    unsafe {
        std::env::set_var("WGPU_BACKEND", "vulkan");
        std::env::set_var(pipeline_cache::ENV_ENABLE, &dir);
    }

    // 1. Cold miss -> compiles and persists cache.
    let (cold_status, cold_px, cold_pipe_ms, cold_total_ms) = run_one_frame([320, 180])?;
    assert!(cold_status.enabled);
    assert_eq!(cold_status.backend, "vulkan");
    assert_eq!(cold_status.state, "cold_miss", "{cold_status:?}");
    let filename = cold_status.filename.clone().expect("cache filename");
    let cache_path = dir.join(&filename);
    assert!(cache_path.is_file(), "cache file must be created at {}", cache_path.display());
    assert!(cold_status.saved_bytes > 0, "wgpu Vulkan PipelineCache must persist >0 bytes");

    // 2. Warm hit -> reloads persisted cache, pixel-identical output.
    let (warm_status, warm_px, warm_pipe_ms, warm_total_ms) = run_one_frame([320, 180])?;
    assert_eq!(warm_status.state, "warm_hit", "{warm_status:?}");
    assert!(warm_status.loaded_bytes > 0);
    assert_eq!(cold_px, warm_px, "warm cache render must be pixel-identical to cold render");

    // 3. Corrupt cache bytes on disk -> discarded and rebuilt cleanly.
    let mut corrupt = std::fs::read(&cache_path)?;
    *corrupt.last_mut().unwrap() ^= 0xff;
    std::fs::write(&cache_path, &corrupt)?;
    let (corrupt_status, corrupt_px, corrupt_pipe_ms, _) = run_one_frame([320, 180])?;
    assert_eq!(corrupt_status.state, "corrupt_discarded", "{corrupt_status:?}");
    assert!(corrupt_status.saved_bytes > 0);
    assert_eq!(cold_px, corrupt_px);
    // Next run after rebuild must hit warm again.
    let (rebuilt_warm, _, _, _) = run_one_frame([320, 180])?;
    assert_eq!(rebuilt_warm.state, "warm_hit", "{rebuilt_warm:?}");

    // 4. Key mismatch on disk (valid envelope checksum, different key hash) -> discarded & rebuilt.
    let mut raw = std::fs::read(&cache_path)?;
    // Header layout: [0..8] magic, [8..40] key_hash, [40..48] len, [48..80] payload_sha256, [80..] payload
    raw[8] ^= 0x55;
    std::fs::write(&cache_path, &raw)?;
    let (mismatch_status, mismatch_px, mismatch_pipe_ms, _) = run_one_frame([320, 180])?;
    assert_eq!(mismatch_status.state, "mismatch_discarded", "{mismatch_status:?}");
    assert!(mismatch_status.saved_bytes > 0);
    assert_eq!(cold_px, mismatch_px);

    // 5. Under `shader-hot`, verify hot-reloading every shader unit (including `Realism` and its
    //    lazy VBAO pipelines) threads the active Vulkan PipelineCache cleanly and preserves output.
    #[cfg(feature = "shader-hot")]
    {
        use agf_render::{Atmosphere, Realism, SceneLightingExt, shader_hot::ShaderUnit};

        let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
        let gpu = Graphics::connect(&instance, None)?;
        assert_eq!(gpu.backend_tag(), "vulkan");
        let mut renderer = Renderer::new(gpu, [320, 180], None)?;
        let before_status = renderer.gpu.pipeline_cache_status();
        assert_eq!(before_status.state, "warm_hit", "{before_status:?}");
        assert!(
            renderer.gpu.pipeline_cache().is_some(),
            "warm Vulkan renderer must carry an active PipelineCache"
        );

        let scene = Scene::empty();
        let draw_with = |r: &mut Renderer, realism: Realism| -> Result<Vec<u8>> {
            r.set_lighting_ext(SceneLightingExt {
                lights: Vec::new(),
                atmosphere: Atmosphere {
                    realism,
                    ..Default::default()
                },
            });
            let ticket = r.draw(&scene, Mode::Diorama, [0, 0, 320, 180], false, None, None)?;
            r.gpu.wait(ticket)?;
            r.gpu.check()?;
            Ok(r.capture()?.pixels)
        };

        let vbao_cfg = Realism {
            gtao: true,
            vbao: true,
            ao_multibounce: true,
            ..Realism::default()
        };
        let vbao_before = draw_with(&mut renderer, vbao_cfg)?;

        let report = renderer.reload_shaders(true);
        assert!(
            report.failed_units.is_empty(),
            "shader-hot reload with active PipelineCache failed: {:?}",
            report.failed_units
        );
        assert_eq!(
            report.rebuilt_units.len(),
            ShaderUnit::ALL.len(),
            "expected all shader units to rebuild: {:?}",
            report.rebuilt_units
        );
        assert!(report.rebuilt_units.contains(&ShaderUnit::Realism));

        let empty_after = draw_with(&mut renderer, Realism::default())?;
        assert_eq!(
            empty_after, cold_px,
            "hot-reloaded cached render must remain pixel-identical"
        );
        let vbao_after = draw_with(&mut renderer, vbao_cfg)?;
        assert_eq!(
            vbao_after, vbao_before,
            "hot-reloaded cached VBAO render must remain pixel-identical"
        );
        renderer.gpu.save_pipeline_cache();
        let after_status = renderer.gpu.pipeline_cache_status();
        assert!(
            after_status.saved_bytes > 0,
            "cache save after hot reload must persist >0 bytes: {after_status:?}"
        );
    }

    eprintln!(
        "ARCH-VK pipeline cache GPU test PASS: cold(pipe={cold_pipe_ms:.1}ms,total={cold_total_ms:.1}ms,saved={}B) warm(pipe={warm_pipe_ms:.1}ms,total={warm_total_ms:.1}ms,loaded={}B) corrupt_rebuild(pipe={corrupt_pipe_ms:.1}ms) mismatch_rebuild(pipe={mismatch_pipe_ms:.1}ms)",
        cold_status.saved_bytes, warm_status.loaded_bytes
    );

    unsafe {
        std::env::remove_var(pipeline_cache::ENV_ENABLE);
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
