//! glTF source resolution and validated static triangle geometry.
use agf_core::mesh::{Image, Material, Mesh, Part, Vertex};
use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use glam::{Mat3, Mat4, Vec3};
use std::{collections::BTreeSet, io::Cursor, sync::Arc};

pub fn image(bytes: &[u8]) -> Result<Image> {
    image_capped(bytes, None)
}
/// Decode a texture. Without a cap the default budget applies (edges up to 8192 and at most
/// 32 MP). With `max_px` (a per-asset manifest value, clamped to
/// [`crate::skinned_glb::TEXTURE_PX_CEILING`]) any texture up to the ceiling is accepted and
/// downsampled so its longer edge is at most `max_px` (ADR-026).
pub fn image_capped(bytes: &[u8], max_px: Option<u32>) -> Result<Image> {
    let reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let (w, h) = reader.into_dimensions()?;
    let ceiling = crate::skinned_glb::TEXTURE_PX_CEILING;
    ensure!(
        w > 0 && h > 0 && w <= ceiling && h <= ceiling
            && (max_px.is_some() || u64::from(w) * u64::from(h) <= 32_000_000),
        "image exceeds texture budget"
    );
    let mut img = image::load_from_memory(bytes)?;
    if let Some(cap) = max_px.map(|c| c.clamp(1, ceiling))
        && w.max(h) > cap
    {
        let s = cap as f64 / w.max(h) as f64;
        let nw = ((w as f64 * s).round() as u32).max(1);
        let nh = ((h as f64 * s).round() as u32).max(1);
        img = img.resize_exact(nw, nh, image::imageops::FilterType::Triangle);
    }
    let img = img.into_rgba8();
    Ok(Image {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
    })
}
fn uri(value: &str, read: &mut impl FnMut(&str) -> Result<Vec<u8>>) -> Result<Vec<u8>> {
    if let Some(data) = value.strip_prefix("data:") {
        let (mime, payload) = data.split_once(',').context("invalid data URI")?;
        ensure!(
            mime.ends_with(";base64") && payload.len() <= 128 * 1024 * 1024,
            "unsupported embedded resource"
        );
        return Ok(base64::engine::general_purpose::STANDARD.decode(payload)?);
    }
    ensure!(
        !value.contains(':')
            && !value.contains('?')
            && !value.contains('#')
            && !value.contains('%'),
        "unsupported external URI {value}"
    );
    read(value)
}
fn span(begin: usize, count: usize, stride: usize, element: usize, limit: usize) -> bool {
    count > 0
        && (count - 1)
            .checked_mul(stride)
            .and_then(|n| begin.checked_add(n))
            .and_then(|n| n.checked_add(element))
            .is_some_and(|end| end <= limit)
}
/// glTF material `extras.agf_weather == "protect"`: the part is never weathered (docs/04 §11.3w).
fn weather_protect(m: &gltf::Material<'_>) -> bool {
    m.extras()
        .as_ref()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw.get()).ok())
        .is_some_and(|v| v["agf_weather"] == "protect")
}

/// Import options for [`load_with`].
#[derive(Clone, Copy, Debug, Default)]
pub struct LoadOptions<'a> {
    /// Scene to import (`None`: the default scene, else the first).
    pub scene: Option<usize>,
    /// Import only the subtree under the node with this name (scanned "set" files hold several
    /// pieces side by side). The node keeps its rotation and scale but its world translation is
    /// dropped, so the piece sits at the origin. Not supported for skinned files.
    pub root_node: Option<&'a str>,
    /// The file carries baked weather masks in `COLOR_0` (`agf-weather-masks/0.1`, docs/04
    /// §11.3w; library entry `weather_masks`), with this height reference in metres: `COLOR_0`
    /// is then not a colour but RGBA masks, stored separately from skin weights.
    pub weather_masks: Option<f32>,
    /// Material names protected from weathering (docs/04 §11.3w library entry `weather_protect`).
    pub weather_protect: &'a [String],
    /// Per-asset texture edge cap ([`image_capped`]); `None` keeps the default budget.
    pub max_texture_px: Option<u32>,
    /// Decoded images shared across loads, by URI (library-shared textures, `../_shared/...`):
    /// every model that names the same file gets the same `Arc<Image>`, so the renderer, which
    /// keys GPU textures by that pointer, uploads it once.
    pub image_cache: Option<&'a std::sync::Mutex<std::collections::HashMap<String, Arc<Image>>>>,
}

pub fn load(
    bytes: &[u8],
    scene_index: Option<usize>,
    read: impl FnMut(&str) -> Result<Vec<u8>>,
) -> Result<Mesh> {
    load_with(bytes, &LoadOptions { scene: scene_index, ..Default::default() }, read)
}

