//! Showcase data in `agf-world/0.1` (ADR-025): the volumetric cloud layer, placed actors (any
//! model with a transform, an optional keyframed path, an animation clip and material surface
//! overrides) and keyframed camera paths for cinematic capture.
//!
//! Everything is optional; a world without these sections renders exactly as before.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Volumetric cloud layer (`clouds`). Omitted fields keep the engine defaults
/// (`agf_render::CloudLayer::default`). Present = on unless `enabled: false`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloudsDesc {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// `[bottom, top]` above sea level (world Y = 0), metres.
    pub altitude_m: [f64; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage_softness: Option<f64>,
    /// Extinction per kilometre at full density.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub density_per_km: Option<f64>,
    /// `stratus` | `stratocumulus` | `cumulus` | `cumulonimbus`, or a number 0..2 (0, 0.5, 1, 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_type: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_variation: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weather: Option<CloudWeatherDesc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape_scale_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_scale_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_strength: Option<f64>,
    /// Domain warp of the base shape by the detail noise (fraction of its tile, 0..1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain_warp: Option<f64>,
    /// Curl-noise displacement of the edge erosion (fraction of the detail tile, 0..2; wispy,
    /// swirled edges, strongest at the cloud base).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curl_strength: Option<f64>,
    /// Optical depth of the shadow actors cast onto the clouds (0 = none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor_shadow: Option<f64>,
    /// Cell rims lower than cores (0 flat deck .. 0.95 tall isolated domes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dome_relief: Option<f64>,
    /// Wind (x, z) in m/s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wind_m_s: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lighting: Option<CloudLightingDesc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<CloudQualityDesc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadows: Option<CloudShadowDesc>,
    /// Keep the analytic sky's painted cumulus as well (default false: the layer replaces it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_sky_clouds: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloudWeatherDesc {
    /// Tile size of the coverage/type map, metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_m: Option<f64>,
    /// Coverage features across one tile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cells: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloudLightingDesc {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub albedo: Option<f64>,
    /// `[forward g, backward g]` of the dual-lobe Henyey-Greenstein phase.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase_g: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase_back_weight: Option<f64>,
    /// `[a, b, c]` multiple-scattering octave attenuation (energy, optical depth, phase).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multi_scatter: Option<[f64; 3]>,
    /// Number of multiple-scattering octaves (1..8, default 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ms_octaves: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub powder: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ambient: Option<f64>,
    /// Direct sun multiple-scattering radiance scale (default 1.0; 0..16).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sun_scale: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloudQualityDesc {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub march_steps: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light_steps: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_distance_m: Option<f64>,
    /// March resolution as a fraction of the render width/height (0.25..1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub march_scale: Option<f64>,
    /// Cloud density fades in over this distance from the camera (m, 0 = off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub near_fade_m: Option<f64>,
    /// Named level applied before the explicit fields: `low` | `medium` | `high` | `cinematic`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<String>,
    /// `sun_transmittance` or `ambient` shows that lighting term alone (tuning aid).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub debug_view: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temporal_blend: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloudShadowDesc {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extent_m: Option<f64>,
}

impl CloudsDesc {
    /// Numeric cloud type (0 stratus, 0.5 stratocumulus, 1 cumulus, 2 cumulonimbus).
    pub fn type_value(&self) -> Result<Option<f64>> {
        Ok(match &self.cloud_type {
            None => None,
            Some(serde_json::Value::Number(n)) => n.as_f64(),
            Some(serde_json::Value::String(s)) => Some(match s.as_str() {
                "stratus" => 0.0,
                "stratocumulus" => 0.5,
                "cumulus" => 1.0,
                "cumulonimbus" => 2.0,
                other => anyhow::bail!(
                    "clouds.cloud_type `{other}` is not stratus|stratocumulus|cumulus|cumulonimbus"
                ),
            }),
            Some(other) => anyhow::bail!("clouds.cloud_type must be a name or number, got {other}"),
        })
    }

    pub fn validate(&self) -> Result<()> {
        let [b, t] = self.altitude_m;
        ensure!(
            b.is_finite() && t.is_finite() && t > b,
            "clouds.altitude_m must be [bottom, top] with top > bottom"
        );
        let unit = |name: &str, v: Option<f64>| -> Result<()> {
            if let Some(v) = v {
                ensure!(
                    v.is_finite() && (0.0..=1.0).contains(&v),
                    "clouds.{name} must be in [0, 1]"
                );
            }
            Ok(())
        };
        unit("coverage", self.coverage)?;
        unit("detail_strength", self.detail_strength)?;
        if let Some(v) = self.type_value()? {
            ensure!(
                (0.0..=2.0).contains(&v),
                "clouds.cloud_type must be in [0, 2]"
            );
        }
        if let Some(v) = self.curl_strength {
            ensure!(v.is_finite() && (0.0..=2.0).contains(&v), "clouds.curl_strength must be in [0, 2]");
        }
        for (name, v) in [
            ("density_per_km", self.density_per_km),
            ("shape_scale_m", self.shape_scale_m),
            ("detail_scale_m", self.detail_scale_m),
        ] {
            if let Some(v) = v {
                ensure!(v.is_finite() && v > 0.0, "clouds.{name} must be positive");
            }
        }
        if let Some(li) = &self.lighting
            && let Some(v) = li.sun_scale
        {
            ensure!(v.is_finite() && (0.0..=16.0).contains(&v), "clouds.lighting.sun_scale must be in [0, 16]");
        }
        if let Some(q) = &self.quality {
            if let Some(s) = q.march_scale {
                ensure!(
                    (0.25..=1.0).contains(&s),
                    "clouds.quality.march_scale must be in [0.25, 1]"
                );
            }
            if let Some(s) = q.march_steps {
                ensure!(
                    (8..=256).contains(&s),
                    "clouds.quality.march_steps must be 8..=256"
                );
            }
            if let Some(s) = q.light_steps {
                ensure!(
                    (1..=16).contains(&s),
                    "clouds.quality.light_steps must be 1..=16"
                );
            }
        }
        Ok(())
    }
}

