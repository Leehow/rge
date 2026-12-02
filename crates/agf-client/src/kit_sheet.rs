//! `agf kit-sheet`: contact sheet of the building kits (P-7 evidence). One row per kit: the
//! kit's pieces side by side (double-width tile), three assembled variants (LOD0, front three
//! quarter view), then LOD1 and LOD2 of the first variant from the same camera. Variant forms
//! come from the world file's `buildings[]` that use the kit (`--world`), else the kit defaults;
//! each variant has its own seed. Writes `<out>.jpg` and `<out>.json`.
use crate::{kit_buildings, outdoor_world::TimeOfDay, scene_gate::GateCamera};
use agf_assets::pbr_library::Library;
use agf_wb_kit::{building_style::BuildingStyle, kit::BuildingForm, kit_gallery, kit_mesh};
use agf_core::{Mode, Placement, Shape, mesh::Mesh};
use agf_render::{Graphics, Renderer};
use anyhow::{Context, Result, bail};
use glam::{Mat4, Vec3};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};

const TILE: [u32; 2] = [440, 400];

fn bind_gallery(kit_id: &str, mesh: &mut Mesh, slots: &[kit_mesh::Slot]) -> Result<()> {
    let kit = kit_buildings::load_kit(kit_id)?;
    let Some(lib) = Library::shared() else {
        return Ok(());
    };
    for (part, slot) in mesh.parts.iter_mut().zip(slots) {
        let Some(role) = &kit.materials[&slot.material].role else {
            continue;
        };
        let Some(set) = lib.role(role, crate::scanned_materials::MATERIAL_TEXTURE_SIZE)? else {
            continue;
        };
        let e = part.material.emissive;
        crate::scanned_materials::bind_part(
            part,
            &set,
            crate::scanned_materials::graded_albedo(role, &set),
            1.0 / set.world_size_m,
        );
        part.material.base = [slot.tint[0], slot.tint[1], slot.tint[2], 1.0];
        part.material.emissive = e;
        if let Some(o) = kit.materials[&slot.material].occlusion {
            part.material.occlusion = o.clamp(0.0, 1.0);
        }
    }
    Ok(())
}