/// Names of the mesh-carrying root nodes of the default (or first) scene, in file order.
pub fn root_mesh_nodes(bytes: &[u8]) -> Result<Vec<String>> {
    let g = gltf::Gltf::from_slice(bytes)?;
    let scene = g.default_scene().or_else(|| g.scenes().next()).context("missing glTF scene")?;
    Ok(scene
        .nodes()
        .filter(|n| n.mesh().is_some() || n.children().next().is_some())
        .map(|n| n.name().map_or_else(|| format!("#{}", n.index()), str::to_owned))
        .collect())
}

/// Find `name` in the scene graph and return it with its world matrix.
fn find_node<'g>(scene: &gltf::Scene<'g>, name: &str) -> Option<(gltf::Node<'g>, Mat4)> {
    let mut stack: Vec<_> = scene.nodes().map(|n| (n, Mat4::IDENTITY)).collect();
    let mut seen = BTreeSet::new();
    while let Some((node, parent)) = stack.pop() {
        if !seen.insert(node.index()) {
            continue;
        }
        let world = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
        let label = node.name().map_or_else(|| format!("#{}", node.index()), str::to_owned);
        if label == name {
            return Some((node, world));
        }
        stack.extend(node.children().map(|c| (c, world)));
    }
    None
}

/// Per-vertex tangents for an indexed triangle list, accumulated over the triangles that share
/// each vertex (indices are kept). Triangles with degenerate UVs contribute nothing; a vertex
/// left without a tangent gets an arbitrary one orthogonal to its normal. Handedness (`w`) comes
/// from the accumulated bitangent, so mirrored UV islands shade correctly.
pub fn generate_tangents(vertices: &mut [Vertex], indices: &[u32], uv_set: u32) {
    let uv = |v: &Vertex| glam::Vec2::from(if uv_set == 0 { v.uv } else { v.uv1 });
    let mut tan = vec![Vec3::ZERO; vertices.len()];
    let mut bit = vec![Vec3::ZERO; vertices.len()];
    for tri in indices.chunks_exact(3) {
        let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| &vertices[i as usize]);
        let du = uv(b) - uv(a);
        let dv = uv(c) - uv(a);
        let det = du.perp_dot(dv);
        if !det.is_finite() || det.abs() < 1e-12 {
            continue;
        }
        let e1 = Vec3::from(b.position) - Vec3::from(a.position);
        let e2 = Vec3::from(c.position) - Vec3::from(a.position);
        // Unnormalised by |det| so larger UV triangles weigh more; sign follows the UV winding.
        let t = (e1 * dv.y - e2 * du.y) * det.signum();
        let bt = (e2 * du.x - e1 * dv.x) * det.signum();
        if !(t.is_finite() && bt.is_finite()) {
            continue;
        }
        for &i in tri {
            tan[i as usize] += t;
            bit[i as usize] += bt;
        }
    }
    for (i, v) in vertices.iter_mut().enumerate() {
        let n = Vec3::from(v.normal).normalize_or(Vec3::Y);
        let mut t = tan[i] - n * n.dot(tan[i]);
        if t.length_squared() < 1e-20 {
            t = n.any_orthonormal_vector();
        }
        let t = t.normalize();
        let w = if n.cross(t).dot(bit[i]) < 0. { -1. } else { 1. };
        v.tangent = t.extend(w).to_array();
    }
}

pub fn load_with(
    bytes: &[u8],
    opts: &LoadOptions<'_>,
    read: impl FnMut(&str) -> Result<Vec<u8>>,
) -> Result<Mesh> {
    load_with_material_names(bytes, opts, read, None)
}