/// Material surface overrides for an actor's parts (thin-surface transmission, detail normal,
/// specular occlusion, a glossy coat). Texture paths resolve like the actor's model.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SurfaceDesc {
    /// Back-lit transmission through thin surfaces (membranes, leaves, ears), 0..1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transmission: Option<f64>,
    /// Linear colour light picks up passing through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transmission_color: Option<[f64; 3]>,
    /// Thickness in the transmission falloff (0 thin .. 1 thick); scales the mask below.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness: Option<f64>,
    /// Image whose R channel is a transmission mask (1 = thin) and G a gloss mask.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_map: Option<String>,
    /// Tangent-space detail normal map tiled over the base UVs (scales, pores, weave).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_normal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_tiling: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_strength: Option<f64>,
    /// Lagarde specular occlusion from AO and roughness on the environment specular.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub specular_occlusion: Option<bool>,
    /// Glossy coat strength (eyes, teeth, wet surfaces), 0..1, and its roughness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gloss: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gloss_roughness: Option<f64>,
    /// Breaks the coat up with UV noise and a cavity mask (0..1), and the noise cells across UV.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gloss_variation: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gloss_noise_tiling: Option<f64>,
    /// Multiplier on the base roughness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness_scale: Option<f64>,
    /// Multiplier on the base metallic factor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metallic_scale: Option<f64>,
}

/// One keyframe of an actor path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActorKey {
    pub t: f64,
    pub position: [f64; 3],
    /// `[yaw, pitch, roll]` degrees; omitted = the actor's base rotation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_deg: Option<[f64; 3]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActorPathDesc {
    pub keys: Vec<ActorKey>,
    #[serde(default)]
    pub looping: bool,
    /// Face along the direction of travel (yaw and pitch from the path tangent).
    #[serde(default)]
    pub orient_to_path: bool,
}

/// World-cinematic look-at target for a placed actor (`actors[].look_at`).
///
/// Turns the actor's head/neck chain toward another actor (optionally a named glTF bone or
/// skeleton-map role such as `"head"`, plus a world-space offset in metres) with yaw/pitch
/// clamping, critically damped smoothing, and overall blend weight. Absent = zero diff.
/// Target links must be acyclic. A target bone is sampled from its animation before look-at.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActorLookAtDesc {
    /// Target actor id in the same world.
    pub target: String,
    /// Optional target bone: exact glTF node name (e.g. `"bone_7"`) or semantic skeleton-map
    /// role (`"head"`, `"jaw"`, `"neck"`, `"chest"`, `"pelvis"`, `"root"`).
    /// Omitted = target actor's bounding-box centre.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bone: Option<String>,
    /// Optional world-space offset in metres added to the resolved target point.
    #[serde(default)]
    pub offset: [f64; 3],
    /// Symmetric yaw clamp in degrees (default `60`).
    #[serde(default = "d_look_clamp_deg")]
    pub max_yaw_deg: f64,
    /// Symmetric pitch clamp in degrees (default `60`).
    #[serde(default = "d_look_clamp_deg")]
    pub max_pitch_deg: f64,
    /// Optional upward pitch clamp override in degrees (default `max_pitch_deg`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_pitch_up_deg: Option<f64>,
    /// Optional downward pitch clamp override in degrees (default `max_pitch_deg`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_pitch_down_deg: Option<f64>,
    /// Critically damped smoothing time constant in seconds (default `0.35`; `0` = instant).
    #[serde(default = "d_look_smooth_s")]
    pub smooth_s: f64,
    /// Overall look-at blend weight in `[0, 1]` (default `1.0`).
    #[serde(default = "one")]
    pub weight: f64,
    /// Optional yaw angle (degrees) beyond which look-at eases back to neutral
    /// (default `max(120, max_yaw_deg)`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub give_up_yaw_deg: Option<f64>,
    /// Pitch angle (degrees) beyond which pitch fades back toward neutral (default `110`,
    /// preserving overhead tracking up to 90° without dropout).
    #[serde(default = "d_look_give_up_pitch")]
    pub give_up_pitch_deg: f64,
    /// Fixed-tick integration rate in Hz for deterministic seeking (default `60`).
    #[serde(default = "d_look_tick_hz")]
    pub tick_hz: f64,
}

fn d_look_clamp_deg() -> f64 {
    60.0
}
fn d_look_smooth_s() -> f64 {
    0.35
}
fn d_look_give_up_pitch() -> f64 {
    110.0
}
fn d_look_tick_hz() -> f64 {
    60.0
}

