//! Bone sockets and attachments (ADR-026).
//!
//! A *socket* is a named frame on a character's bone (manifest data: bone name and a local
//! offset). A *grip* is a frame on a prop (where a hand holds it, where a helmet sits), in the
//! prop's own model space. An attached prop is placed at
//! `parent placement * bone world (scale removed) * socket offset * grip^-1`, so props stay
//! reusable across characters and the same prop can sit in several sockets (sword in hand or
//! sheathed at the hip are two sockets).
//!
//! Attachments are ordinary shapes: they cast and receive shadows like any other model, and
//! [`update`] moves them every frame from the parent's CPU pose (the same `Rig::pose` the
//! renderer's joint palette uses, so they follow the skinned bone exactly).
use crate::{Shape, animation::Rig};
use anyhow::{Context, Result};
use glam::{EulerRot, Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A local frame: translation (metres), rotation (XYZ Euler degrees) and uniform scale.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    #[serde(default)]
    pub translation: [f32; 3],
    #[serde(default)]
    pub rotation_deg: [f32; 3],
    #[serde(default = "one")]
    pub scale: f32,
}
fn one() -> f32 {
    1.0
}
impl Default for Frame {
    fn default() -> Self {
        Self { translation: [0.0; 3], rotation_deg: [0.0; 3], scale: 1.0 }
    }
}
impl Frame {
    pub fn matrix(&self) -> Mat4 {
        let [x, y, z] = self.rotation_deg.map(f32::to_radians);
        Mat4::from_scale_rotation_translation(Vec3::splat(self.scale), Quat::from_euler(EulerRot::XYZ, x, y, z), Vec3::from(self.translation))
    }
}

/// A socket on a bone (manifest `sockets.<name>`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SocketDesc {
    pub bone: String,
    #[serde(flatten)]
    pub offset: Frame,
}

/// An attachment request (`attach: [{socket, model}]` on placements and actors).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttachDesc {
    pub socket: String,
    /// Prop model (path or library id, resolved like the parent's model).
    pub model: String,
    /// Prop grip frame; omitted: the prop's manifest `grip`, else its origin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grip: Option<Frame>,
}

pub const SOCKETS_SCHEMA: &str = "agf-sockets/0.1";
pub const GRIPS_SCHEMA: &str = "agf-grips/0.1";

/// A character's sockets as a standalone file (`agf-sockets/0.1`); the same map is the
/// `sockets` field of a library manifest entry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SocketSet {
    pub schema: String,
    #[serde(default)]
    pub asset: String,
    pub sockets: BTreeMap<String, SocketDesc>,
    #[serde(default)]
    pub notes: Vec<String>,
}

/// Prop grip frames as a standalone file (`agf-grips/0.1`), keyed by prop id; the same frame
/// is the `grip` field of a library manifest entry. Convention: origin at the held point, +Y
/// along the prop's main axis away from the hand (blade, shield top, helmet crown), +Z its
/// front (sword edge side, shield face, helmet front).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GripSet {
    pub schema: String,
    pub grips: BTreeMap<String, Frame>,
    #[serde(default)]
    pub notes: Vec<String>,
}

/// A named surface point on a model (manifest `anchors`), e.g. where a creature perches on a
/// roof ridge: model-space position and outward normal. World loaders transform it with the
/// model's placement and hand the height to the perching actor's foot IK.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Anchor {
    pub name: String,
    pub position: [f32; 3],
    #[serde(default = "up")]
    pub normal: [f32; 3],
}
fn up() -> [f32; 3] {
    [0.0, 1.0, 0.0]
}
impl Anchor {
    /// World position and normal under `model` (the placement's world matrix).
    pub fn world(&self, model: Mat4) -> (Vec3, Vec3) {
        (model.transform_point3(Vec3::from(self.position)), model.transform_vector3(Vec3::from(self.normal)).normalize_or(Vec3::Y))
    }
}

/// A socket resolved against a rig.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Socket {
    pub bone: usize,
    pub offset: Mat4,
}

/// Resolve socket `name` of `sockets` against `rig`. Fails clearly for an unknown socket or a
/// bone the rig does not have.
pub fn resolve(rig: &Rig, sockets: &BTreeMap<String, SocketDesc>, name: &str) -> Result<Socket> {
    let d = sockets.get(name).with_context(|| {
        format!("SOCKET_UNKNOWN: socket `{name}` is not defined (have: {})", sockets.keys().cloned().collect::<Vec<_>>().join(", "))
    })?;
    let bone = rig.nodes.iter().position(|n| n.name == d.bone).with_context(|| {
        format!("SOCKET_BONE_MISSING: socket `{name}` names bone `{}`, which is not in the rig ({} nodes)", d.bone, rig.nodes.len())
    })?;
    anyhow::ensure!(d.offset.scale.is_finite() && d.offset.scale > 0.0, "socket `{name}` scale must be positive");
    Ok(Socket { bone, offset: d.offset.matrix() })
}

/// The bone's scene-space frame with its scale removed (rigs may carry a normalising scale).
pub fn bone_frame(world: &[Mat4], bone: usize) -> Mat4 {
    let (_, r, t) = world[bone].to_scale_rotation_translation();
    Mat4::from_rotation_translation(r.normalize(), t)
}

/// Map from a rigged mesh's scene space to its shape's placement space (identity when the
/// shape bounds equal the mesh bounds).
pub fn mesh_to_shape(shape: &Shape, rig: &Rig) -> Mat4 {
    let lo = Vec3::from(shape.min);
    let ext = Vec3::from(shape.max) - lo;
    Mat4::from_translation(lo) * Mat4::from_scale(ext) * rig.normalize
}

