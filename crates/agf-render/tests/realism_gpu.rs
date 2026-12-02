#![cfg(feature = "gpu-tests")]
//! Realism core (ADR-018) oracles: screen-space AO darkens the ground at a box's base and nowhere
//! else; contact shadows only touch the sunlit side near occluders; sky IBL lights an up-facing
//! surface with the sky colour and a down-facing one with the ground colour.

use agf_core::{
    Camera, Mode, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
};
use agf_render::{
    Atmosphere, Environment, Graphics, OutdoorScene, Realism, Renderer, SceneLightingExt,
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
    Renderer::with_samples(gpu, SIZE, None, 4)
}

fn pixel(px: &[u8], cam: &Camera, world: [f32; 3]) -> [i32; 3] {
    let [x, y] = cam.project(world);
    let i = ((y as usize) * SIZE[0] as usize + x as usize) * 4;
    [px[i] as i32, px[i + 1] as i32, px[i + 2] as i32]
}

fn luma(c: [i32; 3]) -> i32 {
    c[0] + c[1] + c[2]
}

/// Ground slab with a 1 m cube on it, lit mostly by constant ambient (no sun shadows, no
/// hemisphere), so without AO the ground is uniform.
fn box_on_plane() -> Scene {
    Scene {
        bounds: [-10.0, -10.0, 10.0, 10.0],
        visibility: None,
        shapes: vec![
            boxed(
                [-10.0, -1.0, -10.0],
                [10.0, 0.0, 10.0],
                [0.7, 0.7, 0.7, 1.0],
            ),
            boxed([-0.5, 0.0, -0.5], [0.5, 1.0, 0.5], [0.7, 0.7, 0.7, 1.0]),
        ]
        .into(),
    }
}

fn render_box(r: &mut Renderer, realism: Realism, cam: Camera) -> Result<Vec<u8>> {
    r.set_lighting_ext(SceneLightingExt {
        lights: Vec::new(),
        atmosphere: Atmosphere {
            realism,
            ..Default::default()
        },
    });
    r.camera = Some(cam);
    r.draw(
        &box_on_plane(),
        Mode::Diorama,
        [0, 0, SIZE[0], SIZE[1]],
        false,
        None,
        None,
    )?;
    r.gpu.check()?;
    Ok(r.capture()?.pixels)
}

#[test]
fn gtao_darkens_ground_at_box_base_only_when_enabled() -> Result<()> {
    let mut r = renderer()?;
    r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
    r.environment = Some(Environment {
        azimuth: 0.3,
        elevation: -1.2,
        illuminance: 2000.0,
        ambient: 700.0,
        shadows: false,
    });
    // Camera on the -Z side looking down at the box.
    let cam = camera([0.0, 0.3, 0.0], 6.0, 0.0, -0.6);
    let near = [0.0, 0.0, -0.58];
    let far = [2.0, 0.0, -1.8];

    let off = render_box(&mut r, Realism::default(), cam)?;
    let (n0, f0) = (pixel(&off, &cam, near), pixel(&off, &cam, far));
    assert!(
        (luma(n0) - luma(f0)).abs() <= 6,
        "without AO the flat ground must be uniform: near {n0:?} far {f0:?}"
    );

    let ao = Realism {
        gtao: true,
        ..Realism::default()
    };
    let on = render_box(&mut r, ao, cam)?;
    let (n1, f1) = (pixel(&on, &cam, near), pixel(&on, &cam, far));
    assert!(
        luma(n1) + 30 < luma(f1),
        "AO must darken the ground at the box base: near {n1:?} far {f1:?}"
    );
    assert!(
        (luma(f1) - luma(f0)).abs() <= 9,
        "AO must leave open ground (> radius from the box) unchanged: {f1:?} vs {f0:?}"
    );

    // Disabling it again restores the original frame exactly (features are data, default off).
    let again = render_box(&mut r, Realism::default(), cam)?;
    assert_eq!(
        again, off,
        "disabling realism must restore the default render bit-for-bit"
    );
    Ok(())
}