impl ActorLookAtDesc {
    /// Convert into [`agf_core::look_at::LookAtParams`] driving the head/neck chain only
    /// (`spine` weight = `0`, keeping body idle untouched).
    pub fn to_look_at_params(&self) -> agf_core::look_at::LookAtParams {
        // Preserve positive authored values that would otherwise round down to zero in f32.
        let positive = |v: f64| (v as f32).max(f32::from_bits(1));
        agf_core::look_at::LookAtParams {
            max_yaw_deg: positive(self.max_yaw_deg),
            max_pitch_up_deg: positive(self.max_pitch_up_deg.unwrap_or(self.max_pitch_deg)),
            max_pitch_down_deg: positive(self.max_pitch_down_deg.unwrap_or(self.max_pitch_deg)),
            weights: [0.0, 0.35, 0.65],
            smooth_s: self.smooth_s.min(f32::MAX as f64) as f32,
            give_up_yaw_deg: positive(self.give_up_yaw_deg.unwrap_or(self.max_yaw_deg.max(120.0))),
            give_up_pitch_deg: positive(self.give_up_pitch_deg),
            tick_hz: positive(self.tick_hz),
            weight: self.weight as f32,
        }
    }

    pub fn validate(&self, actor_id: &str) -> Result<()> {
        ensure!(
            !self.target.is_empty(),
            "actor `{actor_id}` look_at.target must not be empty"
        );
        ensure!(
            self.target != actor_id,
            "actor `{actor_id}` look_at cannot target itself"
        );
        if let Some(bone) = &self.bone {
            ensure!(
                !bone.trim().is_empty(),
                "actor `{actor_id}` look_at.bone must not be empty"
            );
        }
        ensure!(
            self.offset.iter().all(|v| v.is_finite()),
            "actor `{actor_id}` look_at.offset must be finite"
        );
        ensure!(
            self.max_yaw_deg > 0.0 && self.max_yaw_deg <= 180.0,
            "actor `{actor_id}` look_at.max_yaw_deg must be in (0, 180]"
        );
        ensure!(
            self.max_pitch_deg > 0.0 && self.max_pitch_deg <= 180.0,
            "actor `{actor_id}` look_at.max_pitch_deg must be in (0, 180]"
        );
        if let Some(v) = self.max_pitch_up_deg {
            ensure!(
                v > 0.0 && v <= 180.0,
                "actor `{actor_id}` look_at.max_pitch_up_deg must be in (0, 180]"
            );
        }
        if let Some(v) = self.max_pitch_down_deg {
            ensure!(
                v > 0.0 && v <= 180.0,
                "actor `{actor_id}` look_at.max_pitch_down_deg must be in (0, 180]"
            );
        }
        ensure!(
            self.smooth_s.is_finite() && self.smooth_s >= 0.0,
            "actor `{actor_id}` look_at.smooth_s must be finite and >= 0"
        );
        ensure!(
            self.weight.is_finite() && (0.0..=1.0).contains(&self.weight),
            "actor `{actor_id}` look_at.weight must be in [0, 1]"
        );
        if let Some(v) = self.give_up_yaw_deg {
            ensure!(
                v.is_finite() && (self.max_yaw_deg..=180.0).contains(&v),
                "actor `{actor_id}` look_at.give_up_yaw_deg must be in [max_yaw_deg, 180]"
            );
        }
        let pitch_clamp = self.max_pitch_up_deg.unwrap_or(self.max_pitch_deg)
            .max(self.max_pitch_down_deg.unwrap_or(self.max_pitch_deg));
        ensure!(
            (pitch_clamp..=180.0).contains(&self.give_up_pitch_deg),
            "actor `{actor_id}` look_at.give_up_pitch_deg must be at least both effective pitch clamps and at most 180"
        );
        ensure!(
            self.tick_hz > 0.0 && self.tick_hz <= 240.0,
            "actor `{actor_id}` look_at.tick_hz must be in (0, 240]"
        );
        Ok(())
    }
}

/// A placed model (`actors[]`): a creature, vehicle or hero prop dropped in by data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActorDesc {
    pub id: String,
    /// A `.glb`/`.gltf` path (relative to the world file, then each `AGF_ASSET_PATH` entry) or a
    /// prop-library id.
    pub model: String,
    pub position: [f64; 3],
    #[serde(default)]
    pub rotation_deg: [f64; 3],
    #[serde(default = "one")]
    pub scale: f64,
    /// Scale the model so its largest bounding-box extent equals this (metres); overrides `scale`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<ActorPathDesc>,
    /// Animation clip by name or index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_speed: Option<f64>,
    /// Surface overrides keyed by part index (`"0"`), or `"*"` for every part.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub materials: BTreeMap<String, SurfaceDesc>,
    /// Rigged motion (ADR-026, P-10): skeleton map, procedural flight, clip schedule, path
    /// follower with banking. Overrides `clip`; its `path` replaces `path`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion: Option<agf_core::actor_motion::MotionDesc>,
    /// Props attached to skeleton sockets (`{socket, model, grip?}`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attach: Vec<agf_core::attach::AttachDesc>,
    /// Looping world-time routine (`agf-routine/0.1` file, relative like `model`): perch, take
    /// off, fly, land. Overrides `position`/`path` and the motion path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routine: Option<String>,
    /// Model point placed at the position: `center` (bounding-box centre, default) or `base`
    /// (bottom centre, for standing and perching actors).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot: Option<String>,
    /// World-cinematic head/neck look-at target (another actor, optionally a bone and offset).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look_at: Option<ActorLookAtDesc>,
}

fn one() -> f64 {
    1.0
}

