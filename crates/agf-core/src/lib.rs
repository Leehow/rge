//! CPU presentation primitives. Coordinates are (map u, height, map v).
use glam::{Mat4, Vec3};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Map,
    Diorama,
}

#[derive(Clone, Copy)]
pub struct Clock {
    pub seed: u64,
    pub tick: u64,
}
impl Clock {
    pub fn new(seed: u64) -> Self {
        Self { seed, tick: 0 }
    }
    pub fn advance(&mut self, ticks: u64) -> Option<u64> {
        self.tick = self.tick.checked_add(ticks)?;
        Some(self.tick)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Placement {
    pub detail: picking::Detail,
    pub pick_transform: Option<Mat4>,
    pub playback: Option<animation::Playback>,
    pub mesh: Option<Arc<mesh::Mesh>>,
    pub model: Mat4,
    pub proxy: Option<([f32; 3], [f32; 3])>,
    pub passthrough: bool,
}
/// An opaque tile or box in linear world space. Colors are linear, premultiplied RGBA.
#[derive(Clone, Debug)]
pub struct Shape {
    pub placement: Placement,
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub color: [f32; 4],
    pub object: Option<String>,
    pub cell: Option<[i32; 2]>,
}
#[derive(Clone)]
pub struct Scene {
    pub visibility: Option<Arc<visibility::VisibilityGrid>>,
    pub bounds: [f32; 4],
    pub shapes: Arc<[Shape]>,
}
impl Scene {
    pub fn empty() -> Self {
        Self {
            visibility: None,
            bounds: [0., 0., 1., 1.],
            shapes: Arc::from([]),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Camera {
    pub eye: [f32; 4],
    matrix: Mat4,
    mode: Mode,
    size: [u32; 2],
}
impl Camera {
    pub fn fit(bounds: [f32; 4], size: [u32; 2], mode: Mode) -> Self {
        let [left, top, right, bottom] = bounds;
        let focus = Vec3::new((left + right) * 0.5, 0., (top + bottom) * 0.5);
        let size = size.map(|n| n.max(1));
        let aspect = size[0] as f32 / size[1] as f32;
        let (direction, up) = match mode {
            Mode::Map => (Vec3::Y, Vec3::NEG_Z),
            Mode::Diorama => (Vec3::new(0.8, 1.5, 1.).normalize(), Vec3::Y),
        };
        let span = (right - left).abs().max((bottom - top).abs()).max(1.);
        let view = Mat4::look_at_rh(focus + direction * (span * 3. + 32.), focus, up);
        let mut half_height = 0.5_f32;
        for u in [left, right] {
            for v in [top, bottom] {
                let p = view.transform_point3(Vec3::new(u, 0., v));
                half_height = half_height.max(p.y.abs()).max(p.x.abs() / aspect);
            }
        }
        half_height *= 1.12;
        let half_width = half_height * aspect;
        let projection = Mat4::orthographic_rh(
            -half_width,
            half_width,
            -half_height,
            half_height,
            0.01,
            span * 8. + 80.,
        );
        Self {
            eye: [direction.x, direction.y, direction.z, 0.],
            matrix: projection * view,
            size,
            mode,
        }
    }
    pub fn matrix(&self) -> [f32; 16] {
        self.matrix.to_cols_array()
    }
    pub fn project(&self, point: [f32; 3]) -> [f32; 2] {
        let p = self.matrix.project_point3(Vec3::from(point));
        [
            (1. + p.x) * 0.5 * self.size[0] as f32,
            (1. - p.y) * 0.5 * self.size[1] as f32,
        ]
    }
    pub fn ground(&self, pixel: [f32; 2]) -> Option<[f32; 2]> {
        let x = 2. * pixel[0] / self.size[0] as f32 - 1.;
        let y = 1. - 2. * pixel[1] / self.size[1] as f32;
        let inv = self.matrix.inverse();
        let near = inv.project_point3(Vec3::new(x, y, 0.));
        let ray = inv.project_point3(Vec3::new(x, y, 1.)) - near;
        if ray.y.abs() < 1e-7 {
            return None;
        }
        let t = -near.y / ray.y;
        if !(0. ..=1.).contains(&t) {
            return None;
        }
        let p = near + ray * t;
        Some([p.x, p.z])
    }
    pub fn pick<'a>(&self, scene: &'a Scene, pixel: [f32; 2]) -> Option<&'a Shape> {
        if pixel
            .iter()
            .zip(self.size)
            .any(|(v, n)| !v.is_finite() || *v < 0. || *v >= n as f32)
        {
            return None;
        }
        let x = 2. * pixel[0] / self.size[0] as f32 - 1.;
        let y = 1. - 2. * pixel[1] / self.size[1] as f32;
        let inv = self.matrix.inverse();
        let origin = inv.project_point3(Vec3::new(x, y, 0.));
        let ray = inv.project_point3(Vec3::new(x, y, 1.)) - origin;
        let mut nearest = None;
        let mut best = 1.0;
        for shape in scene.shapes.iter() {
            if shape.placement.passthrough {
                continue;
            }
            let inverse = shape
                .placement
                .pick_transform
                .unwrap_or(shape.placement.model)
                .inverse();
            let origin = inverse.transform_point3(origin);
            let ray = inverse.transform_vector3(ray);
            let (min, max) = shape.placement.proxy.unwrap_or((shape.min, shape.max));
            let mut enter = 0.0_f32;
            let mut leave = 1.0_f32;
            for i in 0..3 {
                if ray[i].abs() < 1e-7 {
                    if origin[i] < min[i] || origin[i] > max[i] {
                        leave = -1.;
                        break;
                    }
                } else {
                    let a = (min[i] - origin[i]) / ray[i];
                    let b = (max[i] - origin[i]) / ray[i];
                    enter = enter.max(a.min(b));
                    leave = leave.min(a.max(b));
                }
            }
            if let Some(enter) = picking::hit(shape, origin, ray, min, max, enter, leave)
                && (self.mode == Mode::Map || enter < best)
            {
                nearest = Some(shape);
                best = enter;
            }
        }
        nearest
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn map_axes_center_and_pick() {
        let shape = Shape {
            placement: Default::default(),
            min: [12., 0., 21.],
            max: [14., 1., 23.],
            color: [1.; 4],
            object: Some("door".into()),
            cell: None,
        };
        let scene = Scene {
            visibility: None,
            bounds: [8., 16., 24., 32.],
            shapes: Arc::from([shape]),
        };
        let map = Camera::fit(scene.bounds, [224, 224], Mode::Map);
        assert_eq!(map.project([16., 0., 24.]), [112., 112.]);
        let point = map.project([13., 1., 22.]);
        assert!((point[0] - 74.5).abs() < 0.01 && (point[1] - 87.).abs() < 0.01);
        for mode in [Mode::Map, Mode::Diorama] {
            let camera = Camera::fit(scene.bounds, [224, 224], mode);
            assert_eq!(
                camera
                    .pick(&scene, camera.project([13., 1., 22.]))
                    .unwrap()
                    .object
                    .as_deref(),
                Some("door")
            );
            assert!(camera.pick(&scene, [-1., 0.]).is_none());
        }
    }
}
pub mod build_stamp;
pub mod perf;
pub mod timing;
pub mod commands;
pub mod flock;
pub mod replay;

pub mod transient;

// Moved to the `agf-geom` leaf crate (WBC slice 1); re-exported so `agf_core::mesh` paths stay.
pub use agf_geom::mesh;
pub use agf_geom::season;
pub mod weather;

pub mod actor_motion;
pub mod anim_lint;
pub use agf_geom::animation;
pub mod attach;
pub mod clip_mix;
pub mod flight;
/// Rigid two-bone IK; callers must opt in.
pub mod two_bone_ik;
/// Perched-act clip baking, foot leveling and lints on the rigid IK; callers must opt in.
pub mod perch_acts;
pub mod locomotion;
pub mod look_at;
pub mod path_follow;
pub mod retarget;
pub mod particles;
pub mod routine;
pub mod skeleton;
pub mod soft;
pub mod wind;
pub mod synthetic_rig;

pub mod camera;

pub mod picking;
pub mod play;
pub mod tactical;
mod transaction;

pub mod visibility;