#[test]
fn contact_shadows_darken_sunlit_ground_next_to_occluder() -> Result<()> {
    let mut r = renderer()?;
    r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
    // Azimuth pi puts the sun toward +Z (Lights::update), so the ground just off the box's -Z
    // face is hidden from it by the box. No shadow maps: only the screen-space contact shadow can
    // darken that ground.
    r.environment = Some(Environment {
        azimuth: std::f32::consts::PI,
        elevation: -0.5,
        illuminance: 30000.0,
        ambient: 50.0,
        shadows: false,
    });
    let cam = camera([0.0, 0.3, 0.0], 6.0, 0.0, -0.6);
    let near = [0.0, 0.0, -0.62];
    let far = [2.0, 0.0, -1.8];
    let off = render_box(&mut r, Realism::default(), cam)?;
    let on = render_box(
        &mut r,
        Realism {
            contact_shadows: true,
            ..Realism::default()
        },
        cam,
    )?;
    let (n0, n1) = (pixel(&off, &cam, near), pixel(&on, &cam, near));
    let (f0, f1) = (pixel(&off, &cam, far), pixel(&on, &cam, far));
    assert!(
        luma(n0) > 60,
        "near ground must be sunlit without contact shadows: {n0:?}"
    );
    assert!(
        luma(n1) + 40 < luma(n0),
        "contact shadow must darken ground hidden from the sun by the box: {n1:?} vs {n0:?}"
    );
    assert!(
        (luma(f1) - luma(f0)).abs() <= 6,
        "open ground must be unchanged by contact shadows: {f1:?} vs {f0:?}"
    );
    Ok(())
}

#[test]
fn sky_ibl_tints_up_faces_with_sky_and_down_faces_with_ground() -> Result<()> {
    let mut r = renderer()?;
    r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
    // No sun, no constant ambient: only image-based light remains.
    r.environment = Some(Environment {
        azimuth: 0.7,
        elevation: -0.8,
        illuminance: 0.0,
        ambient: 0.0,
        shadows: false,
    });
    r.set_outdoor(Some(Arc::new(OutdoorScene::default())));
    let scene = Scene {
        bounds: [-5.0, -5.0, 5.0, 5.0],
        visibility: None,
        shapes: vec![boxed(
            [-1.0, 2.0, -1.0],
            [1.0, 2.4, 1.0],
            [1.0, 1.0, 1.0, 1.0],
        )]
        .into(),
    };
    let ground_color = [0.35, 0.22, 0.10];
    let render = |r: &mut Renderer, ibl: bool, cam: Camera| -> Result<Vec<u8>> {
        r.set_lighting_ext(SceneLightingExt {
            lights: Vec::new(),
            atmosphere: Atmosphere {
                ground_color,
                realism: Realism {
                    sky_ibl: ibl,
                    ..Realism::default()
                },
                ..Default::default()
            },
        });
        r.camera = Some(cam);
        r.draw(
            &scene,
            Mode::Diorama,
            [0, 0, SIZE[0], SIZE[1]],
            false,
            None,
            None,
        )?;
        r.gpu.check()?;
        Ok(r.capture()?.pixels)
    };
    let above = camera([0.0, 2.2, 0.0], 6.0, 0.4, -0.9);
    let below = camera([0.0, 2.2, 0.0], 6.0, 0.4, 0.9);
    let top_point = [0.0, 2.4, 0.0];
    let bottom_point = [0.0, 2.0, 0.0];

    let top_off = pixel(&render(&mut r, false, above)?, &above, top_point);
    let bottom_off = pixel(&render(&mut r, false, below)?, &below, bottom_point);
    assert!(
        luma(top_off) < 15 && luma(bottom_off) < 15,
        "without IBL (and no sun/ambient/hemisphere) the plate is unlit: {top_off:?} {bottom_off:?}"
    );

    let top = pixel(&render(&mut r, true, above)?, &above, top_point);
    let bottom = pixel(&render(&mut r, true, below)?, &below, bottom_point);
    assert!(luma(top) > 60, "IBL must light the up-facing side: {top:?}");
    assert!(
        top[2] > top[0] + 10,
        "up-facing side takes the blue sky tint: {top:?}"
    );
    assert!(
        luma(bottom) > 30,
        "IBL must light the down-facing side: {bottom:?}"
    );
    assert!(
        bottom[0] > bottom[2] + 10,
        "down-facing side takes the (warm) ground colour: {bottom:?}"
    );
    Ok(())
}

