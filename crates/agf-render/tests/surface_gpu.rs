#![cfg(feature = "gpu-tests")]
//! Surface weathering + projected decals (docs/08 §8.3e) oracles: a box decal projected onto a
//! known plane covers exactly its projected rectangle (and nothing on a wall standing in it);
//! the features leave the frame bit-for-bit unchanged when off; height grime darkens the base of
//! a box and not its top; wetness darkens the ground.

use agf_core::{
    Camera, Mode, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
    mesh::Image,
};
use agf_render::{
    Decal, DecalAtlas, DecalLayer, DecalSet, Environment, Graphics, Grime, RECEIVE_MODELS,
    Renderer, Surface, Weathering, Wetness,
};
use anyhow::Result;
use std::sync::Arc;

const SIZE: [u32; 2] = [320, 240];

fn camera(focus: [f32; 3], distance: f32, yaw: f32, pitch: f32) -> Camera {
    Pose {
        projection: Projection::Perspective,
        focus: Focus {
            u: focus[0],
            v: focus[2],
            h: focus[1],
        },
        distance,
        yaw_rad: yaw,
        pitch_rad: pitch,
        ortho_height: 10.0,
        fov_y_rad: 0.8,
        near: 0.1,
        far: 200.0,
        controls: Controls {
            min_distance: 0.5,
            max_distance: 100.0,
            min_ortho_height: 1.0,
            max_ortho_height: 100.0,
            min_pitch_rad: -1.5,
            max_pitch_rad: 1.5,
        },
    }
    .camera(Mode::Diorama, SIZE)
}

fn boxed(min: [f32; 3], max: [f32; 3], color: [f32; 4]) -> Shape {
    Shape {
        placement: Default::default(),
        min,
        max,
        color,
        object: None,
        cell: None,
    }
}

fn renderer() -> Result<Renderer> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let mut r = Renderer::with_samples(gpu, SIZE, None, 4)?;
    r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
    r.environment = Some(Environment {
        azimuth: 0.3,
        elevation: -1.0,
        illuminance: 2000.0,
        ambient: 900.0,
        shadows: false,
    });
    Ok(r)
}

fn draw(r: &mut Renderer, scene: &Scene, cam: Camera) -> Result<Vec<u8>> {
    r.camera = Some(cam);
    r.draw(
        scene,
        Mode::Diorama,
        [0, 0, SIZE[0], SIZE[1]],
        false,
        None,
        None,
    )?;
    r.gpu.check()?;
    Ok(r.capture()?.pixels)
}

fn solid_layer(rgb: [u8; 3]) -> DecalLayer {
    let n = 64usize;
    let px = |c: [u8; 4]| {
        Arc::new(Image {
            width: n as u32,
            height: n as u32,
            rgba: c.repeat(n * n),
        })
    };
    DecalLayer {
        albedo: px([rgb[0], rgb[1], rgb[2], 255]),
        aux: px([128, 128, 255, 0]),
    }
}

/// Grey ground slab (top at y = 0) with a thin wall standing across x = 0.6.
fn ground_and_wall() -> Scene {
    Scene {
        bounds: [-10.0, -10.0, 10.0, 10.0],
        visibility: None,
        shapes: vec![
            boxed(
                [-10.0, -1.0, -10.0],
                [10.0, 0.0, 10.0],
                [0.6, 0.6, 0.6, 1.0],
            ),
            boxed([0.6, 0.0, -2.0], [0.7, 1.2, 2.0], [0.6, 0.6, 0.6, 1.0]),
        ]
        .into(),
    }
}

/// 2 m x 1 m ground decal centred at the origin, projected straight down.
fn ground_decal() -> Decal {
    Decal {
        center: [0.0, 0.0, 0.0],
        axes: [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]],
        half_size: [1.0, 0.5, 0.3],
        angle_fade_deg: [30.0, 45.0],
        distance_fade_m: [100.0, 150.0],
        // Hard edges: the coverage oracle is the exact box footprint.
        edge_fade: 0.0,
        ..Default::default()
    }
}

