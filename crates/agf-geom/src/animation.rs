//! CPU reference for glTF node channels and normalized mesh joint matrices.
use glam::{Mat4, Quat, Vec3, Vec4};
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct Node {
    /// glTF node name (empty when unnamed); skeleton maps refer to joints by it.
    #[serde(default)]
    pub name: String,
    pub parent: Option<usize>,
    pub local: Mat4,
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Property {
    Translation,
    Rotation,
    Scale,
}
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interpolation {
    Step,
    Linear,
    Cubic,
}
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct Curve {
    pub node: usize,
    pub property: Property,
    pub interpolation: Interpolation,
    pub times: Vec<f32>,
    pub values: Vec<Vec4>,
}
impl Curve {
    pub fn sample(&self, t: f32) -> Vec4 {
        let cubic = self.interpolation == Interpolation::Cubic;
        let value = |i: usize| self.values[if cubic { 3 * i + 1 } else { i }];
        let next = self.times.partition_point(|x| *x <= t);
        if next == 0 {
            return value(0);
        }
        let i = next - 1;
        if next == self.times.len() || self.interpolation == Interpolation::Step {
            return value(i);
        }
        let dt = self.times[next] - self.times[i];
        let f = (t - self.times[i]) / dt;
        if self.interpolation == Interpolation::Linear {
            if self.property == Property::Rotation {
                let a = Quat::from_xyzw(value(i).x, value(i).y, value(i).z, value(i).w).normalize();
                let b = Quat::from_array(value(next).to_array()).normalize();
                return Vec4::from_array(a.slerp(b, f).normalize().to_array());
            }
            return value(i).lerp(value(next), f);
        }
        let f2 = f * f;
        let f3 = f2 * f;
        let result = (2. * f3 - 3. * f2 + 1.) * value(i)
            + (f3 - 2. * f2 + f) * dt * self.values[3 * i + 2]
            + (-2. * f3 + 3. * f2) * value(next)
            + (f3 - f2) * dt * self.values[3 * next];
        if self.property == Property::Rotation {
            result.normalize_or_zero()
        } else {
            result
        }
    }
}
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct Clip {
    pub name: String,
    pub duration: f32,
    pub curves: Vec<Curve>,
}
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct Rig {
    pub skinned: bool,
    pub nodes: Vec<Node>,
    pub order: Vec<usize>,
    pub bindings: Vec<(usize, Mat4)>,
    pub clips: Vec<Clip>,
    pub normalize: Mat4,
    pub denormalize: Mat4,
    /// Procedural / mixed pose source evaluated after the clip (ADR-026). A rig with a driver
    /// is owned by one actor (palettes are keyed by mesh identity).
    #[serde(skip)]
    pub driver: Option<std::sync::Arc<dyn PoseDriver>>,
    /// Secondary motion (cloth, hair, membranes): extra palette entries appended after the
    /// joints, driven from the posed skeleton (ADR-026, `soft.rs`).
    #[serde(skip)]
    pub soft: Option<std::sync::Arc<dyn SoftBody>>,
}

/// Extra skinning matrices computed from the posed skeleton each evaluation.
pub trait SoftBody: Send + Sync + std::fmt::Debug {
    /// Number of extra palette entries.
    fn count(&self) -> usize;
    /// The extra entries (mesh-normalised space, like the joint palette) for the posed `world`
    /// matrices and joint `palette` at `seconds`.
    fn extra(&self, rig: &Rig, world: &[Mat4], palette: &[Mat4], seconds: f32) -> Vec<Mat4>;
}

/// Local translation / rotation / scale of one node.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Trs {
    pub t: Vec3,
    pub r: Quat,
    pub s: Vec3,
}
impl Trs {
    pub fn matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.s, self.r, self.t)
    }
    /// Componentwise blend (`w` = 0 gives `self`); rotations take the shortest arc.
    pub fn blend(&self, other: &Trs, w: f32) -> Trs {
        let b = if self.r.dot(other.r) < 0. { -other.r } else { other.r };
        Trs {
            t: self.t.lerp(other.t, w),
            r: self.r.lerp(b, w).normalize(),
            s: self.s.lerp(other.s, w),
        }
    }
}

