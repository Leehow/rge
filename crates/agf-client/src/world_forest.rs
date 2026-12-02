//! World-scale forest for the client (P-14, docs/08 §8.3n, ADR-036).
//!
//! From a world's `forest` section this builds, once per world:
//! - the forest masks over the near field and the far ring ([`agf_assets::forest`]),
//! - the species LOD chains (the same species resolution as scatter and patch trees, so packs and
//!   growth-rule presets apply alike),
//! - per-biome canopy tiles baked top-down from those species ([`agf_assets::forest_canopy`]),
//!   handed to the terrain as [`TerrainCanopy`] (the far tier),
//! - an impostor-tier [`ForestLayer`] for the renderer.
//!
//! Per camera, [`ForestWorld::update`] streams tiles: tiles nearer than `tiers.near_m` become
//! per-camera shapes with the full mesh LOD chain (like scatter trees), tiles out to
//! `tiers.impostor_m` go to the impostor layer, and the terrain canopy covers everything beyond.
//! A tile's trees depend only on its key (cached), so moving the camera never reshuffles trees.
use crate::world_scatter::{ScatterGroup, ScatterItem, ScatterLayer};
use agf_assets::{
    forest::{self, BiomePicks, ClearRect, ForestDesc, ForestField, ForestMask, ForestTree, Placement, SpeciesPick},
    forest_canopy::{self, CanopyBiome, ColorStats, CrownStamp},
    world::WorldDesc,
};
use agf_core::{Shape, mesh::Mesh};
use agf_geom::{Heightfield, Polyline};
use agf_render::{ForestInstance, ForestLayer, ForestTile, TerrainCanopy};
use anyhow::{Context, Result};
use glam::{Mat4, Quat, Vec3};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

/// Most tiles kept in the per-world tree cache before it is cleared.
const TILE_CACHE_MAX: usize = 6000;
/// Trees sink a little so the root flare meets sloped ground (as scatter trees do).
const ROOT_SINK: f32 = 0.25;

struct Stream {
    eye: Option<Vec3>,
    trees: HashMap<[i32; 2], Arc<Vec<ForestTree>>>,
    tiles: HashMap<[i32; 2], Arc<ForestTile>>,
    near_keys: Vec<[i32; 2]>,
    far_keys: Vec<[i32; 2]>,
    near_layer: Arc<ScatterLayer>,
}

pub struct ForestWorld {
    pub desc: ForestDesc,
    seed: u64,
    water_level: f32,
    roads: Vec<Polyline>,
    patch_rects: Vec<[f32; 4]>,
    clear: Vec<ClearRect>,
    near: Arc<Heightfield>,
    far: Option<Arc<Heightfield>>,
    pub near_mask: Arc<ForestMask>,
    pub far_mask: Option<Arc<ForestMask>>,
    picks: Vec<BiomePicks>,
    /// One per species variant: the full LOD chain (last = impostor).
    groups: Vec<ScatterGroup>,
    pub layer: Arc<ForestLayer>,
    pub canopy: TerrainCanopy,
    /// Lowest / highest crown top over all groups (m above the tree base, at scale 1).
    crown_top: f32,
    stream: Mutex<Stream>,
    pub report: Value,
    /// When false, no trees are drawn by either tree tier (coverage gate baseline).
    trees_visible: AtomicBool,
    /// When true (massing mode), all tree instances use neutral white tint `[1, 1, 1]`.
    flat_tint: bool,
}

/// Inputs from the world builder.
pub struct ForestInputs<'a> {
    pub world: &'a WorldDesc,
    pub assets: &'a crate::world_assets::WorldAssets,
    pub near: Arc<Heightfield>,
    pub far: Option<Arc<Heightfield>>,
    pub patch_rects: Vec<[f32; 4]>,
    /// Placed buildings and other footprints kept clear (with their own margins).
    pub clear: Vec<ClearRect>,
    /// Untextured massing override `(linear_grey, roughness)`.
    pub massing: Option<(f32, f32)>,
}

fn field<'a>(desc: &'a ForestDesc, seed: u64, water: f32, roads: &'a [Polyline], rects: &[[f32; 4]], clear: &[ClearRect]) -> ForestField<'a> {
    let mut f = ForestField::new(desc, seed, water, roads, rects);
    f.clear.extend_from_slice(clear);
    f
}

impl ForestWorld {
    /// Read-only view of all forest species LOD groups (used by asset budget lint).
    pub fn groups(&self) -> &[ScatterGroup] {
        &self.groups
    }