fn red_set(decals: Vec<Decal>) -> Arc<DecalSet> {
    Arc::new(DecalSet {
        atlas: Arc::new(DecalAtlas {
            layers: vec![solid_layer([255, 0, 0])],
        }),
        decals,
    })
}

fn is_red(px: &[u8], i: usize) -> bool {
    let (r, g, b) = (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32);
    r > g + 40 && r > b + 40
}

fn shoelace(p: &[[f32; 2]]) -> f32 {
    let mut a = 0.0;
    for i in 0..p.len() {
        let (u, v) = (p[i], p[(i + 1) % p.len()]);
        a += u[0] * v[1] - v[0] * u[1];
    }
    a.abs() * 0.5
}

#[test]
fn decal_projects_onto_plane_with_expected_coverage_and_skips_the_wall() -> Result<()> {
    let mut r = renderer()?;
    let cam = camera([0.0, 0.0, 0.0], 6.0, 0.35, -0.9);
    let scene = ground_and_wall();
    let base = draw(&mut r, &scene, cam)?;
    let red_count = |px: &[u8]| (0..px.len() / 4).filter(|&k| is_red(px, k * 4)).count();
    assert_eq!(red_count(&base), 0, "no red without the decal");

    r.set_surface(Surface {
        decals: Some(red_set(vec![ground_decal()])),
        ..Default::default()
    });
    let on = draw(&mut r, &scene, cam)?;
    // Expected: the ground rectangle x in [-1, 0.6) (the wall hides x >= 0.6 from this side or
    // the part beyond it receives the decal), z in [-0.5, 0.5]. Count only the visible ground
    // part left of the wall; the wall itself must stay grey.
    let quad =
        [[-1.0, -0.5], [0.6, -0.5], [0.6, 0.5], [-1.0, 0.5]].map(|[x, z]| cam.project([x, 0.0, z]));
    let expected = shoelace(&quad);
    let mut left = 0usize;
    let mut wall_red = 0usize;
    for y in 0..SIZE[1] {
        for x in 0..SIZE[0] {
            let i = ((y * SIZE[0] + x) * 4) as usize;
            if !is_red(&on, i) {
                continue;
            }
            // Classify by the ground point under the pixel.
            match cam.ground([x as f32 + 0.5, y as f32 + 0.5]) {
                Some([gx, _]) if gx < 0.6 => left += 1,
                _ => wall_red += 1,
            }
        }
    }
    let ratio = left as f32 / expected;
    eprintln!(
        "decal coverage: {left} px, projected rectangle {expected:.1} px, ratio {ratio:.4}, right of wall line {wall_red} px"
    );
    assert!(
        (0.95..=1.05).contains(&ratio),
        "decal coverage {left} px vs projected rectangle {expected:.0} px (ratio {ratio:.3})"
    );
    // Pixels whose ground point lies right of the wall line are either the wall's faces (normal
    // perpendicular to the projection axis: faded out) or ground behind it; the wall top (1.2 m
    // up) is outside the box's 0.3 m depth. Allow the ground strip behind the wall only.
    let behind =
        [[0.7, -0.5], [1.0, -0.5], [1.0, 0.5], [0.7, 0.5]].map(|[x, z]| cam.project([x, 0.0, z]));
    assert!(
        (wall_red as f32) <= shoelace(&behind) * 1.05 + 8.0,
        "decal leaked onto the wall: {wall_red} px right of x = 0.6"
    );
    // Centre pixel is fully covered and opaque red.
    let [cx, cy] = cam.project([-0.3, 0.0, 0.0]);
    let i = ((cy as usize) * SIZE[0] as usize + cx as usize) * 4;
    assert!(
        is_red(&on, i),
        "centre of the decal is not red: {:?}",
        &on[i..i + 4]
    );
    Ok(())
}