/// Local transforms of every rig node (index = glTF node index).
#[derive(Clone, Debug, PartialEq)]
pub struct Pose(pub Vec<Trs>);
impl Pose {
    pub fn blend(&self, other: &Pose, w: f32) -> Pose {
        Pose(self.0.iter().zip(&other.0).map(|(a, b)| a.blend(b, w)).collect())
    }
}

/// A pose source evaluated at a time (procedural flight, clip mixing). `pose` arrives holding
/// the rest pose with the placement's clip (if any) applied; the driver edits it in place.
/// Drivers must be deterministic in `seconds` for capture (fixed tick, fixed seed).
pub trait PoseDriver: Send + Sync + std::fmt::Debug {
    fn drive(&self, rig: &Rig, seconds: f32, pose: &mut Pose);
}
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Playback {
    pub clip: usize,
    pub speed: f32,
    pub looping: bool,
    pub start: f32,
}
impl Rig {
    /// Bind / rest pose (the glTF node transforms).
    pub fn rest_pose(&self) -> Pose {
        Pose(
            self.nodes
                .iter()
                .map(|n| Trs {
                    t: n.translation,
                    r: n.rotation,
                    s: n.scale,
                })
                .collect(),
        )
    }
    /// Write clip `clip` at clip time `time` (seconds, already wrapped) into `pose`.
    pub fn sample_clip(&self, clip: usize, time: f32, pose: &mut Pose) {
        let Some(c) = self.clips.get(clip) else { return };
        for curve in &c.curves {
            let v = curve.sample(time);
            let n = &mut pose.0[curve.node];
            match curve.property {
                Property::Translation => n.t = v.truncate(),
                Property::Scale => n.s = v.truncate(),
                Property::Rotation => n.r = Quat::from_array(v.to_array()).normalize(),
            }
        }
    }
    /// Clip time of `play` at `seconds` (looping wraps, otherwise clamps).
    pub fn clip_time(&self, play: Playback, seconds: f32) -> Option<f32> {
        let c = self.clips.get(play.clip)?;
        let elapsed = ((seconds - play.start) * play.speed).max(0.);
        Some(if play.looping && c.duration > 0. {
            elapsed % c.duration
        } else {
            elapsed.min(c.duration)
        })
    }
    /// The pose at `seconds`: rest, then the clip, then the driver.
    pub fn pose(&self, play: Option<Playback>, seconds: f32) -> Pose {
        self.pose_with_driver(play, seconds, self.driver.as_deref())
    }