    pub fn build(desc: &ForestDesc, inp: ForestInputs<'_>) -> Result<Self> {
        let start = Instant::now();
        let w = inp.world;
        let seed = w.terrain.seed;
        let water_level = w.terrain.water_level_m as f32;
        let roads: Vec<Polyline> = w
            .roads
            .iter()
            .map(|r| Polyline { points: r.points.iter().map(|p| [p[0] as f32, p[1] as f32]).collect(), half_width: r.width_m as f32 * 0.5 })
            .collect();
        let f = field(desc, seed, water_level, &roads, &inp.patch_rects, &inp.clear);
        let near = &inp.near;
        let half = near.size_m * 0.5;
        let near_mask = Arc::new(f.bake([-half, -half], near.size_m, near.resolution, &near.heights));
        let far_mask = inp.far.as_ref().map(|r| {
            let h = r.size_m * 0.5;
            Arc::new(f.bake([-h, -h], r.size_m, r.resolution, &r.heights))
        });
        let mask_ms = start.elapsed().as_secs_f64() * 1000.0;

        // Species: every biome's species (and edge species) as LOD chains, deduplicated.
        let t = Instant::now();
        let lod = w.trees.as_ref().map(|t| crate::tree_species::TreeLod::from_desc(&t.lod)).unwrap_or_default();
        let variants = w.trees.as_ref().map_or(3, |t| t.variants);
        // Near tiles keep the mesh LOD chain; the impostor (last LOD) is never culled inside them.
        let mut switch = lod.switch_m();
        if let Some(last) = switch.last_mut() {
            *last = f32::MAX;
        }
        let mut groups: Vec<ScatterGroup> = Vec::new();
        let mut by_species: BTreeMap<String, (Vec<u32>, Arc<crate::tree_species::Species>)> = BTreeMap::new();
        let mut resolve = |id: &str| -> Result<Vec<u32>> {
            if let Some((g, _)) = by_species.get(id) {
                return Ok(g.clone());
            }
            let sp = inp.assets.tree_species(&format!("forest species `{id}`"), w.trees.as_ref(), id, variants, &lod)?;
            let base = groups.len() as u32;
            let gs = sp.groups_with(switch.clone());
            let idx: Vec<u32> = (0..gs.len() as u32).map(|i| base + i).collect();
            groups.extend(gs);
            by_species.insert(id.to_owned(), (idx.clone(), sp));
            Ok(idx)
        };
        let mut picks = Vec::new();
        for b in &desc.biomes {
            let mut table = |m: &BTreeMap<String, f64>| -> Result<Vec<SpeciesPick>> {
                m.iter().map(|(id, wgt)| Ok(SpeciesPick { groups: resolve(id)?, weight: *wgt as f32 })).collect()
            };
            picks.push(BiomePicks {
                spacing_m: b.spacing_m as f32,
                scale: b.scale.map(|v| v as f32),
                edge_below: b.edge_below as f32,
                trees: table(&b.species)?,
                edge: table(&b.edge_species)?,
            });
        }
        let species_ms = t.elapsed().as_secs_f64() * 1000.0;
        ensure_impostors(&groups)?;

        // Canopy tiles: top-down views of each variant's LOD0, stamped with the biome's mix.
        let t = Instant::now();
        let c = &desc.canopy;
        let texel = c.texel_m as f32;
        let mut views: HashMap<u32, agf_wb_impostor::TopView> = HashMap::new();
        for g in groups.iter().enumerate() {
            let lod0 = &g.1.lods[0];
            let ext = lod0.bounds[1][0] - lod0.bounds[0][0];
            let px = ((ext * 1.5 / texel).ceil() as u32).clamp(32, 256);
            views.insert(g.0 as u32, agf_wb_impostor::top_view(lod0, px));
        }
        let biomes: Vec<CanopyBiome> = desc
            .biomes
            .iter()
            .zip(&picks)
            .map(|(b, p)| CanopyBiome {
                stamps: p
                    .trees
                    .iter()
                    .flat_map(|s| s.groups.iter().map(move |g| (*g, s.weight / s.groups.len().max(1) as f32)))
                    .map(|(g, wgt)| CrownStamp { view: &views[&g], weight: wgt })
                    .collect(),
                spacing_m: b.spacing_m as f32,
                scale: b.scale.map(|v| v as f32),
            })
            .collect();
        let tiles = forest_canopy::bake(&biomes, c.tile_m as f32, texel, seed ^ 0xCA90_9E);
        let canopy_ms = t.elapsed().as_secs_f64() * 1000.0;
        let crown_top = groups.iter().map(|g| g.lods[0].bounds[1][1]).fold(0.0f32, f32::max);
        let mean_scale = desc.biomes.iter().map(|b| (b.scale[0] + b.scale[1]) as f32 * 0.5).fold(0.0f32, f32::max);
        let shell = c.height_m.map_or(crown_top * mean_scale * 0.8, |h| h as f32);
        let tiers = &desc.tiers;
        let fade = [(tiers.impostor_m - tiers.fade_m) as f32, tiers.impostor_m as f32];
        let mut canopy_albedo: Vec<Arc<agf_core::mesh::Image>> = tiles.albedo.iter().cloned().map(Arc::new).collect();
        if let Some((grey, roughness)) = inp.massing {
            let mut memo: HashMap<usize, Arc<Mesh>> = HashMap::new();
            for g in &mut groups {
                for m in &mut g.lods {
                    let key = Arc::as_ptr(m) as usize;
                    let flat = memo
                        .entry(key)
                        .or_insert_with(|| Arc::new(crate::world_builder::flatten_mesh_flat_grey(m, grey, roughness)));
                    *m = Arc::clone(flat);
                }
            }
            for img in &mut canopy_albedo {
                *img = Arc::new(crate::world_builder::flatten_image_flat_grey(img, grey));
            }
        }
        let canopy = TerrainCanopy {
            near_mask: Arc::new(near_mask.texels.clone()),
            far_mask: far_mask.as_ref().map(|m| Arc::new(m.texels.clone())),
            albedo: canopy_albedo,
            normal_height: tiles.normal_height.iter().cloned().map(Arc::new).collect(),
            tile_m: tiles.tile_m,
            height_scale_m: tiles.height_scale_m,
            shell_m: shell,
            fade_m: fade,
            parallax: c.parallax as f32,
            floor_layer: true,
        };
        let meshes: Vec<Arc<Mesh>> = groups.iter().map(|g| Arc::clone(g.lods.last().unwrap())).collect();
        let layer = Arc::new(ForestLayer::new(meshes, fade, tiers.impostor_shadows));

        // Colour statistics: canopy tiles vs the impostor atlases (side views) of the same trees.
        let impostor_stats: Vec<ColorStats> = groups
            .iter()
            .filter_map(|g| g.lods.last()?.parts.first()?.material.texture.as_ref().map(|i| forest_canopy::color_stats(&i.rgba)))
            .collect();
        // Mean density in rings around the world centre (where the forest actually is).
        let rings: Vec<Value> = [(0.0, 300.0), (300.0, 1000.0), (1000.0, 3000.0), (3000.0, 10000.0)]
            .iter()
            .map(|&(r0, r1): &(f32, f32)| {
                let (mut sum, mut n) = (0.0f64, 0u32);
                for k in 0..4096u32 {
                    let a = k as f32 * 2.399_963;
                    let r = (r0 * r0 + (r1 * r1 - r0 * r0) * ((k as f32 + 0.5) / 4096.0)).sqrt();
                    let (x, z) = (r * a.cos(), r * a.sin());
                    if let Some(m) = near_mask.sample(x, z).or_else(|| far_mask.as_ref().and_then(|f| f.sample(x, z))) {
                        sum += m[0] as f64;
                        n += 1;
                    }
                }
                json!({"ring_m": [r0, r1], "mean_density": if n > 0 { sum / n as f64 } else { 0.0 }})
            })
            .collect();
        let report = json!({
            "density_rings": rings,
            "mask": {"near_resolution": near_mask.resolution, "near_mean_density": near_mask.mean_density(),
                     "far_resolution": far_mask.as_ref().map(|m| m.resolution), "far_mean_density": far_mask.as_ref().map(|m| m.mean_density()),
                     "bake_ms": (mask_ms * 10.0).round() / 10.0},
            "species": by_species.iter().map(|(id, (g, sp))| json!({"id": id, "groups": g, "source": sp.id})).collect::<Vec<_>>(),
            "species_ms": (species_ms * 10.0).round() / 10.0,
            "canopy": {"tile_m": tiles.tile_m, "px": tiles.px, "height_scale_m": tiles.height_scale_m, "shell_m": shell, "fade_m": fade,
                       "stats": tiles.stats, "bake_ms": (canopy_ms * 10.0).round() / 10.0},
            "impostor_atlas_stats": impostor_stats,
            "tiers": {"tile_m": tiers.tile_m, "near_m": tiers.near_m, "impostor_m": tiers.impostor_m, "fade_m": tiers.fade_m},
        });
        Ok(Self {
            desc: desc.clone(),
            seed,
            water_level,
            roads,
            patch_rects: inp.patch_rects,
            clear: inp.clear,
            near: Arc::clone(near),
            far: inp.far,
            near_mask,
            far_mask,
            picks,
            groups,
            layer,
            canopy,
            crown_top,
            stream: Mutex::new(Stream {
                eye: None,
                trees: HashMap::new(),
                tiles: HashMap::new(),
                near_keys: Vec::new(),
                far_keys: Vec::new(),
                near_layer: Arc::new(ScatterLayer::default()),
            }),
            report,
            trees_visible: AtomicBool::new(true),
            flat_tint: inp.massing.is_some(),
        })
    }