#[test]
fn surface_off_and_ablated_frames_are_bit_identical() -> Result<()> {
    let mut r = renderer()?;
    let cam = camera([0.0, 0.0, 0.0], 6.0, 0.35, -0.9);
    let scene = ground_and_wall();
    let base = draw(&mut r, &scene, cam)?;
    // Default surface: nothing changes.
    r.set_surface(Surface::default());
    assert_eq!(
        draw(&mut r, &scene, cam)?,
        base,
        "default surface must not change the frame"
    );
    // Decals + weathering present but ablated by the profile mask.
    r.set_surface(Surface {
        weathering: Weathering {
            wetness: Wetness {
                amount: 1.0,
                ..Default::default()
            },
            ..Default::default()
        },
        decals: Some(red_set(vec![ground_decal()])),
    });
    r.surface_profile_skip = 3;
    assert_eq!(
        draw(&mut r, &scene, cam)?,
        base,
        "ablated surface must not change the frame"
    );
    r.surface_profile_skip = 0;
    assert_ne!(
        draw(&mut r, &scene, cam)?,
        base,
        "enabled surface must change the frame"
    );
    Ok(())
}

#[test]
fn height_grime_darkens_box_base_and_wetness_darkens_ground() -> Result<()> {
    let mut r = renderer()?;
    let scene = Scene {
        bounds: [-10.0, -10.0, 10.0, 10.0],
        visibility: None,
        shapes: vec![
            // Deep slab: its base is 3 m below its top, out of the grime band.
            boxed(
                [-10.0, -3.0, -10.0],
                [10.0, 0.0, 10.0],
                [0.6, 0.6, 0.6, 1.0],
            ),
            boxed([-0.5, 0.0, -0.5], [0.5, 3.0, 0.5], [0.7, 0.7, 0.7, 1.0]),
        ]
        .into(),
    };
    // Look at the -Z face of the tall box.
    let cam = camera([0.0, 1.5, 0.0], 7.0, 0.0, -0.15);
    let luma = |px: &[u8], w: [f32; 3]| {
        let [x, y] = cam.project(w);
        let i = ((y as usize) * SIZE[0] as usize + x as usize) * 4;
        px[i] as i32 + px[i + 1] as i32 + px[i + 2] as i32
    };
    let low = [0.0, 0.15, -0.52];
    let high = [0.0, 2.6, -0.52];
    let ground = [1.5, 0.0, -2.5];
    let off = draw(&mut r, &scene, cam)?;
    r.set_surface(Surface {
        weathering: Weathering {
            grime: Grime {
                strength: 1.0,
                height_m: 1.2,
                noise: 0.0,
                cavity: 0.0,
                occlusion: 0.0,
                receivers: RECEIVE_MODELS,
                ..Default::default()
            },
            ..Default::default()
        },
        decals: None,
    });
    let grimy = draw(&mut r, &scene, cam)?;
    assert!(
        luma(&grimy, low) + 25 < luma(&off, low),
        "grime must darken the base: {} vs {}",
        luma(&grimy, low),
        luma(&off, low)
    );
    assert!(
        (luma(&grimy, high) - luma(&off, high)).abs() <= 3,
        "grime must leave the top: {} vs {}",
        luma(&grimy, high),
        luma(&off, high)
    );
    assert_eq!(
        luma(&grimy, ground),
        luma(&off, ground),
        "grime only reaches 1.2 m above an object's base"
    );
    r.set_surface(Surface {
        weathering: Weathering {
            wetness: Wetness {
                amount: 1.0,
                ..Default::default()
            },
            ..Default::default()
        },
        decals: None,
    });
    let wet = draw(&mut r, &scene, cam)?;
    assert!(
        luma(&wet, ground) + 20 < luma(&off, ground),
        "wet ground must be darker: {} vs {}",
        luma(&wet, ground),
        luma(&off, ground)
    );
    Ok(())
}

