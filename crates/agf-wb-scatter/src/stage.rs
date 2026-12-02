//! Pure serializable `scatter-rule` stage entry point (docs/research/wbc-stage-keys.md §4.3, R2).
//!
//! Takes a plain serializable [`ScatterRuleInput`] (including a concrete [`GroundField`] rather
//! than a `&dyn Fn` callback, and chained `occupied_in` footprints from earlier rules) and returns
//! the sampled [`ScatterRuleOutput`].
use crate::{
    desc::{LayerDesc, ScatterDesc},
    scatter::{DensityMap, Instance, ScatterWorld, Scatterer, Variant},
};
use agf_geom::{BuildingAnchor, Heightfield, Obstacle, Polyline};
use agf_wb_ground::{GroundField, GroundPatch};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Evaluate composite world ground height (patch inside rect, near heightfield outside) without
/// cloning the heightfield. Identical to [`GroundField::height`].
pub fn ground_height(near: &Heightfield, patch: Option<&GroundPatch>, x: f32, z: f32) -> f32 {
    match patch {
        Some(p) if p.inside_distance(x, z) > 0.0 => p.height(x, z),
        _ => near.height_at(x, z),
    }
}

/// Pure serializable input for one `scatter-rule` stage block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScatterRuleInput {
    pub rule: ScatterDesc,
    pub variants: Vec<Variant>,
    pub density_map: Option<DensityMap>,
    pub world_seed: u64,
    pub bounds: [f32; 4],
    pub water_level: Option<f32>,
    pub layers: Vec<LayerDesc>,
    pub buildings: Vec<BuildingAnchor>,
    pub roads: Vec<Polyline>,
    pub obstacles: Vec<Obstacle>,
    pub ground: GroundField,
    /// Occupied ground footprints recorded by earlier rules in rule order.
    pub occupied_in: Vec<Obstacle>,
}

/// Pure output of one `scatter-rule` stage block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScatterRuleOutput {
    pub instances: Vec<Instance>,
    /// Ground footprints recorded by this rule (chained into subsequent rules' `occupied_in`).
    pub footprints: Vec<Obstacle>,
    /// Candidate rejections by reason (sorted map for deterministic serialization).
    pub rejected: BTreeMap<String, usize>,
}

/// Run one scatter rule purely from [`ScatterRuleInput`] (no closures, no IO, no globals).
pub fn run_scatter_rule(input: &ScatterRuleInput) -> Result<ScatterRuleOutput> {
    let height = |x: f32, z: f32| ground_height(&input.ground.near, input.ground.patch.as_ref(), x, z);
    let world = ScatterWorld {
        height: &height,
        bounds: input.bounds,
        water_level: input.water_level,
        layers: &input.layers,
        buildings: &input.buildings,
        roads: &input.roads,
        obstacles: &input.obstacles,
    };
    let mut scatterer = Scatterer::new(world);
    if !input.occupied_in.is_empty() {
        scatterer.seed_occupied(&input.occupied_in);
    }
    let instances = scatterer.run(&input.rule, &input.variants, input.density_map.as_ref(), input.world_seed)?;
    let footprints = Scatterer::footprints_for(&input.rule, &input.variants, &instances);
    let rejected = scatterer
        .rejected
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
    Ok(ScatterRuleOutput { instances, footprints, rejected })
}
