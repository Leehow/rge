//! Impostor tier of the world-scale forest (P-14, docs/08 §8.3n).
//!
//! The client streams tiles of tree instances (impostor quads of the same species meshes the near
//! tier draws) into a [`ForestLayer`] attached to the outdoor scene. Per view the renderer culls
//! whole tiles (frustum, and the tier's outer radius), then concatenates the visible tiles'
//! instances by mesh into one instance buffer, so a view costs one instanced draw per impostor
//! mesh however many tiles are visible. Instances carry tint alpha 2, which makes the impostor
//! shader dither them out over the layer's fade band where the terrain canopy fades in.
use super::*;
use glam::{Mat4, Vec3};

/// One impostor-tier tree: impostor mesh index into [`ForestLayer::meshes`], placement, tint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForestInstance {
    pub mesh: u32,
    pub model: Mat4,
    pub tint: [f32; 3],
}

/// A streamed tile of instances.
#[derive(Debug, Clone, PartialEq)]
pub struct ForestTile {
    pub key: [i32; 2],
    /// World AABB of the instances' crowns.
    pub bounds: [[f32; 3]; 2],
    pub instances: Vec<ForestInstance>,
}

/// The impostor tier attached to an [`OutdoorScene`]. Its tile set changes as the camera moves
/// (`set_tiles`, interior mutability), without rebuilding the scene.
pub struct ForestLayer {
    /// Impostor meshes (one per species variant).
    pub meshes: Vec<Arc<agf_core::mesh::Mesh>>,
    /// Dither-out band (m from the eye).
    pub fade_m: [f32; 2],
    pub cast_shadows: bool,
    tiles: Mutex<(u64, Vec<Arc<ForestTile>>)>,
}

impl std::fmt::Debug for ForestLayer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (generation, tiles) = &*self.tiles.lock().unwrap();
        f.debug_struct("ForestLayer")
            .field("meshes", &self.meshes.len())
            .field("fade_m", &self.fade_m)
            .field("generation", generation)
            .field("tiles", &tiles.len())
            .finish()
    }
}

impl PartialEq for ForestLayer {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl ForestLayer {
    pub fn new(meshes: Vec<Arc<agf_core::mesh::Mesh>>, fade_m: [f32; 2], cast_shadows: bool) -> Self {
        Self {
            meshes,
            fade_m,
            cast_shadows,
            tiles: Mutex::new((0, Vec::new())),
        }
    }

    /// Replace the tile set (tiles kept by `Arc` identity are not re-uploaded).
    pub fn set_tiles(&self, tiles: Vec<Arc<ForestTile>>) {
        let mut t = self.tiles.lock().unwrap();
        t.0 += 1;
        t.1 = tiles;
    }

    pub fn snapshot(&self) -> (u64, Vec<Arc<ForestTile>>) {
        let t = self.tiles.lock().unwrap();
        (t.0, t.1.clone())
    }

    pub fn instance_count(&self) -> usize {
        self.tiles.lock().unwrap().1.iter().map(|t| t.instances.len()).sum()
    }
}

/// Counters for the most recent frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ForestStats {
    pub tiles: u32,
    pub tiles_visible: u32,
    pub instances: u32,
    pub instances_drawn: u32,
    pub draws: u32,
    pub shadow_instances: u32,
}

struct GpuTile {
    src: Arc<ForestTile>,
    lo: Vec3,
    hi: Vec3,
    /// Per mesh: objects and tints.
    runs: Vec<(u32, Vec<abi::ObjectGpu>, Vec<[f32; 4]>)>,
}

/// Concatenated instances for one view.
struct Batch {
    objects: Option<w::Buffer>,
    tints: Option<w::Buffer>,
    capacity: usize,
    draws: Vec<(u32, std::ops::Range<u32>)>,
    /// Visible tile indices and the generation they were built for.
    key: (u64, Vec<u32>),
}

impl Batch {
    fn new() -> Self {
        Self {
            objects: None,
            tints: None,
            capacity: 0,
            draws: Vec::new(),
            key: (u64::MAX, Vec::new()),
        }
    }