#[test]
fn wall_decal_projects_horizontally_onto_the_wall_face() -> Result<()> {
    let mut r = renderer()?;
    // Camera on the -X side of the wall looking at its -X face.
    let cam = [-1.0f32, 1.0]
        .map(|s| camera([0.6, 0.6, 0.0], 5.0, s * std::f32::consts::FRAC_PI_2, -0.2))
        .into_iter()
        .find(|c| c.eye[0] < 0.0)
        .expect("one yaw puts the eye on the -X side");
    let scene = ground_and_wall();
    let wall = Decal {
        center: [0.6, 0.6, 0.0],
        axes: [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]],
        half_size: [0.5, 0.4, 0.4],
        receivers: RECEIVE_MODELS,
        ..Default::default()
    };
    r.set_surface(Surface {
        decals: Some(red_set(vec![wall])),
        ..Default::default()
    });
    let on = draw(&mut r, &scene, cam)?;
    let [cx, cy] = cam.project([0.6, 0.6, 0.0]);
    let i = ((cy as usize) * SIZE[0] as usize + cx as usize) * 4;
    assert!(
        is_red(&on, i),
        "wall decal centre not red: {:?}",
        &on[i..i + 4]
    );
    // The ground in front of the wall (normal perpendicular to the axis) stays grey.
    let [gx, gy] = cam.project([0.3, 0.0, 0.0]);
    let j = ((gy as usize) * SIZE[0] as usize + gx as usize) * 4;
    assert!(
        !is_red(&on, j),
        "ground below a wall decal must stay untouched"
    );
    Ok(())
}

#[test]
fn terrain_blend_moss_soft_transition_and_default_determinism() -> Result<()> {
    use agf_render::Moss;

    let mut r = renderer()?;
    let cam = camera([0.0, 0.0, 0.0], 6.0, 0.35, -0.9);
    let scene = ground_and_wall();

    let legacy_moss = Moss {
        strength: 0.75,
        min_up: 55.0f32.to_radians().cos(),
        color: [0.068, 0.086, 0.021],
        roughness: 0.92,
        noise_scale_m: 1.5,
        coverage: 0.44,
        receivers: RECEIVE_MODELS,
        ..Default::default()
    };
    r.set_surface(Surface {
        weathering: Weathering {
            moss: legacy_moss,
            ..Default::default()
        },
        decals: None,
    });
    let legacy_a = draw(&mut r, &scene, cam)?;
    let legacy_b = draw(&mut r, &scene, cam)?;
    assert_eq!(legacy_a, legacy_b, "legacy moss render must be deterministic");

    let soft_moss = Moss {
        full_up: 31.0f32.to_radians().cos(),
        slope_noise_deg: 10.0,
        edge_softness: 0.40,
        ..legacy_moss
    };
    r.set_surface(Surface {
        weathering: Weathering {
            moss: soft_moss,
            ..Default::default()
        },
        decals: None,
    });
    let soft = draw(&mut r, &scene, cam)?;
    let diff = legacy_a
        .chunks_exact(4)
        .zip(soft.chunks_exact(4))
        .filter(|(a, b)| a[0].abs_diff(b[0]) > 1 || a[1].abs_diff(b[1]) > 1 || a[2].abs_diff(b[2]) > 1)
        .count();
    assert!(
        diff > 200,
        "soft moss transition must visibly feather moss coverage (diff={diff} px)"
    );
    Ok(())
}