/// World transform of a prop in `socket` of `parent` at the given parent world matrices.
pub fn transform(parent: &Shape, rig: &Rig, world: &[Mat4], socket: &Socket, grip: Mat4) -> Mat4 {
    parent.placement.model * mesh_to_shape(parent, rig) * bone_frame(world, socket.bone) * socket.offset * grip.inverse()
}

/// One live attachment: shape indices of the parent and the prop, the socket and the prop's
/// grip frame (prop model space).
#[derive(Clone, Debug)]
pub struct Attachment {
    pub parent: usize,
    pub shape: usize,
    pub socket: Socket,
    pub grip: Mat4,
}

/// Move every attachment to its socket at time `seconds` (parents posed once each).
pub fn update(shapes: &mut [Shape], attachments: &[Attachment], seconds: f32) {
    let mut cache: BTreeMap<usize, Vec<Mat4>> = BTreeMap::new();
    for a in attachments {
        let Some(parent) = shapes.get(a.parent) else { continue };
        let Some(rig) = parent.placement.mesh.as_ref().and_then(|m| m.rig.as_ref()) else { continue };
        let world = cache.entry(a.parent).or_insert_with(|| rig.world(&rig.pose(parent.placement.playback, seconds)));
        let m = transform(parent, rig, world, &a.socket, a.grip);
        if let Some(s) = shapes.get_mut(a.shape) {
            s.placement.model = m;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Placement, animation::*, synthetic_rig::winged};
    use std::sync::Arc;

    fn sockets() -> BTreeMap<String, SocketDesc> {
        let mut s = BTreeMap::new();
        s.insert("hand".into(), SocketDesc { bone: "j10".into(), offset: Frame { translation: [0.1, 0.0, 0.0], rotation_deg: [0.0, 90.0, 0.0], scale: 1.0 } });
        s.insert("bad".into(), SocketDesc { bone: "no_such_bone".into(), offset: Frame::default() });
        s
    }

    fn shape(mesh: Arc<crate::mesh::Mesh>) -> Shape {
        Shape { placement: Placement { mesh: Some(mesh.clone()), model: Mat4::from_translation(Vec3::new(5.0, 0.0, 0.0)), ..Default::default() }, min: mesh.bounds[0], max: mesh.bounds[1], color: [1.0; 4], object: None, cell: None }
    }

    #[test]
    fn attachment_follows_an_animated_bone() {
        let (mut rig, ids) = winged();
        let wrist = ids.wing_l[2];
        // A clip rotating the elbow: the wrist (and anything in its socket) swings.
        let elbow = ids.wing_l[1];
        let q = Quat::from_rotation_y(1.0);
        rig.clips.push(Clip {
            name: "swing".into(),
            duration: 1.0,
            curves: vec![Curve { node: elbow, property: Property::Rotation, interpolation: Interpolation::Linear, times: vec![0.0, 1.0], values: vec![Vec4Like::id(), Vec4Like::q(q)] }],
        });
        let socket = resolve(&rig, &sockets(), "hand").unwrap();
        assert_eq!(socket.bone, wrist);
        let mesh = Arc::new(crate::mesh::Mesh { rig: Some(rig), parts: vec![], bounds: [[0.0; 3], [1.0; 3]], ..Default::default() });
        let mut s = shape(mesh.clone());
        s.placement.playback = Some(Playback { clip: 0, speed: 1.0, looping: false, start: 0.0 });
        let prop = Shape { placement: Placement::default(), min: [0.0; 3], max: [1.0; 3], color: [1.0; 4], object: None, cell: None };
        let mut shapes = vec![s, prop];
        let grip = Mat4::from_translation(Vec3::new(0.0, 0.2, 0.0));
        let att = [Attachment { parent: 0, shape: 1, socket, grip }];
        let rig = mesh.rig.as_ref().unwrap();
        for t in [0.0f32, 0.5, 1.0] {
            update(&mut shapes, &att, t);
            let w = rig.world(&rig.pose(shapes[0].placement.playback, t));
            // The prop's grip point sits at the socket: wrist + offset, in the parent's frame.
            let grip_world = shapes[1].placement.model.transform_point3(Vec3::new(0.0, 0.2, 0.0));
            let expect = Mat4::from_translation(Vec3::new(5.0, 0.0, 0.0)).transform_point3(w[wrist].transform_point3(Vec3::new(0.1, 0.0, 0.0)));
            assert!(grip_world.distance(expect) < 1e-4, "t={t}: {grip_world} vs {expect}");
        }
        // It moved.
        update(&mut shapes, &att, 0.0);
        let a = shapes[1].placement.model.w_axis;
        update(&mut shapes, &att, 1.0);
        assert!(a.distance(shapes[1].placement.model.w_axis) > 0.1);
    }

    #[test]
    fn unknown_bone_or_socket_fails_clearly() {
        let (rig, _) = winged();
        let e = format!("{:#}", resolve(&rig, &sockets(), "bad").unwrap_err());
        assert!(e.contains("SOCKET_BONE_MISSING") && e.contains("no_such_bone"), "{e}");
        let e = format!("{:#}", resolve(&rig, &sockets(), "belt").unwrap_err());
        assert!(e.contains("SOCKET_UNKNOWN") && e.contains("hand"), "{e}");
    }

    /// Quaternion helpers for curve values.
    struct Vec4Like;
    impl Vec4Like {
        fn id() -> glam::Vec4 {
            glam::Vec4::W
        }
        fn q(q: Quat) -> glam::Vec4 {
            glam::Vec4::from_array(q.to_array())
        }
    }
}
