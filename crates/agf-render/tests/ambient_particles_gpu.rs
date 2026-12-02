#![cfg(all(feature = "gpu-tests", feature = "shader-hot"))]

use agf_core::{
    Camera, Mode, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
    particles::{
        EffectDesc,
        sim::{Emitter, ParticleSystem},
    },
};
use agf_render::{Graphics, Renderer, shader_hot};
use anyhow::Result;
use glam::Vec3;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

const SIZE: [u32; 2] = [160, 96];

fn camera() -> Camera {
    Pose {
        projection: Projection::Perspective,
        focus: Focus {
            u: 0.0,
            v: 0.0,
            h: 0.0,
        },
        distance: 6.0,
        yaw_rad: 0.0,
        pitch_rad: 0.0,
        ortho_height: 4.0,
        fov_y_rad: 0.8,
        near: 0.1,
        far: 50.0,
        controls: Controls {
            min_distance: 1.0,
            max_distance: 20.0,
            min_ortho_height: 1.0,
            max_ortho_height: 20.0,
            min_pitch_rad: -1.5,
            max_pitch_rad: 1.5,
        },
    }
    .camera(Mode::Diorama, SIZE)
}

fn renderer(samples: u32) -> Result<Renderer> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let mut r = Renderer::with_samples(gpu, SIZE, None, samples)?;
    r.camera = Some(camera());
    r.clear_rgba = [0.02, 0.02, 0.02, 1.0];
    Ok(r)
}

fn stationary_puff(z: f32, soft_depth: f32) -> Result<Arc<Mutex<ParticleSystem>>> {
    let effect: EffectDesc = serde_json::from_value(serde_json::json!({
        "capacity": 1, "prewarm_s": 0.5, "spawn": {"rate_per_s": 8},
        "init": {"lifetime_s": 2, "size_m": 1.2, "color": "#eeeeee", "alpha": 0.9},
        "render": {"material": "smoke_soft", "lit": false, "soft_depth_m": soft_depth},
        "shading": {"sun_shadow": "none", "fog": false}
    }))?;
    let emitter = Emitter::new(effect, Vec3::new(0.0, 0.0, z), 1.0, 277)?;
    Ok(Arc::new(Mutex::new(ParticleSystem::new(
        vec![emitter],
        Vec3::ZERO,
    )?)))
}

fn frame(r: &mut Renderer, scene: &Scene) -> Result<agf_render::Capture> {
    let ticket = r.draw(
        scene,
        Mode::Diorama,
        [0, 0, SIZE[0], SIZE[1]],
        true,
        None,
        None,
    )?;
    r.gpu.wait(ticket)?;
    r.capture()
}

struct ShaderDir(PathBuf);
impl Drop for ShaderDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "requires a physical GPU; run via the GPU desk queue"]
fn ambient_particles_hot_equals_cold_and_respects_opaque_depth() -> Result<()> {
    let dir =
        ShaderDir(std::env::temp_dir().join(format!("agf-particle-wgsl-{}", std::process::id())));
    std::fs::create_dir(&dir.0)?;
    let mut hot = renderer(4)?;
    hot.set_shader_dir(&dir.0);

    let wall = Scene {
        visibility: None,
        bounds: [-2.0, -2.0, 2.0, 2.0],
        shapes: vec![Shape {
            placement: Default::default(),
            min: [-2.0, -2.0, -1.0],
            max: [2.0, 2.0, -0.9],
            color: [0.13, 0.15, 0.17, 1.0],
            object: None,
            cell: None,
        }]
        .into(),
    };
    let baseline = frame(&mut hot, &wall)?;
    hot.set_world_particles(Some(stationary_puff(0.0, 0.6)?));
    assert!(
        baseline.pixels == frame(&mut hot, &wall)?.pixels,
        "opaque wall must hide all smoke"
    );
    hot.set_world_particles(Some(stationary_puff(-1.1, 0.6)?));
    let soft = frame(&mut hot, &wall)?;
    hot.set_world_particles(Some(stationary_puff(-1.1, 0.02)?));
    let hard = frame(&mut hot, &wall)?;
    let pixel = (SIZE[1] / 2 * SIZE[0] + SIZE[0] / 2) as usize * 4;
    assert!(
        baseline.pixels[pixel] < soft.pixels[pixel] && soft.pixels[pixel] < hard.pixels[pixel],
        "soft depth must attenuate a visible puff near the wall"
    );

    let scene = Scene::empty();
    let original = frame(&mut hot, &scene)?;
    hot.set_world_particles(None);
    let off = frame(&mut hot, &scene)?;
    assert!(
        original.pixels != off.pixels,
        "the smoke pass must change the frame"
    );
    hot.set_world_particles(Some(stationary_puff(-1.1, 0.02)?));

    let src = shader_hot::embedded_source("particles.wgsl").unwrap();
    let edited = src.replace(
        "vec4f(radiance * coverage, coverage)",
        "vec4f(vec3f(0.1, 0.5, 0.05) * coverage, coverage)",
    );
    assert_ne!(src, edited);
    std::fs::write(dir.0.join("particles.wgsl"), edited)?;
    let report = hot.poll_shader_hot_reload();
    assert!(report.failed_units.is_empty(), "{report:?}");
    assert_eq!(
        report.rebuilt_units,
        vec![shader_hot::ShaderUnit::Particles]
    );
    let hot = frame(&mut hot, &scene)?;
    assert!(
        original.pixels != hot.pixels,
        "hot edit must visibly change the smoke"
    );

    let mut cold = renderer(4)?;
    cold.set_shader_dir(&dir.0);
    cold.set_world_particles(Some(stationary_puff(-1.1, 0.02)?));
    assert!(
        hot.pixels == frame(&mut cold, &scene)?.pixels,
        "hot and cold WGSL must match exactly"
    );
    eprintln!(
        "ambient smoke GPU: occlusion delta=0; soft edge R={}/{}/{}; hot/cold delta=0",
        baseline.pixels[pixel], soft.pixels[pixel], hard.pixels[pixel]
    );
    Ok(())
}