#[test]
fn triplanar_detail_projects_in_world_space_independent_of_uv() -> Result<()> {
    use agf_core::mesh::{Material, Mesh, Part, SurfaceParams, Vertex, normalize_positions};
    let mut r = renderer()?;
    let cam = camera([1.0, 1.0, 0.0], 3.5, std::f32::consts::PI, 0.0);
    assert!(cam.eye[2] > 2.0, "camera must face the +Z quad: {:?}", cam.eye);

    // 64x64 detail texture: left half dark albedo modulation (a=64), right half bright (a=192).
    let n = 64usize;
    let mut split = Vec::with_capacity(n * n * 4);
    for _y in 0..n {
        for x in 0..n {
            let a = if x < n / 2 { 64 } else { 192 };
            split.extend_from_slice(&[128, 128, 255, a]);
        }
    }
    let split_img = Arc::new(Image { width: n as u32, height: n as u32, rgba: split });
    let neutral_img = Arc::new(Image {
        width: 4,
        height: 4,
        rgba: [128, 128, 255, 128].repeat(16),
    });

    // Vertical +Z quad over x in [0, 2], y in [0, 2], z = 0, with CONSTANT base UV [0, 0].
    let quad_scene = |surface: SurfaceParams| {
        let v = |p: [f32; 3]| Vertex {
            position: p,
            normal: [0.0, 0.0, 1.0],
            uv: [0.0, 0.0],
            uv1: [0.0, 0.0],
            tangent: [1.0, 0.0, 0.0, 1.0],
            joints: [0; 4],
            weights: [1.0, 0.0, 0.0, 0.0],
        };
        let mut mat = Material::default();
        mat.base = [0.5, 0.5, 0.5, 1.0];
        mat.metallic = 0.0;
        mat.roughness = 0.9;
        mat.surface = surface;
        let mut parts = vec![Part {
            weather_masks: None,
            vertices: vec![
                v([0.0, 0.0, 0.0]),
                v([2.0, 0.0, 0.0]),
                v([2.0, 2.0, 0.0]),
                v([0.0, 2.0, 0.0]),
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
            material: mat,
        }];
        let bounds = normalize_positions(&mut parts);
        let mesh = Arc::new(Mesh { rig: None, parts, bounds, ..Default::default() });
        Scene {
            bounds: [-10.0, -10.0, 10.0, 10.0],
            visibility: None,
            shapes: vec![Shape {
                placement: agf_core::Placement {
                    mesh: Some(mesh),
                    ..Default::default()
                },
                min: bounds[0],
                max: bounds[1],
                color: [1.0; 4],
                object: None,
                cell: None,
            }]
            .into(),
        }
    };

    let sample_mean = |img: &[u8], world: [f32; 3]| -> i32 {
        let [px, py] = cam.project(world);
        let i = ((py as usize) * SIZE[0] as usize + px as usize) * 4;
        (img[i] as i32 + img[i + 1] as i32 + img[i + 2] as i32) / 3
    };

    let none_img = draw(&mut r, &quad_scene(SurfaceParams::default()), cam)?;
    let modes_without_texture = draw(
        &mut r,
        &quad_scene(SurfaceParams {
            detail_albedo: true,
            detail_triplanar: true,
            ..Default::default()
        }),
        cam,
    )?;
    assert_eq!(modes_without_texture, none_img, "detail modes without a texture must not change the frame");
    let uv_img = draw(
        &mut r,
        &quad_scene(SurfaceParams {
            detail_normal: Some(Arc::clone(&split_img)),
            detail_tiling: 1.0,
            detail_strength: 1.0,
            detail_albedo: true,
            detail_triplanar: false,
            ..Default::default()
        }),
        cam,
    )?;
    let tri_img = draw(
        &mut r,
        &quad_scene(SurfaceParams {
            detail_normal: Some(split_img),
            detail_tiling: 0.5, // tile_m = 2.0 -> x in [0,1) dark, x in [1,2) bright
            detail_strength: 1.0,
            detail_albedo: true,
            detail_triplanar: true,
            ..Default::default()
        }),
        cam,
    )?;
    let neut_img = draw(
        &mut r,
        &quad_scene(SurfaceParams {
            detail_normal: Some(neutral_img),
            detail_tiling: 0.5,
            detail_strength: 1.0,
            detail_albedo: true,
            detail_triplanar: true,
            ..Default::default()
        }),
        cam,
    )?;

    let (left, right) = ([0.5, 1.0, 0.0], [1.5, 1.0, 0.0]);
    assert!(
        sample_mean(&none_img, left) > 30,
        "base quad must be visible and lit: {}",
        sample_mean(&none_img, left)
    );
    assert!(
        (sample_mean(&uv_img, right) - sample_mean(&uv_img, left)).abs() <= 2,
        "constant-UV quad with UV detail must stay uniform: L={} R={}",
        sample_mean(&uv_img, left),
        sample_mean(&uv_img, right)
    );
    assert!(
        sample_mean(&tri_img, right) > sample_mean(&tri_img, left) + 30,
        "world-space triplanar detail must modulate across world X even with constant UV: L={} R={}",
        sample_mean(&tri_img, left),
        sample_mean(&tri_img, right)
    );
    assert!(
        (sample_mean(&neut_img, left) - sample_mean(&none_img, left)).abs() <= 2
            && (sample_mean(&neut_img, right) - sample_mean(&none_img, right)).abs() <= 2,
        "neutral triplanar detail must preserve base shading"
    );
    Ok(())
}
