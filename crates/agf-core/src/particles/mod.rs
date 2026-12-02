//! Ambient, continuous subset of the agf-particles/0.1 format from c2e2bb4f.
pub mod sim;
pub mod sprites;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SCHEMA: &str = "agf-particles/0.1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldParticlesDesc {
    pub files: Vec<String>,
    #[serde(default)]
    pub seed: u32,
    pub emitters: Vec<EmitterDesc>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmitterDesc {
    pub id: String,
    pub effect: String,
    pub at: AtDesc,
    #[serde(default = "one")]
    pub rate_scale: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AtDesc {
    pub position: [f32; 3],
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParticlesFile {
    pub schema: String,
    pub effects: BTreeMap<String, EffectDesc>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectDesc {
    pub capacity: u32,
    #[serde(default)]
    pub prewarm_s: f32,
    pub spawn: SpawnDesc,
    #[serde(default)]
    pub shape: ShapeDesc,
    pub init: InitDesc,
    #[serde(default)]
    pub forces: Vec<ForceDesc>,
    #[serde(default)]
    pub over_life: OverLifeDesc,
    pub render: RenderDesc,
    #[serde(default)]
    pub shading: ShadingDesc,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpawnDesc {
    pub rate_per_s: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ShapeDesc {
    #[default]
    Point,
    Disc {
        radius_m: f32,
        #[serde(default = "up")]
        normal: [f32; 3],
    },
}

fn up() -> [f32; 3] {
    [0.0, 1.0, 0.0]
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InitDesc {
    #[serde(default = "zero_range")]
    pub speed_m_s: Range,
    #[serde(default)]
    pub direction_cone_deg: f32,
    pub lifetime_s: Range,
    pub size_m: Range,
    #[serde(default = "zero_range")]
    pub rotation_deg: Range,
    #[serde(default = "zero_range")]
    pub spin_deg_s: Range,
    pub color: String,
    #[serde(default = "one")]
    pub alpha: f32,
}

fn zero_range() -> Range {
    Range::one(0.0)
}
fn one() -> f32 {
    1.0
}
fn yes() -> bool {
    true
}
fn soft_default() -> f32 {
    0.3
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ForceDesc {
    Wind {
        #[serde(default = "one")]
        scale: f32,
    },
    Buoyancy {
        accel_m_s2: f32,
        #[serde(default)]
        decay_s: Option<f32>,
    },
    Drag {
        per_s: f32,
    },
    CurlNoise {
        strength: f32,
        scale_m: f32,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OverLifeDesc {
    pub size: Option<Vec<[f32; 2]>>,
    pub alpha: Option<Vec<[f32; 2]>>,
    pub color: Option<Vec<(f32, String)>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenderDesc {
    pub material: Material,
    #[serde(default = "yes")]
    pub lit: bool,
    #[serde(default = "soft_default")]
    pub soft_depth_m: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Material {
    SmokeSoft,
}

/// A scalar that is either one value or a `[min, max]` range (uniformly sampled).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Range(pub [f32; 2]);

impl<'de> Deserialize<'de> for Range {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum R {
            One(f32),
            Two([f32; 2]),
        }
        Ok(match R::deserialize(d)? {
            R::One(v) => Range([v, v]),
            R::Two(v) => Range(v),
        })
    }
}

impl Range {
    pub const fn one(v: f32) -> Self {
        Self([v, v])
    }
    pub fn at(&self, u: f32) -> f32 {
        self.0[0] + (self.0[1] - self.0[0]) * u
    }
    pub fn lo(&self) -> f32 {
        self.0[0].min(self.0[1])
    }
    pub fn hi(&self) -> f32 {
        self.0[0].max(self.0[1])
    }
    pub fn mean(&self) -> f32 {
        0.5 * (self.0[0] + self.0[1])
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SunShadow {
    None,
    /// One cascade tap per particle in the vertex stage.
    #[default]
    VertexOneCascade,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ambient {
    None,
    /// Sky SH9 irradiance (or the hemisphere fallback), averaged over up and down.
    #[default]
    SkyProbe,
}

/// Lit-billboard shading (all in LIGHT-1 physical units through the scene's lighting).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShadingDesc {
    #[serde(default)]
    pub sun_shadow: SunShadow,
    #[serde(default)]
    pub ambient: Ambient,
    /// Henyey-Greenstein asymmetry (forward scattering > 0).
    #[serde(default)]
    pub phase_g: f32,
    #[serde(default = "yes")]
    pub fog: bool,
    /// Optical density of a puff: self-shadowing of the sun term across the sprite.
    #[serde(default = "one")]
    pub density: f32,
}

impl Default for ShadingDesc {
    fn default() -> Self {
        Self {
            sun_shadow: SunShadow::VertexOneCascade,
            ambient: Ambient::SkyProbe,
            phase_g: 0.3,
            fog: true,
            density: 1.0,
        }
    }
}

/// Parse and check the schema tag of a particles file.
pub fn parse_file(text: &str) -> anyhow::Result<ParticlesFile> {
    let f: ParticlesFile = serde_json::from_str(text)?;
    anyhow::ensure!(
        f.schema == SCHEMA,
        "schema must be `{SCHEMA}`, got `{}`",
        f.schema
    );
    Ok(f)
}

/// sRGB hex (`#rrggbb` or `rrggbb`) to linear RGB.
pub fn hex_linear(s: &str) -> Option<[f32; 3]> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 || !h.is_ascii() {
        return None;
    }
    let c = |i: usize| {
        u8::from_str_radix(&h[i..i + 2], 16)
            .ok()
            .map(|v| srgb_to_linear(v as f32 / 255.0))
    };
    Some([c(0)?, c(2)?, c(4)?])
}

pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Piecewise-linear curve lookup (clamped at both ends; empty = 1).
pub fn curve(points: &[[f32; 2]], t: f32) -> f32 {
    match points {
        [] => 1.0,
        [p] => p[1],
        _ => {
            if t <= points[0][0] {
                return points[0][1];
            }
            for w in points.windows(2) {
                let (a, b) = (w[0], w[1]);
                if t <= b[0] {
                    let u = if b[0] > a[0] {
                        (t - a[0]) / (b[0] - a[0])
                    } else {
                        1.0
                    };
                    return a[1] + (b[1] - a[1]) * u;
                }
            }
            points[points.len() - 1][1]
        }
    }
}

/// Colour curve lookup in linear RGB.
pub fn color_curve(points: &[(f32, [f32; 3])], t: f32) -> [f32; 3] {
    match points {
        [] => [1.0; 3],
        [p] => p.1,
        _ => {
            if t <= points[0].0 {
                return points[0].1;
            }
            for w in points.windows(2) {
                let (a, b) = (&w[0], &w[1]);
                if t <= b.0 {
                    let u = if b.0 > a.0 {
                        (t - a.0) / (b.0 - a.0)
                    } else {
                        1.0
                    };
                    return std::array::from_fn(|i| a.1[i] + (b.1[i] - a.1[i]) * u);
                }
            }
            points[points.len() - 1].1
        }
    }
}
