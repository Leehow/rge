//! Independent perched-act clip data (`agf-perch-act-clip/0.1`) for winged creatures:
//! crouch, look-around with holds, anatomy-driven head scratch, and decaying roll head shake.
//!
//! Each act is authored as standalone, named-joint clip data ([`PerchActClip`]) that compiles
//! directly into an [`crate::animation::Clip`] for playback through [`crate::animation::Rig::sample_clip`] /
//! [`crate::clip_mix::ClipMix`] with no runtime dependency on the procedural flight driver.
//!
//! Nothing here hard-codes joint names or per-world constants: roles come from a resolved
//! [`crate::skeleton::SkeletonMap`], and limb reach / clearance / skull radius are measured
//! directly from the rig's rest geometry.

mod bake;
mod clip;
mod contact;
mod lint;
#[cfg(test)]
mod tests;

pub use bake::{PerchActConfig, PerchRigInfo, WingGeom, bake_perch_act, bake_perch_act_with_mesh};
pub(crate) use bake::scratch_stroke_schedule;
pub use clip::{
    CLIP_SCHEMA, MarkerKind, NamedTrack, PerchActClip, PerchActKind, PhaseMarker, PlantedWindow,
    ScratchAnatomy, ScratchEffector,
};
pub use contact::{
    FootContactSample, FootLevelGeom, FootLockPhaseTrace, SoleSearchStats, ToeGeom,
    measure_foot_mesh_contact,
};
pub(crate) use contact::SupportFoot;
pub use lint::{
    CrouchMetrics, LookAroundMetrics, PerchActLintLimits, PerchActLintReport, PerchActSample,
    ScratchMetrics, ShakeMetrics, head_snout_tip_rig, lint_perch_act, lint_perch_act_with_mesh,
};