/// A camera that follows an actor (`cameras[].rig`): `orbit` circles it at a fixed distance
/// and height, `chase` sits behind and above its direction of travel. Framing rules: the
/// subject's bounding sphere stays inside the `safe_frame` fraction of the view (the camera
/// backs off if needed), the default distance is 2.5 wingspans (5 subject radii), and when
/// cloud hides the subject for more than `occlusion_close_s` the camera closes in. `eye` /
/// `target` of such a camera are only the fallback when the actor is missing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CameraRigDesc {
    /// `orbit` | `chase` | `track` (a fixed eye at `eye_m` that turns to follow the subject).
    pub kind: String,
    /// Eye position of a `track` rig (metres).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eye_m: Option<[f64; 3]>,
    pub actor: String,
    /// Distance to the subject (m); default 5 subject radii (about 2.5 wingspans).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance_m: Option<f64>,
    /// Height of the eye above the actor (metres).
    #[serde(default)]
    pub height_m: f64,
    /// Orbit: start azimuth (degrees, 0 = +Z side); chase: offset from straight behind.
    #[serde(default)]
    pub yaw_deg: f64,
    /// Orbit angular speed (degrees per second).
    #[serde(default)]
    pub orbit_deg_s: f64,
    /// Chase: aim partly toward where the subject will be this many seconds ahead.
    #[serde(default)]
    pub look_ahead_s: f64,
    /// Fraction of the half field of view the subject sphere may fill (default 0.8).
    #[serde(default = "d_safe_frame")]
    pub safe_frame: f64,
    /// Close in when cloud occludes the subject for this long (seconds, default 0.5; 0 = off).
    #[serde(default = "d_occlusion_close")]
    pub occlusion_close_s: f64,
}
fn d_safe_frame() -> f64 {
    0.8
}
fn d_occlusion_close() -> f64 {
    0.5
}

/// What a rig needs to frame its subject.
pub struct RigFrame<'a> {
    pub fov_y_rad: f64,
    pub aspect: f64,
    /// Subject bounding-sphere radius (m).
    pub subject_radius_m: f64,
    /// Subject position at any time.
    pub actor_at: &'a dyn Fn(f64) -> [f64; 3],
    /// True when something (cloud) hides the subject from `eye` at time `t`.
    pub occluded: &'a dyn Fn(f64, [f64; 3], [f64; 3]) -> bool,
}

impl CameraRigDesc {
    /// Smallest distance at which the subject sphere fits in the safe frame.
    pub fn min_distance(&self, f: &RigFrame) -> f64 {
        let half_v = f.fov_y_rad * 0.5;
        let half_h = (half_v.tan() * f.aspect).atan();
        let half = half_v.min(half_h) * self.safe_frame.clamp(0.1, 1.0);
        f.subject_radius_m / half.sin().max(1e-3)
    }

    fn place(&self, t: f64, dist: f64, f: &RigFrame) -> Result<([f64; 3], [f64; 3])> {
        let p = (f.actor_at)(t);
        match self.kind.as_str() {
            "orbit" => {
                let a = (self.yaw_deg + self.orbit_deg_s * t).to_radians();
                Ok((
                    [
                        p[0] + a.sin() * dist,
                        p[1] + self.height_m,
                        p[2] + a.cos() * dist,
                    ],
                    p,
                ))
            }
            "chase" => {
                let dt = 0.25;
                let (a, b) = ((f.actor_at)(t - dt), (f.actor_at)(t + dt));
                let mut v = [b[0] - a[0], 0.0, b[2] - a[2]];
                let len = (v[0] * v[0] + v[2] * v[2]).sqrt();
                v = if len < 1e-3 {
                    [0.0, 0.0, 1.0]
                } else {
                    [v[0] / len, 0.0, v[2] / len]
                };
                let (s, c) = self.yaw_deg.to_radians().sin_cos();
                let back = [-(v[0] * c - v[2] * s), 0.0, -(v[0] * s + v[2] * c)];
                let eye = [
                    p[0] + back[0] * dist,
                    p[1] + self.height_m,
                    p[2] + back[2] * dist,
                ];
                // Aim only partly ahead so the subject stays inside the safe frame.
                let target = if self.look_ahead_s > 0.0 {
                    let q = (f.actor_at)(t + self.look_ahead_s);
                    [
                        p[0] + (q[0] - p[0]) * 0.3,
                        p[1] + (q[1] - p[1]) * 0.3,
                        p[2] + (q[2] - p[2]) * 0.3,
                    ]
                } else {
                    p
                };
                Ok((eye, target))
            }
            "track" => Ok((self.eye_m.context("a track rig needs eye_m")?, p)),
            other => anyhow::bail!("camera rig kind `{other}` is not orbit|chase|track"),
        }
    }

    /// `(eye, target)` at time `t` following the framing rules.
    pub fn pose(&self, t: f64, f: &RigFrame) -> Result<([f64; 3], [f64; 3])> {
        let d_min = self.min_distance(f);
        let base = self
            .distance_m
            .unwrap_or(5.0 * f.subject_radius_m)
            .max(d_min);
        let mut dist = base;
        if self.occlusion_close_s > 0.0 && self.kind != "track" {
            // Fraction of the recent window in which the subject was hidden from the base
            // position; fully hidden for the whole window = halfway to the minimum distance.
            let n = 4;
            let hidden = (0..=n)
                .filter(|k| {
                    let s = t - self.occlusion_close_s * (*k as f64) / n as f64;
                    self.place(s, base, f)
                        .is_ok_and(|(eye, _)| (f.occluded)(s, eye, (f.actor_at)(s)))
                })
                .count() as f64
                / (n + 1) as f64;
            let k = (hidden * hidden * (3.0 - 2.0 * hidden)).clamp(0.0, 1.0);
            dist = base + (d_min - base) * 0.5 * k;
        }
        self.place(t, dist, f)
    }
}