    /// Sample the base clip with an explicit driver instead of the rig's full pose stack.
    pub fn pose_with_driver(
        &self,
        play: Option<Playback>,
        seconds: f32,
        driver: Option<&dyn PoseDriver>,
    ) -> Pose {
        let mut pose = self.rest_pose();
        if let Some(play) = play
            && let Some(time) = self.clip_time(play, seconds)
        {
            self.sample_clip(play.clip, time, &mut pose);
        }
        if let Some(d) = driver {
            d.drive(self, seconds, &mut pose);
        }
        pose
    }
    /// World (scene-space) matrices of every node for `pose`. Nodes whose local transform is
    /// unchanged from the rest pose keep their exact glTF matrix.
    pub fn world(&self, pose: &Pose) -> Vec<Mat4> {
        let mut world = vec![Mat4::IDENTITY; self.nodes.len()];
        for &i in &self.order {
            let n = &self.nodes[i];
            let p = &pose.0[i];
            let local = if p.t == n.translation && p.r == n.rotation && p.s == n.scale {
                n.local
            } else {
                p.matrix()
            };
            world[i] = n.parent.map_or(local, |q| world[q] * local);
        }
        world
    }
    /// Joint palette (entry 0 is the identity for unskinned vertices) for `pose`.
    pub fn palette_of(&self, pose: &Pose) -> Vec<Mat4> {
        let world = self.world(pose);
        std::iter::once(Mat4::IDENTITY)
            .chain(self.bindings.iter().map(|(node, correction)| {
                self.normalize * world[*node] * *correction * self.denormalize
            }))
            .collect()
    }
    pub fn palette(&self, play: Option<Playback>, seconds: f32) -> Vec<Mat4> {
        let pose = self.pose(play, seconds);
        let mut pal = self.palette_of(&pose);
        if let Some(s) = &self.soft {
            let world = self.world(&pose);
            let extra = s.extra(self, &world, &pal, seconds);
            pal.extend(extra);
        }
        pal
    }
    /// Palette length including secondary-motion entries.
    pub fn palette_len(&self) -> usize {
        self.bindings.len() + 1 + self.soft.as_ref().map_or(0, |s| s.count())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interpolates_in_seconds_and_preserves_shortest_rotation() {
        let mut c = Curve {
            node: 0,
            property: Property::Translation,
            interpolation: Interpolation::Cubic,
            times: vec![0., 2.],
            values: vec![
                Vec4::ZERO,
                Vec4::ZERO,
                Vec4::X * 2.,
                Vec4::ZERO,
                Vec4::X,
                Vec4::ZERO,
            ],
        };
        assert!((c.sample(1.).x - 1.).abs() < 1e-6);
        c.interpolation = Interpolation::Step;
        c.values = vec![Vec4::X, Vec4::Y];
        assert_eq!(c.sample(1.99), Vec4::X);
        assert_eq!(c.sample(2.), Vec4::Y);
        c.property = Property::Rotation;
        c.interpolation = Interpolation::Linear;
        c.values = vec![
            Vec4::W,
            -Vec4::from_array(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2).to_array()),
        ];
        assert!(
            (Quat::from_array(c.sample(1.).to_array()) * Vec3::Z
                - Vec3::new(0.5_f32.sqrt(), 0., 0.5_f32.sqrt()))
            .length()
                < 1e-5
        );
    }
    #[test]
    fn child_joint_inherits_parent_and_applies_inverse_bind_once() {
        let node = |x, parent| Node {
            name: String::new(),
            parent,
            local: Mat4::from_translation(Vec3::X * x),
            translation: Vec3::X * x,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        };
        let r = Rig {
            skinned: true,
            nodes: vec![node(3., None), node(2., Some(0))],
            order: vec![0, 1],
            bindings: vec![(1, Mat4::from_translation(-5. * Vec3::X))],
            normalize: Mat4::from_scale(Vec3::splat(0.5)),
            denormalize: Mat4::from_scale(Vec3::splat(2.)),
            driver: None,
            soft: None,
            clips: vec![Clip {
                name: "walk".into(),
                duration: 2.,
                curves: vec![Curve {
                    node: 1,
                    property: Property::Translation,
                    interpolation: Interpolation::Linear,
                    times: vec![0., 2.],
                    values: vec![Vec4::X * 2., Vec4::X * 6.],
                }],
            }],
        };
        assert_eq!(
            r.palette(None, 0.)[1].transform_point3(Vec3::ZERO),
            Vec3::ZERO
        );
        let p = Playback {
            clip: 0,
            speed: 1.,
            looping: false,
            start: 0.,
        };
        assert_eq!(
            r.palette(Some(p), 1.)[1].transform_point3(Vec3::ZERO),
            Vec3::X
        );
        for (seconds, speed, looping, expected) in [
            (0.5, 2., false, 1.),
            (5., 1., false, 2.),
            (5., 1., true, 1.),
            (1., 0., true, 0.),
        ] {
            let playback = Playback {
                speed,
                looping,
                start: 4.,
                ..p
            };
            let matrix = r.palette(Some(playback), 4. + seconds)[1];
            assert_eq!(matrix.transform_point3(Vec3::ZERO), Vec3::X * expected);
        }
    }
}
