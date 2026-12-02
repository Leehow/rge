//! Scatter anchors in world X/Z metres (moved from `agf-assets::scatter`, WBC slice 1).
use serde::{Deserialize, Serialize};

/// A building as an oriented ground rectangle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BuildingAnchor {
    pub id: String,
    pub center: [f32; 2],
    pub yaw: f32,
    /// Half extents along local X and Z.
    pub half: [f32; 2],
    /// World direction the door faces; `None` = the side facing the nearest road.
    pub door_dir: Option<[f32; 2]>,
}

/// Something instances must not overlap (oriented rectangle; a circle is a square of `r`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Obstacle {
    pub center: [f32; 2],
    pub yaw: f32,
    pub half: [f32; 2],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Polyline {
    pub points: Vec<[f32; 2]>,
    pub half_width: f32,
}
