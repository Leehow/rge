//! Tile seams. Neighbouring Recast tiles meet on a shared border line, but each tile simplifies
//! its own contours, so the two sides split the border at different vertices and may round a
//! corner height one voxel apart. Landmass links island edges only where they coincide within
//! 1 cm, so both sides are made identical here: heights of coincident border vertices are
//! unified (within the climb), and every border vertex of one side is inserted into the other
//! side's overlapping edge. Border lines are axis-aligned and vertices are integer voxel
//! coordinates, so inserted vertices are exactly collinear (convexity is preserved).
use super::build::TileMesh;
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy)]
struct BorderEdge {
    tile: usize,
    poly: usize,
    edge: usize,
}

/// Returns (vertices inserted, heights unified).
pub fn stitch(tiles: &mut [TileMesh], ts: i32, climb: i32) -> (usize, usize) {
    // Line key: (axis, coordinate). axis 0: x = c (along z); axis 1: z = c (along x).
    let mut lines: BTreeMap<(u8, i32), Vec<BorderEdge>> = BTreeMap::new();
    for (ti, t) in tiles.iter().enumerate() {
        let (ix0, iz0) = (t.tx * ts, t.tz * ts);
        let mut count: HashMap<(u32, u32), u32> = HashMap::new();
        for p in &t.polys {
            for i in 0..p.len() {
                let (a, b) = (p[i], p[(i + 1) % p.len()]);
                *count.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
        for (pi, p) in t.polys.iter().enumerate() {
            for i in 0..p.len() {
                let (a, b) = (p[i], p[(i + 1) % p.len()]);
                if count[&(a.min(b), a.max(b))] != 1 {
                    continue;
                }
                let (va, vb) = (t.verts[a as usize], t.verts[b as usize]);
                for (axis, c) in [(0u8, ix0), (0, ix0 + ts), (1, iz0), (1, iz0 + ts)] {
                    let k = if axis == 0 { 0 } else { 2 };
                    if va[k] == c && vb[k] == c && va != vb {
                        lines.entry((axis, c)).or_default().push(BorderEdge { tile: ti, poly: pi, edge: i });
                    }
                }
            }
        }
    }
    let along = |axis: u8, v: [i32; 3]| if axis == 0 { v[2] } else { v[0] };
    let ends = |tiles: &[TileMesh], e: &BorderEdge| {
        let t = &tiles[e.tile];
        let p = &t.polys[e.poly];
        (p[e.edge], p[(e.edge + 1) % p.len()])
    };
    // 1. Unify heights of coincident border vertices across tiles.
    let mut unified = 0;
    for ((axis, _), edges) in &lines {
        let mut at: BTreeMap<i32, Vec<(usize, u32)>> = BTreeMap::new();
        for e in edges {
            let (a, b) = ends(tiles, e);
            for v in [a, b] {
                let pos = tiles[e.tile].verts[v as usize];
                let list = at.entry(along(*axis, pos)).or_default();
                if !list.contains(&(e.tile, v)) {
                    list.push((e.tile, v));
                }
            }
        }
        for (_, mut vs) in at {
            vs.sort_by_key(|(t, v)| tiles[*t].verts[*v as usize][1]);
            let mut i = 0;
            while i < vs.len() {
                let mut j = i + 1;
                while j < vs.len() && tiles[vs[j].0].verts[vs[j].1 as usize][1] - tiles[vs[j - 1].0].verts[vs[j - 1].1 as usize][1] <= climb {
                    j += 1;
                }
                let cluster = &vs[i..j];
                if cluster.iter().any(|c| c.0 != cluster[0].0) {
                    let y = cluster.iter().map(|(t, v)| tiles[*t].verts[*v as usize][1]).max().unwrap();
                    for (t, v) in cluster {
                        if tiles[*t].verts[*v as usize][1] != y {
                            tiles[*t].verts[*v as usize][1] = y;
                            unified += 1;
                        }
                    }
                }
                i = j;
            }
        }
    }
    // 2. Insert the other side's border vertices into each edge they fall inside.
    let mut inserts: BTreeMap<(usize, usize), BTreeMap<usize, Vec<[i32; 3]>>> = BTreeMap::new();
    for ((axis, _), edges) in &lines {
        for e in edges {
            let (a, b) = ends(tiles, e);
            let (va, vb) = (tiles[e.tile].verts[a as usize], tiles[e.tile].verts[b as usize]);
            let (sa, sb) = (along(*axis, va), along(*axis, vb));
            let (lo, hi) = (sa.min(sb), sa.max(sb));
            let mut add: Vec<[i32; 3]> = Vec::new();
            for o in edges.iter().filter(|o| o.tile != e.tile) {
                let (c, d) = ends(tiles, o);
                for v in [c, d] {
                    let pv = tiles[o.tile].verts[v as usize];
                    let s = along(*axis, pv);
                    if s <= lo || s >= hi {
                        continue;
                    }
                    let u = (s - sa) as f32 / (sb - sa) as f32;
                    let y = va[1] as f32 + (vb[1] - va[1]) as f32 * u;
                    if (pv[1] as f32 - y).abs() <= climb as f32 && !add.iter().any(|q| along(*axis, *q) == s) {
                        add.push(pv);
                    }
                }
            }
            if !add.is_empty() {
                add.sort_by_key(|q| (along(*axis, *q) - sa).abs());
                inserts.entry((e.tile, e.poly)).or_default().insert(e.edge, add);
            }
        }
    }
    let mut inserted = 0;
    for ((ti, pi), per_edge) in inserts {
        let t = &mut tiles[ti];
        let old = t.polys[pi].clone();
        let mut new = Vec::with_capacity(old.len() + 4);
        for (i, v) in old.iter().enumerate() {
            new.push(*v);
            if let Some(add) = per_edge.get(&i) {
                for q in add {
                    let idx = match t.verts.iter().position(|w| w == q) {
                        Some(k) => k as u32,
                        None => {
                            t.verts.push(*q);
                            (t.verts.len() - 1) as u32
                        }
                    };
                    if new.last() != Some(&idx) {
                        new.push(idx);
                        inserted += 1;
                    }
                }
            }
        }
        t.polys[pi] = new;
    }
    (inserted, unified)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad(tx: i32, x0: i32, x1: i32, z0: i32, z1: i32, extra_left: Option<[i32; 3]>) -> TileMesh {
        let mut verts = vec![[x0, 0, z0], [x1, 0, z0], [x1, 0, z1], [x0, 0, z1]];
        let mut poly = vec![0, 1, 2, 3];
        if let Some(e) = extra_left {
            verts.push(e);
            poly = vec![0, 1, 2, 3, 4];
        }
        TileMesh { tx, tz: 0, verts, polys: vec![poly], areas: vec![255], detail: vec![Default::default()] }
    }

    #[test]
    fn border_vertices_are_shared_after_stitching() {
        // Tile 0 spans x 0..10 with its right edge 10,0..10,10 unsplit; tile 1 spans 10..20 and
        // its left edge has an extra vertex at z = 4 with a height a voxel off.
        let mut a = quad(0, 0, 10, 0, 10, None);
        let mut b = quad(1, 10, 20, 0, 10, Some([10, 1, 4]));
        b.verts[0][1] = 1; // corner one voxel higher on the right tile
        // Right tile's polygon: (10,0)->(20,0)->(20,10)->(10,10)->(10,4) is the left edge split.
        a.polys[0] = vec![0, 1, 2, 3];
        let mut tiles = vec![a, b];
        let (ins, uni) = stitch(&mut tiles, 10, 2);
        assert!(ins >= 1, "the split vertex is inserted into the left tile: {ins}");
        assert!(uni >= 1);
        let left_edge: Vec<[i32; 3]> = tiles[0].polys[0].iter().map(|k| tiles[0].verts[*k as usize]).filter(|v| v[0] == 10).collect();
        assert!(left_edge.contains(&[10, 1, 4]), "{left_edge:?}");
        // Corner (10, 0) has the same height on both sides now.
        let ya = tiles[0].verts.iter().find(|v| v[0] == 10 && v[2] == 0).unwrap()[1];
        let yb = tiles[1].verts.iter().find(|v| v[0] == 10 && v[2] == 0).unwrap()[1];
        assert_eq!(ya, yb);
    }
}