    fn ground(&self, x: f32, z: f32) -> f32 {
        let h = self.near.size_m * 0.5;
        if x.abs() <= h && z.abs() <= h {
            return self.near.height_at(x, z);
        }
        self.far.as_ref().map_or_else(|| self.near.height_at(x, z), |r| r.height_at(x, z))
    }

    fn mask(&self, x: f32, z: f32) -> Option<[f32; 4]> {
        self.near_mask.sample(x, z).or_else(|| self.far_mask.as_ref()?.sample(x, z))
    }

    /// Trees of tile `key` (pure function of the world and the key).
    pub fn tile_trees(&self, key: [i32; 2]) -> Vec<ForestTree> {
        let f = field(&self.desc, self.seed, self.water_level, &self.roads, &self.patch_rects, &self.clear);
        let mask = |x: f32, z: f32| self.mask(x, z);
        let ground = |x: f32, z: f32| self.ground(x, z);
        Placement { field: &f, picks: &self.picks, mask: &mask, ground: &ground }.tile_trees(key)
    }

    fn model(t: &ForestTree) -> Mat4 {
        let s = t.scale;
        Mat4::from_translation(Vec3::new(t.pos[0], t.pos[1] - ROOT_SINK * s, t.pos[2])) * Mat4::from_quat(Quat::from_rotation_y(t.yaw)) * Mat4::from_scale(Vec3::splat(s))
    }