/// Collect original glTF material names in the same order as the returned mesh parts.
pub(crate) fn load_with_material_names(
    bytes: &[u8],
    opts: &LoadOptions<'_>,
    mut read: impl FnMut(&str) -> Result<Vec<u8>>,
    mut material_names: Option<&mut Vec<Option<String>>>,
) -> Result<Mesh> {
    let scene_index = opts.scene;
    let g = gltf::Gltf::from_slice(bytes)?;
    for ext in g.extensions_required() {
        ensure!(
            ext == "KHR_materials_unlit",
            "unsupported required glTF extension {ext}"
        );
    }
    let mut buffers = Vec::new();
    for buffer in g.buffers() {
        let data = match buffer.source() {
            gltf::buffer::Source::Bin => g.blob.as_ref().context("missing BIN chunk")?.clone(),
            gltf::buffer::Source::Uri(name) => uri(name, &mut read)?,
        };
        ensure!(data.len() >= buffer.length(), "truncated glTF buffer");
        buffers.push(data);
    }
    for v in g.views() {
        ensure!(
            v.offset()
                .checked_add(v.length())
                .is_some_and(|end| end <= buffers[v.buffer().index()].len()),
            "buffer view {} out of bounds",
            v.index()
        );
    }
    for a in g.accessors() {
        if let Some(v) = a.view() {
            ensure!(
                span(
                    a.offset(),
                    a.count(),
                    v.stride().unwrap_or(a.size()),
                    a.size(),
                    v.length()
                ),
                "accessor {} exceeds its view",
                a.index()
            );
        }
        if let Some(s) = a.sparse() {
            let i = s.indices();
            let w = i.index_type().size();
            let v = s.values();
            ensure!(
                s.count() <= a.count()
                    && span(i.offset(), s.count(), w, w, i.view().length())
                    && span(v.offset(), s.count(), a.size(), a.size(), v.view().length()),
                "invalid sparse accessor"
            );
            let iv = i.view();
            let start = iv.offset() + i.offset();
            let mut previous = None;
            for b in buffers[iv.buffer().index()][start..start + s.count() * w].chunks_exact(w) {
                let n = match w {
                    1 => u32::from(b[0]),
                    2 => u16::from_le_bytes(b.try_into()?) as u32,
                    4 => u32::from_le_bytes(b.try_into()?),
                    _ => bail!("bad sparse index width"),
                };
                ensure!(
                    (n as usize) < a.count() && previous.is_none_or(|p| p < n),
                    "invalid sparse index"
                );
                previous = Some(n);
            }
        }
    }
    let mut images = Vec::new();
    for img in g.images() {
        if let (gltf::image::Source::Uri { uri: name, .. }, Some(cache)) = (img.source(), opts.image_cache)
            && name.starts_with("../_shared/")
        {
            let key = format!("{name}@{:?}", opts.max_texture_px);
            if let Some(hit) = cache.lock().unwrap().get(&key) {
                images.push(Arc::clone(hit));
                continue;
            }
            let decoded = Arc::new(image_capped(&uri(name, &mut read)?, opts.max_texture_px)?);
            cache.lock().unwrap().insert(key, Arc::clone(&decoded));
            images.push(decoded);
            continue;
        }
        let data = match img.source() {
            gltf::image::Source::View { view, .. } => buffers[view.buffer().index()]
                [view.offset()..view.offset() + view.length()]
                .to_vec(),
            gltf::image::Source::Uri { uri: name, .. } => uri(name, &mut read)?,
        };
        images.push(Arc::new(image_capped(&data, opts.max_texture_px)?));
    }
    let scene = if let Some(i) = scene_index {
        g.scenes().nth(i)
    } else {
        g.default_scene().or_else(|| g.scenes().next())
    }
    .context("missing glTF scene")?;
    let mut rig = super::rig::load(&g, &buffers)?;
    let mut pending: Vec<_> = match opts.root_node {
        None => scene.nodes().map(|n| (n, Mat4::IDENTITY)).collect(),
        Some(name) => {
            ensure!(rig.is_none(), "root_node selection is not supported for skinned files");
            let (node, world) = find_node(&scene, name).with_context(|| format!("glTF node `{name}` not found"))?;
            let local = Mat4::from_cols_array_2d(&node.transform().matrix());
            ensure!(local.determinant().abs() > 1e-10, "singular transform on node `{name}`");
            let mut placed = world;
            placed.w_axis = glam::Vec4::W;
            vec![(node, placed * local.inverse())]
        }
    };
    let mut visited = BTreeSet::new();
    let mut parts = Vec::new();
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    let mut budget = 0usize;
    while let Some((node, parent)) = pending.pop() {
        ensure!(
            visited.insert(node.index()),
            "cyclic or multiply parented glTF node"
        );
        let world = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
        pending.extend(node.children().map(|child| (child, world)));
        let Some(mesh) = node.mesh() else { continue };
        let skin = node.skin();
        let mut joint_base = 0;
        if let Some(r) = &mut rig {
            joint_base = r.bindings.len() + 1;
            if let Some(skin) = &skin {
                let joints: Vec<_> = skin.joints().collect();
                ensure!(
                    !joints.is_empty() && joints.len() <= 128,
                    "skin joint limit"
                );
                let inv = skin
                    .reader(|b| Some(&buffers[b.index()]))
                    .read_inverse_bind_matrices()
                    .map(|v| v.map(|m| Mat4::from_cols_array_2d(&m)).collect::<Vec<_>>())
                    .unwrap_or_else(|| vec![Mat4::IDENTITY; joints.len()]);
                ensure!(
                    inv.len() == joints.len() && inv.iter().all(|m| m.is_finite()),
                    "invalid inverse bind matrices"
                );
                for (j, m) in joints.into_iter().zip(inv) {
                    r.bindings.push((j.index(), m * world.inverse()));
                }
            } else {
                r.bindings.push((node.index(), world.inverse()));
            }
            ensure!(r.bindings.len() < 65535, "model palette too large");
        }
        let basis = Mat3::from_mat4(world);
        ensure!(basis.determinant().abs() > 1e-10, "singular mesh transform");
        let normal_matrix = basis.inverse().transpose();
        for prim in mesh.primitives() {
            ensure!(
                prim.mode() == gltf::mesh::Mode::Triangles && prim.morph_targets().next().is_none(),
                "unsupported primitive mode or morph target"
            );
            let reader = prim.reader(|b| Some(&buffers[b.index()]));
            let positions = reader.read_positions().context("mesh needs POSITION")?;
            budget = budget
                .checked_add(positions.len())
                .context("vertex count overflow")?;
            ensure!(budget <= 4_000_000, "vertex budget exceeded");
            let mut vertices = Vec::with_capacity(positions.len());
            for p in positions {
                let p = world.transform_point3(Vec3::from_array(p));
                ensure!(p.is_finite(), "non-finite position");
                lo = lo.min(p);
                hi = hi.max(p);
                vertices.push(Vertex {
                    tangent: [1., 0., 0., 1.],
                    uv1: [0.; 2],
                    joints: [0; 4],
                    weights: [1., 0., 0., 0.],
                    position: p.to_array(),
                    normal: [0.; 3],
                    uv: [0.; 2],
                });
            }
            if let Some(skin) = &skin {
                ensure!(
                    reader.read_joints(1).is_none() && reader.read_weights(1).is_none(),
                    "additional influence sets unsupported"
                );
                let joints = reader
                    .read_joints(0)
                    .context("missing JOINTS_0")?
                    .into_u16();
                let weights = reader
                    .read_weights(0)
                    .context("missing WEIGHTS_0")?
                    .into_f32();
                ensure!(
                    joints.len() == vertices.len() && weights.len() == vertices.len(),
                    "invalid skin attribute count"
                );
                for (v, (j, w)) in vertices.iter_mut().zip(joints.zip(weights)) {
                    let total = w.iter().sum::<f32>();
                    ensure!(
                        w.iter().all(|v| v.is_finite() && *v >= 0.)
                            && total > 0.
                            && j.iter().all(|idx| usize::from(*idx) < skin.joints().len()),
                        "invalid skin joint or weight"
                    );
                    v.joints = j.map(|i| (joint_base + usize::from(i)) as u16);
                    v.weights = w.map(|x| x / total);
                }
            } else if rig.is_some() {
                for v in &mut vertices {
                    v.joints = [joint_base as u16; 4];
                }
            }
            // RGB-only mask exports have no rain-streak channel (A = 0).
            let weather_masks = if let Some(colors) = opts.weather_masks.and_then(|_| reader.read_colors(0)) {
                use gltf::mesh::util::ReadColors;
                let rgb_only = matches!(colors, ReadColors::RgbU8(_) | ReadColors::RgbU16(_) | ReadColors::RgbF32(_));
                let masks: Vec<_> = if rgb_only {
                    colors.into_rgb_f32().map(|[r, g, b]| crate::weather_masks::pack([r, g, b, 0.])).collect()
                } else {
                    colors.into_rgba_f32().map(crate::weather_masks::pack).collect()
                };
                ensure!(masks.len() == vertices.len(), "COLOR_0 count does not match POSITION");
                Some(masks)
            } else {
                None
            };
            let mut indices: Vec<u32> = if let Some(idx) = reader.read_indices() {
                idx.into_u32().collect()
            } else {
                (0..vertices.len() as u32).collect()
            };
            ensure!(
                indices.len().is_multiple_of(3)
                    && indices.iter().all(|&i| (i as usize) < vertices.len()),
                "invalid triangle indices"
            );
            if basis.determinant() < 0. {
                for tri in indices.as_chunks_mut::<3>().0 {
                    tri.swap(1, 2);
                }
            }
            if let Some(normals) = reader.read_normals() {
                ensure!(normals.len() == vertices.len(), "NORMAL length mismatch");
                for (v, n) in vertices.iter_mut().zip(normals) {
                    let n = (normal_matrix * Vec3::from_array(n)).normalize_or_zero();
                    ensure!(n.is_finite(), "invalid normal");
                    v.normal = n.to_array();
                }
            }
            let m = prim.material();
            let pbr = m.pbr_metallic_roughness();
            let base = pbr.base_color_texture();
            let normal = m.normal_texture();
            let mr = pbr.metallic_roughness_texture();
            let ao = m.occlusion_texture();
            let emissive = m.emissive_texture();
            let coords = [
                base.as_ref().map(|v| v.tex_coord()),
                normal.as_ref().map(|v| v.tex_coord()),
                mr.as_ref().map(|v| v.tex_coord()),
                ao.as_ref().map(|v| v.tex_coord()),
                emissive.as_ref().map(|v| v.tex_coord()),
            ];
            ensure!(
                coords.iter().flatten().all(|&n| n <= 1),
                "unsupported texture coordinate set"
            );
            for set in [0, 1] {
                if let Some(uv) = reader.read_tex_coords(set) {
                    let uv = uv.into_f32();
                    ensure!(uv.len() == vertices.len(), "TEXCOORD length mismatch");
                    for (v, t) in vertices.iter_mut().zip(uv) {
                        ensure!(t.iter().all(|n| n.is_finite()), "nonfinite UV");
                        if set == 0 { v.uv = t } else { v.uv1 = t }
                    }
                } else {
                    ensure!(
                        !coords.contains(&Some(set)),
                        "missing texture coordinates {set}"
                    )
                }
            }
            let image = |texture: gltf::Texture<'_>| images[texture.source().index()].clone();
            let texture = base.as_ref().map(|v| image(v.texture()));
            let maps = [
                normal.as_ref().map(|v| image(v.texture())),
                mr.as_ref().map(|v| image(v.texture())),
                ao.as_ref().map(|v| image(v.texture())),
                emissive.as_ref().map(|v| image(v.texture())),
            ];
            let supplied = reader.read_tangents();
            let has_tangents = supplied.is_some();
            if let Some(ts) = supplied {
                ensure!(ts.len() == vertices.len(), "TANGENT length mismatch");
                for (v, t) in vertices.iter_mut().zip(ts) {
                    let dir = (basis * Vec3::new(t[0], t[1], t[2])).normalize_or_zero();
                    ensure!(
                        dir.length_squared() > 0.9 && (t[3] == 1. || t[3] == -1.),
                        "invalid tangent"
                    );
                    v.tangent = dir.extend(t[3] * basis.determinant().signum()).to_array();
                }
            }
            if reader.read_normals().is_none() {
                let mut flat = Vec::with_capacity(indices.len());
                for tri in indices.as_chunks::<3>().0 {
                    let p = [tri[0], tri[1], tri[2]]
                        .map(|i| Vec3::from_array(vertices[i as usize].position));
                    let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
                    for i in tri {
                        let mut v = vertices[*i as usize];
                        v.normal = n.to_array();
                        flat.push(v);
                    }
                }
                vertices = flat;
                indices = (0..vertices.len() as u32).collect();
            }
            if let Some(n) = &normal
                && !has_tangents
            {
                generate_tangents(&mut vertices, &indices, n.tex_coord());
            }
            let nearest = pbr.base_color_texture().is_some_and(|t| {
                matches!(
                    t.texture().sampler().mag_filter(),
                    Some(gltf::texture::MagFilter::Nearest)
                )
            });
            let material = Material {
                maps,
                uv_sets: coords.map(|v| v.unwrap_or(0) as u8),
                emissive: m.emissive_factor(),
                normal_scale: normal.as_ref().map_or(1., |v| v.scale()),
                occlusion: ao.as_ref().map_or(1., |v| v.strength()),
                nearest,
                base: pbr.base_color_factor(),
                texture,
                cutoff: if m.alpha_mode() == gltf::material::AlphaMode::Mask {
                    m.alpha_cutoff().unwrap_or(0.5)
                } else {
                    -1.
                },
                blend: m.alpha_mode() == gltf::material::AlphaMode::Blend,
                double_sided: m.double_sided(),
                unlit: m.unlit(),
                metallic: pbr.metallic_factor(),
                roughness: pbr.roughness_factor(),
                foliage: false,
                wind_sway: Default::default(),
                impostor: 0,
                weather: agf_core::weather::WeatherLayers {
                    masks: weather_masks.is_some(),
                    masks_height_ref_m: opts.weather_masks.unwrap_or(2.5),
                    protect: weather_protect(&m)
                        || m.name().is_some_and(|n| opts.weather_protect.iter().any(|p| p == n)),
                    ..Default::default()
                },
                surface: Default::default(),
            };
            if let Some(names) = material_names.as_deref_mut() {
                names.push(m.name().map(str::to_owned));
            }
            parts.push(Part {
                weather_masks,
                vertices,
                indices,
                material,
            });
        }
    }
    ensure!(
        lo.is_finite() && hi.is_finite() && !parts.is_empty(),
        "empty glTF scene"
    );
    let extent = hi - lo;
    let safe = Vec3::select(extent.cmpgt(Vec3::splat(1e-8)), extent, Vec3::ONE);
    for part in &mut parts {
        for v in &mut part.vertices {
            v.position = ((Vec3::from(v.position) - lo) / safe).to_array();
            v.normal = (Vec3::from(v.normal) * safe).normalize_or_zero().to_array();
            let tangent = glam::Vec4::from(v.tangent);
            v.tangent = (tangent.truncate() / safe)
                .normalize_or_zero()
                .extend(tangent.w)
                .to_array();
        }
    }
    if let Some(r) = &mut rig {
        r.denormalize = Mat4::from_translation(lo) * Mat4::from_scale(safe);
        r.normalize = r.denormalize.inverse();
    }
    Ok(Mesh {
        rig,
        parts,
        bounds: [lo.to_array(), hi.to_array()],
        ..Default::default()
    })
}

