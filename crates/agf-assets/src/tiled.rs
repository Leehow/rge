//! Finite orthogonal Tiled JSON. Tiles use source order, shared atlases and 32-cell chunks.
use agf_core::mesh::{Image, Material, Mesh, Part, Vertex};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc};

pub const CHUNK: u32 = 32;
type Inputs = BTreeMap<String, Vec<u8>>;

pub(crate) fn inputs(
    bytes: &[u8],
    mut read: impl FnMut(&str) -> Result<Vec<u8>>,
) -> Result<Inputs> {
    let v: Value = serde_json::from_slice(bytes)?;
    let mut deps = BTreeMap::new();
    for item in v["tilesets"].as_array().context("missing tilesets")? {
        let name = item["source"].as_str().unwrap_or("");
        let tileset = if name.is_empty() {
            item.clone()
        } else {
            super::files::relative(name)?;
            let data = read(name)?;
            let value = serde_json::from_slice(&data)?;
            deps.insert(name.into(), data);
            value
        };
        let image = tileset["image"]
            .as_str()
            .context("unsupported tileset without a single image")?;
        let path = super::files::child(name, image)?;
        if let std::collections::btree_map::Entry::Vacant(slot) = deps.entry(path) {
            let b = read(slot.key())?;
            slot.insert(b);
        }
    }
    Ok(deps)
}
fn number(v: &Value, name: &str) -> Result<u32> {
    v[name]
        .as_u64()
        .and_then(|n| n.try_into().ok())
        .with_context(|| format!("invalid Tiled field {name}"))
}
#[derive(Serialize, Deserialize)]
pub struct Tileset {
    first: u32,
    count: u32,
    columns: u32,
    margin: u32,
    spacing: u32,
    image: Arc<Image>,
}
#[derive(Serialize, Deserialize)]
pub struct Layer {
    gids: Vec<u32>,
    opacity: f32,
    visible: bool,
}
#[derive(Serialize, Deserialize)]
pub struct TileMap {
    pub size: [u32; 2],
    tile: [u32; 2],
    sets: Vec<Tileset>,
    layers: Vec<Layer>,
    pub objects: Vec<ValueObject>,
}
#[derive(Serialize, Deserialize)]
pub struct ValueObject {
    pub id: u32,
    pub name: String,
    pub point: bool,
    pub rect: [f32; 4],
    pub layer: String,
}
pub struct Chunk {
    pub rect: [u32; 4],
    pub opacity: f32,
    pub mesh: Arc<Mesh>,
}
impl TileMap {
    pub fn load(bytes: &[u8], deps: &Inputs) -> Result<Self> {
        let m: Value = serde_json::from_slice(bytes)?;
        ensure!(
            m["orientation"] == "orthogonal" && m["infinite"].as_bool() != Some(true),
            "unsupported Tiled orientation or infinite map"
        );
        let size = [number(&m, "width")?, number(&m, "height")?];
        let tile = [number(&m, "tilewidth")?, number(&m, "tileheight")?];
        let count = u64::from(size[0]) * u64::from(size[1]);
        ensure!(
            count > 0 && count <= 1_000_000 && tile[0] > 0 && tile[0] == tile[1],
            "invalid square tile dimensions or grid budget"
        );
        let mut sets = Vec::new();
        for item in m["tilesets"].as_array().context("missing tilesets")? {
            let first = number(item, "firstgid")?;
            let name = item["source"].as_str().unwrap_or("");
            let set: Value = if name.is_empty() {
                item.clone()
            } else {
                serde_json::from_slice(deps.get(name).context("missing external tileset")?)?
            };
            ensure!(
                number(&set, "tilewidth")? == tile[0] && number(&set, "tileheight")? == tile[1],
                "unsupported tileset dimensions"
            );
            ensure!(
                set["tileoffset"].is_null()
                    && set["tiles"].as_array().is_none_or(|tiles| tiles
                        .iter()
                        .all(|t| t["animation"].is_null() && t["image"].is_null())),
                "unsupported tileset animation, collection or offset"
            );
            let n = number(&set, "tilecount")?;
            let columns = number(&set, "columns")?;
            let margin = set
                .get("margin")
                .map(|_| number(&set, "margin"))
                .transpose()?
                .unwrap_or(0);
            let spacing = set
                .get("spacing")
                .map(|_| number(&set, "spacing"))
                .transpose()?
                .unwrap_or(0);
            let image = super::files::child(
                name,
                set["image"].as_str().context("missing tileset image")?,
            )?;
            let image = Arc::new(super::model::image(
                deps.get(&image).context("missing tileset image bytes")?,
            )?);
            ensure!(
                n > 0
                    && columns > 0
                    && first > 0
                    && first.checked_add(n).is_some()
                    && first + n <= 0x1000_0000,
                "invalid tileset GID range"
            );
            let span = |n: u32, sz: u32| {
                u64::from(n) * u64::from(sz)
                    + u64::from(n - 1) * u64::from(spacing)
                    + 2 * u64::from(margin)
            };
            ensure!(
                span(columns, tile[0]) <= u64::from(image.width)
                    && span(n.div_ceil(columns), tile[1]) <= u64::from(image.height),
                "tileset rectangles exceed atlas"
            );
            sets.push(Tileset {
                first,
                count: n,
                columns,
                margin,
                spacing,
                image,
            });
        }
        sets.sort_by_key(|s| s.first);
        ensure!(
            sets.windows(2)
                .all(|s| s[0].first + s[0].count <= s[1].first),
            "overlapping tileset ranges"
        );
        let mut layers = Vec::new();
        let mut objects = Vec::new();
        for (li, l) in m["layers"]
            .as_array()
            .context("missing layers")?
            .iter()
            .enumerate()
        {
            ensure!(
                ["x", "y", "offsetx", "offsety"]
                    .iter()
                    .all(|k| l[k].as_f64().unwrap_or(0.) == 0.)
                    && l["tintcolor"].is_null()
                    && ["parallaxx", "parallaxy"]
                        .iter()
                        .all(|k| l[k].as_f64().unwrap_or(1.) == 1.),
                "unsupported layer transform at layers/{li}"
            );
            match l["type"].as_str() {
                Some("tilelayer") => {
                    ensure!(
                        l["data"].is_array()
                            && l["chunks"].is_null()
                            && l["compression"].is_null()
                            && l["encoding"].is_null(),
                        "unsupported encoded Tiled data at layers/{li}/data"
                    );
                    ensure!(
                        number(l, "width")? == size[0] && number(l, "height")? == size[1],
                        "layer dimensions differ from grid"
                    );
                    let gids: Vec<u32> = serde_json::from_value(l["data"].clone())?;
                    ensure!(
                        gids.len() == count as usize,
                        "unexpected tile count at layers/{li}"
                    );
                    for (i, raw) in gids.iter().enumerate() {
                        let gid = raw & 0x0fff_ffff;
                        ensure!(
                            gid == 0
                                || sets
                                    .iter()
                                    .any(|s| gid >= s.first && gid < s.first + s.count),
                            "unknown GID {gid} at layers/{li}/data/{i}"
                        );
                    }
                    let opacity = l["opacity"].as_f64().unwrap_or(1.) as f32;
                    ensure!((0. ..=1.).contains(&opacity), "invalid layer opacity");
                    layers.push(Layer {
                        gids,
                        opacity,
                        visible: l["visible"].as_bool().unwrap_or(true),
                    });
                }
                Some("objectgroup") => {
                    for o in l["objects"].as_array().context("missing Tiled objects")? {
                        ensure!(
                            ["ellipse", "polygon", "polyline", "gid", "template", "text"]
                                .iter()
                                .all(|k| o[k].is_null())
                                && o["rotation"].as_f64().unwrap_or(0.) == 0.,
                            "unsupported Tiled object at layers/{li}"
                        );
                        let coord = |k: &str| o[k].as_f64().unwrap_or_default() as f32;
                        objects.push(ValueObject {
                            id: number(o, "id")?,
                            name: o["name"].as_str().unwrap_or_default().into(),
                            point: o["point"].as_bool().unwrap_or(false),
                            rect: [coord("x"), coord("y"), coord("width"), coord("height")],
                            layer: l["name"].as_str().unwrap_or("").into(),
                        });
                    }
                }
                _ => bail!("unsupported Tiled layer at layers/{li}/type"),
            }
        }
        Ok(Self {
            size,
            tile,
            sets,
            layers,
            objects,
        })
    }
    pub fn info(&self) -> Value {
        json!({"size":self.size,"tile_px":self.tile,"tilesets":self.sets.len(),"tile_layers":self.layers.len(),"chunk_size":CHUNK,"objects":self.objects})
    }