    fn tint(t: &ForestTree) -> [f32; 3] {
        forest::tree_tint(t.jitter, t.tone)
    }

    /// Camera distance to a tile (its ground box topped by the tallest crown).
    fn tile_distance(&self, key: [i32; 2], eye: Vec3) -> f32 {
        let tm = self.desc.tiers.tile_m as f32;
        let (x0, z0) = (key[0] as f32 * tm, key[1] as f32 * tm);
        let c = [x0 + tm * 0.5, z0 + tm * 0.5];
        let g = self.ground(c[0], c[1]);
        let lo = Vec3::new(x0, g - 20.0, z0);
        let hi = Vec3::new(x0 + tm, g + 20.0 + self.crown_top * 1.2, z0 + tm);
        eye.clamp(lo, hi).distance(eye)
    }

    fn cached_trees(&self, s: &mut Stream, key: [i32; 2]) -> Arc<Vec<ForestTree>> {
        if s.trees.len() > TILE_CACHE_MAX {
            s.trees.clear();
            s.tiles.clear();
        }
        Arc::clone(s.trees.entry(key).or_insert_with(|| Arc::new(self.tile_trees(key))))
    }

    /// Stream tiles for a camera at `eye`; returns the near tier as a scatter layer.
    pub fn update(&self, eye: Vec3) -> Arc<ScatterLayer> {
        let mut s = self.stream.lock().unwrap();
        if s.eye.is_some_and(|e| e.distance(eye) < 2.0) {
            return Arc::clone(&s.near_layer);
        }
        s.eye = Some(eye);
        let tiers = &self.desc.tiers;
        let tm = tiers.tile_m as f32;
        let reach = tiers.impostor_m as f32 + tm;
        let k0 = forest::tile_of(tm, eye.x - reach, eye.z - reach);
        let k1 = forest::tile_of(tm, eye.x + reach, eye.z + reach);
        let mut near_keys = Vec::new();
        let mut far_keys = Vec::new();
        for kz in k0[1]..=k1[1] {
            for kx in k0[0]..=k1[0] {
                let key = [kx, kz];
                // Tiles outside both masks (beyond the far ring) never hold trees.
                let (cx, cz) = ((kx as f32 + 0.5) * tm, (kz as f32 + 0.5) * tm);
                if self.mask(cx, cz).is_none() {
                    continue;
                }
                let d = self.tile_distance(key, eye);
                if d < tiers.near_m as f32 {
                    near_keys.push(key);
                } else if d < tiers.impostor_m as f32 {
                    far_keys.push(key);
                }
            }
        }
        if !self.trees_visible.load(Ordering::Relaxed) {
            near_keys.clear();
            far_keys.clear();
        }
        if near_keys != s.near_keys {
            let mut layer = ScatterLayer { groups: self.groups.clone(), items: Vec::new() };
            for key in &near_keys {
                let trees = self.cached_trees(&mut s, *key);
                for t in trees.iter() {
                    let [r, g, b] = if self.flat_tint { [1.0; 3] } else { Self::tint(t) };
                    layer.items.push(ScatterItem { group: t.group as usize, model: Self::model(t), pos: Vec3::from(t.pos), tint: [r, g, b, 1.0] });
                }
            }
            s.near_layer = Arc::new(layer);
            s.near_keys = near_keys;
        }
        if far_keys != s.far_keys {
            let mut tiles = Vec::with_capacity(far_keys.len());
            for key in &far_keys {
                if let Some(t) = s.tiles.get(key) {
                    tiles.push(Arc::clone(t));
                    continue;
                }
                let trees = self.cached_trees(&mut s, *key);
                let tile = Arc::new(self.render_tile(*key, &trees));
                s.tiles.insert(*key, Arc::clone(&tile));
                tiles.push(tile);
            }
            self.layer.set_tiles(tiles.into_iter().filter(|t| !t.instances.is_empty()).collect());
            s.far_keys = far_keys;
        }
        Arc::clone(&s.near_layer)
    }