/// Entry point: `agf kit-sheet [--out PATH_WITHOUT_EXT] [--kits a,b] [--world FILE] [--time day|golden|dawn]`.
pub fn run(args: &[String]) -> Result<Value> {
    let mut out = PathBuf::from("kit-sheet");
    let mut only: Vec<String> = Vec::new();
    let mut world_file: Option<PathBuf> = None;
    let mut tod = TimeOfDay::Daylight;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut next = || {
            it.next()
                .cloned()
                .with_context(|| format!("{a} needs a value"))
        };
        match a.as_str() {
            "--out" => out = PathBuf::from(next()?),
            "--kits" => only = next()?.split(',').map(str::to_owned).collect(),
            "--world" => world_file = Some(PathBuf::from(next()?)),
            "--time" => {
                tod = match next()?.as_str() {
                    "day" => TimeOfDay::Daylight,
                    "golden" => TimeOfDay::GoldenHour,
                    "night" | "midnight" | "starlight" | "moonlit" => TimeOfDay::Night,
                    "dawn" => TimeOfDay::MistyDawn,
                    other => bail!("--time day|golden|night|dawn, got `{other}`"),
                }
            }
            other => bail!("unknown kit-sheet argument `{other}`"),
        }
    }
    let buildings = match &world_file {
        Some(p) => agf_assets::world::load_world(p)?.buildings,
        None => Vec::new(),
    };
    let ids = if only.is_empty() {
        agf_assets::kit::shipped_kit_ids()?
    } else {
        only
    };
    let desc = agf_assets::world::load_world_bytes(
        br#"{"schema":"agf-world/0.1","id":"kit-sheet","terrain":{"size_m":256,"resolution":129,"seed":7,"base_height_m":2,
            "noise":[{"kind":"fbm","frequency_per_km":3,"amplitude_m":0.4,"octaves":3}]},"sky":{"preset":"day"}}"#,
    )?;
    let bundle = crate::world_builder::build_world(desc, Some(tod))?;
    let sun_alt = (-bundle.world.environment.elevation).to_degrees();
    let mut world = bundle.world.clone();
    let ground = bundle.ground(0.0, 0.0);
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None).context("GPU_UNAVAILABLE")?;
    let wide = [TILE[0] * 2, TILE[1]];
    let mut renderer = Renderer::with_samples(gpu, wide, None, 4)?;
    renderer.set_outdoor(Some(Arc::clone(&world.outdoor)));
    renderer.environment = Some(world.environment);
    renderer.clear_rgba = [0.02, 0.03, 0.05, 1.0];
    renderer.set_lighting_ext(world.lighting_ext.clone());
    renderer.set_post_fx(world.post_fx);
    renderer.set_vfx(Vec::new());
    let cols = 7u32;
    let mut sheet = image::RgbImage::new(TILE[0] * cols, TILE[1] * ids.len() as u32);
    let mut rows = Vec::new();
    let shoot = |renderer: &mut Renderer,
                 world: &mut crate::outdoor_world::RivervaleWorld,
                 mesh: Arc<Mesh>,
                 yaw: f32,
                 eye_dir: Vec3,
                 size: [u32; 2],
                 fill: f32,
                 glow: Option<Arc<Mesh>>|
     -> Result<image::RgbImage> {
        let [min, max] = mesh.bounds;
        let (lo, hi) = (Vec3::from(min), Vec3::from(max));
        let model =
            Mat4::from_translation(Vec3::new(0.0, ground, 0.0)) * Mat4::from_rotation_y(yaw);
        let mut shapes = vec![Shape {
            placement: Placement {
                mesh: Some(Arc::clone(&mesh)),
                model,
                ..Default::default()
            },
            min,
            max,
            color: [1.0; 4],
            object: None,
            cell: None,
        }];
        if let Some(g) = glow {
            let [gmin, gmax] = g.bounds;
            shapes.push(Shape {
                placement: Placement {
                    mesh: Some(g),
                    model,
                    ..Default::default()
                },
                min: gmin,
                max: gmax,
                color: [1.0; 4],
                object: None,
                cell: None,
            });
        }
        world.scene.shapes = Arc::from(shapes);
        let c = model.transform_point3((lo + hi) * 0.5);
        let r = (hi - lo).length() * 0.5;
        let fov = 0.62f32;
        let aspect = size[0] as f32 / size[1] as f32;
        let dist = r * fill / (fov * 0.5).tan() / aspect.min(1.0).max(0.55);
        let _ = &renderer;
        let eye = c + eye_dir.normalize() * dist;
        let cam = GateCamera {
            name: "kit",
            time: tod,
            hour: None,
            eye: [eye.x, eye.y.max(ground + 0.6), eye.z],
            target: c.to_array(),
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
        // Always render at the wide size (resizing mid-run is avoided) and crop the centre.
        renderer.camera = Some(cam.pose_range(0.1, 3000.0).camera(Mode::Diorama, wide));
        let full = [0, 0, wide[0], wide[1]];
        renderer.draw(&world.scene, Mode::Diorama, full, false, None, None)?;
        let ticket = renderer.draw(&world.scene, Mode::Diorama, full, false, None, None)?;
        renderer.gpu.wait(ticket)?;
        let cap = renderer.capture()?;
        let tile = image::RgbaImage::from_raw(cap.size[0], cap.size[1], cap.pixels)
            .context("capture size")?;
        let rgb = image::DynamicImage::ImageRgba8(tile).to_rgb8();
        let x0 = (cap.size[0].saturating_sub(size[0])) / 2;
        Ok(image::imageops::crop_imm(
            &rgb,
            x0,
            0,
            size[0].min(cap.size[0]),
            size[1].min(cap.size[1]),
        )
        .to_image())
    };
    for (row, id) in ids.iter().enumerate() {
        let y0 = row as u32 * TILE[1];
        // Pieces.
        let kit = kit_buildings::load_kit(id)?;
        let (mut gmesh, gslots, pieces) = kit_gallery::gallery(&kit, 5)?;
        bind_gallery(id, &mut gmesh, &gslots)?;
        let gl = Arc::new(gmesh);
        let tile = shoot(
            &mut renderer,
            &mut world,
            gl,
            0.0,
            Vec3::new(0.0, 0.42, 1.0),
            wide,
            0.78,
            None,
        )?;
        image::imageops::replace(&mut sheet, &tile, 0, i64::from(y0));
        // Variants.
        let mut forms: Vec<(String, BuildingForm, BuildingStyle)> = buildings
            .iter()
            .filter(|b| b.kit.as_deref() == Some(id))
            .map(|b| {
                (
                    b.id.clone(),
                    b.form.clone().unwrap_or_default(),
                    b.style.clone(),
                )
            })
            .collect();
        if forms.is_empty() {
            forms.push((
                "defaults".into(),
                BuildingForm::default(),
                BuildingStyle {
                    sag_m: 0.1,
                    lean_deg: 1.0,
                    timber_jitter_m: 0.04,
                    moss: 0.3,
                    seed: 1,
                    ..BuildingStyle::default()
                },
            ));
        }
        let mut variants = Vec::new();
        for k in 0..3usize {
            let (name, form, mut style) = forms[k % forms.len()].clone();
            if k >= forms.len() {
                style.seed = style.seed.wrapping_add(1000 * k as u32 + 17);
            }
            let kb = kit_buildings::kit_building(id, &form, &style)?;
            let tile = shoot(
                &mut renderer,
                &mut world,
                Arc::clone(&kb.lods[0]),
                0.0,
                Vec3::new(0.62, 0.38, 1.0),
                TILE,
                1.0,
                kb.glow
                    .as_ref()
                    .map(|g| Arc::clone(if g.is_lit(sun_alt) { &g.lit } else { &g.dark })),
            )?;
            image::imageops::replace(
                &mut sheet,
                &tile,
                i64::from((2 + k as u32) * TILE[0]),
                i64::from(y0),
            );
            variants.push(json!({"building": name, "seed": style.seed, "report": kb.report}));
            if k == 0 {
                for (j, lod) in kb.lods.iter().enumerate().skip(1).take(2) {
                    let tile = shoot(
                        &mut renderer,
                        &mut world,
                        Arc::clone(lod),
                        0.0,
                        Vec3::new(0.62, 0.38, 1.0),
                        TILE,
                        1.0,
                        kb.glow
                            .as_ref()
                            .map(|g| Arc::clone(if g.is_lit(sun_alt) { &g.lit } else { &g.dark })),
                    )?;
                    image::imageops::replace(
                        &mut sheet,
                        &tile,
                        i64::from((4 + j as u32) * TILE[0]),
                        i64::from(y0),
                    );
                }
            }
        }
        rows.push(json!({"row": row, "kit": id, "pieces": pieces, "variants": variants}));
    }
    let jpg = out.with_extension("jpg");
    if let Some(dir) = jpg.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut file = std::io::BufWriter::new(std::fs::File::create(&jpg)?);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, 90).encode_image(&sheet)?;
    let report = json!({
        "tool": "agf kit-sheet",
        "image": jpg.display().to_string(),
        "tile": TILE,
        "columns": ["pieces (double width, left to right as listed)", "variant 1 LOD0", "variant 2 LOD0", "variant 3 LOD0", "variant 1 LOD1 (merged proxy)", "variant 1 LOD2 (clustered proxy)"],
        "rows": rows,
        "note": "Bare outdoor world (day sky, sun), 4x MSAA, no temporal AA. Variant forms from the world file's buildings using each kit, else the kit defaults; extra variants re-seed the style. LOD columns share variant 1's camera.",
    });
    std::fs::write(
        out.with_extension("json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    Ok(report)
}
