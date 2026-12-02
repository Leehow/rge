#![cfg(feature = "gpu-tests")]
//! L-1: alpha-tested foliage must cut out the same way at 1x MSAA (the `play` preset, no
//! alpha-to-coverage) as at 4x MSAA (offline stills). On Metal a cutout `discard` that followed
//! an earlier discard and `fwidth` was dropped at 1x, so leaf cards drew their transparent texels
//! (navy blocks and white crowns in the play window). The tree is drawn fully opaque and in an
//! LOD cross-fade (tint alpha < 1, which adds the earlier dither discard).

use agf_assets::{
    tree_gen::leaf_card,
    tree_growth::{GrowthMaterials, TreeParams, build},
};
use agf_core::{
    Camera, Mode, Placement, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
    mesh::Material,
};
use agf_render::{Atmosphere, Environment, Graphics, Realism, Renderer, SceneLightingExt};
use anyhow::Result;
use std::sync::Arc;

const SIZE: [u32; 2] = [256, 256];

fn camera(focus: [f32; 3], distance: f32, yaw: f32, pitch: f32) -> Camera {
    Pose {
        projection: Projection::Perspective,
        focus: Focus { u: focus[0], v: focus[2], h: focus[1] },
        distance,
        yaw_rad: yaw,
        pitch_rad: pitch,
        ortho_height: 10.0,
        fov_y_rad: 0.5,
        near: 0.5,
        far: 400.0,
        controls: Controls {
            min_distance: 0.5,
            max_distance: 300.0,
            min_ortho_height: 1.0,
            max_ortho_height: 100.0,
            min_pitch_rad: -1.5,
            max_pitch_rad: 1.5,
        },
    }
    .camera(Mode::Diorama, SIZE)
}

/// Fraction of pixels that differ from the empty background.
fn coverage(px: &[u8], bg: &[u8]) -> f32 {
    let n = px
        .chunks_exact(4)
        .zip(bg.chunks_exact(4))
        .filter(|(a, b)| (0..3).map(|c| (a[c] as i32 - b[c] as i32).abs()).sum::<i32>() > 24)
        .count();
    n as f32 / (SIZE[0] * SIZE[1]) as f32
}

fn draw(samples: u32, tint_alpha: f32) -> Result<(f32, f32)> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let mut r = Renderer::with_samples(gpu, SIZE, None, samples)?;
    r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
    r.environment = Some(Environment { azimuth: 0.6, elevation: -0.9, illuminance: 12000.0, ambient: 900.0, shadows: true });
    // The world path: realism prepass, GTAO and contact shadows on (as in the castle world).
    r.set_lighting_ext(SceneLightingExt { lights: Vec::new(), atmosphere: Atmosphere { realism: Realism::all(), ..Default::default() } });
    let mats = GrowthMaterials {
        bark: Material { base: [0.35, 0.28, 0.22, 1.0], metallic: 0.0, roughness: 0.9, ..Default::default() },
        bark_tile_m: 1.0,
        card: Arc::new(leaf_card(None, 128, 14, 3, [70, 120, 40])),
        card_normal: None,
    };
    let tree = Arc::new(build(&TreeParams::preset("oak").unwrap(), 7, 0, &mats).mesh);
    let [min, max] = tree.bounds;
    let h = max[1] - min[1];
    // A stand of overlapping trees (heavy foliage overdraw, like the castle forest).
    let cam = camera([0.0, h * 0.5, 0.0], h / (2.0 * 0.25f32.tan()) * 4.0, 0.7, -0.15);
    let mut frame = |shapes: Vec<Shape>| -> Result<Vec<u8>> {
        r.camera = Some(cam);
        let scene = Scene { bounds: [-20.0, -20.0, 20.0, 20.0], visibility: None, shapes: shapes.into() };
        r.draw(&scene, Mode::Diorama, [0, 0, SIZE[0], SIZE[1]], false, None, None)?;
        r.gpu.check()?;
        Ok(r.capture()?.pixels)
    };
    let bg = frame(Vec::new())?;
    let w = (max[0] - min[0]).max(max[2] - min[2]) * 0.6;
    let mut shapes = Vec::new();
    for i in 0..5 {
        for j in 0..4 {
            let t = glam::Vec3::new((i as f32 - 2.0) * w, 0.0, (j as f32 - 1.5) * w);
            let model = glam::Mat4::from_translation(t) * glam::Mat4::from_rotation_y((i * 4 + j) as f32 * 0.9);
            shapes.push(Shape {
                placement: Placement { mesh: Some(Arc::clone(&tree)), model, ..Default::default() },
                min: (glam::Vec3::from(min) + t - glam::Vec3::splat(w)).to_array(),
                max: (glam::Vec3::from(max) + t + glam::Vec3::splat(w)).to_array(),
                color: [1.0, 1.0, 1.0, tint_alpha],
                object: None,
                cell: None,
            });
        }
    }
    let px = frame(shapes)?;
    // Leaf texels are green-dominant; transparent card texels drawn by mistake are not.
    let mut leafy = 0usize;
    let mut drawn = 0usize;
    for (a, b) in px.chunks_exact(4).zip(bg.chunks_exact(4)) {
        if (0..3).map(|c| (a[c] as i32 - b[c] as i32).abs()).sum::<i32>() > 24 {
            drawn += 1;
            leafy += usize::from(a[1] as i32 >= a[2] as i32);
        }
    }
    Ok((coverage(&px, &bg), leafy as f32 / drawn.max(1) as f32))
}

#[test]
fn foliage_cutout_matches_between_1x_and_4x_msaa() -> Result<()> {
    for tint_alpha in [1.0f32, 0.7] {
        let (c4, g4) = draw(4, tint_alpha)?;
        let (c1, g1) = draw(1, tint_alpha)?;
        eprintln!("tint alpha {tint_alpha}: coverage 4x {c4:.3} 1x {c1:.3}; leaf-coloured share 4x {g4:.2} 1x {g1:.2}");
        assert!(c4 > 0.05, "the tree must be visible at 4x ({c4:.3})");
        // Same cutout at both sample counts: 1x may lose sub-pixel coverage, never add cards.
        assert!(c1 <= c4 * 1.15 + 0.01, "tint {tint_alpha}: 1x covers {c1:.3} vs 4x {c4:.3} (transparent card texels drawn?)");
        assert!(c1 >= c4 * 0.6, "tint {tint_alpha}: 1x covers {c1:.3} vs 4x {c4:.3}");
        // Drawn pixels are leaves (green-dominant); card texels that escaped the cutout are not.
        assert!(g1 >= g4 - 0.05, "tint {tint_alpha}: leaf-coloured share 1x {g1:.2} vs 4x {g4:.2} (cutout dropped at 1x)");
    }
    Ok(())
}