fn render_scene(r: &mut Renderer, scene: &Scene, realism: Realism, cam: Camera) -> Result<Vec<u8>> {
    r.set_lighting_ext(SceneLightingExt {
        lights: Vec::new(),
        atmosphere: Atmosphere {
            realism,
            ..Default::default()
        },
    });
    r.camera = Some(cam);
    r.draw(scene, Mode::Diorama, [0, 0, SIZE[0], SIZE[1]], false, None, None)?;
    r.gpu.check()?;
    Ok(r.capture()?.pixels)
}

#[test]
fn vbao_darkens_crevice_and_reduces_thin_occluder_halo() -> Result<()> {
    let mut r = renderer()?;
    r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
    r.environment = Some(Environment {
        azimuth: 0.3,
        elevation: -1.2,
        illuminance: 2000.0,
        ambient: 700.0,
        shadows: false,
    });
    let cam = camera([0.0, 0.3, 0.0], 6.0, 0.0, -0.6);
    let near = [0.0, 0.0, -0.58];
    let far = [2.0, 0.0, -1.8];

    let off = render_box(&mut r, Realism::default(), cam)?;
    let vbao_cfg = Realism {
        gtao: true,
        vbao: true,
        vbao_thickness_m: 0.25,
        ..Realism::default()
    };
    let on = render_box(&mut r, vbao_cfg, cam)?;
    let (n1, f0, f1) = (
        pixel(&on, &cam, near),
        pixel(&off, &cam, far),
        pixel(&on, &cam, far),
    );
    assert!(
        luma(n1) + 25 < luma(f1),
        "VBAO must darken the ground at the box base: near {n1:?} far {f1:?}"
    );
    assert!(
        (luma(f1) - luma(f0)).abs() <= 9,
        "VBAO must leave open ground (> radius) unchanged: {f1:?} vs {f0:?}"
    );
    let again = render_box(&mut r, Realism::default(), cam)?;
    assert_eq!(again, off, "disabling VBAO must restore default bit-for-bit");

    // Thin slab floating 0.85 m in front of a vertical wall (within radius = 2.0 m):
    // legacy GTAO treats the thin slab as infinitely thick and casts a dark halo onto the wall
    // beside its silhouette; VBAO's finite thickness lets light pass behind the slab.
    let wall_scene = Scene {
        bounds: [-10.0, -10.0, 10.0, 10.0],
        visibility: None,
        shapes: vec![
            // Back wall facing -Z at z = 0.0.
            boxed([-6.0, -4.0, 0.0], [6.0, 6.0, 0.5], [0.75, 0.75, 0.75, 1.0]),
            // Thin vertical bar floating 0.85 m in front of the wall (z = -0.89..-0.85).
            boxed([-0.25, -1.0, -0.89], [0.25, 3.0, -0.85], [0.75, 0.75, 0.75, 1.0]),
        ]
        .into(),
    };
    let wall_cam = camera([0.0, 1.0, 0.0], 5.5, 0.0, 0.0);
    // Wall point right next to the floating bar's screen-space silhouette.
    let halo_pt = [0.42, 1.0, 0.0];
    let gtao_wall = render_scene(
        &mut r,
        &wall_scene,
        Realism {
            gtao: true,
            gtao_radius_m: 2.0,
            vbao: false,
            ..Realism::default()
        },
        wall_cam,
    )?;
    let vbao_wall = render_scene(
        &mut r,
        &wall_scene,
        Realism {
            gtao: true,
            gtao_radius_m: 2.0,
            vbao: true,
            vbao_thickness_m: 0.2,
            ..Realism::default()
        },
        wall_cam,
    )?;
    let (h_gtao, h_vbao) = (
        pixel(&gtao_wall, &wall_cam, halo_pt),
        pixel(&vbao_wall, &wall_cam, halo_pt),
    );
    assert!(
        luma(h_vbao) > luma(h_gtao) + 12,
        "VBAO must reduce false dark halo on wall behind thin floating occluder: vbao={h_vbao:?} gtao={h_gtao:?}"
    );
    let gtao_again = render_scene(
        &mut r,
        &wall_scene,
        Realism {
            gtao: true,
            gtao_radius_m: 2.0,
            ..Realism::default()
        },
        wall_cam,
    )?;
    assert_eq!(gtao_again, gtao_wall, "disabling VBAO must restore legacy GTAO and its blur exactly");
    let vbao_only = render_scene(
        &mut r,
        &wall_scene,
        Realism {
            gtao_radius_m: 2.0,
            vbao: true,
            vbao_thickness_m: 0.2,
            ..Realism::default()
        },
        wall_cam,
    )?;
    assert_eq!(
        vbao_only, vbao_wall,
        "VBAO must select the same resolve and denoise pipelines without the GTAO toggle"
    );
    Ok(())
}

