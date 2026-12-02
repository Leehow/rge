//! `agf tree-sheet`: close-up turntable contact sheet of the growth-tree species (P-8 evidence).
//!
//! One row per species, rendered on a bare outdoor world (generated terrain, sky, sun, the
//! outdoor lighting path) with the tree turned on a turntable in front of a fixed camera:
//! columns 1–4 are LOD0 at yaw 0°, 90°, 180°, 270°; columns 5–8 show LOD0, LOD1 (reduced
//! cards), LOD2 (crown proxy) and the impostor from one identical framing (yaw 45°, camera a
//! little above), so the silhouettes can be compared. Writes `<out>.jpg` and `<out>.json`.
//!
//! `--project DIR --imported a,b` adds rows for trees imported into a project (ADR-023,
//! `agf assets import`), at their own scanned size, after the `--species` rows; `--neutral` puts
//! every tree on a mid-grey ground disc (albedo 0.18) so scanned and generated trees compare
//! under the same light (day sun + sky, fixed exposure).
use crate::{
    outdoor_world::{RivervaleWorld, TimeOfDay},
    scene_gate::GateCamera,
    tree_species::{self, TreeLod},
};
use agf_core::{Mode, Placement, Shape};
use agf_render::{Graphics, Renderer};
use anyhow::{Context, Result, bail};
use glam::{Mat4, Vec3};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};

const TILE: [u32; 2] = [400, 450];

fn apply_world(renderer: &mut Renderer, world: &RivervaleWorld) {
    renderer.set_outdoor(Some(Arc::clone(&world.outdoor)));
    renderer.environment = Some(world.environment);
    renderer.clear_rgba = [0.02, 0.03, 0.05, 1.0];
    renderer.set_lighting_ext(world.lighting_ext.clone());
    renderer.set_post_fx(world.post_fx);
    renderer.set_vfx(Vec::new());
}