    pub fn chunks(&self) -> Vec<Chunk> {
        let [w, h] = self.size;
        let mut out = Vec::new();
        for layer in self.layers.iter().filter(|l| l.visible && l.opacity > 0.) {
            for y0 in (0..h).step_by(CHUNK as usize) {
                for x0 in (0..w).step_by(CHUNK as usize) {
                    let cw = (w - x0).min(CHUNK);
                    let ch = (h - y0).min(CHUNK);
                    let mut parts: BTreeMap<usize, Part> = BTreeMap::new();
                    for y in 0..ch {
                        for x in 0..cw {
                            let raw = layer.gids[((y0 + y) * w + x0 + x) as usize];
                            let gid = raw & 0x0fff_ffff;
                            if gid == 0 {
                                continue;
                            }
                            let si = self.sets.partition_point(|s| s.first <= gid) - 1;
                            let s = &self.sets[si];
                            let local = gid - s.first;
                            let sx = s.margin + (local % s.columns) * (self.tile[0] + s.spacing);
                            let sy = s.margin + (local / s.columns) * (self.tile[1] + s.spacing);
                            let part = parts.entry(si).or_insert_with(|| Part {
                                weather_masks: None,
                                vertices: Vec::new(),
                                indices: Vec::new(),
                                material: Material {
                                    texture: Some(s.image.clone()),
                                    nearest: true,
                                    unlit: true,
                                    double_sided: true,
                                    blend: true,
                                    ..Default::default()
                                },
                            });
                            let base = part.vertices.len() as u32;
                            for (dx, dy) in [(0, 0), (0, 1), (1, 1), (1, 0)] {
                                let (mut u, mut v) = (dx, dy);
                                if raw & 0x8000_0000 != 0 {
                                    u = 1 - u
                                }
                                if raw & 0x4000_0000 != 0 {
                                    v = 1 - v
                                }
                                if raw & 0x2000_0000 != 0 {
                                    std::mem::swap(&mut u, &mut v)
                                }
                                let uv = [
                                    (sx + u * self.tile[0]) as f32 / s.image.width as f32,
                                    (sy + v * self.tile[1]) as f32 / s.image.height as f32,
                                ];
                                part.vertices.push(Vertex {
                                    tangent: [1., 0., 0., 1.],
                                    uv1: [0.; 2],
                                    position: [
                                        (x + dx) as f32 / cw as f32,
                                        0.,
                                        (y + dy) as f32 / ch as f32,
                                    ],
                                    normal: [0., 1., 0.],
                                    uv,
                                    joints: [0; 4],
                                    weights: [1., 0., 0., 0.],
                                });
                            }
                            part.indices.extend([
                                base,
                                base + 1,
                                base + 2,
                                base,
                                base + 2,
                                base + 3,
                            ]);
                        }
                    }
                    if !parts.is_empty() {
                        out.push(Chunk {
                            rect: [x0, y0, cw, ch],
                            opacity: layer.opacity,
                            mesh: Arc::new(Mesh {
                                bounds: [[0.; 3], [cw as f32, 0., ch as f32]],
                                rig: None,
                                parts: parts.into_values().collect(),
                                ..Default::default()
                            }),
                        });
                    }
                }
            }
        }
        out
    }
}
