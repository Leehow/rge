//! `agf-play/0.1`: the playable demo's data (world, input map, character, cameras, collision,
//! quality presets). Paths are relative to the play file.
use agf_core::play::{collision::ProxyOverride, controller::ControllerParams, orbit::OrbitParams};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub const PLAY_SCHEMA: &str = "agf-play/0.1";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlayConfig {
    pub schema: String,
    pub world: String,
    pub input_map: String,
    pub hero: HeroDesc,
    #[serde(default)]
    pub controller: ControllerParams,
    #[serde(default)]
    pub camera: OrbitParams,
    #[serde(default)]
    pub camera_modes: CameraModes,
    #[serde(default)]
    pub collision: CollisionDesc,
    #[serde(default)]
    pub quality: QualityDesc,
    #[serde(default)]
    pub window: WindowDesc,
    /// Recorded input paths by name (`--bench NAME`).
    #[serde(default)]
    pub bench_paths: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeroDesc {
    /// Actor id in the world file (a rigged model with `motion.locomotion`). Missing model: a
    /// placeholder capsule is drawn so the demo stays playable.
    pub actor: String,
    /// Spawn point (x, z); the height comes from the ground.
    pub spawn: [f32; 2],
    #[serde(default)]
    pub yaw_deg: f32,
    /// Head/neck look-at toward this actor while it is within `look_at_range_m`.
    #[serde(default)]
    pub look_at_actor: Option<String>,
    #[serde(default = "d_look_range")]
    pub look_at_range_m: f32,
    /// Input action -> one-shot clip in `motion.locomotion.actions` (P-10 `set_action`).
    /// Actions whose clip the model lacks are reported once and ignored.
    #[serde(default)]
    pub actions: BTreeMap<String, String>,
    /// Calm wind for the hero's cloth and hair until the wind field (W-1) drives it: m/s.
    #[serde(default)]
    pub wind_m_s: [f32; 3],
}
fn d_look_range() -> f32 {
    400.0
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CameraModes {
    /// World cameras with an actor rig, cycled by `toggle_camera` after the player camera.
    #[serde(default)]
    pub follow: Vec<String>,
    /// World cameras cycled by `cycle_cinematic`.
    #[serde(default)]
    pub cinematic: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct CollisionDesc {
    /// Terrain heightfield spacing (m); deep-water barriers use at least 0.5 m.
    pub cell_m: f32,
    /// Only shapes whose world bounds touch this XZ rectangle `[x0, z0, x1, z1]` get proxies;
    /// it is also the walkable area (leaving it respawns).
    pub region: [f32; 4],
    /// Object ids (or `prefix*`) without collision (grass cards, reeds, the actors).
    pub exclude: Vec<String>,
    /// Shapes thinner than this in both X and Z are ignored (small clutter).
    pub min_footprint_m: f32,
    /// Object ids (or `prefix*`) that only get a trunk column (trees).
    pub trunks: Vec<String>,
    pub trunk_radius_m: f32,
    pub overrides: Vec<ProxyOverride>,
}
impl Default for CollisionDesc {
    fn default() -> Self {
        Self { cell_m: 0.25, region: [-80.0, -80.0, 80.0, 80.0], exclude: Vec::new(), min_footprint_m: 0.3, trunks: Vec::new(), trunk_radius_m: 0.3, overrides: Vec::new() }
    }
}

/// Quality presets as data: the showcase trades quality for frame rate here.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QualityDesc {
    pub default: String,
    pub presets: BTreeMap<String, QualityPreset>,
}
impl Default for QualityDesc {
    fn default() -> Self {
        let mut presets = BTreeMap::new();
        presets.insert("high".into(), QualityPreset::default());
        Self { default: "high".into(), presets }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct QualityPreset {
    /// MSAA samples (1 or 4).
    pub samples: u32,
    /// Internal render resolution per axis (0.5..1) through the temporal stage.
    pub render_scale: f32,
    /// Temporal backend: `off`, `wgsl`, `metalfx` (falls back to wgsl when unavailable).
    pub temporal: String,
    pub clouds: bool,
    pub cloud_march_steps: Option<u32>,
    pub cloud_light_steps: Option<u32>,
    pub cloud_march_scale: Option<f32>,
    pub cloud_shadows: Option<bool>,
    /// `off` or `world` (the world file's GI settings).
    pub gi: String,
    /// Directional shadow cascades (1..=4) outdoors. Not enforced yet: the renderer always
    /// fits 4 outdoors; the value is reported as `not_enforced` (needs a render-side knob).
    pub shadow_cascades: u32,
    /// Largest texture edge kept on upload (not enforced yet; reported).
    pub max_texture_px: Option<u32>,
}
impl Default for QualityPreset {
    fn default() -> Self {
        Self {
            samples: 4,
            render_scale: 1.0,
            temporal: "off".into(),
            clouds: true,
            cloud_march_steps: None,
            cloud_light_steps: None,
            cloud_march_scale: None,
            cloud_shadows: None,
            gi: "world".into(),
            shadow_cascades: 4,
            max_texture_px: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct WindowDesc {
    /// Physical pixels.
    pub size: [u32; 2],
    pub vsync: bool,
    pub title: String,
}
impl Default for WindowDesc {
    fn default() -> Self {
        Self { size: [2560, 1440], vsync: true, title: "AGF — Castle & Dragon".into() }
    }
}

impl PlayConfig {
    pub fn load(path: &Path) -> Result<(Self, PathBuf)> {
        let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
        let c: Self = serde_json::from_slice(&bytes).with_context(|| format!("parse {}", path.display()))?;
        c.validate()?;
        Ok((c, path.parent().unwrap_or(Path::new(".")).to_path_buf()))
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(self.schema == PLAY_SCHEMA, "play schema `{}` (expected {PLAY_SCHEMA})", self.schema);
        self.controller.validate()?;
        ensure!(self.quality.presets.contains_key(&self.quality.default), "quality.default `{}` is not a preset", self.quality.default);
        for (n, q) in &self.quality.presets {
            ensure!(matches!(q.samples, 1 | 4), "quality {n}: samples must be 1 or 4");
            ensure!((0.5..=1.0).contains(&q.render_scale), "quality {n}: render_scale must be 0.5..=1");
            ensure!(matches!(q.temporal.as_str(), "off" | "wgsl" | "metalfx"), "quality {n}: temporal off|wgsl|metalfx");
            ensure!(matches!(q.gi.as_str(), "off" | "world"), "quality {n}: gi off|world");
            ensure!((1..=4).contains(&q.shadow_cascades), "quality {n}: shadow_cascades 1..=4");
        }
        let r = self.collision.region;
        ensure!(r[0] < r[2] && r[1] < r[3], "collision.region must be [x0, z0, x1, z1] with x0 < x1, z0 < z1");
        Ok(())
    }
    /// Quality names in a stable cycling order (the default first).
    pub fn quality_order(&self) -> Vec<String> {
        let mut v: Vec<String> = self.quality.presets.keys().cloned().collect();
        v.sort_by_key(|k| (k != &self.quality.default, k.clone()));
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_in_play_file_parses_and_validates() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/play/castle-demo.play.json");
        let (c, dir) = PlayConfig::load(&p).unwrap();
        assert!(dir.join(&c.world).is_file(), "world {}", c.world);
        let map = std::fs::read(dir.join(&c.input_map)).unwrap();
        let map = agf_core::play::input::InputMap::from_json(&map).unwrap();
        for a in ["run", "respawn", "toggle_camera", "cycle_cinematic", "toggle_help", "jump", "attack"] {
            assert!(map.buttons.contains_key(a), "input map lacks `{a}`");
        }
        for (name, rel) in &c.bench_paths {
            let r: agf_core::play::input::InputRecording = serde_json::from_slice(&std::fs::read(dir.join(rel)).unwrap()).unwrap();
            r.validate().unwrap_or_else(|e| panic!("bench {name}: {e}"));
        }
        assert!(c.quality_order()[0] == c.quality.default);
    }

    #[test]
    fn bad_quality_is_rejected() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/play/castle-demo.play.json");
        let (mut c, _) = PlayConfig::load(&p).unwrap();
        c.quality.presets.get_mut(&c.quality.default.clone()).unwrap().render_scale = 0.2;
        assert!(c.validate().is_err());
    }
}