#[test]
fn multibounce_ao_lifts_and_warms_occluded_crevice() -> Result<()> {
    let mut r = renderer()?;
    r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
    r.environment = Some(Environment {
        azimuth: 0.3,
        elevation: -1.2,
        illuminance: 500.0,
        ambient: 1200.0,
        shadows: false,
    });
    // Warm sandstone albedo so multi-bounce inter-reflection visibly lifts and warms crevices.
    let warm_scene = Scene {
        bounds: [-10.0, -10.0, 10.0, 10.0],
        visibility: None,
        shapes: vec![
            boxed([-10.0, -1.0, -10.0], [10.0, 0.0, 10.0], [0.85, 0.45, 0.25, 1.0]),
            boxed([-0.6, 0.0, -0.6], [0.6, 1.2, 0.6], [0.85, 0.45, 0.25, 1.0]),
        ]
        .into(),
    };
    let cam = camera([0.0, 0.3, 0.0], 6.0, 0.0, -0.6);
    let near = [0.0, 0.0, -0.66];
    let far = [2.2, 0.0, -2.0];
    let single_ao = Realism {
        gtao: true,
        vbao: true,
        gtao_intensity: 1.5,
        ..Realism::default()
    };
    let multi_ao = Realism { ao_multibounce: true, ..single_ao };
    let single = render_scene(&mut r, &warm_scene, single_ao, cam)?;
    let multi = render_scene(&mut r, &warm_scene, multi_ao, cam)?;
    let single_again = render_scene(&mut r, &warm_scene, single_ao, cam)?;
    assert_eq!(single_again, single, "ON → OFF must restore exactly the single-bounce frame");

    let legacy = Realism { vbao: false, ..single_ao };
    let legacy_with_multibounce_requested = Realism { ao_multibounce: true, ..legacy };
    let legacy_frame = render_scene(&mut r, &warm_scene, legacy, cam)?;
    let with_request = render_scene(&mut r, &warm_scene, legacy_with_multibounce_requested, cam)?;
    assert_eq!(with_request, legacy_frame, "without VBAO the legacy GTAO shader must be used");
    let (s_near, m_near) = (pixel(&single, &cam, near), pixel(&multi, &cam, near));
    let (s_far, m_far) = (pixel(&single, &cam, far), pixel(&multi, &cam, far));
    assert!(
        luma(m_near) > luma(s_near) + 12,
        "multi-bounce AO must lift occluded crevice brightness: multi={m_near:?} single={s_near:?}"
    );
    assert!(
        (m_near[0] - s_near[0]) > (m_near[2] - s_near[2]),
        "multi-bounce AO must lift red more than blue on warm sandstone: multi={m_near:?} single={s_near:?}"
    );
    assert!(
        (luma(m_far) - luma(s_far)).abs() <= 4,
        "multi-bounce AO must leave unoccluded open ground unchanged: multi={m_far:?} single={s_far:?}"
    );
    Ok(())
}