    fn build(&mut self, d: &w::Device, q: &w::Queue, tiles: &[GpuTile], visible: Vec<u32>, generation: u64, meshes: usize) {
        if self.key.0 == generation && self.key.1 == visible {
            return;
        }
        let mut objects: Vec<abi::ObjectGpu> = Vec::new();
        let mut tints: Vec<[f32; 4]> = Vec::new();
        self.draws.clear();
        for m in 0..meshes as u32 {
            let start = objects.len() as u32;
            for &t in &visible {
                for (mesh, o, c) in &tiles[t as usize].runs {
                    if *mesh == m {
                        objects.extend_from_slice(o);
                        tints.extend_from_slice(c);
                    }
                }
            }
            let end = objects.len() as u32;
            if end > start {
                self.draws.push((m, start..end));
            }
        }
        if !objects.is_empty() {
            if objects.len() > self.capacity {
                let cap = objects.len().next_power_of_two();
                let make = |label, size| {
                    d.create_buffer(&w::BufferDescriptor {
                        label: Some(label),
                        size,
                        usage: w::BufferUsages::VERTEX | w::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    })
                };
                self.objects = Some(make("forest objects", (cap * size_of::<abi::ObjectGpu>()) as u64));
                self.tints = Some(make("forest tints", (cap * 16) as u64));
                self.capacity = cap;
            }
            q.write_buffer(self.objects.as_ref().unwrap(), 0, bytemuck::cast_slice(&objects));
            q.write_buffer(self.tints.as_ref().unwrap(), 0, bytemuck::cast_slice(&tints));
        }
        self.key = (generation, visible);
    }

    fn instances(&self) -> u32 {
        self.draws.iter().map(|(_, r)| r.end - r.start).sum()
    }
}

pub(crate) struct ForestGpu {
    layer: Option<Arc<ForestLayer>>,
    generation: u64,
    tiles: Vec<GpuTile>,
    main: Batch,
    shadows: Vec<Batch>,
    pub(crate) stats: ForestStats,
    /// Offline ablation: skip the tier entirely.
    pub(crate) skip: bool,
}

impl ForestGpu {
    pub fn new() -> Self {
        Self {
            layer: None,
            generation: u64::MAX,
            tiles: Vec::new(),
            main: Batch::new(),
            shadows: (0..lighting::CASCADES).map(|_| Batch::new()).collect(),
            stats: ForestStats::default(),
            skip: false,
        }
    }

    pub fn layer(&self) -> Option<&Arc<ForestLayer>> {
        self.layer.as_ref()
    }

    /// Reset cached visible-tile batch keys and stats for a brand-new resident request while
    /// keeping strong-`Arc`-keyed tile prep and GPU buffers warm.
    pub fn reset_for_new_request(&mut self) {
        self.main.key = (u64::MAX, Vec::new());
        for s in &mut self.shadows {
            s.key = (u64::MAX, Vec::new());
        }
        self.stats = ForestStats::default();
    }

