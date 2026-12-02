#![cfg(feature = "gpu-tests")]
//! Weathering stack (weather.wgsl, docs/08 §8.3w) on the real draw path.
use agf_core::{
    Camera, Mode, Scene, Shape,
    mesh::{Material, Mesh, Part, Vertex},
    weather::WeatherLayers,
};
use agf_render::{Atmosphere, Graphics, Realism, Renderer, SceneLightingExt};
use anyhow::Result;
use std::sync::Arc;

const SIZE: u32 = 65;

/// A flat `size` m square (normal +y), `n` x `n` quads, with an optional uniform mask stream.
fn square(size: f32, n: u32, masks: Option<[u8; 4]>, material: Material) -> Scene {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for j in 0..=n {
        for i in 0..=n {
            let (u, v) = (i as f32 / n as f32, j as f32 / n as f32);
            vertices.push(Vertex {
                position: [u, 0., v],
                normal: [0., 1., 0.],
                tangent: [1., 0., 0., 1.],
                uv: [u, v],
                uv1: [0.; 2],
                joints: [0; 4],
                weights: [1., 0., 0., 0.],
            });
        }
    }
    for j in 0..n {
        for i in 0..n {
            let a = j * (n + 1) + i;
            let c = a + n + 1;
            indices.extend_from_slice(&[a, c, a + 1, a + 1, c, c + 1]);
        }
    }
    Scene {
        visibility: None,
        bounds: [0., 0., size, size],
        shapes: vec![Shape {
            placement: agf_core::Placement {
                mesh: Some(Arc::new(Mesh {
                    rig: None,
                    bounds: [[0.; 3], [1., 0., 1.]],
                    parts: vec![Part {
                        weather_masks: masks.map(|rgba| vec![rgba; vertices.len()]),
                        material,
                        vertices,
                        indices,
                    }],
                    ..Default::default()
                })),
                ..Default::default()
            },
            min: [0.; 3],
            max: [size, 0., size],
            color: [1.; 4],
            cell: None,
            object: None,
        }]
        .into(),
    }
}

fn renderer(size: f32) -> Result<Renderer> {
    let gpu = Graphics::connect(
        &agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle()),
        None,
    )?;
    let mut r = Renderer::new(gpu, [SIZE, SIZE], None)?;
    r.camera = Some(Camera::fit([0., 0., size, size], [SIZE, SIZE], Mode::Map));
    r.environment = Some(agf_render::Environment {
        ambient: 1000.,
        illuminance: 0.,
        shadows: false,
        ..Default::default()
    });
    Ok(r)
}

fn grey() -> Material {
    Material {
        base: [0.45, 0.42, 0.38, 1.],
        metallic: 0.,
        roughness: 0.8,
        ..Default::default()
    }
}

fn draw(r: &mut Renderer, s: &Scene) -> Result<Vec<u8>> {
    r.draw(s, Mode::Diorama, [0, 0, SIZE, SIZE], true, None, None)?;
    Ok(r.capture()?.pixels)
}

/// Macro variation: a 40 m square under the stack spreads in value; off, it is uniform; a family
/// whose layers are all zero shades exactly like no family.
#[test]
fn macro_variation_spreads_value_and_an_empty_family_is_identical() -> Result<()> {
    let mut r = renderer(40.)?;
    // Centre half of the frame (the square fills it; the fit leaves a margin of clear colour).
    let spread = |px: &[u8]| {
        let mut v: Vec<u8> = (SIZE / 4..SIZE * 3 / 4)
            .flat_map(|y| {
                (SIZE / 4..SIZE * 3 / 4).map(move |x| px[((y * SIZE + x) * 4 + 1) as usize])
            })
            .collect();
        v.sort_unstable();
        (v[v.len() / 20], v[v.len() * 19 / 20])
    };
    let plain = draw(&mut r, &square(40., 40, None, grey()))?;
    let empty = draw(
        &mut r,
        &square(
            40.,
            40,
            None,
            Material {
                weather: WeatherLayers::default(),
                ..grey()
            },
        ),
    )?;
    assert_eq!(plain, empty);
    let fam = WeatherLayers {
        macro_value: 0.25,
        macro_scale_m: 4.,
        ..Default::default()
    };
    let varied = draw(
        &mut r,
        &square(
            40.,
            40,
            None,
            Material {
                weather: fam,
                ..grey()
            },
        ),
    )?;
    let (p5, p95) = spread(&plain);
    let (v5, v95) = spread(&varied);
    assert!(p95 - p5 <= 2, "plain square not uniform: {p5}..{p95}");
    assert!(v95 - v5 >= 20, "macro variation too weak: {v5}..{v95}");
    Ok(())
}

