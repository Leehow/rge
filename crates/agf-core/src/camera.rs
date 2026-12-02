use super::{Camera, Mode};
use anyhow::{Result, ensure};
use glam::{Mat4, Vec3};
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub struct Focus {
    pub u: f32,
    pub v: f32,
    #[serde(default)]
    pub h: f32,
}
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub struct Controls {
    pub min_distance: f32,
    pub max_distance: f32,
    pub min_ortho_height: f32,
    pub max_ortho_height: f32,
    pub min_pitch_rad: f32,
    pub max_pitch_rad: f32,
}
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Projection {
    Orthographic,
    Perspective,
}
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub struct Pose {
    pub projection: Projection,
    pub focus: Focus,
    pub distance: f32,
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub ortho_height: f32,
    pub fov_y_rad: f32,
    pub near: f32,
    pub far: f32,
    pub controls: Controls,
}
impl Pose {
    pub fn validate(&self, mode: Mode) -> Result<()> {
        ensure!(
            self.near > 0.
                && self.near < self.far
                && self.distance > 0.
                && self.ortho_height > 0.
                && self.fov_y_rad > 0.
                && self.fov_y_rad < std::f32::consts::PI,
            "invalid camera frustum"
        );
        let c = self.controls;
        ensure!(
            c.min_distance <= c.max_distance
                && c.min_ortho_height <= c.max_ortho_height
                && c.min_pitch_rad <= c.max_pitch_rad,
            "inverted camera controls"
        );
        ensure!(
            mode != Mode::Map || self.projection == Projection::Orthographic,
            "2D camera requires orthographic projection"
        );
        Ok(())
    }
    pub fn camera(self, mode: Mode, size: [u32; 2]) -> Camera {
        let (s, c) = self.yaw_rad.sin_cos();
        let (sin_pitch, cos_pitch) = self.pitch_rad.sin_cos();
        let direction = if mode == Mode::Map {
            Vec3::Y
        } else {
            Vec3::new(-s * cos_pitch, -sin_pitch, -c * cos_pitch)
        };
        let up = if mode == Mode::Map {
            Vec3::NEG_Z
        } else if cos_pitch.abs() < 1e-5 {
            Vec3::new(s, 0., c)
        } else {
            Vec3::Y
        };
        let focus = Vec3::new(self.focus.u, self.focus.h, self.focus.v);
        let view = Mat4::look_at_rh(focus + direction * self.distance, focus, up);
        let aspect = size[0].max(1) as f32 / size[1].max(1) as f32;
        let half = self.ortho_height * 0.5;
        let projection = match self.projection {
            Projection::Orthographic => Mat4::orthographic_rh(
                -half * aspect,
                half * aspect,
                -half,
                half,
                self.near,
                self.far,
            ),
            Projection::Perspective => {
                Mat4::perspective_rh(self.fov_y_rad, aspect, self.near, self.far)
            }
        };
        Camera {
            eye: if self.projection == Projection::Orthographic {
                direction.extend(0.).to_array()
            } else {
                (focus + direction * self.distance).extend(1.).to_array()
            },
            matrix: projection * view,
            size,
            mode,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_axes_and_clip_planes_in_both_projections() {
        let pose = Pose {
            projection: Projection::Orthographic,
            focus: Focus {
                u: 2.,
                v: 3.,
                h: 0.,
            },
            distance: 10.,
            yaw_rad: 0.,
            pitch_rad: 0.,
            ortho_height: 8.,
            fov_y_rad: std::f32::consts::FRAC_PI_2,
            near: 2.,
            far: 20.,
            controls: Controls {
                min_distance: 1.,
                max_distance: 100.,
                min_ortho_height: 1.,
                max_ortho_height: 100.,
                min_pitch_rad: -1.5,
                max_pitch_rad: 1.5,
            },
        };
        let map = pose.camera(Mode::Map, [400, 200]);
        let perspective = Pose {
            projection: Projection::Perspective,
            ..pose
        }
        .camera(Mode::Diorama, [400, 200]);
        let close = |got: f32, want: f32| assert!((got - want).abs() < 0.0001, "{got} vs {want}");
        let depth = |camera: &Camera, point: [f32; 3]| {
            let clip = Mat4::from_cols_array(&camera.matrix()) * Vec3::from_array(point).extend(1.);
            clip.z / clip.w
        };
        // The map eye is (2,10,3), facing down. 2 horizontal world units span 50 px.
        assert_eq!(map.project([4., 0., 5.]), [250., 150.]);
        close(depth(&map, [2., 8., 3.]), 0.);
        close(depth(&map, [2., -10., 3.]), 1.);
        // The perspective eye is (2,0,-7), looking along +Z. At distance 10 its
        // vertical half-frustum is 10 units, so a 5-unit rise occupies 50 pixels.
        close(perspective.project([2., 5., 3.])[1], 50.);
        close(depth(&perspective, [2., 0., -5.]), 0.);
        close(depth(&perspective, [2., 0., 13.]), 1.);
        assert!(depth(&perspective, [2., 0., -6.]) < 0.);
        assert!(depth(&perspective, [2., 0., 14.]) > 1.);
    }
}