    /// Track the scene's layer and its current tile set (CPU instance data only).
    pub fn sync(&mut self, layer: Option<&Arc<ForestLayer>>) {
        let same = match (layer, &self.layer) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.layer = layer.cloned();
            self.tiles.clear();
            self.generation = u64::MAX;
            self.main = Batch::new();
            self.shadows = (0..lighting::CASCADES).map(|_| Batch::new()).collect();
        }
        let Some(l) = &self.layer else {
            self.stats = ForestStats::default();
            return;
        };
        let (generation, tiles) = l.snapshot();
        if generation == self.generation {
            return;
        }
        let mut old: Vec<GpuTile> = std::mem::take(&mut self.tiles);
        let meshes = &l.meshes;
        self.tiles = tiles
            .into_iter()
            .map(|t| {
                if let Some(i) = old.iter().position(|g| Arc::ptr_eq(&g.src, &t)) {
                    return old.swap_remove(i);
                }
                let mut runs: Vec<(u32, Vec<abi::ObjectGpu>, Vec<[f32; 4]>)> = Vec::new();
                for inst in &t.instances {
                    let Some(mesh) = meshes.get(inst.mesh as usize) else { continue };
                    let [min, max] = mesh.bounds;
                    let shape = Shape {
                        placement: agf_core::Placement {
                            mesh: Some(Arc::clone(mesh)),
                            model: inst.model,
                            ..Default::default()
                        },
                        min,
                        max,
                        color: [inst.tint[0], inst.tint[1], inst.tint[2], 2.0],
                        object: None,
                        cell: None,
                    };
                    let run = match runs.iter_mut().find(|r| r.0 == inst.mesh) {
                        Some(r) => r,
                        None => {
                            runs.push((inst.mesh, Vec::new(), Vec::new()));
                            runs.last_mut().unwrap()
                        }
                    };
                    run.1.push(abi::ObjectGpu::from_shape(&shape));
                    run.2.push(shape.color);
                }
                GpuTile {
                    lo: Vec3::from(t.bounds[0]),
                    hi: Vec3::from(t.bounds[1]),
                    src: t,
                    runs,
                }
            })
            .collect();
        self.generation = generation;
        self.stats.tiles = self.tiles.len() as u32;
        self.stats.instances = self.tiles.iter().map(|t| t.src.instances.len() as u32).sum();
    }

    fn visible(&self, clip: Mat4, eye: Option<Vec3>, reach: f32) -> Vec<u32> {
        let planes = terrain_chunks::frustum_planes(clip);
        self.tiles
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                eye.is_none_or(|e| e.clamp(t.lo, t.hi).distance(e) < reach)
                    && terrain_chunks::box_in_frustum(&planes, t.lo, t.hi)
            })
            .map(|(i, _)| i as u32)
            .collect()
    }

    pub fn prepare_main(&mut self, d: &w::Device, q: &w::Queue, clip: Mat4, eye: Vec3) {
        let Some(l) = &self.layer else { return };
        let (n, reach) = (l.meshes.len(), l.fade_m[1]);
        let vis = self.visible(clip, Some(eye), reach);
        self.stats.tiles_visible = vis.len() as u32;
        self.main.build(d, q, &self.tiles, vis, self.generation, n);
        self.stats.instances_drawn = self.main.instances();
        self.stats.draws = self.main.draws.len() as u32;
    }

    pub fn prepare_shadows(&mut self, d: &w::Device, q: &w::Queue, clips: &[Mat4], active: usize) {
        let Some(l) = &self.layer else { return };
        let n = l.meshes.len();
        let cast = l.cast_shadows;
        let mut total = 0;
        for c in 0..lighting::CASCADES {
            let vis = if cast && c < active { self.visible(clips[c], None, f32::INFINITY) } else { Vec::new() };
            let (tiles, generation) = (&self.tiles, self.generation);
            self.shadows[c].build(d, q, tiles, vis, generation, n);
            total += self.shadows[c].instances();
        }
        self.stats.shadow_instances = total;
    }

    fn batch_draws<'a>(&'a self, batch: &'a Batch) -> Option<(&'a ForestLayer, &'a w::Buffer, &'a w::Buffer)> {
        if self.skip || batch.draws.is_empty() {
            return None;
        }
        Some((self.layer.as_deref()?, batch.objects.as_ref()?, batch.tints.as_ref()?))
    }

    pub fn draw(&self, pass: &mut w::RenderPass<'_>, models: &models::Models, multibounce: bool, foliage_lighting: bool) -> Result<()> {
        let Some((l, objects, tints)) = self.batch_draws(&self.main) else { return Ok(()) };
        pass.set_vertex_buffer(0, objects.slice(..));
        pass.set_vertex_buffer(1, tints.slice(..));
        for (m, range) in &self.main.draws {
            models.draw(pass, &l.meshes[*m as usize], None, range.clone(), Mode::Diorama, false, multibounce, foliage_lighting)?;
        }
        Ok(())
    }

    pub fn draw_prepass(&self, pass: &mut w::RenderPass<'_>, models: &models::Models) -> Result<()> {
        let Some((l, objects, tints)) = self.batch_draws(&self.main) else { return Ok(()) };
        pass.set_vertex_buffer(0, objects.slice(..));
        pass.set_vertex_buffer(1, tints.slice(..));
        for (m, range) in &self.main.draws {
            models.draw_prepass(pass, &l.meshes[*m as usize], None, range.clone())?;
        }
        Ok(())
    }

    pub fn cast(&self, pass: &mut w::RenderPass<'_>, models: &models::Models, cascade: usize) -> Result<()> {
        let b = &self.shadows[cascade];
        let Some((l, objects, tints)) = self.batch_draws(b) else { return Ok(()) };
        pass.set_vertex_buffer(0, objects.slice(..));
        pass.set_vertex_buffer(1, tints.slice(..));
        for (m, range) in &b.draws {
            models.cast(pass, &l.meshes[*m as usize], None, range.clone(), cascade)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shader_hot::{ShaderUnit, cold_source};

    /// The shaders the forest tiers touch parse and validate (CPU, no GPU needed).
    #[test]
    fn forest_shaders_validate() {
        for unit in [ShaderUnit::Impostor, ShaderUnit::Outdoor] {
            cold_source(unit)
                .validate()
                .unwrap_or_else(|e| panic!("{e}"));
        }
    }

    #[test]
    fn layer_generations_and_counts() {
        let l = ForestLayer::new(Vec::new(), [10.0, 20.0], true);
        assert_eq!(l.snapshot().0, 0);
        let t = Arc::new(ForestTile {
            key: [0, 0],
            bounds: [[0.0; 3], [1.0; 3]],
            instances: vec![ForestInstance { mesh: 0, model: Mat4::IDENTITY, tint: [1.0; 3] }; 3],
        });
        l.set_tiles(vec![Arc::clone(&t), t]);
        assert_eq!((l.snapshot().0, l.instance_count()), (1, 6));
    }
}
