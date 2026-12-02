//! Turn project content and the backend view into a player frame.
use agf_assets::{Map, Project};
use agf_core::Placement;
use agf_core::{Mode, Scene, Shape};
use anyhow::{Context, Result, ensure};
use glam::{Mat4, Vec3};
use serde_json::Value;

pub fn project(project: &Project, view: &Value, mode: Mode, time_ms: f64) -> Result<(Scene, f64)> {
    with_cues(project, view, mode, time_ms, std::iter::empty(), 0)
}
pub fn with_cues<'a>(
    project: &Project,
    view: &Value,
    mode: Mode,
    time_ms: f64,
    cues: impl Iterator<Item = &'a agf_core::transient::Cue>,
    now: u64,
) -> Result<(Scene, f64)> {
    let mut clips = std::collections::BTreeMap::new();
    for cue in cues.filter(|c| c.until_ms > now && c.payload["kind"] == "animate") {
        if let Some(id) = cue.payload["target_view_id"].as_str() {
            clips.insert(id, cue);
        }
    }
    let mut next_frame = f64::INFINITY;
    let scene = project
        .scenes
        .get(view["scene_id"].as_str().context("missing scene id")?)
        .context("backend scene not present in project")?;
    let map = Map::from_scene(scene)?;
    let mut shapes = Vec::new();
    if mode == Mode::Map
        && let Some(id) = scene["map_asset_id"].as_str()
    {
        for chunk in project.tilemaps.get(id).context("missing tilemap")? {
            let [x, y, w, h] = chunk.rect;
            let left = map.origin[0] + x as f32 * map.cell_size;
            let top = map.origin[1] + y as f32 * map.cell_size;
            shapes.push(Shape {
                placement: Placement {
                    mesh: Some(chunk.mesh.clone()),
                    passthrough: true,
                    ..Default::default()
                },
                min: [left, 0., top],
                max: [
                    left + w as f32 * map.cell_size,
                    0.,
                    top + h as f32 * map.cell_size,
                ],
                color: [1., 1., 1., chunk.opacity],
                cell: None,
                object: None,
            });
        }
    } else {
        let ([x0, y0], [x1, y1]) = map.grid_range()?;
        shapes.reserve(((x1 - x0) * (y1 - y0)) as usize);
        for y in y0..y1 {
            for x in x0..x1 {
                let u = map.origin[0] + x as f32 * map.cell_size;
                let v = map.origin[1] + y as f32 * map.cell_size;
                let left = u.max(map.bounds[0]);
                let right = (u + map.cell_size).min(map.bounds[2]);
                let top = v.max(map.bounds[1]);
                let bottom = (v + map.cell_size).min(map.bounds[3]);
                let gap = map.cell_size * 0.012;
                let dx = gap.min((right - left) * 0.2);
                let dz = gap.min((bottom - top) * 0.2);
                let color = if (x + y) % 2 == 0 {
                    [0.34, 0.29, 0.21, 1.]
                } else {
                    [0.30, 0.25, 0.19, 1.]
                };
                shapes.push(Shape {
                    placement: Default::default(),
                    min: [left + dx, -0.18 * map.cell_size, top + dz],
                    max: [right - dx, 0., bottom - dz],
                    color,
                    object: None,
                    cell: Some([x, y]),
                });
            }
        }
    }
    let fog = agf_core::visibility::VisibilityGrid::read(&view["visibility"])?;
    let mut objects = Vec::new();
    for (item, dynamic) in scene["decorations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| (v, false))
        .chain(
            view["entities"]
                .as_array()
                .context("missing entities")?
                .iter()
                .map(|v| (v, true)),
        )
    {
        let p = &item["pose"];
        let u = p["u"].as_f64().context("missing u")? as f32;
        let v = p["v"].as_f64().context("missing v")? as f32;
        let obscured = fog.as_ref().is_some_and(|g| !g.visible(u, v));
        if dynamic && obscured {
            continue;
        }
        let prefab = project
            .prefabs
            .get(item["prefab"].as_str().context("missing prefab id")?)
            .with_context(|| format!("unknown prefab {}", item["prefab"]))?;
        let profile = if mode == Mode::Map { "2d" } else { "3d" };
        let binding = &prefab["profiles"][profile];
        ensure!(binding.is_object(), "missing prefab profile {profile}");
        let state = &binding["states"][item["state"].as_str().unwrap_or("default")];
        let asset = state["asset_id"]
            .as_str()
            .or_else(|| binding["asset_id"].as_str())
            .context("missing asset")?;
        let cue = clips
            .get(item["id"].as_str().unwrap_or_default())
            .copied()
            .filter(|c| {
                let alias = c.payload["clip"].as_str().unwrap_or_default();
                let key = if mode == Mode::Map { "image" } else { "gltf" };
                project.assets[asset][key]["clips"].get(alias).is_some()
            });
        let override_state;
        let (state, elapsed) = if let Some(c) = cue {
            override_state = {
                let mut v = state.clone();
                v["clip"] = c.payload["clip"].clone();
                v["loop"] = Value::Bool(false);
                v
            };
            next_frame = next_frame.min(time_ms + (c.until_ms - now) as f64);
            (&override_state, now.saturating_sub(c.started_ms) as f64)
        } else {
            (state, time_ms)
        };
        let source = &project.assets[asset]["source"];
        let mut pivot = vector(&binding["pivot"])?;
        let mesh = if mode == Mode::Map && project.assets[asset]["asset_type"] == "image" {
            let (frame, next) =
                crate::sprite::frame(&project.assets[asset]["image"], state, elapsed)?;
            next_frame = next_frame.min(time_ms + next - elapsed);
            if let Some(f) = frame {
                if let Some(p) = f["pivot_px"].as_array() {
                    pivot.x =
                        p[0].as_f64().unwrap() as f32 / f["rect_px"][2].as_f64().unwrap() as f32;
                    pivot.y = 1.
                        - p[1].as_f64().unwrap() as f32 / f["rect_px"][3].as_f64().unwrap() as f32;
                }
                project
                    .meshes
                    .get(&format!("{asset}#{}", f["id"].as_str().unwrap()))
                    .cloned()
            } else {
                project.meshes.get(asset).cloned()
            }
        } else {
            project.meshes.get(asset).cloned()
        };
        ensure!(
            source["kind"] == "builtin" || mesh.is_some(),
            "unsupported drawable asset {asset}"
        );
        let playback = if let Some(alias) = state["clip"].as_str()
            && mode == Mode::Diorama
        {
            let clip = project.assets[asset]["gltf"]["clips"][alias]["animation_index"]
                .as_u64()
                .context("unknown animation clip alias")? as usize;
            ensure!(
                mesh.as_ref()
                    .and_then(|m| m.rig.as_ref())
                    .is_some_and(|r| clip < r.clips.len()),
                "clip index outside glTF"
            );
            Some(agf_core::animation::Playback {
                clip,
                looping: state["loop"].as_bool().unwrap_or(true),
                speed: state["speed"].as_f64().unwrap_or(1.) as f32,
                start: ((time_ms - elapsed) / 1000.) as f32,
            })
        } else {
            None
        };
        let size: Vec3 = vector(&binding["size"])?;
        if let Some(model) = &mesh
            && model.rig.as_ref().is_some_and(|r| r.skinned)
        {
            let extent = Vec3::from(model.bounds[1]) - Vec3::from(model.bounds[0]);
            let fit = size / extent;
            ensure!(
                fit.is_finite()
                    && fit.min_element() > 0.
                    && fit.max_element() - fit.min_element() <= 0.0001 * fit.max_element(),
                "skinned prefab requires uniform fit"
            );
        }
        let rotation = vector(&binding["root_rotation_rad"])?;
        let h = p["h"].as_f64().unwrap_or_default() as f32;
        let yaw = (p["yaw_rad"].as_f64().unwrap_or_default()
            + state["rotation_offset_rad"].as_f64().unwrap_or_default()) as f32;
        let anchor = Mat4::from_translation(Vec3::new(u, h, v));
        let (low, high, model) = if mode == Mode::Map {
            let low = Vec3::new(-pivot.x * size.x, 0., (pivot.y - 1.) * size.y);
            (
                low,
                low + Vec3::new(size.x, 0., size.y),
                anchor * Mat4::from_rotation_y(yaw + rotation.z),
            )
        } else {
            let low = -pivot * size;
            (
                low,
                low + size,
                anchor
                    * Mat4::from_rotation_y(yaw)
                    * Mat4::from_rotation_z(rotation.z)
                    * Mat4::from_rotation_y(rotation.y)
                    * Mat4::from_rotation_x(rotation.x),
            )
        };
        let color: [f32; 4] = if state["tint"].is_array() {
            serde_json::from_value(state["tint"].clone())?
        } else {
            [1., 1., 1., 1.]
        };
        let color = [
            linear(color[0]),
            linear(color[1]),
            linear(color[2]),
            color[3],
        ];
        let pick = &binding["pick"];
        let pass = obscured
            || pick["mode"] == "ignore"
            || pick["behavior"] == "passthrough"
            || (item["pickable"] != true && pick["behavior"] != "block");
        use agf_core::picking::Detail;
        let mut detail = Detail::Bounds;
        let mut pick_transform = None;
        let proxy = if !pass && pick["mode"] == "proxy" {
            let offset = vector(&pick["offset"])?;
            let size = &pick["size"];
            let shape = pick["shape"].as_str().unwrap();
            let r = size[0].as_f64().unwrap() as f32;
            let (center, half) = match (mode, shape) {
                (Mode::Map, "rect") => (
                    Vec3::new(offset.x, 0., -offset.y),
                    Vec3::new(r / 2., 0., size[1].as_f64().unwrap() as f32 / 2.),
                ),
                (Mode::Map, "circle") => {
                    detail = Detail::Circle { radius: r };
                    (Vec3::new(offset.x, 0., -offset.y), Vec3::new(r, 0., r))
                }
                (Mode::Diorama, "box") => (offset, vector(size)? * 0.5),
                (Mode::Diorama, "capsule") => {
                    let h = size[1].as_f64().unwrap() as f32;
                    ensure!(h >= 2. * r, "capsule shorter than its diameter");
                    detail = Detail::Capsule { radius: r };
                    (offset, Vec3::new(r, h / 2., r))
                }
                _ => anyhow::bail!("invalid pick proxy {shape} for {mode:?}"),
            };
            pick_transform = Some(anchor * Mat4::from_rotation_y(yaw));
            Some(((center - half).to_array(), (center + half).to_array()))
        } else if !pass && pick["mode"] == "alpha" {
            ensure!(
                mode == Mode::Map && project.assets[asset]["asset_type"] == "image",
                "alpha picking requires a 2D image"
            );
            let offset = vector(&pick["offset"])?;
            pick_transform =
                Some(model * Mat4::from_translation(Vec3::new(offset.x, 0., -offset.y)));
            detail = Detail::Alpha {
                threshold: pick["alpha_threshold"].as_f64().unwrap() as f32,
            };
            None
        } else {
            None
        };
        let object = item["object_id"]
            .as_str()
            .filter(|_| item["pickable"] == true && pick["behavior"] == "target")
            .map(str::to_owned);
        objects.push((
            binding["layer"].as_i64().unwrap_or(0),
            v,
            item["id"].as_str().unwrap_or(""),
            Shape {
                placement: Placement {
                    detail,
                    pick_transform,
                    playback,
                    mesh,
                    model,
                    proxy,
                    passthrough: pass,
                },
                min: low.to_array(),
                max: high.to_array(),
                color,
                cell: None,
                object,
            },
        ));
    }
    objects.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.total_cmp(&b.1))
            .then_with(|| a.2.cmp(b.2))
    });
    shapes.extend(objects.into_iter().map(|v| v.3));
    Ok((
        Scene {
            visibility: fog.map(std::sync::Arc::new),
            bounds: map.bounds,
            shapes: shapes.into(),
        },
        next_frame,
    ))
}
fn vector(v: &Value) -> Result<Vec3> {
    Ok(Vec3::from_array(serde_json::from_value(v.clone())?))
}