/// One keyframe of a camera path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CameraKey {
    pub t: f64,
    pub eye: [f64; 3],
    pub target: [f64; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focal_length_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_distance_m: Option<f64>,
}

/// Keyframed camera path (`camera_paths[]`), interpolated with centripetal Catmull-Rom.
/// Optics and grade not given per key come from the camera named by `camera`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CameraPathDesc {
    pub name: String,
    /// Camera whose lens, aperture, time of day and grade the path uses.
    pub camera: String,
    pub keys: Vec<CameraKey>,
}

/// Validate actors, camera paths and their references (`camera_names` = the world's cameras).
pub fn validate(
    actors: &[ActorDesc],
    paths: &[CameraPathDesc],
    camera_names: &[&str],
) -> Result<()> {
    let mut ids = std::collections::HashSet::new();
    for a in actors {
        ensure!(ids.insert(a.id.as_str()), "duplicate actor id `{}`", a.id);
        ensure!(!a.model.is_empty(), "actor `{}` needs a model", a.id);
        ensure!(
            a.position.iter().all(|v| v.is_finite()),
            "actor `{}` position must be finite",
            a.id
        );
        ensure!(
            a.scale.is_finite() && a.scale > 0.0,
            "actor `{}` scale must be positive",
            a.id
        );
        if let Some(s) = a.size_m {
            ensure!(
                s.is_finite() && s > 0.0,
                "actor `{}` size_m must be positive",
                a.id
            );
        }
        if let Some(p) = &a.path {
            ensure!(!p.keys.is_empty(), "actor `{}` path needs keys", a.id);
            ensure!(
                p.keys.windows(2).all(|w| w[1].t > w[0].t),
                "actor `{}` path keys must have increasing t",
                a.id
            );
        }
        for k in a.materials.keys() {
            ensure!(
                k == "*" || k.parse::<usize>().is_ok(),
                "actor `{}` materials key `{k}` must be `*` or a part index",
                a.id
            );
        }
    }
    let mut look_targets: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    for a in actors {
        if let Some(la) = &a.look_at {
            la.validate(&a.id)?;
            ensure!(
                ids.contains(la.target.as_str()),
                "actor `{}` look_at targets unknown actor `{}`",
                a.id,
                la.target
            );
            look_targets.insert(a.id.as_str(), la.target.as_str());
        }
    }
    for &start in look_targets.keys() {
        let mut seen = std::collections::HashSet::new();
        let mut cur = Some(start);
        while let Some(id) = cur {
            ensure!(
                seen.insert(id),
                "actor `{start}` look_at forms a target cycle involving `{id}`"
            );
            cur = look_targets.get(id).copied();
        }
    }
    let mut names = std::collections::HashSet::new();
    for p in paths {
        ensure!(
            names.insert(p.name.as_str()),
            "duplicate camera path `{}`",
            p.name
        );
        ensure!(
            camera_names.contains(&p.camera.as_str()),
            "camera path `{}` names unknown camera `{}`",
            p.name,
            p.camera
        );
        ensure!(
            p.keys.len() >= 2,
            "camera path `{}` needs at least two keys",
            p.name
        );
        ensure!(
            p.keys.windows(2).all(|w| w[1].t > w[0].t),
            "camera path `{}` keys must have increasing t",
            p.name
        );
    }
    Ok(())
}

/// Centripetal Catmull-Rom through `p0..p3` at `u` in [0, 1] between `p1` and `p2`.
pub fn catmull_rom(p: [[f64; 3]; 4], u: f64) -> [f64; 3] {
    let d = |a: [f64; 3], b: [f64; 3]| {
        ((0..3).map(|i| (b[i] - a[i]).powi(2)).sum::<f64>())
            .sqrt()
            .powf(0.5)
            .max(1e-6)
    };
    let t0 = 0.0;
    let t1 = t0 + d(p[0], p[1]);
    let t2 = t1 + d(p[1], p[2]);
    let t3 = t2 + d(p[2], p[3]);
    let t = t1 + (t2 - t1) * u;
    let lerp = |a: [f64; 3], b: [f64; 3], ta: f64, tb: f64| -> [f64; 3] {
        let w = (t - ta) / (tb - ta);
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * w)
    };
    let a1 = lerp(p[0], p[1], t0, t1);
    let a2 = lerp(p[1], p[2], t1, t2);
    let a3 = lerp(p[2], p[3], t2, t3);
    let b1 = lerp(a1, a2, t0, t2);
    let b2 = lerp(a2, a3, t1, t3);
    lerp(b1, b2, t1, t2)
}

/// Sample a keyed curve at `t` (clamped to the key range): `get(i)` is key `i`'s point. Ends
/// repeat the first/last key so the curve passes through every key.
pub fn sample_keys(times: &[f64], get: impl Fn(usize) -> [f64; 3], t: f64) -> [f64; 3] {
    let n = times.len();
    if n == 1 || t <= times[0] {
        return get(0);
    }
    if t >= times[n - 1] {
        return get(n - 1);
    }
    let i = times.windows(2).position(|w| t < w[1]).unwrap_or(n - 2);
    let u = (t - times[i]) / (times[i + 1] - times[i]);
    let at = |k: isize| get(k.clamp(0, n as isize - 1) as usize);
    let i = i as isize;
    catmull_rom([at(i - 1), at(i), at(i + 1), at(i + 2)], u)
}

