//! Quadric-error simplification (meshoptimizer) for opaque surfaces and border-locked
//! simplification + area-compensated card culling for cut-out parts.
use glam::Vec3;
use meshopt::{SimplifyOptions, VertexDataAdapter};

/// An output primitive in metres.
#[derive(Clone, Debug, Default)]
pub struct Geo {
    pub pos: Vec<Vec3>,
    pub nrm: Vec<Vec3>,
    pub uv: Vec<[f32; 2]>,
    pub uv1: Vec<[f32; 2]>,
    pub idx: Vec<u32>,
}

impl Geo {
    pub fn tris(&self) -> usize {
        self.idx.len() / 3
    }

    /// Keep only the vertices `idx` references (order of first use).
    pub fn compact(mut self) -> Geo {
        let mut map = vec![u32::MAX; self.pos.len()];
        let mut out = Geo::default();
        for i in self.idx.iter_mut() {
            let v = *i as usize;
            if map[v] == u32::MAX {
                map[v] = out.pos.len() as u32;
                out.pos.push(self.pos[v]);
                out.nrm.push(self.nrm[v]);
                out.uv.push(self.uv[v]);
                if !self.uv1.is_empty() {
                    out.uv1.push(self.uv1[v]);
                }
            }
            *i = map[v];
        }
        out.idx = self.idx;
        out
    }
}

fn positions_bytes(g: &Geo) -> Vec<u8> {
    let mut b = Vec::with_capacity(g.pos.len() * 12);
    for p in &g.pos {
        for c in p.to_array() {
            b.extend_from_slice(&c.to_le_bytes());
        }
    }
    b
}

/// Simplify `g` to about `target` triangles with quadric error metrics weighted by normals and
/// UVs. `lock_border` keeps open borders (card outlines). Falls back to sloppy simplification
/// when the topology-preserving pass stalls far above the target (very fragmented input).
pub fn simplify(g: &Geo, target: usize, lock_border: bool) -> Geo {
    simplify_to(g, target, lock_border, false)
}

/// [`simplify`]; `strict` falls back to sloppy simplification whenever the result is above the
/// target (props/ground cover must meet their per-LOD budget).
pub fn simplify_to(g: &Geo, target: usize, lock_border: bool, strict: bool) -> Geo {
    if g.tris() <= target {
        return g.clone().compact();
    }
    let bytes = positions_bytes(g);
    let adapter = VertexDataAdapter::new(&bytes, 12, 0).expect("vertex adapter");
    let mut attrs = Vec::with_capacity(g.pos.len() * 5);
    for i in 0..g.pos.len() {
        attrs.extend_from_slice(&g.nrm[i].to_array());
        attrs.extend_from_slice(&g.uv[i]);
    }
    let weights = [0.4, 0.4, 0.4, 0.8, 0.8];
    let locks = vec![false; g.pos.len()];
    let mut opts = SimplifyOptions::None;
    if lock_border {
        opts |= SimplifyOptions::LockBorder;
    }
    let idx = meshopt::simplify_with_attributes_and_locks(&g.idx, &adapter, &attrs, &weights, 5 * 4, &locks, target * 3, 0.25, opts, None);
    let over = if strict { idx.len() / 3 > target } else { idx.len() / 3 > target * 3 / 2 };
    let idx = if over && !lock_border {
        meshopt::simplify_sloppy(&g.idx, &adapter, target * 3, 0.5, None)
    } else {
        idx
    };
    Geo { idx, ..g.clone() }.compact()
}

/// Connected components of the triangles (union-find over shared vertex indices).
pub fn components(g: &Geo) -> Vec<Vec<usize>> {
    let n = g.pos.len();
    let mut parent: Vec<u32> = (0..n as u32).collect();
    fn find(p: &mut [u32], mut x: u32) -> u32 {
        while p[x as usize] != x {
            p[x as usize] = p[p[x as usize] as usize];
            x = p[x as usize];
        }
        x
    }
    for t in g.idx.chunks(3) {
        let a = find(&mut parent, t[0]);
        for &v in &t[1..] {
            let b = find(&mut parent, v);
            if a != b {
                parent[b as usize] = a;
            }
        }
    }
    let mut by_root: std::collections::BTreeMap<u32, Vec<usize>> = Default::default();
    for (ti, t) in g.idx.chunks(3).enumerate() {
        by_root.entry(find(&mut parent, t[0])).or_default().push(ti);
    }
    by_root.into_values().collect()
}

pub fn hash01(a: u64) -> f32 {
    let mut x = a.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x ^= x >> 31;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 29;
    (x >> 40) as f32 / (1u64 << 24) as f32
}

/// Reduce a cut-out part to about `target` triangles: border-locked simplification first (cards
/// keep their outlines), then drop whole components at random and scale the survivors about
/// their centroids by `1/sqrt(keep)` so the covered area stays about the same.
pub fn reduce_cutout(g: &Geo, target: usize, seed: u64) -> Geo {
    let s = simplify(g, target, true);
    if s.tris() <= target {
        return s;
    }
    let comps = components(&s);
    // Keep components in a seeded order until the budget is met (never over it), then scale
    // the survivors by 1/sqrt(kept fraction) about their feet to keep the covered area.
    let mut order: Vec<usize> = (0..comps.len()).collect();
    order.sort_by(|&a, &b| hash01(seed ^ (a as u64 + 1)).total_cmp(&hash01(seed ^ (b as u64 + 1))).then(a.cmp(&b)));
    let mut kept = Vec::new();
    let mut tris = 0;
    for ci in order {
        if tris + comps[ci].len() > target {
            continue;
        }
        tris += comps[ci].len();
        kept.push(ci);
    }
    kept.sort_unstable();
    let keep = (tris as f32 / s.tris() as f32).max(0.02);
    let scale = (1.0 / keep.sqrt()).min(2.5);
    let mut out = s.clone();
    out.idx.clear();
    let mut moved = vec![false; out.pos.len()];
    for &ci in &kept {
        let c = &comps[ci];
        let mut centre = Vec3::ZERO;
        let mut lo = f32::INFINITY;
        let mut n = 0.0;
        for &t in c {
            for k in 0..3 {
                let p = s.pos[s.idx[t * 3 + k] as usize];
                centre += p;
                lo = lo.min(p.y);
                n += 1.0;
            }
        }
        // Scale about the component's foot so grass and leaves stay attached at the base.
        let anchor = Vec3::new(centre.x / n, lo, centre.z / n);
        for &t in c {
            for k in 0..3 {
                let v = s.idx[t * 3 + k] as usize;
                if !moved[v] {
                    out.pos[v] = anchor + (s.pos[v] - anchor) * scale;
                    moved[v] = true;
                }
                out.idx.push(v as u32);
            }
        }
    }
    out.compact()
}