/// Entry point: `agf tree-sheet [--out PATH_WITHOUT_EXT] [--species a,b,...] [--world FILE]`.
pub fn run(args: &[String]) -> Result<Value> {
    let mut out = PathBuf::from("tree-sheet");
    let mut only: Vec<String> = Vec::new();
    let mut world_file: Option<PathBuf> = None;
    let mut project: Option<PathBuf> = None;
    let mut imported: Vec<String> = Vec::new();
    let mut neutral = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut next = || it.next().cloned().with_context(|| format!("{a} needs a value"));
        match a.as_str() {
            "--out" => out = PathBuf::from(next()?),
            "--species" => only = next()?.split(',').map(str::to_owned).collect(),
            "--world" => world_file = Some(PathBuf::from(next()?)),
            "--project" => project = Some(PathBuf::from(next()?)),
            "--imported" => imported = next()?.split(',').map(str::to_owned).collect(),
            "--neutral" => neutral = true,
            other => bail!("unknown tree-sheet argument `{other}`"),
        }
    }
    let trees = match &world_file {
        Some(p) => agf_assets::world::load_world(p)?.trees,
        None => None,
    };
    let ids: Vec<String> = if only.is_empty() && imported.is_empty() {
        agf_assets::tree_growth::PRESETS.iter().map(|s| (*s).to_owned()).collect()
    } else {
        only
    };
    let proj = match &project {
        Some(p) => Some(agf_assets::project_assets::ProjectAssets::open(p)?.with_context(|| format!("{} has no assets.lock.json", p.display()))?),
        None => None,
    };
    let n_proc = ids.len();
    let ids: Vec<String> = ids.into_iter().chain(imported.iter().cloned()).collect();
    let lod = trees.as_ref().map(|t| TreeLod::from_desc(&t.lod)).unwrap_or_default();
    let desc = agf_assets::world::load_world_bytes(
        br#"{"schema":"agf-world/0.1","id":"tree-sheet","terrain":{"size_m":256,"resolution":129,"seed":7,"base_height_m":2,
            "noise":[{"kind":"fbm","frequency_per_km":3,"amplitude_m":1.5,"octaves":3}]},"sky":{"preset":"day"}}"#,
    )?;
    let bundle = crate::world_builder::build_world(desc, Some(TimeOfDay::Daylight))?;
    let mut world = bundle.world.clone();
    let ground = bundle.ground(0.0, 0.0);
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None).context("GPU_UNAVAILABLE")?;
    let mut renderer = Renderer::with_samples(gpu, TILE, None, 4)?;
    apply_world(&mut renderer, &world);
    let cols = 8u32;
    let mut sheet = image::RgbImage::new(TILE[0] * cols, TILE[1] * ids.len() as u32);
    let mut rows = Vec::new();
    for (row, id) in ids.iter().enumerate() {
        let sp = if row < n_proc {
            let params = tree_species::resolve_params(trees.as_ref(), id)?;
            tree_species::species(id, &params, 1, &lod)?
        } else {
            let p = proj.as_ref().context("--imported needs --project")?;
            let params = tree_species::resolve_params(None, "oak")?;
            let lib = p.library_with(id).with_context(|| format!("`{id}` is neither imported nor in an installed pack"))?;
            crate::scanned_trees::species(lib, std::slice::from_ref(id), id, &params, false, &lod)?
        };
        let v = &sp.variants[0];
        let h = v.lods[0].bounds[1][1] - v.lods[0].bounds[0][1];
        let width = (v.lods[0].bounds[1][0] - v.lods[0].bounds[0][0]).max(v.lods[0].bounds[1][2] - v.lods[0].bounds[0][2]);
        let fov = 0.75f32;
        let dist = (h.max(width) * 0.62) / (fov * 0.5).tan();
        let views: [(usize, f32, f32); 8] = [
            (0, 0.0, 1.7),
            (0, 90.0, 1.7),
            (0, 180.0, 1.7),
            (0, 270.0, 1.7),
            (0, 45.0, h * 0.35),
            (1, 45.0, h * 0.35),
            (2, 45.0, h * 0.35),
            (3, 45.0, h * 0.35),
        ];
        for (col, (lod_i, yaw_deg, eye_h)) in views.iter().enumerate() {
            let mesh = Arc::clone(&v.lods[*lod_i]);
            let [min, max] = mesh.bounds;
            let model = Mat4::from_translation(Vec3::new(0.0, ground - 0.25, 0.0)) * Mat4::from_rotation_y(yaw_deg.to_radians());
            let mut shapes = vec![Shape {
                placement: Placement { mesh: Some(mesh), model, ..Default::default() },
                min,
                max,
                color: [1.0; 4],
                object: None,
                cell: None,
            }];
            if neutral {
                shapes.push(grey_disc(ground + 0.02, dist * 3.0));
            }
            world.scene.shapes = Arc::from(shapes);
            let cam = GateCamera {
                name: "tree",
                time: TimeOfDay::Daylight,
                hour: None,
                eye: [0.0, ground + eye_h, dist],
                target: [0.0, ground + h * 0.48, 0.0],
                fov_y_rad: fov,
                hero: false,
                exposure_bias_ev: 0.0,
                lut: None,
                lut_strength: 1.0,
                composition: None,
                dof: None,
                rig: None,
                light_rig: None,
            };
            renderer.camera = Some(cam.pose_range(0.2, 3000.0).camera(Mode::Diorama, TILE));
            let full = [0, 0, TILE[0], TILE[1]];
            renderer.draw(&world.scene, Mode::Diorama, full, false, None, None)?;
            let ticket = renderer.draw(&world.scene, Mode::Diorama, full, false, None, None)?;
            renderer.gpu.wait(ticket)?;
            let cap = renderer.capture()?;
            let tile = image::RgbaImage::from_raw(cap.size[0], cap.size[1], cap.pixels).context("capture size")?;
            let tile = image::DynamicImage::ImageRgba8(tile).to_rgb8();
            image::imageops::replace(&mut sheet, &tile, i64::from(col as u32 * TILE[0]), i64::from(row as u32 * TILE[1]));
        }
        rows.push(json!({"row": row, "source": if row < n_proc { "procedural" } else { "imported" }, "species": sp.report(), "height_m": h, "crown_width_m": width}));
    }
    let jpg = out.with_extension("jpg");
    if let Some(dir) = jpg.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut file = std::io::BufWriter::new(std::fs::File::create(&jpg)?);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, 90).encode_image(&sheet)?;
    let report = json!({
        "tool": "agf tree-sheet",
        "image": jpg.display().to_string(),
        "tile": TILE,
        "columns": ["LOD0 yaw 0", "LOD0 yaw 90", "LOD0 yaw 180", "LOD0 yaw 270", "LOD0 yaw 45 (raised)", "LOD1 yaw 45", "LOD2 crown proxy yaw 45", "impostor yaw 45"],
        "lod": {"distances_m": lod.distances_m, "cull_m": lod.cull_m, "fade_m": lod.fade_m, "impostor_frames": lod.impostor.frames, "impostor_frame_px": lod.impostor.frame_px},
        "rows": rows,
        "neutral_ground": neutral,
        "note": "Bare outdoor world (generated terrain, day sky, sun), 4x MSAA, no temporal AA, 1 variant per species. Columns 5-8 share one camera so LOD silhouettes compare directly; the impostor column is magnified far beyond its working distance.",
    });
    std::fs::write(out.with_extension("json"), serde_json::to_vec_pretty(&report)?)?;
    Ok(report)
}

/// A flat mid-grey (albedo 0.18, rough, dielectric) disc of radius `r` at height `y`.
fn grey_disc(y: f32, r: f32) -> Shape {
    use agf_core::mesh::{Material, Mesh, Part, Vertex};
    let n = 48;
    let mut vertices = vec![Vertex { position: [0.5, 0.5, 0.5], normal: [0., 1., 0.], uv: [0.5, 0.5], tangent: [1., 0., 0., 1.], uv1: [1., 0.], joints: [0; 4], weights: [1., 0., 0., 0.] }];
    let mut indices = Vec::new();
    for i in 0..=n {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        vertices.push(Vertex { position: [0.5 + 0.5 * a.cos(), 0.5, 0.5 + 0.5 * a.sin()], ..vertices[0] });
        if i > 0 {
            indices.extend([0, i as u32 + 1, i as u32]);
        }
    }
    let mesh = Mesh {
        rig: None,
        parts: vec![Part { weather_masks: None, vertices, indices, material: Material { base: [0.18, 0.18, 0.18, 1.0], metallic: 0.0, roughness: 0.95, double_sided: true, ..Default::default() } }],
        bounds: [[-r, y - 0.01, -r], [r, y + 0.01, r]],
        ..Default::default()
    };
    let [min, max] = mesh.bounds;
    Shape { placement: Placement { mesh: Some(Arc::new(mesh)), model: Mat4::IDENTITY, ..Default::default() }, min, max, color: [1.0; 4], object: None, cell: None }
}
