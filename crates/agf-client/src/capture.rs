//! Headless capture uses the same project, geometry, camera, UI layout, and GPU passes as the window.
use crate::{Mode, Player, Scene, Shape, egui, player_frame, projection, snapshot::SnapshotPlayer};
use agf_assets::Project;
use agf_core::{
    Placement,
    camera::{Controls, Focus, Pose, Projection},
};
use agf_render::{Graphics, Renderer};
use anyhow::{Context, Result, ensure};
use glam::Vec3;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

pub struct Settings<'a> {
    pub mode: Mode,
    pub profile: &'a str,
    pub render_profile: &'a str,
    pub reference: bool,
    pub tick: u64,
    pub seed: u64,
}

fn renderer(size: [u32; 2], quality: &str) -> Result<Renderer> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None).context("GPU_UNAVAILABLE")?;
    Renderer::with_samples(
        gpu,
        size,
        None,
        if quality == "standard_v1" { 4 } else { 1 },
    )
}

fn stamp(
    r: &Renderer,
    settings: &Settings<'_>,
    vp: [u32; 4],
    submission: &wgpu::SubmissionIndex,
) -> Value {
    let adapter = r.gpu.adapter.get_info();
    let frame = r
        .submitted_frame()
        .expect("capture stamp requires a submitted frame");
    json!({"engine_version":env!("CARGO_PKG_VERSION"),"build":agf_core::build_stamp::json(),"gpu_layout_version":agf_render::GPU_LAYOUT_VERSION,"gpu":adapter.name,"backend":format!("{:?}",adapter.backend),
        "samples":r.samples,"shadow_bounds":r.light_bounds(),"light_matrix":r.light_matrix(),"culled":r.culled,"device_epoch":frame.device_epoch,"target_generation":frame.target_generation,"pipeline_generation":frame.pipeline_generation,"frame_id":frame.frame_id,"submission":format!("{submission:?}"),
        "viewport":vp,"resolution":r.size,"tick":settings.tick,"seed":settings.seed,"profile":settings.profile,
        "render_profile":settings.render_profile,"execution_path":if settings.reference{"reference"}else{"optimized"} })
}