    fn render_tile(&self, key: [i32; 2], trees: &[ForestTree]) -> ForestTile {
        let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
        let mut instances: Vec<ForestInstance> = trees
            .iter()
            .map(|t| {
                let b = self.groups[t.group as usize].lods[0].bounds;
                let r = (b[1][0] - b[0][0]).max(b[1][2] - b[0][2]) * 0.5 * t.scale;
                let p = Vec3::from(t.pos);
                lo = lo.min(p - Vec3::new(r, ROOT_SINK + 1.0, r));
                hi = hi.max(p + Vec3::new(r, b[1][1] * t.scale + 1.0, r));
                ForestInstance { mesh: t.group, model: Self::model(t), tint: if self.flat_tint { [1.0; 3] } else { Self::tint(t) } }
            })
            .collect();
        instances.sort_by_key(|i| i.mesh);
        if instances.is_empty() {
            lo = Vec3::ZERO;
            hi = Vec3::ZERO;
        }
        ForestTile { key, bounds: [lo.to_array(), hi.to_array()], instances }
    }

    /// Rule components at a point (tuning aid; water distance ignored).
    pub fn debug_point(&self, x: f32, z: f32) -> Value {
        let f = field(&self.desc, self.seed, self.water_level, &self.roads, &self.patch_rects, &self.clear);
        let h = self.ground(x, z);
        json!({"x": x, "z": z, "h": h, "coverage": f.coverage(x, z), "exclusion_dry": f.exclusion(x, z, f32::INFINITY),
               "biomes": f.biome_weights(x, z, h, 0.0, 0.0), "mask": self.mask(x, z)})
    }

    /// Per-tier counts for the current camera (reports).
    pub fn counts(&self) -> Value {
        let s = self.stream.lock().unwrap();
        let near: usize = s.near_keys.iter().filter_map(|k| s.trees.get(k)).map(|t| t.len()).sum();
        json!({"near_tiles": s.near_keys.len(), "near_trees": near, "impostor_tiles": s.far_keys.len(), "impostor_trees": self.layer.instance_count()})
    }

    /// Hide or show both tree tiers (coverage gate baseline: terrain and canopy only).
    pub fn set_trees_visible(&self, on: bool) {
        self.trees_visible.store(on, Ordering::Relaxed);
        self.stream.lock().unwrap().eye = None;
    }
}

fn ensure_impostors(groups: &[ScatterGroup]) -> Result<()> {
    for (i, g) in groups.iter().enumerate() {
        let last = g.lods.last().context("forest species without LODs")?;
        anyhow::ensure!(
            last.parts.first().is_some_and(|p| p.material.impostor > 0),
            "forest species group {i}: the last LOD is not an impostor"
        );
    }
    Ok(())
}

/// Shapes of the near tier for `eye` (mesh LOD per distance).
pub fn near_shapes(layer: &ScatterLayer, eye: Vec3) -> Vec<Shape> {
    layer.shapes(Some(eye))
}
