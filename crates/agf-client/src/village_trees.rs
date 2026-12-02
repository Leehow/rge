//! Tree assets for the outdoor village: procedural skeleton trees (`agf_assets::tree_gen`) dressed
//! with scanned bark and leaf-cluster cards composited from the CC0 leaf atlases, plus the
//! distance-based LOD swap used by every outdoor renderer path.
use agf_assets::{
    pbr_library::Library,
    tree_gen::{self, LeafAtlas, TreeKind, TreeMaterials, TreeSpec},
};
use agf_core::{
    Shape,
    mesh::{Material, Mesh},
};
use anyhow::Result;
use glam::Vec3;
use std::sync::Arc;

/// Distance (m) at which trees switch from the hero mesh to the reduced mesh.
pub const LOD1_DISTANCE: f32 = 24.0;
/// Leaf card texture size.
const CARD_SIZE: u32 = 512;

/// One tree species/season variant with its LOD chain (index 0 = nearest).
pub struct TreeVariant {
    pub lods: [Arc<Mesh>; 2],
}

pub struct TreeSet {
    pub summer_oak: Vec<TreeVariant>,
    pub autumn_oak: Vec<TreeVariant>,
    pub birch: Vec<TreeVariant>,
}

pub fn bark_material() -> Result<(Material, f32)> {
    if let Some(lib) = Library::shared()
        && let Some(set) = lib.role("mat:rough_bark", crate::scanned_materials::MATERIAL_TEXTURE_SIZE)?
    {
        return Ok((
            Material {
                texture: Some(Arc::clone(&set.albedo)),
                maps: [
                    Some(Arc::clone(&set.normal)),
                    Some(Arc::clone(&set.arm)),
                    Some(Arc::clone(&set.arm)),
                    None,
                ],
                metallic: 1.0,
                roughness: 1.0,
                ..Default::default()
            },
            set.world_size_m,
        ));
    }
    Ok((
        Material {
            base: [0.20, 0.15, 0.11, 1.0],
            metallic: 0.0,
            roughness: 0.9,
            ..Default::default()
        },
        1.0,
    ))
}

/// Two leaf-cluster cards per season (albedo with opacity, and normal), composited from the
/// scanned atlas when present.
fn leaf_cards(role: &str, grid: (u32, u32), fallback: [u8; 3], seeds: [u64; 2]) -> Result<Vec<Card>> {
    let set = match Library::shared() {
        Some(lib) => lib.role(role, 1024)?,
        None => None,
    };
    Ok(seeds
        .iter()
        .map(|seed| {
            let atlas = set.as_ref().map(|s| LeafAtlas {
                image: &s.albedo,
                cols: grid.0,
                rows: grid.1,
                normal: Some(&s.normal),
            });
            let (albedo, normal) = tree_gen::leaf_card_maps(atlas.as_ref(), CARD_SIZE, 26, *seed, fallback);
            Card { albedo: Arc::new(albedo), normal: set.as_ref().map(|_| Arc::new(normal)) }
        })
        .collect())
}

/// One composited leaf card.
struct Card {
    albedo: Arc<agf_core::mesh::Image>,
    normal: Option<Arc<agf_core::mesh::Image>>,
}

fn variants(
    kind: TreeKind,
    heights: &[f32],
    seed0: u64,
    bark: &(Material, f32),
    cards: &[Card],
    leaf_tint: [f32; 3],
) -> Vec<TreeVariant> {
    heights
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let mats = TreeMaterials {
                bark: bark.0.clone(),
                bark_tile_m: bark.1,
                leaves: {
                    let c = &cards[i % cards.len()];
                    match &c.normal {
                        Some(n) => tree_gen::leaf_material_with_normal(Arc::clone(&c.albedo), Arc::clone(n), leaf_tint),
                        None => tree_gen::leaf_material(Arc::clone(&c.albedo), leaf_tint),
                    }
                },
                card_rects: Vec::new(),
            };
            let spec = TreeSpec {
                kind,
                seed: seed0 + i as u64 * 7919,
                height: *h,
            };
            TreeVariant {
                lods: [0, 1].map(|l| Arc::new(tree_gen::build_tree(&spec, l, &mats))),
            }
        })
        .collect()
}

pub fn build_tree_set() -> Result<TreeSet> {
    let bark = bark_material()?;
    // Summer atlas: 3x2 oak leaves. Autumn atlas: 3x3 maple leaves.
    let summer = leaf_cards("leaf:summer", (3, 2), [70, 112, 42], [11, 23])?;
    let autumn = leaf_cards("leaf:autumn", (3, 3), [170, 82, 34], [37, 41])?;
    Ok(TreeSet {
        // Leaf tints pull the scanned atlases into a natural range: the summer oak scan is a pale
        // lime under flat light, the maple scan is mostly yellow; the reference autumn is orange-red.
        summer_oak: variants(TreeKind::Oak, &[8.0, 9.0, 7.2], 101, &bark, &summer, [0.52, 0.62, 0.42]),
        autumn_oak: variants(TreeKind::Oak, &[8.4, 7.6, 9.0], 211, &bark, &autumn, [1.0, 0.56, 0.36]),
        birch: variants(TreeKind::Birch, &[10.5, 9.0], 307, &bark, &summer, [0.6, 0.68, 0.46]),
    })
}

/// Swap each tree shape in `range` to the LOD for its distance from `eye`, then group equal
/// meshes so the renderer draws each LOD as one instanced batch. Returns whether anything changed.
pub fn apply_lod(shapes: &mut [Shape], range: std::ops::Range<usize>, set: &TreeSet, eye: Vec3) -> bool {
    let all: Vec<&TreeVariant> = set
        .summer_oak
        .iter()
        .chain(&set.autumn_oak)
        .chain(&set.birch)
        .collect();
    let mut changed = false;
    for shape in &mut shapes[range.clone()] {
        let Some(mesh) = &shape.placement.mesh else {
            continue;
        };
        let Some(variant) = all
            .iter()
            .find(|v| v.lods.iter().any(|l| Arc::ptr_eq(l, mesh)))
        else {
            continue;
        };
        let pos = shape.placement.model.w_axis.truncate();
        let want = &variant.lods[usize::from(pos.distance(eye) > LOD1_DISTANCE)];
        if !Arc::ptr_eq(want, mesh) {
            shape.placement.mesh = Some(Arc::clone(want));
            changed = true;
        }
    }
    if changed {
        shapes[range].sort_by_key(|s| s.placement.mesh.as_ref().map_or(0, |m| Arc::as_ptr(m) as usize));
    }
    changed
}