/// Linear interpolation of an optional scalar over the keys (keys without it are skipped).
pub fn sample_scalar(times: &[f64], values: &[Option<f64>], t: f64) -> Option<f64> {
    let pts: Vec<(f64, f64)> = times
        .iter()
        .zip(values)
        .filter_map(|(t, v)| v.map(|v| (*t, v)))
        .collect();
    let first = *pts.first()?;
    if t <= first.0 {
        return Some(first.1);
    }
    for w in pts.windows(2) {
        if t < w[1].0 {
            let u = (t - w[0].0) / (w[1].0 - w[0].0);
            return Some(w[0].1 + (w[1].1 - w[0].1) * u);
        }
    }
    pts.last().map(|p| p.1)
}

impl CameraPathDesc {
    pub fn duration(&self) -> f64 {
        self.keys.last().map_or(0.0, |k| k.t) - self.keys.first().map_or(0.0, |k| k.t)
    }
    /// `(eye, target, focal_length_mm, focus_distance_m)` at path time `t` (from the first key).
    pub fn sample(&self, t: f64) -> ([f64; 3], [f64; 3], Option<f64>, Option<f64>) {
        let t = self.keys[0].t + t;
        let times: Vec<f64> = self.keys.iter().map(|k| k.t).collect();
        let eye = sample_keys(&times, |i| self.keys[i].eye, t);
        let target = sample_keys(&times, |i| self.keys[i].target, t);
        let focal: Vec<Option<f64>> = self.keys.iter().map(|k| k.focal_length_mm).collect();
        let focus: Vec<Option<f64>> = self.keys.iter().map(|k| k.focus_distance_m).collect();
        (
            eye,
            target,
            sample_scalar(&times, &focal, t),
            sample_scalar(&times, &focus, t),
        )
    }
}

