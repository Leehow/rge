use crate::animation::{Clip, Curve, Interpolation, Pose, Property, Rig};
use anyhow::{Context, Result, bail, ensure};
use glam::{Quat, Vec4};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const CLIP_SCHEMA: &str = "agf-perch-act-clip/0.1";

/// Which perched act a clip represents.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PerchActKind {
    Crouch,
    LookAround,
    HeadScratch,
    HeadShake,
}

impl PerchActKind {
    pub const ALL: [Self; 4] = [
        Self::Crouch,
        Self::LookAround,
        Self::HeadScratch,
        Self::HeadShake,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Crouch => "crouch",
            Self::LookAround => "look_around",
            Self::HeadScratch => "head_scratch",
            Self::HeadShake => "head_shake",
        }
    }
}

/// Anatomy-driven choice of scratching effector for [`PerchActKind::HeadScratch`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScratchEffector {
    /// Hind foot reaches the lowered cheek/jaw after shifting weight onto the stance foot.
    HindFootLeft,
    /// Wing thumb/wrist claw reaches the head when the hind leg cannot reach within limb limits.
    WingThumbLeft,
}

/// Anatomy measurements recorded into a clip so reviewers and lints see why an effector was chosen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScratchAnatomy {
    pub effector: ScratchEffector,
    /// Two-bone hind-leg reach (rig units).
    pub hind_leg_reach: f32,
    /// Distance from hip to comfortably curled cheek target (rig units).
    pub hip_to_curled_cheek: f32,
    /// Ratio `hip_to_curled_cheek / hind_leg_reach`.
    pub hind_reach_ratio: f32,
    /// Two-bone wing-arm reach (shoulder to wrist/thumb claw, rig units).
    pub wing_arm_reach: f32,
    /// Distance from shoulder to head (rig units).
    pub shoulder_to_head: f32,
    /// Whether eyelid nodes were found on the rig (`eyes half-closed if lids`).
    pub has_eyelids: bool,
    pub eyelid_nodes: Vec<String>,
    pub stroke_hz: f32,
    pub stroke_count: usize,
    pub weight_shift_s: [f32; 2],
    pub contact_window_s: [f32; 2],
    pub foot_lift_s: f32,
    pub foot_down_s: f32,
}

/// A named phase or contact marker stored alongside clip curves (for events, plots, and strips).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PhaseMarker {
    pub time_s: f32,
    pub label: String,
    pub kind: MarkerKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkerKind {
    Phase,
    WeightShift,
    FootLift,
    FootDown,
    ClawContactStart,
    ClawStrokePeak,
    ClawContactEnd,
    HoldStart,
    HoldEnd,
    ShakePeak,
}

/// Time interval during which a foot (`0 = left`, `1 = right`) is planted on the perch surface.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlantedWindow {
    pub foot: usize,
    pub start_s: f32,
    pub end_s: f32,
}

/// One serialized animation curve keyed by glTF node name (portable across reloads/re-exports).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NamedTrack {
    pub node: String,
    pub property: Property,
    pub interpolation: Interpolation,
    pub times: Vec<f32>,
    pub values: Vec<[f32; 4]>,
}

/// Standalone perched-act clip data (`agf-perch-act-clip/0.1`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PerchActClip {
    pub schema: String,
    pub name: String,
    pub act: PerchActKind,
    pub asset: String,
    pub skeleton_map: String,
    pub duration_s: f32,
    pub sample_hz: f32,
    pub looping: bool,
    /// Perch surface height in rig space (along `map.up`) that the clip's feet stand on.
    pub ground_y_rig: f32,
    /// Stance spots `[left, right]` in rig space (on `ground_y_rig`) at the settled perch pose.
    pub stance_rig: Vec<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scratch_anatomy: Option<ScratchAnatomy>,
    pub planted_windows: Vec<PlantedWindow>,
    pub markers: Vec<PhaseMarker>,
    pub tracks: Vec<NamedTrack>,
}

impl PerchActClip {
    pub fn from_json(bytes: &[u8]) -> Result<Self> {
        let clip: Self = serde_json::from_slice(bytes).context("parse perch act clip")?;
        ensure!(
            clip.schema == CLIP_SCHEMA,
            "unsupported clip schema {}",
            clip.schema
        );
        ensure!(
            clip.duration_s > 0.0 && clip.duration_s.is_finite(),
            "bad clip duration"
        );
        ensure!(!clip.tracks.is_empty(), "clip has no tracks");
        Ok(clip)
    }

    pub fn to_json_pretty(&self) -> Result<String> {
        Ok(serde_json::to_string_pretty(self)? + "\n")
    }

    /// Compile this named-joint clip into an [`crate::animation::Clip`] bound to `rig`'s node indices.
    pub fn to_rig_clip(&self, rig: &Rig) -> Result<Clip> {
        let mut by_name: BTreeMap<&str, usize> = BTreeMap::new();
        for (i, n) in rig.nodes.iter().enumerate() {
            if !n.name.is_empty() {
                by_name.insert(n.name.as_str(), i);
            }
        }
        let mut curves = Vec::with_capacity(self.tracks.len());
        for tr in &self.tracks {
            let Some(&node) = by_name.get(tr.node.as_str()) else {
                bail!("clip `{}` targets unknown node `{}`", self.name, tr.node);
            };
            ensure!(
                tr.times.len() == tr.values.len() && !tr.times.is_empty(),
                "clip `{}` track `{}` has mismatched key counts",
                self.name,
                tr.node
            );
            curves.push(Curve {
                node,
                property: tr.property,
                interpolation: tr.interpolation,
                times: tr.times.clone(),
                values: tr.values.iter().copied().map(Vec4::from_array).collect(),
            });
        }
        Ok(Clip {
            name: self.name.clone(),
            duration: self.duration_s,
            curves,
        })
    }

    /// Evaluate the clip on `rig` at `time_s` using only [`Rig::sample_clip`] (no procedural driver).
    pub fn sample_pose_via_rig(&self, rig: &Rig, time_s: f32) -> Result<Pose> {
        let clip = self.to_rig_clip(rig)?;
        let mut temp_rig = rig.clone();
        temp_rig.driver = None;
        temp_rig.clips = vec![clip];
        let mut pose = temp_rig.rest_pose();
        temp_rig.sample_clip(0, time_s.clamp(0.0, self.duration_s), &mut pose);
        Ok(pose)
    }

    /// Write a pre-compiled [`Clip`] (from [`Self::to_rig_clip`]) directly into `pose` at `time_s`
    /// without cloning the [`Rig`], matching [`Rig::sample_clip`] semantics.
    pub fn sample_compiled_into(compiled: &Clip, time_s: f32, pose: &mut Pose) {
        let t = time_s.clamp(0.0, compiled.duration.max(0.0));
        for curve in &compiled.curves {
            let v = curve.sample(t);
            if let Some(n) = pose.0.get_mut(curve.node) {
                match curve.property {
                    Property::Translation => n.t = v.truncate(),
                    Property::Scale => n.s = v.truncate(),
                    Property::Rotation => n.r = Quat::from_array(v.to_array()).normalize(),
                }
            }
        }
    }
}
