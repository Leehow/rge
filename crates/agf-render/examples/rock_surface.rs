//! Fixed-camera GPU comparison of legacy and opt-in world-projected rock.
use agf_core::{
    Mode, Placement, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
    mesh::{Image, Material, Mesh, Part, SurfaceParams, Vertex},
};
use agf_render::{
    Environment, Graphics, OutdoorScene, OutdoorSky, Renderer, TerrainHeightfield, TerrainLayers,
};
use anyhow::{Result, anyhow, ensure};
use std::{path::PathBuf, sync::Arc};

const SIZE: [u32; 2] = [768, 512];

fn tile(pixel: impl Fn(u32, u32) -> [u8; 4]) -> Arc<Image> {
    let n = 64;
    let mut rgba = Vec::new();
    for y in 0..n {
        for x in 0..n {
            rgba.extend(pixel(x, y));
        }
    }
    Arc::new(Image {
        width: n,
        height: n,
        rgba,
    })
}

fn rock_panel(enabled: bool, rock: &Arc<Image>, normal: &Arc<Image>, arm: &Arc<Image>) -> Scene {
    // The quad intentionally has constant UVs: only projection from the world position can
    // recover the texture on its vertical face. Place it in front of the cliff's slope.
    let vertices = [
        [-7., 5., 15.],
        [7., 5., 15.],
        [7., 15., 15.],
        [-7., 15., 15.],
    ]
    .map(|position| Vertex {
        position,
        normal: [0., 0., 1.],
        tangent: [1., 0., 0., 1.],
        uv: [0.25, 0.25],
        uv1: [0.; 2],
        joints: [0; 4],
        // Joint 0 is the identity pose. A zero weight sum collapses the quad
        // to one point, so the sample window never sees the vertical face.
        weights: [1., 0., 0., 0.],
    })
    .to_vec();
    let mut parts = vec![Part {
        weather_masks: None,
        vertices,
        indices: vec![0, 1, 2, 0, 2, 3],
        material: Material {
            texture: Some(Arc::clone(rock)),
            maps: [
                Some(Arc::clone(normal)),
                Some(Arc::clone(arm)),
                Some(Arc::clone(arm)),
                None,
            ],
            metallic: 0.,
            double_sided: true,
            surface: SurfaceParams {
                base_triplanar_m: if enabled { 5. } else { 0. },
                ..Default::default()
            },
            ..Default::default()
        },
    }];
    let bounds = agf_core::mesh::normalize_positions(&mut parts);
    Scene {
        bounds: [-50., -50., 50., 50.],
        visibility: None,
        shapes: vec![Shape {
            placement: Placement {
                mesh: Some(Arc::new(Mesh {
                    rig: None,
                    parts,
                    bounds,
                    ..Default::default()
                })),
                ..Default::default()
            },
            min: bounds[0],
            max: bounds[1],
            color: [1.; 4],
            object: None,
            cell: None,
        }]
        .into(),
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    ensure!(
        args.next().as_deref() == Some(std::ffi::OsStr::new("--out")),
        "expected --out DIR"
    );
    let out = PathBuf::from(
        args.next()
            .ok_or_else(|| anyhow!("missing output directory"))?,
    );
    ensure!(args.next().is_none(), "unexpected extra argument");
    std::fs::create_dir_all(&out)?;

    let rock = tile(|x, y| {
        let v = if (x + y / 8) % 32 < 5 || (y + x / 8) % 23 < 3 {
            83
        } else {
            163
        };
        [v, v - 5, v - 10, 255]
    });
    let ground = tile(|_, _| [70, 112, 50, 255]);
    let flat = tile(|_, _| [128, 128, 255, 255]);
    let normal = tile(|x, _| [128, if x % 32 < 5 { 94 } else { 128 }, 255, 255]);
    let arm = tile(|x, _| [if x % 32 < 5 { 120 } else { 235 }, 223, 0, 255]);
    let mut layers = TerrainLayers {
        albedo: vec![Arc::clone(&ground); 5],
        normal: vec![flat; 5],
        arm: vec![Arc::clone(&arm); 5],
        world_size_m: [5.; 5],
        bedrock: false,
        bedrock_keep: [0.0; 4],
    };
    layers.albedo[4] = Arc::clone(&rock);
    layers.normal[4] = Arc::clone(&normal);

    let res = 129;
    let heights = (0..res)
        .flat_map(|z| {
            (0..res).map(move |x| {
                let x = (x as f32 - 64.) * 0.5;
                let z = (z as f32 - 64.) * 0.5;
                26. * (-(x * x / 256. + z * z / 81.)).exp()
            })
        })
        .collect();
    let hf = Arc::new(TerrainHeightfield::new(
        64.,
        res,
        [-32., -32.],
        Arc::new(heights),
    ));
    let mut sky = OutdoorSky::daylight();
    sky.mountain_height = 0.0;
    let camera = Pose {
        projection: Projection::Perspective,
        focus: Focus {
            u: 0.,
            v: 0.,
            h: 12.,
        },
        distance: 56.,
        yaw_rad: std::f32::consts::PI,
        pitch_rad: -0.20,
        ortho_height: 30.,
        fov_y_rad: 0.62,
        near: 0.2,
        far: 260.,
        controls: Controls {
            min_distance: 1.,
            max_distance: 100.,
            min_ortho_height: 1.,
            max_ortho_height: 100.,
            min_pitch_rad: -1.5,
            max_pitch_rad: 1.5,
        },
    }
    .camera(Mode::Diorama, SIZE);
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let mut renderer = Renderer::with_samples(Graphics::connect(&instance, None)?, SIZE, None, 4)?;
    renderer.environment = Some(Environment {
        azimuth: 2.3,
        elevation: -0.55,
        illuminance: 24_000.,
        ambient: 110.,
        shadows: true,
    });
    renderer.camera = Some(camera);
    let mut draw = |terrain_enabled: bool, mesh_enabled: bool, revision| -> Result<Vec<u8>> {
        let mut layers = layers.clone();
        layers.bedrock = terrain_enabled;
        renderer.set_outdoor(Some(Arc::new(OutdoorScene {
            sky: sky.clone(),
            terrain_layers: Some(Arc::new(layers)),
            heightfield: Some(Arc::clone(&hf)),
            revision,
            ..Default::default()
        })));
        renderer.draw(
            &rock_panel(mesh_enabled, &rock, &normal, &arm),
            Mode::Diorama,
            [0, 0, SIZE[0], SIZE[1]],
            false,
            None,
            None,
        )?;
        renderer.gpu.check()?;
        Ok(renderer.capture()?.pixels)
    };
    let off = draw(false, false, 1)?;
    let terrain_only = draw(true, false, 2)?;
    let on = draw(true, true, 3)?;
    let changed_at = |left: &[u8], right: &[u8], rect: [u32; 4]| -> usize {
        let [x0, y0, x1, y1] = rect;
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| ((y * SIZE[0] + x) * 4) as usize))
            .filter(|&i| (0..3).any(|d| left[i + d].abs_diff(right[i + d]) > 2))
            .count()
    };
    let panel = camera.project([0., 10., 15.]);
    let (cx, cy) = (panel[0] as u32, panel[1] as u32);
    ensure!(
        cx >= 16 && cy >= 16 && cx + 16 < SIZE[0] && cy + 16 < SIZE[1],
        "panel outside the comparison camera"
    );
    let panel_changed = changed_at(&terrain_only, &on, [cx - 16, cy - 16, cx + 16, cy + 16]);
    let frame = [0, 0, SIZE[0], SIZE[1]];
    let changed = changed_at(&off, &on, frame);
    let terrain_changed = changed_at(&off, &terrain_only, frame);
    for (name, pixels) in [("before", off), ("after", on)] {
        image::save_buffer(
            out.join(format!("{name}.png")),
            &pixels,
            SIZE[0],
            SIZE[1],
            image::ColorType::Rgba8,
        )?;
    }
    let summary = format!(
        "{{\"width\":{},\"height\":{},\"changed_gt2\":{changed},\"panel_changed_gt2\":{panel_changed},\"terrain_changed_gt2\":{terrain_changed}}}\n",
        SIZE[0], SIZE[1]
    );
    std::fs::write(out.join("summary.json"), &summary)?;
    println!("{summary}");
    ensure!(
        panel_changed > 128 && terrain_changed > 400,
        "bedrock projection not visible in the comparison"
    );
    Ok(())
}