impl ActorPathDesc {
    /// `(position, rotation_deg override, tangent)` at time `t` (looping wraps over the range).
    pub fn sample(&self, t: f64) -> ([f64; 3], Option<[f64; 3]>, [f64; 3]) {
        let times: Vec<f64> = self.keys.iter().map(|k| k.t).collect();
        let (t0, t1) = (times[0], *times.last().unwrap());
        let t = if self.looping && t1 > t0 {
            t0 + (t - t0).rem_euclid(t1 - t0)
        } else {
            t
        };
        let pos = sample_keys(&times, |i| self.keys[i].position, t);
        let eps = ((t1 - t0) * 1e-3).max(1e-3);
        let a = sample_keys(&times, |i| self.keys[i].position, t - eps);
        let b = sample_keys(&times, |i| self.keys[i].position, t + eps);
        let tangent = std::array::from_fn(|i| b[i] - a[i]);
        let rots: Vec<Option<[f64; 3]>> = self.keys.iter().map(|k| k.rotation_deg).collect();
        let rot = if rots.iter().all(Option::is_some) {
            Some(sample_keys(&times, |i| rots[i].unwrap(), t))
        } else {
            None
        };
        (pos, rot, tangent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catmull_rom_passes_through_keys_and_is_smooth() {
        let times = [0.0, 1.0, 2.0, 3.0];
        let pts = [
            [0.0, 0.0, 0.0],
            [10.0, 2.0, 0.0],
            [20.0, 0.0, 5.0],
            [30.0, 1.0, 5.0],
        ];
        for (i, &t) in times.iter().enumerate() {
            let p = sample_keys(&times, |k| pts[k], t);
            assert!(
                (0..3).all(|c| (p[c] - pts[i][c]).abs() < 1e-9),
                "key {i}: {p:?}"
            );
        }
        // Velocity is continuous across a key (finite-difference both sides).
        let v = |t: f64| {
            let a = sample_keys(&times, |k| pts[k], t - 1e-4);
            let b = sample_keys(&times, |k| pts[k], t + 1e-4);
            (b[0] - a[0]) / 2e-4
        };
        // Centripetal parameterisation keeps the tangent direction continuous; the per-segment
        // speed may differ by the chord-length ratio, so compare within that tolerance.
        let (l, r) = (v(1.0 - 1e-3), v(1.0 + 1e-3));
        assert!(
            l > 0.0 && r > 0.0 && (l - r).abs() < 0.3 * l.max(r),
            "velocity jump {l} vs {r}"
        );
        assert_eq!(sample_keys(&times, |k| pts[k], -5.0), pts[0]);
        assert_eq!(sample_keys(&times, |k| pts[k], 9.0), pts[3]);
    }

    #[test]
    fn camera_path_samples_and_validates() {
        let path: CameraPathDesc = serde_json::from_value(serde_json::json!({
            "name": "flyby", "camera": "hero",
            "keys": [
                {"t": 0, "eye": [0, 3000, 0], "target": [0, 2500, -1000], "focal_length_mm": 35},
                {"t": 4, "eye": [400, 3050, -200], "target": [0, 2500, -1000], "focal_length_mm": 85}
            ]
        }))
        .unwrap();
        let (eye, _, f, focus) = path.sample(2.0);
        assert!(eye[0] > 0.0 && eye[0] < 400.0);
        assert!((f.unwrap() - 60.0).abs() < 1e-9);
        assert!(focus.is_none());
        assert_eq!(path.duration(), 4.0);
        assert!(validate(&[], std::slice::from_ref(&path), &["hero"]).is_ok());
        assert!(validate(&[], std::slice::from_ref(&path), &["other"]).is_err());
    }

    #[test]
    fn actor_paths_loop_and_report_tangent() {
        let p = ActorPathDesc {
            keys: vec![
                ActorKey {
                    t: 0.0,
                    position: [0.0, 0.0, 0.0],
                    rotation_deg: None,
                },
                ActorKey {
                    t: 1.0,
                    position: [10.0, 0.0, 0.0],
                    rotation_deg: None,
                },
                ActorKey {
                    t: 2.0,
                    position: [20.0, 0.0, 0.0],
                    rotation_deg: None,
                },
            ],
            looping: true,
            orient_to_path: true,
        };
        let (a, rot, tan) = p.sample(0.5);
        let (b, _, _) = p.sample(2.5);
        assert!(rot.is_none());
        assert!(tan[0] > 0.0);
        assert!((a[0] - b[0]).abs() < 1e-9);
    }

    #[test]
    fn rig_keeps_subject_in_safe_frame_and_closes_in_when_occluded() {
        let rig: CameraRigDesc =
            serde_json::from_value(serde_json::json!({"kind": "chase", "actor": "d"})).unwrap();
        let at = |t: f64| [t * 20.0, 100.0, 0.0];
        let clear = |_: f64, _: [f64; 3], _: [f64; 3]| false;
        let f = RigFrame {
            fov_y_rad: 0.4,
            aspect: 16.0 / 9.0,
            subject_radius_m: 8.0,
            actor_at: &at,
            occluded: &clear,
        };
        let (eye, target) = rig.pose(2.0, &f).unwrap();
        let d = ((eye[0] - target[0]).powi(2) + (eye[2] - target[2]).powi(2)).sqrt();
        // Default 5 radii, but never closer than the safe-frame fit (8 / sin(0.8 * 0.2)).
        let d_min = 8.0 / (0.16f64).sin();
        assert!(
            d >= d_min - 1e-6 && (d - 40f64.max(d_min)).abs() < 1e-6,
            "distance {d}"
        );
        assert!(eye[0] < target[0], "chase sits behind the travel direction");
        let hidden = |_: f64, _: [f64; 3], _: [f64; 3]| true;
        let wide = CameraRigDesc {
            distance_m: Some(150.0),
            ..rig.clone()
        };
        let f2 = RigFrame {
            occluded: &hidden,
            ..f
        };
        let (eye2, t2) = wide.pose(2.0, &f2).unwrap();
        let d2 = ((eye2[0] - t2[0]).powi(2) + (eye2[2] - t2[2]).powi(2)).sqrt();
        assert!(
            d2 < 150.0 && d2 >= wide.min_distance(&f2) - 1e-6,
            "closed in to {d2}"
        );
    }

    #[test]
    fn clouds_desc_parses_names_and_rejects_bad_ranges() {
        let c: CloudsDesc = serde_json::from_value(serde_json::json!({
            "altitude_m": [2200, 3000], "coverage": 0.85, "cloud_type": "stratocumulus",
            "quality": {"march_scale": 0.5}, "shadows": {"strength": 0.8}
        }))
        .unwrap();
        assert_eq!(c.type_value().unwrap(), Some(0.5));
        assert!(c.validate().is_ok());
        let bad = CloudsDesc {
            altitude_m: [3000.0, 2000.0],
            ..c.clone()
        };
        assert!(bad.validate().is_err());
        let bad = CloudsDesc {
            coverage: Some(1.5),
            ..c.clone()
        };
        assert!(bad.validate().is_err());
        let bad = CloudsDesc {
            cloud_type: Some(serde_json::json!("nimbus")),
            ..c
        };
        assert!(bad.validate().is_err());
    }

    #[test]
    fn actor_look_at_ranges_agree_between_world_schema_validator_and_solver() {
        use serde_json::json;

        let base = json!({
            "schema": "agf-world/0.1", "id": "look-at-bounds",
            "terrain": { "size_m": 256, "resolution": 65, "seed": 1 },
            "actors": [
                {"id":"dragon", "model":"dragon.glb", "position":[0,0,10]},
                {"id":"hero", "model":"hero.glb", "position":[0,0,0],
                 "look_at":{"target":"dragon", "give_up_pitch_deg":180}}
            ]
        });
        for (field, accepted, rejected) in [
            ("tick_hz", vec![json!(0.5), json!(240)], vec![json!(0), json!(240.01)]),
            ("smooth_s", vec![json!(0), json!(61)], vec![json!(-0.01)]),
            ("weight", vec![json!(0), json!(1)], vec![json!(-0.01), json!(1.01)]),
            ("max_yaw_deg", vec![json!(0.01), json!(180)], vec![json!(0), json!(180.01)]),
            ("max_pitch_deg", vec![json!(0.01), json!(180)], vec![json!(0), json!(180.01)]),
            ("max_pitch_up_deg", vec![json!(0.01), json!(180)], vec![json!(0), json!(180.01)]),
            ("max_pitch_down_deg", vec![json!(0.01), json!(180)], vec![json!(0), json!(180.01)]),
            ("give_up_yaw_deg", vec![json!(60), json!(180)], vec![json!(59.99), json!(180.01)]),
            ("give_up_pitch_deg", vec![json!(80), json!(180)], vec![json!(79.99), json!(180.01)]),
            ("target", vec![json!("dragon")], vec![json!("unknown")]),
        ] {
            for (values, valid) in [(accepted, true), (rejected, false)] {
                for value in values {
                    let mut world = base.clone();
                    let look = &mut world["actors"][1]["look_at"];
                    if field == "give_up_pitch_deg" {
                        look["max_pitch_down_deg"] = json!(80);
                    }
                    look[field] = value.clone();
                    let actors: Vec<ActorDesc> = serde_json::from_value(world["actors"].clone()).unwrap();
                    assert_eq!(validate(&actors, &[], &[]).is_ok(), valid, "validator: {field}={value}");
                    let loaded = crate::world::load_world_bytes(&serde_json::to_vec(&world).unwrap());
                    assert_eq!(loaded.is_ok(), valid, "loader: {field}={value}: {:#?}", loaded.err());
                    if valid {
                        actors[1].look_at.as_ref().unwrap().to_look_at_params().validate().unwrap();
                    }
                }
            }
        }
    }

    #[test]
    fn actor_look_at_schema_and_validation() {
        let minimal: ActorLookAtDesc =
            serde_json::from_value(serde_json::json!({ "target": "dragon" })).unwrap();
        assert_eq!(minimal.target, "dragon");
        assert_eq!(minimal.bone, None);
        assert_eq!(minimal.offset, [0.0, 0.0, 0.0]);
        assert_eq!(minimal.max_yaw_deg, 60.0);
        assert_eq!(minimal.max_pitch_deg, 60.0);
        assert_eq!(minimal.smooth_s, 0.35);
        assert_eq!(minimal.weight, 1.0);
        let params = minimal.to_look_at_params();
        assert_eq!(params.weights, [0.0, 0.35, 0.65]);
        assert_eq!(params.max_yaw_deg, 60.0);
        assert_eq!(params.max_pitch_up_deg, 60.0);
        assert_eq!(params.max_pitch_down_deg, 60.0);
        assert_eq!(params.weight, 1.0);
        params.validate().unwrap();

        let mk = |id: &str, look_at: Option<serde_json::Value>| -> ActorDesc {
            let mut v = serde_json::json!({
                "id": id,
                "model": "m.glb",
                "position": [0, 0, 0]
            });
            if let Some(la) = look_at {
                v["look_at"] = la;
            }
            serde_json::from_value(v).unwrap()
        };

        // Valid hero -> dragon with bone, offset, clamps, smoothing, weight.
        let actors = vec![
            mk("dragon", None),
            mk(
                "hero",
                Some(serde_json::json!({
                    "target": "dragon",
                    "bone": "head",
                    "offset": [0.0, 0.4, 0.0],
                    "max_yaw_deg": 55.0,
                    "max_pitch_deg": 45.0,
                    "smooth_s": 0.4,
                    "weight": 0.85
                })),
            ),
        ];
        validate(&actors, &[], &[]).unwrap();

        // Unknown target rejected.
        let missing = vec![mk("hero", Some(serde_json::json!({ "target": "ghost" })))];
        assert!(validate(&missing, &[], &[]).is_err());

        let link = |id: &str, target: &str| mk(id, Some(serde_json::json!({ "target": target, "bone": "head" })));
        let chain = [link("a", "b"), link("b", "c"), mk("c", None)];
        validate(&chain, &[], &[]).unwrap();
        let self_ref = [link("a", "a")];
        assert!(validate(&self_ref, &[], &[]).unwrap_err().to_string().contains("cannot target itself"));
        let cycle = [link("a", "b"), link("b", "c"), link("c", "a")];
        assert!(validate(&cycle, &[], &[]).unwrap_err().to_string().contains("target cycle"));

        // Out-of-range values rejected.
        for bad_la in [
            serde_json::json!({ "target": "dragon", "max_yaw_deg": 200.0 }),
            serde_json::json!({ "target": "dragon", "max_pitch_deg": -5.0 }),
            serde_json::json!({ "target": "dragon", "weight": 1.2 }),
            serde_json::json!({ "target": "dragon", "smooth_s": -0.1 }),
            serde_json::json!({ "target": "dragon", "bone": "   " }),
        ] {
            let bad = vec![mk("dragon", None), mk("hero", Some(bad_la))];
            assert!(validate(&bad, &[], &[]).is_err());
        }

        // Unknown field rejected by serde.
        assert!(
            serde_json::from_value::<ActorLookAtDesc>(serde_json::json!({
                "target": "dragon",
                "bogus": 1
            }))
            .is_err()
        );

        // Full world JSON schema + loader validation (valid & invalid).
        let world_json = serde_json::json!({
            "schema": "agf-world/0.1",
            "id": "lookat-schema-test",
            "terrain": { "size_m": 256, "resolution": 65, "seed": 1 },
            "actors": [
                { "id": "dragon", "model": "wyvern_rig_4k.glb", "position": [0, 10, 20] },
                {
                    "id": "hero",
                    "model": "fighter_hero_rig_4k.glb",
                    "position": [0, 0, 0],
                    "look_at": {
                        "target": "dragon",
                        "bone": "head",
                        "offset": [0, 0.2, 0],
                        "max_yaw_deg": 60,
                        "max_pitch_deg": 60,
                        "smooth_s": 0.35,
                        "weight": 1.0
                    }
                }
            ]
        });
        let w = crate::world::load_world_bytes(&serde_json::to_vec(&world_json).unwrap()).unwrap();
        assert_eq!(w.actors.len(), 2);
        assert!(w.actors[0].look_at.is_none());
        assert_eq!(w.actors[1].look_at.as_ref().unwrap().target, "dragon");

        // Schema rejects unknown field inside actors[].look_at.
        let mut bad_world = world_json;
        bad_world["actors"][1]["look_at"]["unknown_key"] = serde_json::json!(true);
        assert!(crate::world::load_world_bytes(&serde_json::to_vec(&bad_world).unwrap()).is_err());
    }
}