/// Each linear edge repeats its endpoint sample for half a source texel. The
/// interior retains its original texel scale while neighboring atlas frames stay isolated.
fn sprite_axis(start: u32, len: u32, extent: u32, nearest: bool) -> Vec<(f32, f32)> {
    let width = len as f32;
    let uv = |offset| (start as f32 + offset) / extent as f32;
    if nearest || len == extent {
        return vec![(0., uv(0.)), (1., uv(width))];
    }
    if len == 1 {
        return vec![(0., uv(0.5)), (1., uv(0.5))];
    }
    vec![
        (0., uv(0.5)),
        (0.5 / width, uv(0.5)),
        (1. - 0.5 / width, uv(width - 0.5)),
        (1., uv(width - 0.5)),
    ]
}

pub fn sprite(image: Arc<Image>, rect: [u32; 4], nearest: bool) -> Result<Mesh> {
    let [x, y, w, h] = rect;
    ensure!(
        w > 0
            && h > 0
            && x.checked_add(w).is_some_and(|end| end <= image.width)
            && y.checked_add(h).is_some_and(|end| end <= image.height),
        "sprite frame outside image"
    );
    let columns = sprite_axis(x, w, image.width, nearest);
    let rows = sprite_axis(y, h, image.height, nearest);
    let stride = columns.len() as u32;
    let mut vertices = Vec::with_capacity(columns.len() * rows.len());
    for &(z, v) in &rows {
        for &(x, u) in &columns {
            vertices.push(Vertex {
                tangent: [1., 0., 0., 1.],
                uv1: [0.; 2],
                joints: [0; 4],
                weights: [1., 0., 0., 0.],
                position: [x, 0., z],
                normal: [0., 1., 0.],
                uv: [u, v],
            });
        }
    }
    let mut indices = Vec::with_capacity((columns.len() - 1) * (rows.len() - 1) * 6);
    for row in 0..rows.len() as u32 - 1 {
        for col in 0..stride - 1 {
            let top = row * stride + col;
            let bottom = top + stride;
            indices.extend_from_slice(&[top, bottom, bottom + 1, top, bottom + 1, top + 1]);
        }
    }
    let material = Material {
        nearest,
        texture: Some(image),
        base: [1.; 4],
        unlit: true,
        blend: true,
        double_sided: true,
        ..Default::default()
    };
    Ok(Mesh {
        rig: None,
        bounds: [[0., 0., 0.], [w as f32, 0., h as f32]],
        parts: vec![Part {
            weather_masks: None,
            vertices,
            indices,
            material,
        }],
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A two-node glTF (`left`, `right`, each a textured quad 1 m apart) with an external
    /// `.bin` and an external PNG used as base colour and normal map. The right quad's second
    /// triangle has degenerate UVs (all three corners at one texel), as scanned meshes often do.
    fn two_node_gltf() -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let mut bin = Vec::new();
        let quad = |x0: f32, degenerate: bool| {
            let p = [[x0, 0., 0.], [x0 + 1., 0., 0.], [x0 + 1., 1., 0.], [x0, 1., 0.]];
            let uv = if degenerate {
                [[0., 1.], [1., 1.], [0.5, 0.5], [0.5, 0.5]]
            } else {
                [[0., 1.], [1., 1.], [1., 0.], [0., 0.]]
            };
            (p, uv)
        };
        let mut views = Vec::new();
        let mut accessors = Vec::new();
        let mut meshes = Vec::new();
        for (m, (x0, degenerate)) in [(-2.0f32, false), (5.0, true)].into_iter().enumerate() {
            let (p, uv) = quad(x0, degenerate);
            let base = accessors.len();
            let mut push = |bytes: Vec<u8>, count: usize, ty: &str, ctype: u32, minmax: Option<([f32; 3], [f32; 3])>| {
                let off = bin.len();
                bin.extend_from_slice(&bytes);
                views.push(serde_json::json!({"buffer": 0, "byteOffset": off, "byteLength": bytes.len()}));
                let mut a = serde_json::json!({"bufferView": views.len() - 1, "componentType": ctype, "count": count, "type": ty});
                if let Some((lo, hi)) = minmax {
                    a["min"] = serde_json::json!(lo);
                    a["max"] = serde_json::json!(hi);
                }
                accessors.push(a);
            };
            push(p.iter().flatten().flat_map(|f| f.to_le_bytes()).collect(), 4, "VEC3", 5126, Some(([x0, 0., 0.], [x0 + 1., 1., 0.])));
            push([[0f32, 0., 1.]; 4].iter().flatten().flat_map(|f| f.to_le_bytes()).collect(), 4, "VEC3", 5126, None);
            push(uv.iter().flatten().flat_map(|f: &f32| f.to_le_bytes()).collect(), 4, "VEC2", 5126, None);
            push([0u16, 1, 2, 0, 2, 3].iter().flat_map(|i| i.to_le_bytes()).collect(), 6, "SCALAR", 5123, None);
            meshes.push(serde_json::json!({"primitives": [{
                "attributes": {"POSITION": base, "NORMAL": base + 1, "TEXCOORD_0": base + 2},
                "indices": base + 3, "material": 0
            }]}));
            let _ = m;
        }
        let doc = serde_json::json!({
            "asset": {"version": "2.0"},
            "extensionsUsed": ["KHR_materials_specular"],
            "scene": 0,
            "scenes": [{"nodes": [0, 1]}],
            "nodes": [
                {"name": "left", "mesh": 0, "translation": [0., 0., 3.]},
                {"name": "right", "mesh": 1, "translation": [0., 0., -3.], "scale": [2., 2., 2.]}
            ],
            "meshes": meshes,
            "materials": [{"normalTexture": {"index": 0}, "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}, "metallicFactor": 0},
                "extensions": {"KHR_materials_specular": {"specularFactor": 0.5}}}],
            "textures": [{"source": 0}],
            "images": [{"uri": "textures/t.png"}],
            "buffers": [{"uri": "q.bin", "byteLength": bin.len()}],
            "bufferViews": views,
            "accessors": accessors,
        });
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(4, 4, image::Rgba([128, 128, 255, 255]))
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        (serde_json::to_vec(&doc).unwrap(), bin, png)
    }

    fn resolver<'a>(bin: &'a [u8], png: &'a [u8]) -> impl FnMut(&str) -> Result<Vec<u8>> + 'a {
        move |uri| match uri {
            "q.bin" => Ok(bin.to_vec()),
            "textures/t.png" => Ok(png.to_vec()),
            other => bail!("unexpected uri {other}"),
        }
    }

    #[test]
    fn external_buffers_and_textures_resolve_through_the_reader() {
        let (doc, bin, png) = two_node_gltf();
        let mesh = load(&doc, None, resolver(&bin, &png)).unwrap();
        assert_eq!(mesh.parts.len(), 2);
        assert!(mesh.parts.iter().all(|p| p.material.texture.is_some() && p.material.maps[0].is_some()));
        // Both node translations apply: z spans -3..3, x spans -2..(5*2+2).
        assert_eq!(mesh.bounds[0][2], -3.0);
        assert_eq!(mesh.bounds[1][2], 3.0);
        assert_eq!(mesh.bounds[1][0], 12.0);
        // A reader failure surfaces as an error, not an empty texture.
        assert!(load(&doc, None, |_| bail!("offline")).is_err());
    }

    #[test]
    fn root_node_selects_one_piece_and_drops_its_translation() {
        let (doc, bin, png) = two_node_gltf();
        assert_eq!(root_mesh_nodes(&doc).unwrap(), vec!["left", "right"]);
        let right = load_with(&doc, &LoadOptions { scene: None, root_node: Some("right"), ..Default::default() }, resolver(&bin, &png)).unwrap();
        assert_eq!(right.parts.len(), 1);
        // Scale 2 kept, node translation (0,0,-3) dropped: x 10..12, z 0.
        assert_eq!(right.bounds, [[10., 0., 0.], [12., 2., 0.]]);
        assert!(load_with(&doc, &LoadOptions { scene: None, root_node: Some("nope"), ..Default::default() }, resolver(&bin, &png)).is_err());
    }

    #[test]
    fn missing_tangents_are_generated_per_vertex_and_tolerate_degenerate_uvs() {
        let (doc, bin, png) = two_node_gltf();
        let mesh = load(&doc, None, resolver(&bin, &png)).unwrap();
        for p in &mesh.parts {
            // Indexed geometry is kept (no per-triangle flattening).
            assert_eq!(p.vertices.len(), 4);
            assert_eq!(p.indices.len(), 6);
            for v in &p.vertices {
                let t = glam::Vec4::from(v.tangent);
                assert!((t.truncate().length() - 1.0).abs() < 1e-4 && t.w.abs() == 1.0);
                assert!(t.truncate().dot(Vec3::from(v.normal)).abs() < 1e-4);
            }
        }
        // The well-formed quad's tangent follows +U (= +X).
        assert!(mesh.parts.iter().any(|p| p.vertices.iter().all(|v| v.tangent[0] > 0.99)));
    }
    #[test]
    fn credited_public_glb_contains_geometry_and_mask_material() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/archive-room/models/pine_sapling_small.glb");
        let mesh = load(&std::fs::read(path).unwrap(), Some(0), |_| {
            bail!("unexpected external dependency")
        })
        .unwrap();
        assert_eq!(mesh.parts.len(), 2);
        assert_eq!(
            mesh.parts.iter().map(|p| p.vertices.len()).sum::<usize>(),
            57110
        );
        assert!(mesh.parts.iter().all(|p| p.material.texture.is_some()));
        assert!(
            mesh.parts
                .iter()
                .any(|p| p.material.cutoff > 0.2 && p.material.double_sided)
        );
    }

    #[test]
    fn weather_masks_color0_and_material_protect_follow_convention() {
        let mut bin = Vec::new();
        let mut views = Vec::new();
        let mut accessors = Vec::new();
        let mut push = |bytes: Vec<u8>, count: usize, kind: &str, comp: u32, bounds: Option<([f32; 3], [f32; 3])>| {
            let offset = bin.len();
            bin.extend_from_slice(&bytes);
            while !bin.len().is_multiple_of(4) {
                bin.push(0);
            }
            views.push(serde_json::json!({"buffer": 0, "byteOffset": offset, "byteLength": bytes.len()}));
            let mut a = serde_json::json!({"bufferView": views.len() - 1, "componentType": comp, "count": count, "type": kind});
            if let Some((lo, hi)) = bounds {
                a["min"] = serde_json::json!(lo);
                a["max"] = serde_json::json!(hi);
            }
            accessors.push(a);
        };
        let p = [[0f32, 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]];
        let c = [[0.8f32, 0.2, 1.0, 0.5]; 4];
        push(p.iter().flatten().flat_map(|f| f.to_le_bytes()).collect(), 4, "VEC3", 5126, Some(([0., 0., 0.], [1., 1., 0.])));
        push([[0f32, 0., 1.]; 4].iter().flatten().flat_map(|f| f.to_le_bytes()).collect(), 4, "VEC3", 5126, None);
        push(c.iter().flatten().flat_map(|f| f.to_le_bytes()).collect(), 4, "VEC4", 5126, None);
        push([0u16, 1, 2, 0, 2, 3].iter().flat_map(|i| i.to_le_bytes()).collect(), 6, "SCALAR", 5123, None);
        let doc = serde_json::json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{"name": "wall", "mesh": 0}],
            "meshes": [{"primitives": [
                {"attributes": {"POSITION": 0, "NORMAL": 1, "COLOR_0": 2}, "indices": 3, "material": 0},
                {"attributes": {"POSITION": 0, "NORMAL": 1, "COLOR_0": 2}, "indices": 3, "material": 1},
                {"attributes": {"POSITION": 0, "NORMAL": 1, "COLOR_0": 2}, "indices": 3, "material": 2}
            ]}],
            "materials": [
                {"name": "stone", "pbrMetallicRoughness": {"metallicFactor": 0}},
                {"name": "banner", "extras": {"agf_weather": "protect"}, "pbrMetallicRoughness": {"metallicFactor": 0}},
                {"name": "glass", "pbrMetallicRoughness": {"metallicFactor": 0}}
            ],
            "buffers": [{"uri": "q.bin", "byteLength": bin.len()}],
            "bufferViews": views,
            "accessors": accessors
        });
        let doc = serde_json::to_vec(&doc).unwrap();
        // Without weather_masks option, COLOR_0 does not create a weather stream.
        let plain = load_with(&doc, &LoadOptions::default(), |u| if u == "q.bin" { Ok(bin.clone()) } else { bail!("{u}") }).unwrap();
        assert!(!plain.parts[0].material.weather.masks);
        assert_eq!(plain.parts[0].vertices[0].weights, [1., 0., 0., 0.]);
        assert!(plain.parts[1].material.weather.protect);
        assert!(!plain.parts[2].material.weather.protect);
        // With weather_masks + weather_protect, COLOR_0 populates the separate stream and both protect mechanisms apply.
        let prot = vec!["glass".to_owned()];
        let masked = load_with(
            &doc,
            &LoadOptions { weather_masks: Some(3.0), weather_protect: &prot, ..Default::default() },
            |u| if u == "q.bin" { Ok(bin.clone()) } else { bail!("{u}") },
        )
        .unwrap();
        assert!(masked.parts[0].material.weather.masks);
        assert_eq!(masked.parts[0].material.weather.masks_height_ref_m, 3.0);
        assert_eq!(masked.parts[0].weather_masks.as_ref().unwrap()[0], [204, 51, 255, 128]);
        assert_eq!(masked.parts[0].vertices[0].weights, [1.0, 0.0, 0.0, 0.0]);
        assert!(!masked.parts[0].material.weather.protect);
        assert!(masked.parts[1].material.weather.protect);
        assert!(masked.parts[2].material.weather.protect);
        // Applying a family activates stone and keeps protected parts off.
        let mut applied = masked;
        agf_core::weather::apply(&mut applied, &agf_core::weather::WeatherLayers { moss: 0.5, ..Default::default() });
        assert!(applied.parts[0].material.weather.is_active() && applied.parts[0].material.weather.masks);
        assert!(!applied.parts[1].material.weather.is_active());
        assert!(!applied.parts[2].material.weather.is_active());
    }
}