/// A mesh without a stream must not read a preceding draw's mask or its own skin weights.
#[test]
fn weather_without_mask_stream_reads_zero() -> Result<()> {
    let mut r = renderer(1.)?;
    let on = Material {
        weather: WeatherLayers {
            edge_wear: 1.,
            masks: true,
            ..Default::default()
        },
        ..grey()
    };
    let worn = draw(&mut r, &square(1., 2, Some([255, 0, 0, 0]), on.clone()))?;
    let absent = draw(&mut r, &square(1., 2, None, on.clone()))?;
    let zeros = draw(&mut r, &square(1., 2, Some([0; 4]), on.clone()))?;
    let off = draw(&mut r, &square(1., 2, Some([255, 0, 0, 0]), grey()))?;
    let unflagged = Material {
        weather: WeatherLayers {
            masks: false,
            ..on.weather
        },
        ..grey()
    };
    let unflagged = draw(&mut r, &square(1., 2, Some([255, 0, 0, 0]), unflagged))?;
    let centre = |px: &[u8]| px[((SIZE / 2 * SIZE + SIZE / 2) * 4 + 1) as usize];
    assert!(
        centre(&worn) > centre(&zeros) + 8,
        "positive control: edge mask did not lighten"
    );
    assert_eq!(
        absent, zeros,
        "missing stream did not shade like an explicit zero stream"
    );
    assert_eq!(unflagged, zeros, "unflagged weather read the stream");
    assert_eq!(
        centre(&absent),
        centre(&off),
        "missing stream changed the face"
    );
    Ok(())
}

/// A moving joint must still affect geometry while the separate R mask affects shading.
#[test]
fn weather_rigged_mesh_skins_and_applies_mask() -> Result<()> {
    use agf_core::animation::{Node, Rig};
    use glam::{Mat4, Quat, Vec3};
    let half = |rig: Option<Rig>, joints: [u16; 4], weights: [f32; 4], masks: [u8; 4]| -> Scene {
        let p = [[0., 0., 0.], [0., 0., 1.], [0.5, 0., 1.], [0.5, 0., 0.]];
        // No drawn index addresses the zero-mask prefix. Using the index-buffer
        // ordinal instead of the fetched vertex index would read only zeros.
        let vertices = [p[0]; 6]
            .into_iter()
            .chain(p)
            .map(|position| Vertex {
                position,
                normal: [0., 1., 0.],
                tangent: [1., 0., 0., 1.],
                uv: [0.; 2],
                uv1: [0.; 2],
                joints,
                weights,
            })
            .collect::<Vec<_>>();
        Scene {
            visibility: None,
            bounds: [0., 0., 1., 1.],
            shapes: vec![Shape {
                placement: agf_core::Placement {
                    mesh: Some(Arc::new(Mesh {
                        rig,
                        bounds: [[0.; 3], [1., 0., 1.]],
                        parts: vec![Part {
                            weather_masks: Some([[0; 4]; 6].into_iter().chain([masks; 4]).collect()),
                            material: Material {
                                weather: WeatherLayers {
                                    edge_wear: 1.,
                                    masks: true,
                                    ..Default::default()
                                },
                                ..grey()
                            },
                            vertices,
                            indices: vec![6, 7, 8, 6, 8, 9],
                        }],
                        ..Default::default()
                    })),
                    ..Default::default()
                },
                min: [0.; 3],
                max: [1., 0., 1.],
                color: [1.; 4],
                cell: None,
                object: None,
            }]
            .into(),
        }
    };
    let rig = || {
        let t = Vec3::new(0.5, 0., 0.);
        Rig {
            skinned: true,
            nodes: vec![Node {
                name: "translate".into(),
                parent: None,
                local: Mat4::from_translation(t),
                translation: t,
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            }],
            order: vec![0],
            bindings: vec![(0, Mat4::IDENTITY)],
            clips: Vec::new(),
            normalize: Mat4::IDENTITY,
            denormalize: Mat4::IDENTITY,
            driver: None,
            soft: None,
        }
    };
    let mut r = renderer(1.)?;
    let lit = |px: &[u8], x: u32| px[((SIZE / 2 * SIZE + x) * 4 + 1) as usize];
    let (left, right) = (SIZE / 4, SIZE * 3 / 4);
    let weights = [1., 0., 0., 0.];
    let worn_mask = [255, 0, 0, 0];
    let rest = draw(&mut r, &half(Some(rig()), [0; 4], weights, worn_mask))?;
    let moved = draw(&mut r, &half(Some(rig()), [1, 0, 0, 0], weights, worn_mask))?;
    let zero = draw(&mut r, &half(Some(rig()), [1, 0, 0, 0], weights, [0; 4]))?;
    assert!(
        lit(&rest, left) > lit(&rest, right) + 20,
        "reference half is not visible on the left"
    );
    assert!(
        lit(&moved, right) > lit(&moved, left) + 20,
        "masked rig did not move"
    );
    assert!(
        lit(&moved, right) > lit(&zero, right) + 8,
        "mask did not shade the moved half"
    );
    // Blend moving and identity joints; the result covers a different region from either endpoint.
    let blended = draw(
        &mut r,
        &half(Some(rig()), [1, 0, 0, 0], [0.5, 0.5, 0., 0.], worn_mask),
    )?;
    let covered = SIZE * 3 / 8;
    assert!(
        lit(&blended, covered) > lit(&moved, covered) + 20,
        "weight blend was ignored"
    );
    Ok(())
}