#[test]
fn vbao_round_trip_matches_a_cold_off_renderer() -> Result<()> {
    let make_renderer = || -> Result<Renderer> {
        let mut r = renderer()?;
        r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
        r.environment = Some(Environment {
            azimuth: 0.3,
            elevation: -1.2,
            illuminance: 500.0,
            ambient: 1200.0,
            shadows: false,
        });
        Ok(r)
    };
    let cam = camera([0.0, 0.3, 0.0], 6.0, 0.0, -0.6);
    // Leave GTAO active so the OFF frames exercise its distinct resolve, blur and GI bindings.
    let off = Realism {
        gtao: true,
        gtao_intensity: 1.5,
        ..Realism::default()
    };
    let on = Realism {
        vbao: true,
        ao_multibounce: true,
        ..off
    };
    let mut r = make_renderer()?;
    let first = render_box(&mut r, off, cam)?;
    let enabled = render_box(&mut r, on, cam)?;
    let last = render_box(&mut r, off, cam)?;
    assert!(enabled != first, "ON must change the actual framebuffer");
    drop(r);

    let mut cold_off = make_renderer()?;
    let cold = render_box(&mut cold_off, off, cam)?;
    assert_eq!(last.len(), cold.len());
    assert!(
        first == cold,
        "initial OFF frame must match the independent cold OFF framebuffer"
    );
    let first_difference = last.iter().zip(&cold).position(|(a, b)| a != b);
    assert_eq!(
        first_difference, None,
        "OFF → ON → OFF must match the independent cold OFF framebuffer byte-for-byte"
    );
    Ok(())
}

#[cfg(feature = "shader-hot")]
#[test]
fn realism_hot_reload_preserves_gtao_and_vbao_pixels() -> Result<()> {
    let mut r = renderer()?;
    r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
    r.environment = Some(Environment {
        azimuth: 0.3,
        elevation: -1.2,
        illuminance: 500.0,
        ambient: 1200.0,
        shadows: false,
    });
    let cam = camera([0.0, 0.3, 0.0], 6.0, 0.0, -0.6);
    let gtao = Realism {
        gtao: true,
        gtao_intensity: 1.5,
        ..Realism::default()
    };
    let vbao = Realism {
        vbao: true,
        ao_multibounce: true,
        ..gtao
    };

    let gtao_before = render_box(&mut r, gtao, cam)?;
    let vbao_before = render_box(&mut r, vbao, cam)?;
    assert_ne!(
        vbao_before, gtao_before,
        "VBAO + multi-bounce must differ from legacy GTAO before hot reload"
    );

    let report = r.reload_shaders(true);
    assert!(
        report.failed_units.is_empty(),
        "hot reload must rebuild all shader units cleanly: {:?}",
        report.failed_units
    );
    assert!(
        report
            .rebuilt_units
            .contains(&agf_render::shader_hot::ShaderUnit::Realism),
        "Realism shader unit must be rebuilt: {:?}",
        report.rebuilt_units
    );

    let gtao_after = render_box(&mut r, gtao, cam)?;
    let vbao_after = render_box(&mut r, vbao, cam)?;
    assert_eq!(
        gtao_after, gtao_before,
        "legacy GTAO frame must match byte-for-byte after shader-hot rebuild"
    );
    assert_eq!(
        vbao_after, vbao_before,
        "VBAO + multi-bounce frame must match byte-for-byte after shader-hot rebuild"
    );
    Ok(())
}