pub fn pose(
    project: &Project,
    view: &Value,
    mode: Mode,
    id: Option<&str>,
) -> Option<agf_core::camera::Pose> {
    let profile = if mode == Mode::Map { "2d" } else { "3d" };
    let scene = project.scenes.get(view["scene_id"].as_str()?)?;
    let camera = scene["cameras"]
        .as_array()?
        .iter()
        .find(|v| v["profile"] == profile && id.is_none_or(|id| v["id"] == id))?;
    serde_json::from_value(camera.clone()).ok()
}

pub fn focus<'a>(
    mut pose: agf_core::camera::Pose,
    view: &Value,
    cues: impl DoubleEndedIterator<Item = &'a agf_core::transient::Cue>,
    now: u64,
) -> agf_core::camera::Pose {
    if let Some(c) = cues
        .rev()
        .find(|c| c.until_ms > now && c.payload["kind"] == "camera_focus")
        && let Some(entity) = view["entities"].as_array().and_then(|items| {
            items
                .iter()
                .find(|e| e["id"] == c.payload["target_view_id"])
        })
        && let Ok(p) = serde_json::from_value::<agf_core::camera::Focus>(entity["pose"].clone())
        && agf_core::visibility::VisibilityGrid::read(&view["visibility"])
            .is_ok_and(|g| g.is_none_or(|g| g.visible(p.u, p.v)))
    {
        pose.focus = p;
    }
    pose
}

fn linear(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}
pub fn environment(project: &Project, view: &Value) -> Option<(agf_render::Environment, [f64; 4])> {
    let e = &project.scenes.get(view["scene_id"].as_str()?)?["environment"];
    let color: [f32; 4] = serde_json::from_value(e["clear_rgba"].clone()).ok()?;
    Some((
        agf_render::Environment {
            azimuth: e["sun_yaw_rad"].as_f64()? as f32,
            elevation: e["sun_pitch_rad"].as_f64()? as f32,
            illuminance: e["sun_illuminance_lux"].as_f64()? as f32,
            ambient: e["ambient_brightness"].as_f64()? as f32,
            shadows: e["shadows_enabled"].as_bool()?,
        },
        [
            linear(color[0]) as f64,
            linear(color[1]) as f64,
            linear(color[2]) as f64,
            1.,
        ],
    ))
}