/// Vertex-mask layers must be modulated by the material's own texel height/AO term (never a flat
/// smooth vertex gradient): under the same full cavity mask, a low-AO mortar texel darkens more
/// than a high-AO proud stone texel.
#[test]
fn mask_layer_is_modulated_by_material_ao_texel() -> Result<()> {
    use agf_core::mesh::Image;
    let mut r = renderer(1.)?;
    // Left half of the AO texture = deep mortar (AO ~0.12), right half = proud stone (AO 1.0).
    let mut rgba = Vec::with_capacity(4 * 4 * 4);
    for _y in 0..4 {
        for x in 0..4 {
            let v = if x < 2 { 30u8 } else { 255u8 };
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let ao_img = Arc::new(Image {
        width: 4,
        height: 4,
        rgba,
    });
    let mut mat = grey();
    mat.maps[2] = Some(ao_img);
    mat.occlusion = 1.0;
    let plain = draw(&mut r, &square(1., 2, Some([0, 255, 0, 0]), mat.clone()))?;
    let mut dirty = mat;
    dirty.weather = WeatherLayers {
        cavity_dirt: 1.0,
        masks: true,
        ..Default::default()
    };
    let weathered = draw(&mut r, &square(1., 2, Some([0, 255, 0, 0]), dirty))?;
    let px = |buf: &[u8], x: u32| buf[((SIZE / 2 * SIZE + x) * 4 + 1) as usize] as f32;
    let (left, right) = (SIZE * 3 / 8, SIZE * 5 / 8);
    let (pl, pr) = (px(&plain, left), px(&plain, right));
    assert!(
        pl > 20.0 && pr > 20.0,
        "plain pixels too dark: left {pl} right {pr}"
    );
    let ratio_mortar = px(&weathered, left) / pl;
    let ratio_stone = px(&weathered, right) / pr;
    assert!(
        ratio_mortar < ratio_stone - 0.05,
        "cavity dirt did not concentrate in low-AO mortar texels: mortar ratio {ratio_mortar:.3} ({}->{}) vs stone ratio {ratio_stone:.3} ({}->{})",
        pl,
        px(&weathered, left),
        pr,
        px(&weathered, right),
    );
    Ok(())
}

/// A resident mesh must see changes to both the flags and the layer uniform. A → B → A returns
/// the original pixels without re-uploading the mesh; B must also match a fresh material upload.
#[test]
fn weather_uniform_resident_roundtrip_matches_fresh() -> Result<()> {
    let mut r = renderer(1.)?;
    let off = grey();
    let on = Material {
        weather: WeatherLayers {
            edge_wear: 1.,
            masks: true,
            ..Default::default()
        },
        ..off.clone()
    };
    let s = square(1., 2, Some([255, 0, 0, 0]), off.clone());
    let mesh = s.shapes[0].placement.mesh.as_ref().unwrap();
    let a = draw(&mut r, &s)?;

    assert!(r.update_material_uniform(mesh, 0, &on));
    let b = draw(&mut r, &s)?;
    assert_ne!(
        b, a,
        "the resident weather edit never reached the model shader"
    );
    let fresh = draw(&mut renderer(1.)?, &square(1., 2, Some([255, 0, 0, 0]), on))?;
    assert_eq!(b, fresh);

    assert!(r.update_material_uniform(mesh, 0, &off));
    assert_eq!(draw(&mut r, &s)?, a);
    Ok(())
}

/// Weather-enabled models must select the lazy multi-bounce weather variants when VBAO
/// multi-bounce is active, keeping masked shading and unmasked zero-mask semantics intact.
#[test]
fn weather_masked_and_unmasked_work_with_vbao_multibounce() -> Result<()> {
    let mut r = renderer(1.)?;
    r.set_lighting_ext(SceneLightingExt {
        lights: Vec::new(),
        atmosphere: Atmosphere {
            realism: Realism {
                gtao: true,
                vbao: true,
                ao_multibounce: true,
                ..Realism::default()
            },
            ..Default::default()
        },
    });
    let on = Material {
        weather: WeatherLayers {
            edge_wear: 1.,
            masks: true,
            ..Default::default()
        },
        ..grey()
    };
    let worn = draw(&mut r, &square(1., 2, Some([255, 0, 0, 0]), on.clone()))?;
    r.gpu.check()?;
    let absent = draw(&mut r, &square(1., 2, None, on.clone()))?;
    r.gpu.check()?;
    let zeros = draw(&mut r, &square(1., 2, Some([0; 4]), on))?;
    r.gpu.check()?;
    let centre = |px: &[u8]| px[((SIZE / 2 * SIZE + SIZE / 2) * 4 + 1) as usize];
    assert!(
        centre(&worn) > centre(&zeros) + 8,
        "masked weather+multibounce did not lighten edge wear"
    );
    assert_eq!(
        absent, zeros,
        "unmasked weather+multibounce did not match explicit zero mask stream"
    );
    Ok(())
}
