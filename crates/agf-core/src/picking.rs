use crate::Shape;
use glam::{DVec3, Vec3};
#[derive(Clone, Copy, Debug, Default)]
pub enum Detail {
    #[default]
    Bounds,
    Circle {
        radius: f32,
    },
    Capsule {
        radius: f32,
    },
    Alpha {
        threshold: f32,
    },
}
pub(crate) fn hit(
    shape: &Shape,
    origin: Vec3,
    ray: Vec3,
    min: [f32; 3],
    max: [f32; 3],
    enter: f32,
    leave: f32,
) -> Option<f32> {
    if enter > leave {
        return None;
    }
    let center = (Vec3::from(min) + Vec3::from(max)) * 0.5;
    match shape.placement.detail {
        Detail::Bounds => Some(enter),
        Detail::Circle { radius } => {
            let p = origin + enter * ray - center;
            (p.x * p.x + p.z * p.z <= radius * radius).then_some(enter)
        }
        Detail::Alpha { threshold } => {
            let part = shape.placement.mesh.as_ref()?.parts.first()?;
            let texture = part.material.texture.as_ref()?;
            let min = Vec3::from(min);
            let delta = Vec3::from(max) - min;
            if delta.x <= 0. || delta.z <= 0. {
                return None;
            }
            let local = (origin + enter * ray - min) / Vec3::new(delta.x, 1., delta.z);
            let first = part.vertices.first()?.uv;
            let last = part.vertices.get(2)?.uv;
            let sample = |t: f32, start: f32, end: f32, size: u32| {
                let min = (start * size as f32).round() as u32;
                let max = (end * size as f32).round() as u32;
                ((start + t * (end - start)) * size as f32)
                    .floor()
                    .clamp(min as f32, max.saturating_sub(1) as f32) as usize
            };
            let x = sample(local.x, first[0], last[0], texture.width);
            let y = sample(local.z, first[1], last[1], texture.height);
            let alpha = texture.rgba.get((y * texture.width as usize + x) * 4 + 3)?;
            (f32::from(*alpha) / 255. >= threshold).then_some(enter)
        }
        Detail::Capsule { radius } => {
            let p = (origin - center).as_dvec3();
            let d = ray.as_dvec3();
            let r = f64::from(radius);
            let half = (f64::from(max[1] - min[1]) * 0.5 - r).max(0.);
            let dy = p.y - p.y.clamp(-half, half);
            if p.x * p.x + dy * dy + p.z * p.z <= r * r {
                return Some(0.);
            }
            let mut best = f64::INFINITY;
            let mut roots = |a: f64, b: f64, c: f64, accept: &dyn Fn(f64) -> bool| {
                let disc = b * b - a * c;
                if a <= 0. || disc < 0. {
                    return;
                }
                for t in [(-b - disc.sqrt()) / a, (-b + disc.sqrt()) / a] {
                    if (0. ..=1.).contains(&t) && accept(t) {
                        best = best.min(t)
                    }
                }
            };
            roots(
                d.x * d.x + d.z * d.z,
                p.x * d.x + p.z * d.z,
                p.x * p.x + p.z * p.z - r * r,
                &|t| (p.y + t * d.y).abs() <= half,
            );
            for end in [-half, half] {
                let o = p - DVec3::Y * end;
                roots(
                    d.length_squared(),
                    o.dot(d),
                    o.length_squared() - r * r,
                    &|_| true,
                );
            }
            best.is_finite().then_some(best as f32)
        }
    }
}