pub fn scene(
    project: Project,
    snapshot: &Path,
    camera_id: &str,
    out: &Path,
    settings: &Settings<'_>,
) -> Result<Value> {
    // Read the envelope once so the recorded hash, frame and state always share the same bytes.
    let bytes = fs::read(snapshot)?;
    let e = agf_protocol::Envelope::decode(std::str::from_utf8(&bytes)?)?;
    ensure!(e.kind == "view.snapshot", "expected a snapshot envelope");
    let (session, epoch) = (e.session_id.clone(), e.epoch.clone());
    let mut player = SnapshotPlayer::from_snapshot(project, settings.mode, e)?;
    player.set_time(settings.tick as f64 * 1000. / 60.);
    let size = [1280, 720];
    let mut mode = settings.mode;
    let ctx = crate::ui_context();
    crate::configure_ui(&ctx, &player.project);
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(size[0] as f32, size[1] as f32),
        )),
        time: Some(settings.tick as f64 / 60.),
        ..Default::default()
    };
    let (output, viewport) = player_frame(&ctx, input, &mut player, &mut mode, size);
    let scene = player.scene();
    let pose = projection::pose(
        &player.project,
        player.replica.view(),
        mode,
        Some(camera_id),
    )
    .context("unknown camera for profile")?;
    let camera = pose.camera(mode, [viewport[2], viewport[3]]);
    let mut r = renderer(size, settings.render_profile)?;
    if let Some((env, clear)) = player.environment() {
        r.environment = Some(env);
        r.clear_rgba = clear;
    }
    r.camera = Some(camera);
    r.time_seconds = settings.tick as f32 / 60.;
    let ticket = r.draw(
        scene,
        mode,
        viewport,
        settings.reference,
        Some((&ctx, output)),
        None,
    )?;
    r.gpu.wait(ticket.clone())?;
    let pixels = r.capture()?;
    pixels.save(&out.join("final.png"))?;
    let mut view_objects = Vec::new();
    for item in scene.shapes.iter() {
        let Some(id) = &item.object else { continue };
        let mut lo = [f32::INFINITY; 2];
        let mut hi = [f32::NEG_INFINITY; 2];
        for x in [item.min[0], item.max[0]] {
            for y in [item.min[1], item.max[1]] {
                for z in [item.min[2], item.max[2]] {
                    let p = camera.project(
                        item.placement
                            .model
                            .transform_point3(Vec3::new(x, y, z))
                            .to_array(),
                    );
                    for axis in 0..2 {
                        let v = p[axis] + viewport[axis] as f32;
                        lo[axis] = lo[axis].min(v);
                        hi[axis] = hi[axis].max(v)
                    }
                }
            }
        }
        view_objects.push(json!({"object_id":id,"screen_bounds_px":[lo,hi]}));
    }
    let mut report = stamp(&r, settings, viewport, &ticket);
    let fields = json!({"content_hash":player.project.lock["content_hash"],"content_generation":1,"scene_generation":1,"session_id":session,"epoch":epoch,
        "seq":player.replica.seq,"revision":player.replica.revision,"scene_id":player.replica.view()["scene_id"],"camera_id":camera_id,
        "fixture_sha256":format!("sha256:{:x}",Sha256::digest(&bytes)),"frame_rgba_sha256":format!("sha256:{:x}",Sha256::digest(&pixels.pixels)),
        "objects":view_objects,"semantic":player.replica.inspect()["semantic"],"resources":{"meshes":player.project.meshes.len(),"gpu_completed":true},"artifacts":["final.png","inspection.json"]});
    report
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    fs::write(
        out.join("inspection.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    Ok(report)
}

pub fn preview(project: &Project, id: &str, out: &Path, settings: &Settings<'_>) -> Result<Value> {
    let a = project
        .assets
        .get(id)
        .with_context(|| format!("unknown asset {id}"))?;
    let mode = settings.mode;
    let mesh = project.meshes.get(id).cloned();
    ensure!(
        mesh.is_some() || a["asset_type"] == "builtin",
        "unsupported preview asset"
    );
    ensure!(
        a["asset_type"] != "gltf" || mode == Mode::Diorama,
        "3D asset requires 3d preview"
    );
    let extent = mesh
        .as_ref()
        .map(|m| Vec3::from(m.bounds[1]) - Vec3::from(m.bounds[0]))
        .unwrap_or(Vec3::ONE);
    let scaled = extent / extent.max_element().max(0.0001);
    let min = Vec3::new(-scaled.x / 2., 0., -scaled.z / 2.);
    let scene = Scene {
        visibility: None,
        bounds: [-1., -1., 1., 1.],
        shapes: vec![Shape {
            placement: Placement {
                mesh,
                ..Default::default()
            },
            min: min.to_array(),
            max: (min + scaled).to_array(),
            color: [1.; 4],
            object: Some(id.into()),
            cell: None,
        }]
        .into(),
    };
    let size = [512, 512];
    let vp = [0, 0, size[0], size[1]];
    let mut r = renderer(size, settings.render_profile)?;
    if mode == Mode::Diorama {
        r.environment = Some(Default::default())
    }
    let mut frames = Vec::new();
    let mut artifacts = Vec::new();
    let angles: &[(&str, f32, f32, [f64; 4])] = if mode == Mode::Map {
        &[
            ("transparent", 0., -90., [0.; 4]),
            ("dark", 0., -90., [0.03, 0.03, 0.03, 1.]),
            ("light", 0., -90., [0.8, 0.8, 0.8, 1.]),
        ]
    } else {
        &[
            ("front", 0., 0., [0.04, 0.04, 0.04, 1.]),
            ("side", 90., 0., [0.04, 0.04, 0.04, 1.]),
            ("back", 180., 0., [0.04, 0.04, 0.04, 1.]),
            ("top", 0., -90., [0.04, 0.04, 0.04, 1.]),
            ("oblique", 42., -32., [0.04, 0.04, 0.04, 1.]),
        ]
    };
    for &(name, yaw, pitch, background) in angles {
        let pose = Pose {
            projection: Projection::Orthographic,
            focus: Focus {
                u: 0.,
                v: 0.,
                h: scaled.y * 0.5,
            },
            distance: 3.,
            yaw_rad: yaw.to_radians(),
            pitch_rad: pitch.to_radians(),
            ortho_height: 1.65,
            fov_y_rad: 1.,
            near: 0.01,
            far: 10.,
            controls: Controls {
                min_distance: 1.,
                max_distance: 10.,
                min_ortho_height: 1.,
                max_ortho_height: 10.,
                min_pitch_rad: -1.58,
                max_pitch_rad: 0.,
            },
        };
        r.camera = Some(pose.camera(mode, size));
        r.clear_rgba = background;
        r.time_seconds = settings.tick as f32 / 60.;
        let ticket = r.draw(&scene, mode, vp, settings.reference, None, None)?;
        r.gpu.wait(ticket.clone())?;
        let path = format!("{name}.png");
        r.capture()?.save(&out.join(&path))?;
        frames.push(json!({"image":path,"view":name,"frame":stamp(&r,settings,vp,&ticket)}));
        artifacts.push(path);
    }
    artifacts.push("preview.json".into());
    let report = json!({"asset_id":id,"content_hash":project.lock["content_hash"],"source":a["source"],"provenance":a["provenance"],"source_extent":extent.to_array(),"frames":frames,"artifacts":artifacts});
    fs::write(
        out.join("preview.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    Ok(report)
}

pub fn probe() -> Result<Value> {
    let mut r = renderer([33, 17], "reference_v1")?;
    let scene = Scene {
        visibility: None,
        bounds: [0., 0., 1., 1.],
        shapes: vec![Shape {
            placement: Default::default(),
            min: [0.; 3],
            max: [1., 0., 1.],
            color: [0.5, 0.5, 0.5, 1.],
            object: None,
            cell: None,
        }]
        .into(),
    };
    let ticket = r.draw(&scene, Mode::Map, [0, 0, 33, 17], true, None, None)?;
    r.gpu.wait(ticket)?;
    let capture = r.capture()?;
    let offset = (8 * 33 + 16) * 4;
    let pixel = &capture.pixels[offset..offset + 4];
    ensure!(
        pixel == [188, 188, 188, 255],
        "GPU reference pixel differs {pixel:?}"
    );
    let info = r.gpu.adapter.get_info();
    Ok(
        json!({"available":true,"adapter":info.name,"backend":format!("{:?}",info.backend),"driver":info.driver,"readback":pixel,"device_epoch":r.device_epoch}),
    )
}
