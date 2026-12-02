//! Procedural 3D mesh builder (`agf-mesh/0.1`), GLB auditor, and GLB normalizer.
//!
//! Features:
//! - Bounded declarative JSON IR ([`MeshRecipe`]) with `Lathe`, `Box`, `Cylinder`, `Sphere`,
//!   `Column`, and ear-clipped `Extrude` primitives plus instanced `RepeatSpec`.
//! - Deterministic `0.0001m` vertex quantization, unit normals, planar/cylindrical/lathe UVs,
//!   and orthogonal unit tangents (`[tx, ty, tz, ±1.0]`) for every vertex.
//! - Real glTF 2.0 empty child nodes for 3D sockets (`position` + unit quaternion `rotation`).
//! - Optional embedded procedural PBR textures baked via [`crate::mat_gen::bake_material`].
//! - Structured JSON Pointer diagnostics (e.g. `/parts/0/shape/profile/1`).
//! - External GLB auditing ([`audit_glb`]) and normalization ([`normalize_glb`]).

use crate::mat_gen::{MatPreset, MatRecipe, bake_material};
use anyhow::{Context, Result, bail, ensure};
use glam::{EulerRot, Mat3, Mat4, Quat, Vec2, Vec3, Vec4};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;
use std::fmt;

const MAX_PARTS: usize = 512;
const MAX_REPEAT_COUNT: u32 = 256;
const MAX_SEGMENTS: u32 = 256;
const MAX_RINGS: u32 = 128;
const MAX_FLUTES: u32 = 64;
const MAX_TRIANGLES: usize = 250_000;

fn default_base_color() -> [f32; 4] {
    [0.8, 0.8, 0.8, 1.0]
}
fn default_roughness() -> f32 {
    0.6
}
fn default_one_scale() -> [f32; 3] {
    [1.0, 1.0, 1.0]
}
fn default_segments() -> u32 {
    24
}
fn default_rings() -> u32 {
    16
}
fn default_flutes() -> u32 {
    12
}
fn default_column_segments() -> u32 {
    48
}
fn default_true() -> bool {
    true
}

/// Structured validation or audit diagnostic referencing an exact JSON Pointer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshDiagnostic {
    pub code: String,
    pub source_id: String,
    pub pointer: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<Value>,
}

/// Error carrying structured JSON Pointer diagnostics when a [`MeshRecipe`] fails validation.
#[derive(Debug, Clone)]
pub struct MeshBuildError {
    pub diagnostics: Vec<MeshDiagnostic>,
}

impl fmt::Display for MeshBuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (idx, d) in self.diagnostics.iter().enumerate() {
            if idx > 0 {
                writeln!(f)?;
            }
            write!(f, "{} at {}: {}", d.code, d.pointer, d.message)?;
        }
        Ok(())
    }
}

impl std::error::Error for MeshBuildError {}

/// Declarative PBR material specification for a [`MeshRecipe`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshMaterialSpec {
    #[serde(default = "default_base_color")]
    pub base_color: [f32; 4],
    #[serde(default)]
    pub metallic: f32,
    #[serde(default = "default_roughness")]
    pub roughness: f32,
    #[serde(default)]
    pub emissive: [f32; 3],
    #[serde(default)]
    pub mat_recipe: Option<MatRecipe>,
}

impl Default for MeshMaterialSpec {
    fn default() -> Self {
        Self {
            base_color: default_base_color(),
            metallic: 0.0,
            roughness: default_roughness(),
            emissive: [0.0; 3],
            mat_recipe: None,
        }
    }
}

/// Repetition parameters for linear, radial, or spiral arrays of a [`MeshPart`].
///
/// For instance `k in 0..count`, the step transform `T_step(k)` (composed from `k * step_pos`,
/// `k * step_rot_deg`, and `step_scale^k`) is pre-multiplied onto the base part transform so
/// radial rotations orbit cleanly around the origin while linear steps translate in world axes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepeatSpec {
    pub count: u32,
    #[serde(default)]
    pub step_pos: [f32; 3],
    #[serde(default)]
    pub step_rot_deg: [f32; 3],
    #[serde(default = "default_one_scale")]
    pub step_scale: [f32; 3],
}

/// Bounded declarative 3D geometry primitives (`agf-mesh/0.1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ShapeOp {
    /// Surface of revolution around the `+Y` axis.
    /// `profile` contains `[radius, y]` points ordered bottom-to-top on outer surfaces (and
    /// optionally over a rim and top-to-bottom on inner cavities).
    #[serde(alias = "Lathe")]
    Lathe {
        profile: Vec<[f32; 2]>,
        #[serde(default = "default_segments")]
        segments: u32,
        #[serde(default = "default_true")]
        close_caps: bool,
    },
    /// Centered box spanning `[-size/2, +size/2]` with optional chamfer bevel.
    #[serde(alias = "Box")]
    Box {
        size: [f32; 3],
        #[serde(default)]
        bevel: f32,
    },
    /// Tapered cylinder / frustum / cone resting on `y = 0` up to `y = height`.
    #[serde(alias = "Cylinder")]
    Cylinder {
        radius_top: f32,
        radius_bottom: f32,
        height: f32,
        #[serde(default = "default_segments")]
        segments: u32,
    },
    /// UV sphere centered at the local origin.
    #[serde(alias = "Sphere")]
    Sphere {
        radius: f32,
        #[serde(default = "default_rings")]
        rings: u32,
        #[serde(default = "default_segments")]
        segments: u32,
    },
    /// Sculpted classical / Gothic fluted column resting on `y = 0` up to `y = height`,
    /// complete with square plinth base, molded attic torus, fluted entasis shaft, and capital.
    #[serde(alias = "Column")]
    Column {
        radius: f32,
        height: f32,
        #[serde(default = "default_flutes")]
        flutes: u32,
        #[serde(default = "default_column_segments")]
        segments: u32,
    },
    /// Ear-clipped 2D XY polygon extruded along `Z` over `[-depth/2, +depth/2]`.
    #[serde(alias = "Extrude")]
    Extrude {
        polygon: Vec<[f32; 2]>,
        depth: f32,
    },
    /// Draped cloth hanging from a line: pinned at `x = ±width/2, y = 0`, the top edge sags
    /// between the pins as a catenary (`sag` m at the middle) and the sheet falls `drop` m
    /// toward `-Y`. Vertical folds (`folds` across the width, `fold_depth` m deep at the hem,
    /// shallow at the line) and deterministic wrinkle noise (`wrinkle` m, `seed`) displace it
    /// along `Z`; the hem flares slightly. Both faces are emitted `thickness` apart, UVs in metres.
    #[serde(alias = "Cloth")]
    Cloth {
        width: f32,
        drop: f32,
        #[serde(default)]
        sag: f32,
        #[serde(default = "default_cloth_folds")]
        folds: f32,
        #[serde(default = "default_cloth_fold_depth")]
        fold_depth: f32,
        #[serde(default)]
        wrinkle: f32,
        #[serde(default)]
        seed: u32,
        #[serde(default = "default_cloth_segments")]
        segments: [u32; 2],
        #[serde(default = "default_cloth_thickness")]
        thickness: f32,
    },
}

fn default_cloth_folds() -> f32 {
    3.0
}
fn default_cloth_fold_depth() -> f32 {
    0.03
}
fn default_cloth_segments() -> [u32; 2] {
    [24, 20]
}
fn default_cloth_thickness() -> f32 {
    0.004
}

/// Deterministic value noise in [-1, 1] for cloth wrinkles.
fn cloth_noise(x: f32, y: f32, seed: u32) -> f32 {
    let h = |ix: i32, iy: i32| {
        let mut v = (ix as u32).wrapping_mul(0x8da6_b343) ^ (iy as u32).wrapping_mul(0xd816_3841) ^ seed.wrapping_mul(0xcb1a_b31f);
        v ^= v >> 13;
        v = v.wrapping_mul(0x5bd1_e995);
        v ^= v >> 15;
        (v & 0xffff) as f32 / 32767.5 - 1.0
    };
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let (ix, iy) = (x0 as i32, y0 as i32);
    let top = h(ix, iy) + (h(ix + 1, iy) - h(ix, iy)) * sx;
    let bot = h(ix, iy + 1) + (h(ix + 1, iy + 1) - h(ix, iy + 1)) * sx;
    top + (bot - top) * sy
}

/// Draped cloth sheet (see [`ShapeOp::Cloth`]).
#[allow(clippy::too_many_arguments)]
fn build_cloth(width: f32, drop: f32, sag: f32, folds: f32, fold_depth: f32, wrinkle: f32, seed: u32, segments: [u32; 2], thickness: f32) -> MeshBuf {
    let (nx, ny) = (segments[0].max(2), segments[1].max(2));
    let half = width * 0.5;
    // Catenary top edge: 0 at the pins, -sag at the middle.
    let k = 3.0 / width.max(1e-3);
    let ch = (k * half).cosh() - 1.0;
    let top = |x: f32| -sag * (1.0 - ((k * x).cosh() - 1.0) / ch.max(1e-6));
    let phase = (seed % 997) as f32 * 0.61;
    let point = |i: u32, j: u32| {
        let u = i as f32 / nx as f32;
        let t = j as f32 / ny as f32;
        let x = -half + u * width;
        // Folds open toward the hem; near the pins the fabric is gathered a little more.
        let gather = 1.0 + 0.35 * (2.0 * u - 1.0).abs();
        let depth = fold_depth * (0.2 + 0.8 * t) * gather;
        let z = depth * (std::f32::consts::TAU * folds * u + phase).sin()
            + wrinkle * cloth_noise(x * 9.0, t * drop * 9.0, seed) * (0.4 + 0.6 * t)
            + fold_depth * 0.6 * t * t;
        // Hem hangs slightly shorter where folds pull the fabric sideways.
        let y = top(x) * (1.0 - 0.25 * t) - t * drop * (1.0 - 0.03 * (std::f32::consts::TAU * folds * u + phase).cos().abs());
        Vec3::new(x, y, z)
    };
    let mut grid = Vec::with_capacity(((nx + 1) * (ny + 1)) as usize);
    for j in 0..=ny {
        for i in 0..=nx {
            grid.push(point(i, j));
        }
    }
    let at = |i: u32, j: u32| grid[(j * (nx + 1) + i) as usize];
    let mut m = MeshBuf::default();
    for side in [1.0f32, -1.0] {
        let base = m.vertices.len() as u32;
        for j in 0..=ny {
            for i in 0..=nx {
                let du = at(i.min(nx - 1) + 1, j) - at(i.saturating_sub(1).min(nx - 1), j);
                let dv = at(i, j.min(ny - 1) + 1) - at(i, j.saturating_sub(1).min(ny - 1));
                // Front face looks toward +Z (sheet goes down = -Y, across = +X).
                let n = dv.cross(du).normalize_or(Vec3::Z) * side;
                let p = at(i, j) + n * (thickness * 0.5);
                let uv = Vec2::new(p.x, -p.y);
                let index = m.push_vertex(p, n, uv) as usize;
                m.vertices[index].uv1 = Vec2::new(j as f32 / ny as f32, i as f32 / nx as f32);
            }
        }
        for j in 0..ny {
            for i in 0..nx {
                let a = base + j * (nx + 1) + i;
                let b = a + 1;
                let c = a + nx + 1;
                let d = c + 1;
                if side > 0.0 {
                    m.push_tri(a, c, b);
                    m.push_tri(b, c, d);
                } else {
                    m.push_tri(a, b, c);
                    m.push_tri(b, d, c);
                }
            }
        }
    }
    m
}

/// A single positioned, oriented, and optionally repeated geometric part.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshPart {
    pub id: String,
    pub material: String,
    #[serde(default)]
    pub pos: [f32; 3],
    #[serde(default)]
    pub rot_deg: [f32; 3],
    #[serde(default = "default_one_scale")]
    pub scale: [f32; 3],
    #[serde(default)]
    pub repeat: Option<RepeatSpec>,
    pub shape: ShapeOp,
}

/// Named 3D attachment point emitted as a standard glTF 2.0 empty child node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SocketSpec {
    pub name: String,
    #[serde(default)]
    pub pos: [f32; 3],
    #[serde(default)]
    pub rot_deg: [f32; 3],
}

/// Bounded declarative JSON IR for procedural 3D meshes (`agf-mesh/0.1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshRecipe {
    pub name: String,
    pub materials: BTreeMap<String, MeshMaterialSpec>,
    pub parts: Vec<MeshPart>,
    #[serde(default)]
    pub sockets: Vec<SocketSpec>,
}

/// Result of compiling a [`MeshRecipe`] into a deterministic binary GLB 2.0 asset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BuiltMesh {
    #[serde(skip)]
    pub glb_bytes: Vec<u8>,
    pub sha256: String,
    pub triangles: usize,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    pub sockets: Vec<SocketSpec>,
    pub diagnostics: Vec<MeshDiagnostic>,
}

#[derive(Clone, Copy, Debug)]
struct GenVertex {
    pos: Vec3,
    normal: Vec3,
    uv: Vec2,
    uv1: Vec2,
    tangent: Vec4,
}

#[derive(Default, Clone)]
struct MeshBuf {
    vertices: Vec<GenVertex>,
    indices: Vec<u32>,
}

impl MeshBuf {
    fn push_vertex(&mut self, pos: Vec3, normal: Vec3, uv: Vec2) -> u32 {
        let idx = self.vertices.len() as u32;
        self.vertices.push(GenVertex {
            pos,
            normal,
            uv,
            uv1: Vec2::ZERO,
            tangent: Vec4::new(1.0, 0.0, 0.0, 1.0),
        });
        idx
    }

    fn push_tri(&mut self, a: u32, b: u32, c: u32) {
        self.indices.extend_from_slice(&[a, b, c]);
    }

    fn append_transformed(&mut self, src: &MeshBuf, world: Mat4) {
        if src.vertices.is_empty() || src.indices.is_empty() {
            return;
        }
        let basis = Mat3::from_mat4(world);
        let det = basis.determinant();
        let normal_mat = basis.inverse().transpose();
        let flip = det < 0.0;
        let base = self.vertices.len() as u32;
        self.vertices.reserve(src.vertices.len());
        for v in &src.vertices {
            let p = world.transform_point3(v.pos);
            let mut n = (normal_mat * v.normal).normalize_or_zero();
            if n.length_squared() < 0.5 {
                n = Vec3::Y;
            }
            self.vertices.push(GenVertex {
                pos: p,
                normal: n,
                uv: v.uv,
                uv1: v.uv1,
                tangent: Vec4::new(1.0, 0.0, 0.0, 1.0),
            });
        }
        self.indices.reserve(src.indices.len());
        for tri in src.indices.chunks_exact(3) {
            if flip {
                self.indices
                    .extend_from_slice(&[base + tri[0], base + tri[2], base + tri[1]]);
            } else {
                self.indices
                    .extend_from_slice(&[base + tri[0], base + tri[1], base + tri[2]]);
            }
        }
    }
}

#[inline]
fn clean_f32(v: f32) -> f32 {
    if v == 0.0 { 0.0 } else { v }
}

/// Quantize vertex positions onto a deterministic `0.0001m` grid.
#[inline]
fn quantize_pos(v: f32) -> f32 {
    clean_f32((v * 10_000.0).round() / 10_000.0)
}

#[inline]
fn quantize_vec3_pos(v: Vec3) -> [f32; 3] {
    [quantize_pos(v.x), quantize_pos(v.y), quantize_pos(v.z)]
}

#[inline]
fn quantize_attr(v: f32) -> f32 {
    clean_f32((v * 100_000.0).round() / 100_000.0)
}

fn quantize_unit_vec3(v: Vec3, fallback: Vec3) -> Vec3 {
    let n = v.normalize_or_zero();
    let n = if n.length_squared() > 0.5 { n } else { fallback };
    let q = Vec3::new(quantize_attr(n.x), quantize_attr(n.y), quantize_attr(n.z));
    if q.length_squared() > 0.95 {
        q
    } else {
        fallback
    }
}

/// Deterministic yaw-pitch-roll (`YXZ`) Euler degrees to canonical unit quaternion.
fn euler_deg_to_quat(rot_deg: [f32; 3]) -> Quat {
    let rx = (rot_deg[0] as f64).to_radians() as f32;
    let ry = (rot_deg[1] as f64).to_radians() as f32;
    let rz = (rot_deg[2] as f64).to_radians() as f32;
    let mut q = Quat::from_euler(EulerRot::YXZ, ry, rx, rz).normalize();
    if q.w < 0.0 {
        q = -q;
    }
    q
}

fn canonical_quat_array(mut q: Quat) -> [f32; 4] {
    q = q.normalize();
    if q.w < 0.0 {
        q = -q;
    }
    let arr = [
        quantize_attr(q.x),
        quantize_attr(q.y),
        quantize_attr(q.z),
        quantize_attr(q.w),
    ];
    let len = (arr[0] * arr[0] + arr[1] * arr[1] + arr[2] * arr[2] + arr[3] * arr[3]).sqrt();
    if len > 1e-6 {
        [
            clean_f32(arr[0] / len),
            clean_f32(arr[1] / len),
            clean_f32(arr[2] / len),
            clean_f32(arr[3] / len),
        ]
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

fn quat_to_euler_deg(q: Quat) -> [f32; 3] {
    let (ry, rx, rz) = q.normalize().to_euler(EulerRot::YXZ);
    [
        quantize_pos(rx.to_degrees()),
        quantize_pos(ry.to_degrees()),
        quantize_pos(rz.to_degrees()),
    ]
}

fn det_cos_sin(step: u32, total: u32) -> (f32, f32) {
    let angle = 2.0 * PI * (step as f64) / (total as f64);
    let c = angle.cos() as f32;
    let s = angle.sin() as f32;
    let snap = |x: f32| if x.abs() < 1e-6 { 0.0 } else { x };
    (snap(c), snap(s))
}

/// Compute orthogonal unit tangents + handedness (`±1.0`) for every vertex using UV derivatives,
/// with deterministic orthonormal fallback at UV poles or degenerate seams.
fn compute_tangents(buf: &mut MeshBuf) {
    let nverts = buf.vertices.len();
    let mut tan1 = vec![Vec3::ZERO; nverts];
    let mut tan2 = vec![Vec3::ZERO; nverts];

    for tri in buf.indices.chunks_exact(3) {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        let p0 = buf.vertices[i0].pos;
        let p1 = buf.vertices[i1].pos;
        let p2 = buf.vertices[i2].pos;
        let uv0 = buf.vertices[i0].uv;
        let uv1 = buf.vertices[i1].uv;
        let uv2 = buf.vertices[i2].uv;

        let e1 = p1 - p0;
        let e2 = p2 - p0;
        let d1 = uv1 - uv0;
        let d2 = uv2 - uv0;
        let det = d1.x * d2.y - d2.x * d1.y;
        if det.is_finite() && det.abs() > 1e-10 {
            let inv = 1.0 / det;
            let sdir = (e1 * d2.y - e2 * d1.y) * inv;
            let tdir = (e2 * d1.x - e1 * d2.x) * inv;
            if sdir.is_finite() && tdir.is_finite() {
                tan1[i0] += sdir;
                tan1[i1] += sdir;
                tan1[i2] += sdir;
                tan2[i0] += tdir;
                tan2[i1] += tdir;
                tan2[i2] += tdir;
            }
        }
    }

    for (i, v) in buf.vertices.iter_mut().enumerate() {
        let n = quantize_unit_vec3(v.normal, Vec3::Y);
        v.normal = n;
        let t_raw = tan1[i] - n * n.dot(tan1[i]);
        let (t, w) = if t_raw.length_squared() > 1e-8 {
            let t = t_raw.normalize();
            let w = if n.cross(t).dot(tan2[i]) < 0.0 {
                -1.0_f32
            } else {
                1.0_f32
            };
            (t, w)
        } else {
            let up = if n.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
            (up.cross(n).normalize(), 1.0_f32)
        };
        let t_orth = (t - n * n.dot(t)).normalize_or_zero();
        let fallback = if n.y.abs() < 0.9 {
            Vec3::Y.cross(n).normalize()
        } else {
            Vec3::X.cross(n).normalize()
        };
        let t_q = quantize_unit_vec3(t_orth, fallback);
        v.tangent = Vec4::new(t_q.x, t_q.y, t_q.z, w);
    }
}

/// Push a flat triangle with automatic CCW orientation check against `expected_normal`.
fn push_oriented_tri(
    buf: &mut MeshBuf,
    pts: [Vec3; 3],
    uvs: [Vec2; 3],
    expected_normal: Vec3,
) {
    let n = expected_normal.normalize_or_zero();
    let n = if n.length_squared() > 0.5 { n } else { Vec3::Y };
    let gn = (pts[1] - pts[0]).cross(pts[2] - pts[0]);
    if gn.length_squared() < 1e-14 {
        return;
    }
    let flip = gn.dot(n) < 0.0;
    let i0 = buf.push_vertex(pts[0], n, uvs[0]);
    let i1 = buf.push_vertex(pts[1], n, uvs[1]);
    let i2 = buf.push_vertex(pts[2], n, uvs[2]);
    if flip {
        buf.push_tri(i0, i2, i1);
    } else {
        buf.push_tri(i0, i1, i2);
    }
}

/// Push a flat quad (`p0, p1, p2, p3` around perimeter) with guaranteed outward CCW winding.
fn push_oriented_quad(
    buf: &mut MeshBuf,
    pts: [Vec3; 4],
    uvs: [Vec2; 4],
    expected_normal: Vec3,
) {
    let n = expected_normal.normalize_or_zero();
    let n = if n.length_squared() > 0.5 { n } else { Vec3::Y };
    let gn = (pts[1] - pts[0]).cross(pts[2] - pts[0]);
    if gn.length_squared() < 1e-14 {
        return;
    }
    let flip = gn.dot(n) < 0.0;
    let i0 = buf.push_vertex(pts[0], n, uvs[0]);
    let i1 = buf.push_vertex(pts[1], n, uvs[1]);
    let i2 = buf.push_vertex(pts[2], n, uvs[2]);
    let i3 = buf.push_vertex(pts[3], n, uvs[3]);
    if flip {
        buf.push_tri(i0, i2, i1);
        buf.push_tri(i0, i3, i2);
    } else {
        buf.push_tri(i0, i1, i2);
        buf.push_tri(i0, i2, i3);
    }
}

/// Project a 3D point onto a deterministic planar UV basis orthogonal to `normal`.
fn planar_uv(p: Vec3, normal: Vec3) -> Vec2 {
    let n = normal.normalize_or_zero();
    let up = if n.y.abs() < 0.9 { Vec3::Y } else { Vec3::Z };
    let u_axis = up.cross(n).normalize_or_zero();
    let v_axis = n.cross(u_axis).normalize_or_zero();
    Vec2::new(p.dot(u_axis), p.dot(v_axis))
}

fn build_lathe(profile: &[[f32; 2]], segments: u32, close_caps: bool) -> MeshBuf {
    let mut buf = MeshBuf::default();
    if profile.len() < 2 || segments < 3 {
        return buf;
    }

    // Collect non-degenerate profile segments with their 2D (dr, dy) outward normals
    struct Seg {
        p0: [f32; 2],
        p1: [f32; 2],
        n2: Vec2, // (nr, ny)
        v0: f32,
        v1: f32,
    }
    let mut segs: Vec<Seg> = Vec::new();
    let mut arc = 0.0_f32;
    for pair in profile.windows(2) {
        let p0 = pair[0];
        let p1 = pair[1];
        let dr = p1[0] - p0[0];
        let dy = p1[1] - p0[1];
        let len = dr.hypot(dy);
        if len < 1e-6 {
            continue;
        }
        let v0 = arc;
        arc += len;
        segs.push(Seg {
            p0,
            p1,
            n2: Vec2::new(dy / len, -dr / len),
            v0,
            v1: arc,
        });
    }
    if segs.is_empty() {
        return buf;
    }
    let total_v = arc.max(1e-6);

    // Precompute smoothed vs crease-split 2D normals at each segment's start and end
    let crease_cos = 0.707_f32; // ~45 deg crease angle
    let mut n_start: Vec<Vec2> = segs.iter().map(|s| s.n2).collect();
    let mut n_end: Vec<Vec2> = segs.iter().map(|s| s.n2).collect();
    for i in 0..segs.len().saturating_sub(1) {
        if segs[i].n2.dot(segs[i + 1].n2) > crease_cos {
            let avg = (segs[i].n2 + segs[i + 1].n2).normalize_or_zero();
            if avg.length_squared() > 0.5 {
                n_end[i] = avg;
                n_start[i + 1] = avg;
            }
        }
    }

    let trig: Vec<(f32, f32)> = (0..=segments).map(|s| det_cos_sin(s, segments)).collect();

    for (idx, seg) in segs.iter().enumerate() {
        let r0 = seg.p0[0];
        let y0 = seg.p0[1];
        let r1 = seg.p1[0];
        let y1 = seg.p1[1];
        if r0 <= 1e-6 && r1 <= 1e-6 {
            continue;
        }
        let v0 = seg.v0 / total_v;
        let v1 = seg.v1 / total_v;
        let ns = n_start[idx];
        let ne = n_end[idx];

        let base = buf.vertices.len() as u32;
        for (s, &(c, sn)) in trig.iter().enumerate() {
            let u = s as f32 / segments as f32;
            let p0 = Vec3::new(r0 * c, y0, -r0 * sn);
            let p1 = Vec3::new(r1 * c, y1, -r1 * sn);
            let n0 = if r0 <= 1e-6 && ns.y.abs() > 0.85 {
                Vec3::new(0.0, ns.y.signum(), 0.0)
            } else {
                Vec3::new(ns.x * c, ns.y, -ns.x * sn).normalize_or_zero()
            };
            let n1 = if r1 <= 1e-6 && ne.y.abs() > 0.85 {
                Vec3::new(0.0, ne.y.signum(), 0.0)
            } else {
                Vec3::new(ne.x * c, ne.y, -ne.x * sn).normalize_or_zero()
            };
            buf.push_vertex(p0, n0, Vec2::new(u, v0));
            buf.push_vertex(p1, n1, Vec2::new(u, v1));
        }
        for s in 0..segments {
            let a0 = base + s * 2;
            let a1 = a0 + 1;
            let b0 = base + (s + 1) * 2;
            let b1 = b0 + 1;
            if r0 > 1e-6 && r1 > 1e-6 {
                buf.push_tri(a0, b0, b1);
                buf.push_tri(a0, b1, a1);
            } else if r0 <= 1e-6 {
                buf.push_tri(a0, b1, a1);
            } else {
                buf.push_tri(a0, b0, b1);
            }
        }
    }

    if close_caps {
        let first = profile[0];
        if first[0] > 1e-5 {
            let r = first[0];
            let y = first[1];
            let n = Vec3::NEG_Y;
            let center = buf.push_vertex(Vec3::new(0.0, y, 0.0), n, Vec2::new(0.5, 0.5));
            let ring_base = buf.vertices.len() as u32;
            for &(c, sn) in &trig {
                buf.push_vertex(
                    Vec3::new(r * c, y, -r * sn),
                    n,
                    Vec2::new(0.5 + 0.5 * c, 0.5 - 0.5 * sn),
                );
            }
            for s in 0..segments {
                buf.push_tri(center, ring_base + s + 1, ring_base + s);
            }
        }
        let last = *profile.last().unwrap();
        if last[0] > 1e-5 {
            let r = last[0];
            let y = last[1];
            let n = Vec3::Y;
            let center = buf.push_vertex(Vec3::new(0.0, y, 0.0), n, Vec2::new(0.5, 0.5));
            let ring_base = buf.vertices.len() as u32;
            for &(c, sn) in &trig {
                buf.push_vertex(
                    Vec3::new(r * c, y, -r * sn),
                    n,
                    Vec2::new(0.5 + 0.5 * c, 0.5 - 0.5 * sn),
                );
            }
            for s in 0..segments {
                buf.push_tri(center, ring_base + s, ring_base + s + 1);
            }
        }
    }

    buf
}

fn build_box(size: [f32; 3], bevel: f32) -> MeshBuf {
    let mut buf = MeshBuf::default();
    let hx = size[0] * 0.5;
    let hy = size[1] * 0.5;
    let hz = size[2] * 0.5;
    let b = bevel.min(hx.min(hy).min(hz) * 0.45).max(0.0);

    if b <= 1e-5 {
        let faces: [([Vec3; 4], Vec3); 6] = [
            // +X
            (
                [
                    Vec3::new(hx, -hy, hz),
                    Vec3::new(hx, -hy, -hz),
                    Vec3::new(hx, hy, -hz),
                    Vec3::new(hx, hy, hz),
                ],
                Vec3::X,
            ),
            // -X
            (
                [
                    Vec3::new(-hx, -hy, -hz),
                    Vec3::new(-hx, -hy, hz),
                    Vec3::new(-hx, hy, hz),
                    Vec3::new(-hx, hy, -hz),
                ],
                Vec3::NEG_X,
            ),
            // +Y
            (
                [
                    Vec3::new(-hx, hy, hz),
                    Vec3::new(hx, hy, hz),
                    Vec3::new(hx, hy, -hz),
                    Vec3::new(-hx, hy, -hz),
                ],
                Vec3::Y,
            ),
            // -Y
            (
                [
                    Vec3::new(-hx, -hy, -hz),
                    Vec3::new(hx, -hy, -hz),
                    Vec3::new(hx, -hy, hz),
                    Vec3::new(-hx, -hy, hz),
                ],
                Vec3::NEG_Y,
            ),
            // +Z
            (
                [
                    Vec3::new(-hx, -hy, hz),
                    Vec3::new(hx, -hy, hz),
                    Vec3::new(hx, hy, hz),
                    Vec3::new(-hx, hy, hz),
                ],
                Vec3::Z,
            ),
            // -Z
            (
                [
                    Vec3::new(hx, -hy, -hz),
                    Vec3::new(-hx, -hy, -hz),
                    Vec3::new(-hx, hy, -hz),
                    Vec3::new(hx, hy, -hz),
                ],
                Vec3::NEG_Z,
            ),
        ];
        for (pts, n) in faces {
            let uvs = pts.map(|p| planar_uv(p, n));
            push_oriented_quad(&mut buf, pts, uvs, n);
        }
        return buf;
    }

    // Watertight 44-triangle chamfered box: 6 inset faces + 12 bevel strips + 8 corner tris
    let ix = hx - b;
    let iy = hy - b;
    let iz = hz - b;

    // 1. 6 inset flat faces
    for &sx in &[-1.0_f32, 1.0] {
        let n = Vec3::new(sx, 0.0, 0.0);
        let pts = [
            Vec3::new(sx * hx, -iy, -iz),
            Vec3::new(sx * hx, -iy, iz),
            Vec3::new(sx * hx, iy, iz),
            Vec3::new(sx * hx, iy, -iz),
        ];
        push_oriented_quad(&mut buf, pts, pts.map(|p| planar_uv(p, n)), n);
    }
    for &sy in &[-1.0_f32, 1.0] {
        let n = Vec3::new(0.0, sy, 0.0);
        let pts = [
            Vec3::new(-ix, sy * hy, -iz),
            Vec3::new(ix, sy * hy, -iz),
            Vec3::new(ix, sy * hy, iz),
            Vec3::new(-ix, sy * hy, iz),
        ];
        push_oriented_quad(&mut buf, pts, pts.map(|p| planar_uv(p, n)), n);
    }
    for &sz in &[-1.0_f32, 1.0] {
        let n = Vec3::new(0.0, 0.0, sz);
        let pts = [
            Vec3::new(-ix, -iy, sz * hz),
            Vec3::new(ix, -iy, sz * hz),
            Vec3::new(ix, iy, sz * hz),
            Vec3::new(-ix, iy, sz * hz),
        ];
        push_oriented_quad(&mut buf, pts, pts.map(|p| planar_uv(p, n)), n);
    }

    // 2. 12 edge bevel strips (4 along X, 4 along Y, 4 along Z)
    for &sy in &[-1.0_f32, 1.0] {
        for &sz in &[-1.0_f32, 1.0] {
            let n = Vec3::new(0.0, sy, sz).normalize();
            let pts = [
                Vec3::new(-ix, sy * hy, sz * iz),
                Vec3::new(ix, sy * hy, sz * iz),
                Vec3::new(ix, sy * iy, sz * hz),
                Vec3::new(-ix, sy * iy, sz * hz),
            ];
            push_oriented_quad(&mut buf, pts, pts.map(|p| planar_uv(p, n)), n);
        }
    }
    for &sx in &[-1.0_f32, 1.0] {
        for &sz in &[-1.0_f32, 1.0] {
            let n = Vec3::new(sx, 0.0, sz).normalize();
            let pts = [
                Vec3::new(sx * hx, -iy, sz * iz),
                Vec3::new(sx * hx, iy, sz * iz),
                Vec3::new(sx * ix, iy, sz * hz),
                Vec3::new(sx * ix, -iy, sz * hz),
            ];
            push_oriented_quad(&mut buf, pts, pts.map(|p| planar_uv(p, n)), n);
        }
    }
    for &sx in &[-1.0_f32, 1.0] {
        for &sy in &[-1.0_f32, 1.0] {
            let n = Vec3::new(sx, sy, 0.0).normalize();
            let pts = [
                Vec3::new(sx * hx, sy * iy, -iz),
                Vec3::new(sx * hx, sy * iy, iz),
                Vec3::new(sx * ix, sy * hy, iz),
                Vec3::new(sx * ix, sy * hy, -iz),
            ];
            push_oriented_quad(&mut buf, pts, pts.map(|p| planar_uv(p, n)), n);
        }
    }

    // 3. 8 corner chamfer triangles
    for &sx in &[-1.0_f32, 1.0] {
        for &sy in &[-1.0_f32, 1.0] {
            for &sz in &[-1.0_f32, 1.0] {
                let n = Vec3::new(sx, sy, sz).normalize();
                let pts = [
                    Vec3::new(sx * hx, sy * iy, sz * iz),
                    Vec3::new(sx * ix, sy * hy, sz * iz),
                    Vec3::new(sx * ix, sy * iy, sz * hz),
                ];
                push_oriented_tri(&mut buf, pts, pts.map(|p| planar_uv(p, n)), n);
            }
        }
    }

    buf
}

fn build_cylinder(radius_top: f32, radius_bottom: f32, height: f32, segments: u32) -> MeshBuf {
    build_lathe(&[[radius_bottom, 0.0], [radius_top, height]], segments, true)
}

fn build_sphere(radius: f32, rings: u32, segments: u32) -> MeshBuf {
    let mut buf = MeshBuf::default();
    let stride = segments + 1;
    let trig: Vec<(f32, f32)> = (0..=segments).map(|s| det_cos_sin(s, segments)).collect();

    for r in 0..=rings {
        let phi = PI * (r as f64) / (rings as f64);
        let sin_p = phi.sin() as f32;
        let cos_p = phi.cos() as f32;
        let v = r as f32 / rings as f32;
        for (s, &(c, sn)) in trig.iter().enumerate() {
            let u = s as f32 / segments as f32;
            let n = Vec3::new(sin_p * c, cos_p, -sin_p * sn).normalize_or_zero();
            let p = n * radius;
            buf.push_vertex(p, n, Vec2::new(u, v));
        }
    }

    for r in 0..rings {
        for s in 0..segments {
            let v00 = r * stride + s;
            let v10 = (r + 1) * stride + s;
            let v11 = v10 + 1;
            let v01 = v00 + 1;
            if r > 0 {
                buf.push_tri(v00, v10, v11);
            }
            if r + 1 < rings {
                buf.push_tri(v00, v11, v01);
            }
        }
    }

    buf
}

fn build_column(radius: f32, height: f32, flutes: u32, segments: u32) -> MeshBuf {
    let mut buf = MeshBuf::default();
    let plinth_h = (height * 0.08).clamp(0.04, radius * 0.9);
    let base_mold_h = (height * 0.08).clamp(0.04, radius * 0.85);
    let neck_h = (height * 0.08).clamp(0.04, radius * 0.85);
    let abacus_h = (height * 0.08).clamp(0.04, radius * 0.9);
    let shaft_y0 = plinth_h + base_mold_h;
    let shaft_y1 = (height - neck_h - abacus_h).max(shaft_y0 + height * 0.25);

    // 1. Beveled square plinth resting cleanly on y = 0
    let plinth_w = radius * 2.55;
    let plinth = build_box(
        [plinth_w, plinth_h, plinth_w],
        (plinth_h * 0.14).min(radius * 0.08),
    );
    buf.append_transformed(&plinth, Mat4::from_translation(Vec3::new(0.0, plinth_h * 0.5, 0.0)));

    // 2. Molded Attic torus / scotia base
    let lathe_segs = segments.clamp(12, 96);
    let base_profile = [
        [radius * 1.24, plinth_h],
        [radius * 1.28, plinth_h + base_mold_h * 0.22],
        [radius * 1.20, plinth_h + base_mold_h * 0.42],
        [radius * 1.06, plinth_h + base_mold_h * 0.62],
        [radius * 1.14, plinth_h + base_mold_h * 0.82],
        [radius * 1.00, shaft_y0],
    ];
    let base_mesh = build_lathe(&base_profile, lathe_segs, true);
    buf.append_transformed(&base_mesh, Mat4::IDENTITY);

    // 3. Sculpted fluted entasis shaft
    let shaft_segs = if flutes > 0 {
        segments.max(flutes * 4).clamp(16, MAX_SEGMENTS)
    } else {
        segments.clamp(12, MAX_SEGMENTS)
    };
    let shaft_rings = 14u32;
    let shaft_h = shaft_y1 - shaft_y0;
    let stride = shaft_segs + 1;

    let smoothstep = |e0: f32, e1: f32, x: f32| -> f32 {
        let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };

    let sample_shaft_r = |theta: f64, t: f32| -> f32 {
        // Classical subtle entasis curve (gentle swell at 1/3 height, tapering to 0.90 at top)
        let entasis = 1.0 - 0.10 * t + 0.025 * (t * std::f32::consts::PI).sin();
        let base_r = radius * entasis;
        if flutes == 0 {
            return base_r;
        }
        // Taper flutes smoothly into sculpted apophyge scallops at both shaft ends
        let end_fade = smoothstep(0.02, 0.09, t) * smoothstep(0.02, 0.09, 1.0 - t);
        let phase = (theta * flutes as f64 / (2.0 * PI)).rem_euclid(1.0) as f32;
        let groove = if phase > 0.12 && phase < 0.88 {
            let u = (phase - 0.12) / 0.76; // 0..1 inside flute channel
            (u * std::f32::consts::PI).sin().powf(0.75)
        } else {
            0.0
        };
        base_r - radius * 0.11 * groove * end_fade
    };

    let shaft_base = buf.vertices.len() as u32;
    let eps_theta = 2.0 * PI / (shaft_segs as f64 * 4.0);
    let eps_t = 0.005_f32;
    for r_idx in 0..=shaft_rings {
        let t = r_idx as f32 / shaft_rings as f32;
        let y = shaft_y0 + t * shaft_h;
        for s in 0..=shaft_segs {
            let theta = 2.0 * PI * (s as f64) / (shaft_segs as f64);
            let (c, sn) = det_cos_sin(s, shaft_segs);
            let rr = sample_shaft_r(theta, t);
            let pos = Vec3::new(rr * c, y, -rr * sn);

            // Central-difference analytical surface tangent & normal for crisp flute shading
            let r_plus = sample_shaft_r(theta + eps_theta, t);
            let r_minus = sample_shaft_r(theta - eps_theta, t);
            let dr_dtheta = (r_plus - r_minus) / (2.0 * eps_theta as f32);
            let dp_dtheta = Vec3::new(
                dr_dtheta * c - rr * sn,
                0.0,
                -dr_dtheta * sn - rr * c,
            );

            let t_hi = (t + eps_t).min(1.0);
            let t_lo = (t - eps_t).max(0.0);
            let dr_dy =
                (sample_shaft_r(theta, t_hi) - sample_shaft_r(theta, t_lo)) / ((t_hi - t_lo) * shaft_h);
            let dp_dy = Vec3::new(dr_dy * c, 1.0, -dr_dy * sn);
            let n = dp_dtheta.cross(dp_dy).normalize_or_zero();
            let u = s as f32 / shaft_segs as f32;
            let v = t * (shaft_h / (2.0 * std::f32::consts::PI * radius)).max(1.0);
            buf.push_vertex(pos, n, Vec2::new(u, v));
        }
    }
    for r_idx in 0..shaft_rings {
        for s in 0..shaft_segs {
            let v00 = shaft_base + r_idx * stride + s;
            let v10 = v00 + 1;
            let v01 = shaft_base + (r_idx + 1) * stride + s;
            let v11 = v01 + 1;
            buf.push_tri(v00, v10, v11);
            buf.push_tri(v00, v11, v01);
        }
    }

    // 4. Astragal necking + flaring Echinus capital collar
    let cap_y0 = shaft_y1;
    let cap_y1 = height - abacus_h;
    let cap_profile = [
        [radius * 0.90, cap_y0],
        [radius * 0.98, cap_y0 + (cap_y1 - cap_y0) * 0.16],
        [radius * 0.93, cap_y0 + (cap_y1 - cap_y0) * 0.30],
        [radius * 1.12, cap_y0 + (cap_y1 - cap_y0) * 0.65],
        [radius * 1.28, cap_y1],
    ];
    let cap_mesh = build_lathe(&cap_profile, lathe_segs, true);
    buf.append_transformed(&cap_mesh, Mat4::IDENTITY);

    // 5. Stepped beveled square Abacus capital crowning y = height
    let abacus_w = radius * 2.65;
    let abacus = build_box(
        [abacus_w, abacus_h, abacus_w],
        (abacus_h * 0.14).min(radius * 0.08),
    );
    buf.append_transformed(
        &abacus,
        Mat4::from_translation(Vec3::new(0.0, height - abacus_h * 0.5, 0.0)),
    );

    buf
}

fn cross2d(o: Vec2, a: Vec2, b: Vec2) -> f32 {
    (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x)
}

fn segments_properly_intersect(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    let c1 = cross2d(a, b, c);
    let c2 = cross2d(a, b, d);
    let c3 = cross2d(c, d, a);
    let c4 = cross2d(c, d, b);
    let eps = 1e-7;
    ((c1 > eps && c2 < -eps) || (c1 < -eps && c2 > eps))
        && ((c3 > eps && c4 < -eps) || (c3 < -eps && c4 > eps))
}

fn point_in_tri_2d(p: Vec2, a: Vec2, b: Vec2, c: Vec2) -> bool {
    let eps = -1e-7;
    cross2d(a, b, p) >= eps && cross2d(b, c, p) >= eps && cross2d(c, a, p) >= eps
}

/// Validate and ear-clip a simple 2D polygon into CCW triangle indices.
fn triangulate_polygon_2d(
    raw: &[[f32; 2]],
    part_idx: usize,
    source_id: &str,
) -> std::result::Result<(Vec<Vec2>, Vec<[usize; 3]>), MeshDiagnostic> {
    let mut pts: Vec<Vec2> = Vec::with_capacity(raw.len());
    for (k, p) in raw.iter().enumerate() {
        if !p[0].is_finite() || !p[1].is_finite() {
            return Err(MeshDiagnostic {
                code: "MESH_NON_FINITE_VERTEX".into(),
                source_id: source_id.into(),
                pointer: format!("/parts/{part_idx}/shape/polygon/{k}"),
                message: "extrude polygon point contains non-finite coordinate".into(),
                observed: Some(json!(p)),
                limit: None,
            });
        }
        let v = Vec2::new(p[0], p[1]);
        if pts.last().is_none_or(|prev| prev.distance_squared(v) > 1e-12) {
            pts.push(v);
        }
    }
    if pts.len() >= 2 && pts.first().unwrap().distance_squared(*pts.last().unwrap()) <= 1e-12 {
        pts.pop();
    }
    if pts.len() < 3 {
        return Err(MeshDiagnostic {
            code: "MESH_INVALID_POLYGON".into(),
            source_id: source_id.into(),
            pointer: format!("/parts/{part_idx}/shape/polygon"),
            message: "extrude polygon must contain at least 3 distinct points".into(),
            observed: Some(json!(pts.len())),
            limit: Some(json!(3)),
        });
    }

    // Reject self-intersecting non-adjacent edges before area check (symmetric bowties have area 0)
    let n = pts.len();
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        for j in (i + 2)..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            let c = pts[j];
            let d = pts[(j + 1) % n];
            if segments_properly_intersect(a, b, c, d) {
                return Err(MeshDiagnostic {
                    code: "MESH_SELF_INTERSECTING_POLYGON".into(),
                    source_id: source_id.into(),
                    pointer: format!("/parts/{part_idx}/shape/polygon/{j}"),
                    message: format!("extrude polygon edge {j} intersects non-adjacent edge {i}"),
                    observed: Some(json!([c.x, c.y])),
                    limit: None,
                });
            }
        }
    }

    // Signed area (shoelace formula)
    let mut area2 = 0.0_f64;
    for i in 0..pts.len() {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        area2 += (a.x as f64) * (b.y as f64) - (b.x as f64) * (a.y as f64);
    }
    if area2.abs() < 1e-8 {
        return Err(MeshDiagnostic {
            code: "MESH_DEGENERATE_POLYGON".into(),
            source_id: source_id.into(),
            pointer: format!("/parts/{part_idx}/shape/polygon"),
            message: "extrude polygon has near-zero area".into(),
            observed: Some(json!(area2 * 0.5)),
            limit: Some(json!(1e-8)),
        });
    }

    // Ensure CCW winding for ear clipping
    if area2 < 0.0 {
        pts.reverse();
    }

    let mut ring: Vec<usize> = (0..pts.len()).collect();
    let mut tris: Vec<[usize; 3]> = Vec::with_capacity(pts.len().saturating_sub(2));
    let mut guard = 0usize;
    let max_iters = pts.len() * pts.len() + 16;

    while ring.len() > 3 {
        guard += 1;
        if guard > max_iters {
            return Err(MeshDiagnostic {
                code: "MESH_EARCLIP_FAILED".into(),
                source_id: source_id.into(),
                pointer: format!("/parts/{part_idx}/shape/polygon"),
                message: "failed to triangulate polygon via ear-clipping".into(),
                observed: None,
                limit: None,
            });
        }

        let m = ring.len();
        let mut clipped = false;
        for idx in 0..m {
            let prev = ring[(idx + m - 1) % m];
            let curr = ring[idx];
            let next = ring[(idx + 1) % m];
            let a = pts[prev];
            let b = pts[curr];
            let c = pts[next];
            if cross2d(a, b, c) <= 1e-8 {
                continue;
            }
            let mut has_interior = false;
            for &other in &ring {
                if other == prev || other == curr || other == next {
                    continue;
                }
                let p = pts[other];
                if p.distance_squared(a) < 1e-12
                    || p.distance_squared(b) < 1e-12
                    || p.distance_squared(c) < 1e-12
                {
                    continue;
                }
                if point_in_tri_2d(p, a, b, c) {
                    has_interior = true;
                    break;
                }
            }
            if !has_interior {
                tris.push([prev, curr, next]);
                ring.remove(idx);
                clipped = true;
                break;
            }
        }

        if !clipped {
            // Trim a redundant collinear vertex if present
            let mut removed_collinear = false;
            for idx in 0..m {
                let prev = ring[(idx + m - 1) % m];
                let curr = ring[idx];
                let next = ring[(idx + 1) % m];
                if cross2d(pts[prev], pts[curr], pts[next]).abs() <= 1e-8 {
                    ring.remove(idx);
                    removed_collinear = true;
                    break;
                }
            }
            if !removed_collinear {
                return Err(MeshDiagnostic {
                    code: "MESH_EARCLIP_FAILED".into(),
                    source_id: source_id.into(),
                    pointer: format!("/parts/{part_idx}/shape/polygon"),
                    message: "polygon contains no valid convex ear".into(),
                    observed: None,
                    limit: None,
                });
            }
        }
    }

    if ring.len() == 3 && cross2d(pts[ring[0]], pts[ring[1]], pts[ring[2]]).abs() > 1e-10 {
        tris.push([ring[0], ring[1], ring[2]]);
    }

    if tris.is_empty() {
        return Err(MeshDiagnostic {
            code: "MESH_DEGENERATE_POLYGON".into(),
            source_id: source_id.into(),
            pointer: format!("/parts/{part_idx}/shape/polygon"),
            message: "extrude polygon produced zero triangles".into(),
            observed: None,
            limit: None,
        });
    }

    Ok((pts, tris))
}

fn build_extrude(pts: &[Vec2], tris: &[[usize; 3]], depth: f32) -> MeshBuf {
    let mut buf = MeshBuf::default();
    let hz = depth * 0.5;
    let mut min_xy = Vec2::splat(f32::INFINITY);
    let mut max_xy = Vec2::splat(f32::NEG_INFINITY);
    for &p in pts {
        min_xy = min_xy.min(p);
        max_xy = max_xy.max(p);
    }

    // Front face (+Z, CCW)
    let front_base = buf.vertices.len() as u32;
    for &p in pts {
        buf.push_vertex(Vec3::new(p.x, p.y, hz), Vec3::Z, Vec2::new(p.x - min_xy.x, p.y - min_xy.y));
    }
    for &[a, b, c] in tris {
        buf.push_tri(front_base + a as u32, front_base + b as u32, front_base + c as u32);
    }

    // Back face (-Z, reversed winding)
    let back_base = buf.vertices.len() as u32;
    for &p in pts {
        buf.push_vertex(
            Vec3::new(p.x, p.y, -hz),
            Vec3::NEG_Z,
            Vec2::new(max_xy.x - p.x, p.y - min_xy.y),
        );
    }
    for &[a, b, c] in tris {
        buf.push_tri(back_base + a as u32, back_base + c as u32, back_base + b as u32);
    }

    // Sharp-shaded side walls around the CCW perimeter
    let mut perim = 0.0_f32;
    for i in 0..pts.len() {
        let p0 = pts[i];
        let p1 = pts[(i + 1) % pts.len()];
        let edge = p1 - p0;
        let len = edge.length();
        if len < 1e-6 {
            continue;
        }
        let n = Vec3::new(edge.y / len, -edge.x / len, 0.0);
        let u0 = perim;
        let u1 = perim + len;
        perim = u1;

        let f0 = Vec3::new(p0.x, p0.y, hz);
        let b0 = Vec3::new(p0.x, p0.y, -hz);
        let b1 = Vec3::new(p1.x, p1.y, -hz);
        let f1 = Vec3::new(p1.x, p1.y, hz);
        push_oriented_quad(
            &mut buf,
            [f0, b0, b1, f1],
            [
                Vec2::new(u0, depth),
                Vec2::new(u0, 0.0),
                Vec2::new(u1, 0.0),
                Vec2::new(u1, depth),
            ],
            n,
        );
    }

    buf
}

fn check_vec3_finite(
    v: [f32; 3],
    source_id: &str,
    pointer: &str,
    diags: &mut Vec<MeshDiagnostic>,
) {
    if !v.iter().all(|x| x.is_finite()) {
        diags.push(MeshDiagnostic {
            code: "MESH_NON_FINITE_TRANSFORM".into(),
            source_id: source_id.into(),
            pointer: pointer.into(),
            message: "transform vector contains non-finite component".into(),
            observed: Some(json!(v)),
            limit: None,
        });
    }
}

/// Validate a [`MeshRecipe`] and pre-triangulate any `Extrude` polygons, collecting exact
/// JSON Pointer diagnostics for every violation.
fn validate_recipe(
    recipe: &MeshRecipe,
) -> std::result::Result<BTreeMap<usize, (Vec<Vec2>, Vec<[usize; 3]>)>, MeshBuildError> {
    let mut diags = Vec::new();
    let mut extrude_cache = BTreeMap::new();

    if recipe.parts.is_empty() {
        diags.push(MeshDiagnostic {
            code: "MESH_EMPTY_PARTS".into(),
            source_id: recipe.name.clone(),
            pointer: "/parts".into(),
            message: "mesh recipe must contain at least one part".into(),
            observed: Some(json!(0)),
            limit: Some(json!(1)),
        });
    } else if recipe.parts.len() > MAX_PARTS {
        diags.push(MeshDiagnostic {
            code: "MESH_PART_LIMIT".into(),
            source_id: recipe.name.clone(),
            pointer: "/parts".into(),
            message: format!("part count {} exceeds limit {MAX_PARTS}", recipe.parts.len()),
            observed: Some(json!(recipe.parts.len())),
            limit: Some(json!(MAX_PARTS)),
        });
    }

    for (name, mat) in &recipe.materials {
        if !mat.base_color.iter().all(|v| v.is_finite()) {
            diags.push(MeshDiagnostic {
                code: "MESH_INVALID_MATERIAL".into(),
                source_id: name.clone(),
                pointer: format!("/materials/{name}/base_color"),
                message: "base_color must be finite".into(),
                observed: Some(json!(mat.base_color)),
                limit: None,
            });
        }
        if !mat.metallic.is_finite() || !(0.0..=1.0).contains(&mat.metallic) {
            diags.push(MeshDiagnostic {
                code: "MESH_INVALID_MATERIAL".into(),
                source_id: name.clone(),
                pointer: format!("/materials/{name}/metallic"),
                message: "metallic must be finite within [0.0, 1.0]".into(),
                observed: Some(json!(mat.metallic)),
                limit: Some(json!([0.0, 1.0])),
            });
        }
        if !mat.roughness.is_finite() || !(0.0..=1.0).contains(&mat.roughness) {
            diags.push(MeshDiagnostic {
                code: "MESH_INVALID_MATERIAL".into(),
                source_id: name.clone(),
                pointer: format!("/materials/{name}/roughness"),
                message: "roughness must be finite within [0.0, 1.0]".into(),
                observed: Some(json!(mat.roughness)),
                limit: Some(json!([0.0, 1.0])),
            });
        }
        if !mat.emissive.iter().all(|v| v.is_finite() && *v >= 0.0) {
            diags.push(MeshDiagnostic {
                code: "MESH_INVALID_MATERIAL".into(),
                source_id: name.clone(),
                pointer: format!("/materials/{name}/emissive"),
                message: "emissive components must be finite and >= 0.0".into(),
                observed: Some(json!(mat.emissive)),
                limit: Some(json!(0.0)),
            });
        }
    }

    for (i, part) in recipe.parts.iter().enumerate() {
        let sid = if part.id.is_empty() {
            format!("part_{i}")
        } else {
            part.id.clone()
        };

        if !recipe.materials.contains_key(&part.material) {
            diags.push(MeshDiagnostic {
                code: "MESH_UNKNOWN_MATERIAL".into(),
                source_id: sid.clone(),
                pointer: format!("/parts/{i}/material"),
                message: format!("unknown material `{}`", part.material),
                observed: Some(json!(part.material)),
                limit: None,
            });
        }
        check_vec3_finite(part.pos, &sid, &format!("/parts/{i}/pos"), &mut diags);
        check_vec3_finite(part.rot_deg, &sid, &format!("/parts/{i}/rot_deg"), &mut diags);
        check_vec3_finite(part.scale, &sid, &format!("/parts/{i}/scale"), &mut diags);
        if part.scale.iter().any(|s| s.abs() < 1e-6) {
            diags.push(MeshDiagnostic {
                code: "MESH_SINGULAR_SCALE".into(),
                source_id: sid.clone(),
                pointer: format!("/parts/{i}/scale"),
                message: "part scale components must be non-zero".into(),
                observed: Some(json!(part.scale)),
                limit: Some(json!(1e-6)),
            });
        }

        if let Some(rep) = &part.repeat {
            if rep.count == 0 || rep.count > MAX_REPEAT_COUNT {
                diags.push(MeshDiagnostic {
                    code: "MESH_INVALID_REPEAT".into(),
                    source_id: sid.clone(),
                    pointer: format!("/parts/{i}/repeat/count"),
                    message: format!(
                        "repeat count {} must be within 1..={MAX_REPEAT_COUNT}",
                        rep.count
                    ),
                    observed: Some(json!(rep.count)),
                    limit: Some(json!([1, MAX_REPEAT_COUNT])),
                });
            }
            check_vec3_finite(
                rep.step_pos,
                &sid,
                &format!("/parts/{i}/repeat/step_pos"),
                &mut diags,
            );
            check_vec3_finite(
                rep.step_rot_deg,
                &sid,
                &format!("/parts/{i}/repeat/step_rot_deg"),
                &mut diags,
            );
            check_vec3_finite(
                rep.step_scale,
                &sid,
                &format!("/parts/{i}/repeat/step_scale"),
                &mut diags,
            );
            if rep.step_scale.iter().any(|s| s.abs() < 1e-6) {
                diags.push(MeshDiagnostic {
                    code: "MESH_SINGULAR_SCALE".into(),
                    source_id: sid.clone(),
                    pointer: format!("/parts/{i}/repeat/step_scale"),
                    message: "repeat step_scale components must be non-zero".into(),
                    observed: Some(json!(rep.step_scale)),
                    limit: Some(json!(1e-6)),
                });
            }
        }

        match &part.shape {
            ShapeOp::Lathe {
                profile, segments, ..
            } => {
                if profile.len() < 2 {
                    diags.push(MeshDiagnostic {
                        code: "MESH_INVALID_PROFILE".into(),
                        source_id: sid.clone(),
                        pointer: format!("/parts/{i}/shape/profile"),
                        message: "lathe profile requires at least 2 points".into(),
                        observed: Some(json!(profile.len())),
                        limit: Some(json!(2)),
                    });
                }
                let mut has_non_zero_radius = false;
                for (k, pt) in profile.iter().enumerate() {
                    if !pt[0].is_finite() || !pt[1].is_finite() {
                        diags.push(MeshDiagnostic {
                            code: "MESH_INVALID_PROFILE".into(),
                            source_id: sid.clone(),
                            pointer: format!("/parts/{i}/shape/profile/{k}"),
                            message: "lathe profile point must be finite".into(),
                            observed: Some(json!(pt)),
                            limit: None,
                        });
                    } else if pt[0] < 0.0 {
                        diags.push(MeshDiagnostic {
                            code: "MESH_INVALID_PROFILE".into(),
                            source_id: sid.clone(),
                            pointer: format!("/parts/{i}/shape/profile/{k}"),
                            message: format!("lathe radius {} must be >= 0.0", pt[0]),
                            observed: Some(json!(pt[0])),
                            limit: Some(json!(0.0)),
                        });
                    } else if pt[0] > 1e-6 {
                        has_non_zero_radius = true;
                    }
                }
                if profile.len() >= 2 && !has_non_zero_radius {
                    diags.push(MeshDiagnostic {
                        code: "MESH_DEGENERATE_PROFILE".into(),
                        source_id: sid.clone(),
                        pointer: format!("/parts/{i}/shape/profile"),
                        message: "lathe profile must have at least one point with radius > 0".into(),
                        observed: Some(json!(0.0)),
                        limit: Some(json!(1e-6)),
                    });
                }
                if *segments < 3 || *segments > MAX_SEGMENTS {
                    diags.push(MeshDiagnostic {
                        code: "MESH_INVALID_SEGMENTS".into(),
                        source_id: sid.clone(),
                        pointer: format!("/parts/{i}/shape/segments"),
                        message: format!("lathe segments {segments} must be within 3..={MAX_SEGMENTS}"),
                        observed: Some(json!(segments)),
                        limit: Some(json!([3, MAX_SEGMENTS])),
                    });
                }
            }
            ShapeOp::Box { size, bevel } => {
                for (axis, &dim) in size.iter().enumerate() {
                    if !dim.is_finite() || dim <= 0.0 {
                        diags.push(MeshDiagnostic {
                            code: "MESH_INVALID_BOX".into(),
                            source_id: sid.clone(),
                            pointer: format!("/parts/{i}/shape/size/{axis}"),
                            message: format!("box dimension {dim} must be > 0.0"),
                            observed: Some(json!(dim)),
                            limit: Some(json!(0.0)),
                        });
                    }
                }
                if !bevel.is_finite() || *bevel < 0.0 {
                    diags.push(MeshDiagnostic {
                        code: "MESH_INVALID_BEVEL".into(),
                        source_id: sid.clone(),
                        pointer: format!("/parts/{i}/shape/bevel"),
                        message: format!("box bevel {bevel} must be >= 0.0"),
                        observed: Some(json!(bevel)),
                        limit: Some(json!(0.0)),
                    });
                }
            }
            ShapeOp::Cylinder {
                radius_top,
                radius_bottom,
                height,
                segments,
            } => {
                if !radius_top.is_finite() || *radius_top < 0.0 {
                    diags.push(MeshDiagnostic {
                        code: "MESH_INVALID_CYLINDER".into(),
                        source_id: sid.clone(),
                        pointer: format!("/parts/{i}/shape/radius_top"),
                        message: format!("cylinder radius_top {radius_top} must be >= 0.0"),
                        observed: Some(json!(radius_top)),
                        limit: Some(json!(0.0)),
                    });
                }
                if !radius_bottom.is_finite() || *radius_bottom < 0.0 {
                    diags.push(MeshDiagnostic {
                        code: "MESH_INVALID_CYLINDER".into(),
                        source_id: sid.clone(),
                        pointer: format!("/parts/{i}/shape/radius_bottom"),
                        message: format!("cylinder radius_bottom {radius_bottom} must be >= 0.0"),
                        observed: Some(json!(radius_bottom)),
                        limit: Some(json!(0.0)),
                    });
                }
                if *radius_top <= 1e-6 && *radius_bottom <= 1e-6 {
                    diags.push(MeshDiagnostic {
                        code: "MESH_INVALID_CYLINDER".into(),
                        source_id: sid.clone(),
                        pointer: format!("/parts/{i}/shape"),
                        message: "cylinder must have at least one positive radius".into(),
                        observed: Some(json!([radius_top, radius_bottom])),
                        limit: Some(json!(1e-6)),
                    });
                }
                if !height.is_finite() || *height <= 0.0 {
                    diags.push(MeshDiagnostic {
                        code: "MESH_INVALID_CYLINDER".into(),
                        source_id: sid.clone(),
                        pointer: format!("/parts/{i}/shape/height"),
                        message: format!("cylinder height {height} must be > 0.0"),
                        observed: Some(json!(height)),
                        limit: Some(json!(0.0)),
                    });
                }
                if *segments < 3 || *segments > MAX_SEGMENTS {
                    diags.push(MeshDiagnostic {
                        code: "MESH_INVALID_SEGMENTS".into(),
                        source_id: sid.clone(),
                        pointer: format!("/parts/{i}/shape/segments"),
                        message: format!(
                            "cylinder segments {segments} must be within 3..={MAX_SEGMENTS}"
                        ),
                        observed: Some(json!(segments)),
                        limit: Some(json!([3, MAX_SEGMENTS])),
                    });
                }
            }
            ShapeOp::Sphere {
                radius,
                rings,
                segments,
            } => {
                if !radius.is_finite() || *radius <= 0.0 {
                    diags.push(MeshDiagnostic {
                        code: "MESH_INVALID_SPHERE".into(),
                        source_id: sid.clone(),
                        pointer: format!("/parts/{i}/shape/radius"),
                        message: format!("sphere radius {radius} must be > 0.0"),
                        observed: Some(json!(radius)),
                        limit: Some(json!(0.0)),
                    });
                }
                if *rings < 2 || *rings > MAX_RINGS {
                    diags.push(MeshDiagnostic {
                        code: "MESH_INVALID_RINGS".into(),
                        source_id: sid.clone(),
                        pointer: format!("/parts/{i}/shape/rings"),
                        message: format!("sphere rings {rings} must be within 2..={MAX_RINGS}"),
                        observed: Some(json!(rings)),
                        limit: Some(json!([2, MAX_RINGS])),
                    });
                }
                if *segments < 3 || *segments > MAX_SEGMENTS {
                    diags.push(MeshDiagnostic {
                        code: "MESH_INVALID_SEGMENTS".into(),
                        source_id: sid.clone(),
                        pointer: format!("/parts/{i}/shape/segments"),
                        message: format!(
                            "sphere segments {segments} must be within 3..={MAX_SEGMENTS}"
                        ),
                        observed: Some(json!(segments)),
                        limit: Some(json!([3, MAX_SEGMENTS])),
                    });
                }
            }
            ShapeOp::Column {
                radius,
                height,
                flutes,
                segments,
            } => {
                if !radius.is_finite() || *radius <= 0.0 {
                    diags.push(MeshDiagnostic {
                        code: "MESH_INVALID_COLUMN".into(),
                        source_id: sid.clone(),
                        pointer: format!("/parts/{i}/shape/radius"),
                        message: format!("column radius {radius} must be > 0.0"),
                        observed: Some(json!(radius)),
                        limit: Some(json!(0.0)),
                    });
                }
                if !height.is_finite() || *height <= 0.0 {
                    diags.push(MeshDiagnostic {
                        code: "MESH_INVALID_COLUMN".into(),
                        source_id: sid.clone(),
                        pointer: format!("/parts/{i}/shape/height"),
                        message: format!("column height {height} must be > 0.0"),
                        observed: Some(json!(height)),
                        limit: Some(json!(0.0)),
                    });
                }
                if *flutes > MAX_FLUTES {
                    diags.push(MeshDiagnostic {
                        code: "MESH_INVALID_COLUMN".into(),
                        source_id: sid.clone(),
                        pointer: format!("/parts/{i}/shape/flutes"),
                        message: format!("column flutes {flutes} exceeds limit {MAX_FLUTES}"),
                        observed: Some(json!(flutes)),
                        limit: Some(json!(MAX_FLUTES)),
                    });
                }
                if *segments < 6 || *segments > MAX_SEGMENTS {
                    diags.push(MeshDiagnostic {
                        code: "MESH_INVALID_SEGMENTS".into(),
                        source_id: sid.clone(),
                        pointer: format!("/parts/{i}/shape/segments"),
                        message: format!(
                            "column segments {segments} must be within 6..={MAX_SEGMENTS}"
                        ),
                        observed: Some(json!(segments)),
                        limit: Some(json!([6, MAX_SEGMENTS])),
                    });
                }
            }
            ShapeOp::Extrude { polygon, depth } => {
                if !depth.is_finite() || *depth <= 0.0 {
                    diags.push(MeshDiagnostic {
                        code: "MESH_INVALID_EXTRUDE".into(),
                        source_id: sid.clone(),
                        pointer: format!("/parts/{i}/shape/depth"),
                        message: format!("extrude depth {depth} must be > 0.0"),
                        observed: Some(json!(depth)),
                        limit: Some(json!(0.0)),
                    });
                }
                match triangulate_polygon_2d(polygon, i, &sid) {
                    Ok(tri) => {
                        extrude_cache.insert(i, tri);
                    }
                    Err(d) => diags.push(d),
                }
            }
            ShapeOp::Cloth { width, drop, sag, folds, fold_depth, wrinkle, segments, thickness, .. } => {
                let ok = [*width, *drop].iter().all(|v| v.is_finite() && *v > 0.0)
                    && [*sag, *folds, *fold_depth, *wrinkle, *thickness].iter().all(|v| v.is_finite() && *v >= 0.0)
                    && *sag <= *drop
                    && segments.iter().all(|n| (2..=128).contains(n));
                if !ok {
                    diags.push(MeshDiagnostic {
                        code: "MESH_INVALID_CLOTH".into(),
                        source_id: sid.clone(),
                        pointer: format!("/parts/{i}/shape"),
                        message: "cloth needs width, drop > 0; sag <= drop; non-negative folds/fold_depth/wrinkle/thickness; segments 2..=128".into(),
                        observed: Some(json!([width, drop, sag, segments])),
                        limit: None,
                    });
                }
            }
        }
    }

    for (s, sock) in recipe.sockets.iter().enumerate() {
        if sock.name.trim().is_empty() {
            diags.push(MeshDiagnostic {
                code: "MESH_INVALID_SOCKET".into(),
                source_id: format!("socket_{s}"),
                pointer: format!("/sockets/{s}/name"),
                message: "socket name must not be empty".into(),
                observed: Some(json!(sock.name)),
                limit: None,
            });
        }
        check_vec3_finite(sock.pos, &sock.name, &format!("/sockets/{s}/pos"), &mut diags);
        check_vec3_finite(
            sock.rot_deg,
            &sock.name,
            &format!("/sockets/{s}/rot_deg"),
            &mut diags,
        );
    }

    if diags.is_empty() {
        Ok(extrude_cache)
    } else {
        Err(MeshBuildError { diagnostics: diags })
    }
}

struct GlbMaterialDef {
    name: String,
    base_color: [f32; 4],
    metallic: f32,
    roughness: f32,
    emissive: [f32; 3],
    normal_scale: f32,
    occlusion_strength: f32,
    double_sided: bool,
    alpha_mode: &'static str,
    alpha_cutoff: Option<f32>,
    unlit: bool,
    base_color_image: Option<(Vec<u8>, &'static str)>,
    normal_image: Option<(Vec<u8>, &'static str)>,
    mr_image: Option<(Vec<u8>, &'static str)>,
    ao_image: Option<(Vec<u8>, &'static str)>,
    emissive_image: Option<(Vec<u8>, &'static str)>,
}

struct GlbSocketDef {
    name: String,
    pos: [f32; 3],
    rotation: [f32; 4],
}

struct GlbAssembly {
    glb_bytes: Vec<u8>,
    sha256: String,
    triangles: usize,
    bounds_min: [f32; 3],
    bounds_max: [f32; 3],
}

fn append_aligned(bin: &mut Vec<u8>, data: &[u8]) -> usize {
    bin.resize(bin.len().next_multiple_of(4), 0);
    let offset = bin.len();
    bin.extend_from_slice(data);
    bin.resize(bin.len().next_multiple_of(4), 0);
    offset
}

/// Assemble quantized primitives, materials (with optional embedded PNG/JPEG textures),
/// and empty socket child nodes into a deterministic binary glTF 2.0 (`.glb`) blob.
fn assemble_glb(
    root_name: &str,
    generator: &str,
    mut prim_data: Vec<(GlbMaterialDef, MeshBuf)>,
    sockets: &[GlbSocketDef],
) -> Result<GlbAssembly> {
    let mut bin: Vec<u8> = Vec::new();
    let mut buffer_views: Vec<Value> = Vec::new();
    let mut accessors: Vec<Value> = Vec::new();
    let mut images: Vec<Value> = Vec::new();
    let mut textures: Vec<Value> = Vec::new();
    let mut materials: Vec<Value> = Vec::new();
    let mut primitives: Vec<Value> = Vec::new();
    let mut uses_unlit = false;

    let mut global_min = Vec3::splat(f32::INFINITY);
    let mut global_max = Vec3::splat(f32::NEG_INFINITY);
    let mut total_triangles = 0usize;

    fn push_image(
        bytes: &[u8],
        mime: &str,
        bin: &mut Vec<u8>,
        buffer_views: &mut Vec<Value>,
        images: &mut Vec<Value>,
        textures: &mut Vec<Value>,
    ) -> usize {
        let offset = append_aligned(bin, bytes);
        let bv_idx = buffer_views.len();
        buffer_views.push(json!({
            "buffer": 0,
            "byteOffset": offset,
            "byteLength": bytes.len(),
        }));
        let img_idx = images.len();
        images.push(json!({
            "bufferView": bv_idx,
            "mimeType": mime,
        }));
        let tex_idx = textures.len();
        textures.push(json!({
            "sampler": 0,
            "source": img_idx,
        }));
        tex_idx
    }

    for (mat, buf) in &mut prim_data {
        if buf.vertices.is_empty() || buf.indices.is_empty() {
            continue;
        }
        // Quantize positions first, then compute tangents on quantized geometry
        for v in &mut buf.vertices {
            v.pos = Vec3::from_array(quantize_vec3_pos(v.pos));
            v.uv = Vec2::new(quantize_attr(v.uv.x), quantize_attr(v.uv.y));
        }
        compute_tangents(buf);

        let mut pmin = Vec3::splat(f32::INFINITY);
        let mut pmax = Vec3::splat(f32::NEG_INFINITY);
        let mut pos_bytes = Vec::with_capacity(buf.vertices.len() * 12);
        let mut norm_bytes = Vec::with_capacity(buf.vertices.len() * 12);
        let mut tan_bytes = Vec::with_capacity(buf.vertices.len() * 16);
        let mut uv_bytes = Vec::with_capacity(buf.vertices.len() * 8);

        for v in &buf.vertices {
            pmin = pmin.min(v.pos);
            pmax = pmax.max(v.pos);
            global_min = global_min.min(v.pos);
            global_max = global_max.max(v.pos);

            for c in v.pos.to_array() {
                pos_bytes.extend_from_slice(&clean_f32(c).to_le_bytes());
            }
            for c in v.normal.to_array() {
                norm_bytes.extend_from_slice(&clean_f32(c).to_le_bytes());
            }
            for c in v.tangent.to_array() {
                tan_bytes.extend_from_slice(&clean_f32(c).to_le_bytes());
            }
            for c in v.uv.to_array() {
                uv_bytes.extend_from_slice(&clean_f32(c).to_le_bytes());
            }
        }

        let mut idx_bytes = Vec::with_capacity(buf.indices.len() * 4);
        for &idx in &buf.indices {
            idx_bytes.extend_from_slice(&idx.to_le_bytes());
        }
        total_triangles += buf.indices.len() / 3;

        let pos_off = append_aligned(&mut bin, &pos_bytes);
        let pos_bv = buffer_views.len();
        buffer_views.push(json!({
            "buffer": 0,
            "byteOffset": pos_off,
            "byteLength": pos_bytes.len(),
            "target": 34962,
        }));
        let pos_acc = accessors.len();
        accessors.push(json!({
            "bufferView": pos_bv,
            "componentType": 5126,
            "count": buf.vertices.len(),
            "type": "VEC3",
            "min": [clean_f32(pmin.x), clean_f32(pmin.y), clean_f32(pmin.z)],
            "max": [clean_f32(pmax.x), clean_f32(pmax.y), clean_f32(pmax.z)],
        }));

        let norm_off = append_aligned(&mut bin, &norm_bytes);
        let norm_bv = buffer_views.len();
        buffer_views.push(json!({
            "buffer": 0,
            "byteOffset": norm_off,
            "byteLength": norm_bytes.len(),
            "target": 34962,
        }));
        let norm_acc = accessors.len();
        accessors.push(json!({
            "bufferView": norm_bv,
            "componentType": 5126,
            "count": buf.vertices.len(),
            "type": "VEC3",
        }));

        let tan_off = append_aligned(&mut bin, &tan_bytes);
        let tan_bv = buffer_views.len();
        buffer_views.push(json!({
            "buffer": 0,
            "byteOffset": tan_off,
            "byteLength": tan_bytes.len(),
            "target": 34962,
        }));
        let tan_acc = accessors.len();
        accessors.push(json!({
            "bufferView": tan_bv,
            "componentType": 5126,
            "count": buf.vertices.len(),
            "type": "VEC4",
        }));

        let uv_off = append_aligned(&mut bin, &uv_bytes);
        let uv_bv = buffer_views.len();
        buffer_views.push(json!({
            "buffer": 0,
            "byteOffset": uv_off,
            "byteLength": uv_bytes.len(),
            "target": 34962,
        }));
        let uv_acc = accessors.len();
        accessors.push(json!({
            "bufferView": uv_bv,
            "componentType": 5126,
            "count": buf.vertices.len(),
            "type": "VEC2",
        }));

        // Only cloth carries authored UV1 coordinates; rigid recipes keep the old GLB layout.
        let uv1_acc = buf.vertices.iter().any(|v| v.uv1 != Vec2::ZERO).then(|| {
            let mut bytes = Vec::with_capacity(buf.vertices.len() * 8);
            for v in &buf.vertices {
                for c in v.uv1.to_array() {
                    bytes.extend_from_slice(&c.to_le_bytes());
                }
            }
            let offset = append_aligned(&mut bin, &bytes);
            let view = buffer_views.len();
            buffer_views.push(json!({
                "buffer": 0, "byteOffset": offset, "byteLength": bytes.len(), "target": 34962,
            }));
            let index = accessors.len();
            accessors.push(json!({
                "bufferView": view, "componentType": 5126, "count": buf.vertices.len(), "type": "VEC2",
            }));
            index
        });

        let idx_off = append_aligned(&mut bin, &idx_bytes);
        let idx_bv = buffer_views.len();
        buffer_views.push(json!({
            "buffer": 0,
            "byteOffset": idx_off,
            "byteLength": idx_bytes.len(),
            "target": 34963,
        }));
        let idx_acc = accessors.len();
        accessors.push(json!({
            "bufferView": idx_bv,
            "componentType": 5125,
            "count": buf.indices.len(),
            "type": "SCALAR",
        }));

        let mut pbr = serde_json::Map::new();
        pbr.insert(
            "baseColorFactor".into(),
            json!(mat.base_color.map(clean_f32)),
        );
        pbr.insert("metallicFactor".into(), json!(clean_f32(mat.metallic)));
        pbr.insert("roughnessFactor".into(), json!(clean_f32(mat.roughness)));
        if let Some((bytes, mime)) = &mat.base_color_image {
            let tex = push_image(
                bytes,
                mime,
                &mut bin,
                &mut buffer_views,
                &mut images,
                &mut textures,
            );
            pbr.insert("baseColorTexture".into(), json!({ "index": tex }));
        }
        if let Some((bytes, mime)) = &mat.mr_image {
            let tex = push_image(
                bytes,
                mime,
                &mut bin,
                &mut buffer_views,
                &mut images,
                &mut textures,
            );
            pbr.insert("metallicRoughnessTexture".into(), json!({ "index": tex }));
        }

        let mut mat_obj = serde_json::Map::new();
        mat_obj.insert("name".into(), json!(mat.name));
        mat_obj.insert("pbrMetallicRoughness".into(), Value::Object(pbr));
        if let Some((bytes, mime)) = &mat.normal_image {
            let tex = push_image(
                bytes,
                mime,
                &mut bin,
                &mut buffer_views,
                &mut images,
                &mut textures,
            );
            mat_obj.insert(
                "normalTexture".into(),
                json!({ "index": tex, "scale": clean_f32(mat.normal_scale) }),
            );
        }
        if let Some((bytes, mime)) = &mat.ao_image {
            let tex = push_image(
                bytes,
                mime,
                &mut bin,
                &mut buffer_views,
                &mut images,
                &mut textures,
            );
            mat_obj.insert(
                "occlusionTexture".into(),
                json!({ "index": tex, "strength": clean_f32(mat.occlusion_strength) }),
            );
        }
        let has_emissive_tex = mat.emissive_image.is_some();
        if let Some((bytes, mime)) = &mat.emissive_image {
            let tex = push_image(
                bytes,
                mime,
                &mut bin,
                &mut buffer_views,
                &mut images,
                &mut textures,
            );
            mat_obj.insert("emissiveTexture".into(), json!({ "index": tex }));
        }
        let em_nonzero = mat.emissive.iter().any(|&c| c > 0.0);
        if em_nonzero {
            mat_obj.insert("emissiveFactor".into(), json!(mat.emissive.map(clean_f32)));
        } else if has_emissive_tex {
            mat_obj.insert("emissiveFactor".into(), json!([1.0, 1.0, 1.0]));
        }
        if mat.double_sided {
            mat_obj.insert("doubleSided".into(), json!(true));
        }
        if mat.alpha_mode != "OPAQUE" {
            mat_obj.insert("alphaMode".into(), json!(mat.alpha_mode));
            if let Some(cut) = mat.alpha_cutoff {
                mat_obj.insert("alphaCutoff".into(), json!(clean_f32(cut)));
            }
        }
        if mat.unlit {
            uses_unlit = true;
            mat_obj.insert("extensions".into(), json!({ "KHR_materials_unlit": {} }));
        }

        let emitted_mat_idx = materials.len();
        materials.push(Value::Object(mat_obj));
        let mut primitive = json!({
            "attributes": {
                "POSITION": pos_acc,
                "NORMAL": norm_acc,
                "TANGENT": tan_acc,
                "TEXCOORD_0": uv_acc,
            },
            "indices": idx_acc,
            "material": emitted_mat_idx,
            "mode": 4,
        });
        if let Some(uv1_acc) = uv1_acc {
            primitive["attributes"]["TEXCOORD_1"] = json!(uv1_acc);
        }
        primitives.push(primitive);
    }

    ensure!(
        !primitives.is_empty() && global_min.is_finite() && global_max.is_finite(),
        "mesh produced zero non-empty primitives"
    );
    ensure!(
        total_triangles <= MAX_TRIANGLES,
        "triangle count {total_triangles} exceeds budget {MAX_TRIANGLES}"
    );

    let mut nodes: Vec<Value> = Vec::with_capacity(1 + sockets.len());
    let mut root_node = serde_json::Map::new();
    root_node.insert("name".into(), json!(root_name));
    root_node.insert("mesh".into(), json!(0));
    if !sockets.is_empty() {
        let children: Vec<usize> = (1..=sockets.len()).collect();
        root_node.insert("children".into(), json!(children));
    }
    nodes.push(Value::Object(root_node));

    for sock in sockets {
        nodes.push(json!({
            "name": sock.name,
            "translation": [
                quantize_pos(sock.pos[0]),
                quantize_pos(sock.pos[1]),
                quantize_pos(sock.pos[2]),
            ],
            "rotation": sock.rotation.map(clean_f32),
        }));
    }

    let mut doc = serde_json::Map::new();
    doc.insert(
        "asset".into(),
        json!({ "version": "2.0", "generator": generator }),
    );
    doc.insert("scene".into(), json!(0));
    doc.insert(
        "scenes".into(),
        json!([{ "name": root_name, "nodes": [0] }]),
    );
    doc.insert("nodes".into(), Value::Array(nodes));
    doc.insert(
        "meshes".into(),
        json!([{ "name": root_name, "primitives": primitives }]),
    );
    doc.insert("materials".into(), Value::Array(materials));
    doc.insert("accessors".into(), Value::Array(accessors));
    doc.insert("bufferViews".into(), Value::Array(buffer_views));
    doc.insert("buffers".into(), json!([{ "byteLength": bin.len() }]));
    if !textures.is_empty() {
        doc.insert(
            "samplers".into(),
            json!([{
                "magFilter": 9729,
                "minFilter": 9987,
                "wrapS": 10497,
                "wrapT": 10497,
            }]),
        );
        doc.insert("images".into(), Value::Array(images));
        doc.insert("textures".into(), Value::Array(textures));
    }
    if uses_unlit {
        doc.insert("extensionsUsed".into(), json!(["KHR_materials_unlit"]));
    }

    let mut json_bytes = serde_json::to_vec(&Value::Object(doc))?;
    json_bytes.resize(json_bytes.len().next_multiple_of(4), b' ');
    bin.resize(bin.len().next_multiple_of(4), 0);

    let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut glb = Vec::with_capacity(total_len);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2_u32.to_le_bytes());
    glb.extend_from_slice(&(total_len as u32).to_le_bytes());
    glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"JSON");
    glb.extend_from_slice(&json_bytes);
    glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"BIN\0");
    glb.extend_from_slice(&bin);

    let sha256 = format!("sha256:{:x}", Sha256::digest(&glb));
    Ok(GlbAssembly {
        glb_bytes: glb,
        sha256,
        triangles: total_triangles,
        bounds_min: quantize_vec3_pos(global_min),
        bounds_max: quantize_vec3_pos(global_max),
    })
}

/// Compile a bounded declarative [`MeshRecipe`] into a deterministic binary GLB 2.0 asset.
pub fn build_glb(recipe: &MeshRecipe) -> Result<BuiltMesh> {
    let extrude_cache = validate_recipe(recipe).map_err(anyhow::Error::new)?;

    let mut by_material: BTreeMap<String, MeshBuf> = BTreeMap::new();
    let mut diagnostics: Vec<MeshDiagnostic> = Vec::new();

    for (idx, part) in recipe.parts.iter().enumerate() {
        let local_mesh = match &part.shape {
            ShapeOp::Lathe {
                profile,
                segments,
                close_caps,
            } => build_lathe(profile, *segments, *close_caps),
            ShapeOp::Box { size, bevel } => {
                let max_b = size[0].min(size[1]).min(size[2]) * 0.45;
                if *bevel > max_b {
                    diagnostics.push(MeshDiagnostic {
                        code: "MESH_BEVEL_CLAMPED".into(),
                        source_id: part.id.clone(),
                        pointer: format!("/parts/{idx}/shape/bevel"),
                        message: format!("bevel {bevel} clamped to safe maximum {max_b:.4}"),
                        observed: Some(json!(bevel)),
                        limit: Some(json!(max_b)),
                    });
                }
                build_box(*size, *bevel)
            }
            ShapeOp::Cylinder {
                radius_top,
                radius_bottom,
                height,
                segments,
            } => build_cylinder(*radius_top, *radius_bottom, *height, *segments),
            ShapeOp::Sphere {
                radius,
                rings,
                segments,
            } => build_sphere(*radius, *rings, *segments),
            ShapeOp::Column {
                radius,
                height,
                flutes,
                segments,
            } => build_column(*radius, *height, *flutes, *segments),
            ShapeOp::Extrude { depth, .. } => {
                let (pts, tris) = &extrude_cache[&idx];
                build_extrude(pts, tris, *depth)
            }
            ShapeOp::Cloth { width, drop, sag, folds, fold_depth, wrinkle, seed, segments, thickness } => {
                build_cloth(*width, *drop, *sag, *folds, *fold_depth, *wrinkle, *seed, *segments, *thickness)
            }
        };

        let base_t = Mat4::from_scale_rotation_translation(
            Vec3::from_array(part.scale),
            euler_deg_to_quat(part.rot_deg),
            Vec3::from_array(part.pos),
        );
        let target = by_material.entry(part.material.clone()).or_default();

        if let Some(rep) = &part.repeat {
            for k in 0..rep.count {
                let kf = k as f32;
                let step_scale = Vec3::new(
                    rep.step_scale[0].powi(k as i32),
                    rep.step_scale[1].powi(k as i32),
                    rep.step_scale[2].powi(k as i32),
                );
                let step_rot = euler_deg_to_quat([
                    rep.step_rot_deg[0] * kf,
                    rep.step_rot_deg[1] * kf,
                    rep.step_rot_deg[2] * kf,
                ]);
                let step_pos = Vec3::from_array(rep.step_pos) * kf;
                let world =
                    Mat4::from_scale_rotation_translation(step_scale, step_rot, step_pos) * base_t;
                target.append_transformed(&local_mesh, world);
            }
        } else {
            target.append_transformed(&local_mesh, base_t);
        }
    }

    // Build material definitions + bake embedded procedural PBR textures in deterministic order
    let mut prim_data: Vec<(GlbMaterialDef, MeshBuf)> = Vec::new();
    for (mat_name, buf) in by_material {
        if buf.indices.is_empty() {
            continue;
        }
        let spec = &recipe.materials[&mat_name];
        let baked = match &spec.mat_recipe {
            Some(mr) => Some(bake_material(mr)?),
            None => None,
        };
        let def = GlbMaterialDef {
            name: mat_name,
            base_color: spec.base_color,
            metallic: spec.metallic,
            roughness: spec.roughness,
            emissive: spec.emissive,
            normal_scale: 1.0,
            occlusion_strength: 1.0,
            double_sided: false,
            alpha_mode: "OPAQUE",
            alpha_cutoff: None,
            unlit: false,
            base_color_image: baked.as_ref().map(|b| (b.albedo_png.clone(), "image/png")),
            normal_image: baked.as_ref().map(|b| (b.normal_png.clone(), "image/png")),
            mr_image: baked
                .as_ref()
                .map(|b| (b.metallic_roughness_png.clone(), "image/png")),
            ao_image: baked.as_ref().map(|b| (b.ao_png.clone(), "image/png")),
            emissive_image: baked
                .and_then(|b| b.emissive_png)
                .map(|png| (png, "image/png")),
        };
        prim_data.push((def, buf));
    }

    let glb_sockets: Vec<GlbSocketDef> = recipe
        .sockets
        .iter()
        .map(|s| GlbSocketDef {
            name: s.name.clone(),
            pos: [
                quantize_pos(s.pos[0]),
                quantize_pos(s.pos[1]),
                quantize_pos(s.pos[2]),
            ],
            rotation: canonical_quat_array(euler_deg_to_quat(s.rot_deg)),
        })
        .collect();

    let assembled = assemble_glb(
        &recipe.name,
        "AGF agf-mesh/0.1",
        prim_data,
        &glb_sockets,
    )?;

    Ok(BuiltMesh {
        glb_bytes: assembled.glb_bytes,
        sha256: assembled.sha256,
        triangles: assembled.triangles,
        bounds_min: assembled.bounds_min,
        bounds_max: assembled.bounds_max,
        sockets: recipe.sockets.clone(),
        diagnostics,
    })
}

/// Inspect and validate a standalone GLB binary, reporting triangles, bounds, attribute coverage,
/// grounding/centering checks, and extracted glTF empty socket nodes.
pub fn audit_glb(glb_bytes: &[u8]) -> Result<Value> {
    let g = gltf::Gltf::from_slice(glb_bytes).context("invalid GLB container")?;
    let loaded = crate::model::load(glb_bytes, None, |uri| {
        bail!("external URI `{uri}` is unsupported in standalone GLB audit")
    })
    .context("GLB failed agf_assets::model::load validation")?;

    let scene = g
        .default_scene()
        .or_else(|| g.scenes().next())
        .context("missing glTF scene")?;

    let mut has_normals = true;
    let mut has_uvs = true;
    let mut has_tangents = true;
    let mut primitive_count = 0usize;
    let mut sockets: Vec<Value> = Vec::new();
    let mut visited = BTreeSet::new();

    let mut stack: Vec<_> = scene.nodes().map(|n| (n, Mat4::IDENTITY)).collect();
    while let Some((node, parent)) = stack.pop() {
        ensure!(visited.insert(node.index()), "cyclic glTF node graph");
        let world = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
        let has_children = node.children().next().is_some();
        if let Some(mesh) = node.mesh() {
            for prim in mesh.primitives() {
                primitive_count += 1;
                if prim.get(&gltf::Semantic::Normals).is_none() {
                    has_normals = false;
                }
                if prim.get(&gltf::Semantic::TexCoords(0)).is_none() {
                    has_uvs = false;
                }
                if prim.get(&gltf::Semantic::Tangents).is_none() {
                    has_tangents = false;
                }
            }
        } else if !has_children {
            let (_s, rot, pos) = world.to_scale_rotation_translation();
            let q = canonical_quat_array(rot);
            sockets.push(json!({
                "name": node.name().unwrap_or(""),
                "pos": quantize_vec3_pos(pos),
                "rotation": q,
                "rot_deg": quat_to_euler_deg(rot),
            }));
        }
        for child in node.children().collect::<Vec<_>>().into_iter().rev() {
            stack.push((child, world));
        }
    }

    let vertices: usize = loaded.parts.iter().map(|p| p.vertices.len()).sum();
    let triangles: usize = loaded.parts.iter().map(|p| p.indices.len() / 3).sum();
    let bmin = loaded.bounds[0];
    let bmax = loaded.bounds[1];
    let extent = [
        quantize_pos(bmax[0] - bmin[0]),
        quantize_pos(bmax[1] - bmin[1]),
        quantize_pos(bmax[2] - bmin[2]),
    ];
    let grounded = bmin[1].abs() <= 0.002;
    let centered_xz =
        ((bmin[0] + bmax[0]) * 0.5).abs() <= 0.002 && ((bmin[2] + bmax[2]) * 0.5).abs() <= 0.002;

    let mut diagnostics = Vec::new();
    if !has_normals {
        diagnostics.push(json!({
            "code": "GLB_MISSING_NORMALS",
            "pointer": "/meshes",
            "message": "one or more primitives are missing NORMAL attributes"
        }));
    }
    if !has_uvs {
        diagnostics.push(json!({
            "code": "GLB_MISSING_UVS",
            "pointer": "/meshes",
            "message": "one or more primitives are missing TEXCOORD_0 attributes"
        }));
    }
    if !has_tangents {
        diagnostics.push(json!({
            "code": "GLB_MISSING_TANGENTS",
            "pointer": "/meshes",
            "message": "one or more primitives are missing TANGENT attributes"
        }));
    }
    if !grounded {
        diagnostics.push(json!({
            "code": "GLB_NOT_GROUNDED",
            "pointer": "/scenes/0",
            "message": format!("min_y is {:.4}m instead of 0.0m", bmin[1])
        }));
    }
    if !centered_xz {
        diagnostics.push(json!({
            "code": "GLB_NOT_CENTERED_XZ",
            "pointer": "/scenes/0",
            "message": format!(
                "XZ center is ({:.4}, {:.4}) instead of (0, 0)",
                (bmin[0] + bmax[0]) * 0.5,
                (bmin[2] + bmax[2]) * 0.5
            )
        }));
    }

    Ok(json!({
        "valid": true,
        "sha256": format!("sha256:{:x}", Sha256::digest(glb_bytes)),
        "byte_length": glb_bytes.len(),
        "primitives": primitive_count,
        "materials": g.materials().len(),
        "textures": g.textures().len(),
        "vertices": vertices,
        "triangles": triangles,
        "bounds_min": bmin.map(quantize_pos),
        "bounds_max": bmax.map(quantize_pos),
        "extent": extent,
        "grounded": grounded,
        "centered_xz": centered_xz,
        "has_normals": has_normals,
        "has_uvs": has_uvs,
        "has_tangents": has_tangents,
        "sockets": sockets,
        "diagnostics": diagnostics,
    }))
}

fn triplanar_uv(pos: Vec3, normal: Vec3) -> Vec2 {
    let an = normal.abs();
    if an.y >= an.x && an.y >= an.z {
        Vec2::new(pos.x, pos.z)
    } else if an.x >= an.z {
        Vec2::new(pos.z, pos.y)
    } else {
        Vec2::new(pos.x, pos.y)
    }
}

/// Normalize an arbitrary standalone GLB:
/// - Ground `min_y = 0.0` and center X/Z at `0.0`
/// - Optionally uniformly scale to `target_height_m`
/// - Synthesize any missing normals (flat-split), UVs (triplanar), and orthogonal tangents
/// - Quantize vertex positions to `0.0001m` and preserve embedded textures, materials & sockets.
///
/// Returns `(normalized_glb_bytes, audit_report_json)`.
///
/// A GLB with skins or animations takes [`crate::skinned_glb::normalize_skinned_glb`] instead,
/// which keeps the skeleton, inverse binds and clips and caps textures at
/// [`crate::skinned_glb::DEFAULT_GENERATED_TEXTURE_PX`] (ADR-026).
pub fn normalize_glb(glb_bytes: &[u8], target_height_m: Option<f32>) -> Result<(Vec<u8>, Value)> {
    if crate::skinned_glb::is_rigged(glb_bytes) {
        return crate::skinned_glb::normalize_skinned_glb(
            glb_bytes,
            &crate::skinned_glb::NormalizeOptions {
                target_height_m,
                max_texture_px: Some(crate::skinned_glb::DEFAULT_GENERATED_TEXTURE_PX),
                ..Default::default()
            },
        );
    }
    if let Some(h) = target_height_m {
        ensure!(
            h.is_finite() && h > 0.0,
            "target_height_m must be finite and positive"
        );
    }

    let g = gltf::Gltf::from_slice(glb_bytes).context("invalid input GLB")?;
    let mut buffers: Vec<Vec<u8>> = Vec::new();
    for b in g.buffers() {
        let data = match b.source() {
            gltf::buffer::Source::Bin => g.blob.as_ref().context("missing GLB BIN chunk")?.clone(),
            gltf::buffer::Source::Uri(u) => {
                bail!("external buffer URI `{u}` unsupported in normalize_glb")
            }
        };
        ensure!(data.len() >= b.length(), "truncated glTF buffer");
        buffers.push(data);
    }

    let mut image_blobs: Vec<(Vec<u8>, &'static str)> = Vec::new();
    for img in g.images() {
        match img.source() {
            gltf::image::Source::View { view, mime_type } => {
                let start = view.offset();
                let end = start + view.length();
                ensure!(
                    end <= buffers[view.buffer().index()].len(),
                    "image buffer view out of bounds"
                );
                let mime = match mime_type {
                    "image/jpeg" => "image/jpeg",
                    _ => "image/png",
                };
                image_blobs.push((buffers[view.buffer().index()][start..end].to_vec(), mime));
            }
            gltf::image::Source::Uri { uri, .. } => {
                bail!("external image URI `{uri}` unsupported in normalize_glb")
            }
        }
    }

    let scene = g
        .default_scene()
        .or_else(|| g.scenes().next())
        .context("missing glTF scene")?;

    let mut raw_prims: Vec<(GlbMaterialDef, MeshBuf, bool)> = Vec::new();
    let mut raw_sockets: Vec<(String, Vec3, Quat)> = Vec::new();
    let mut raw_min = Vec3::splat(f32::INFINITY);
    let mut raw_max = Vec3::splat(f32::NEG_INFINITY);
    let mut visited = BTreeSet::new();

    let mut stack: Vec<_> = scene.nodes().map(|n| (n, Mat4::IDENTITY)).collect();
    while let Some((node, parent)) = stack.pop() {
        ensure!(visited.insert(node.index()), "cyclic glTF node graph");
        let world = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
        let has_children = node.children().next().is_some();

        if let Some(mesh) = node.mesh() {
            let basis = Mat3::from_mat4(world);
            ensure!(basis.determinant().abs() > 1e-10, "singular mesh transform");
            let normal_mat = basis.inverse().transpose();
            let flip = basis.determinant() < 0.0;

            for prim in mesh.primitives() {
                ensure!(
                    prim.mode() == gltf::mesh::Mode::Triangles,
                    "only triangle primitives are supported in normalize_glb"
                );
                let reader = prim.reader(|b| Some(&buffers[b.index()]));
                let positions: Vec<Vec3> = reader
                    .read_positions()
                    .context("primitive missing POSITION")?
                    .map(|p| world.transform_point3(Vec3::from_array(p)))
                    .collect();
                ensure!(!positions.is_empty(), "empty primitive positions");
                for &p in &positions {
                    ensure!(p.is_finite(), "non-finite vertex position");
                    raw_min = raw_min.min(p);
                    raw_max = raw_max.max(p);
                }

                let mut indices: Vec<u32> = if let Some(idx) = reader.read_indices() {
                    idx.into_u32().collect()
                } else {
                    (0..positions.len() as u32).collect()
                };
                ensure!(
                    indices.len().is_multiple_of(3)
                        && indices.iter().all(|&i| (i as usize) < positions.len()),
                    "invalid primitive indices"
                );
                if flip {
                    for tri in indices.chunks_exact_mut(3) {
                        tri.swap(1, 2);
                    }
                }

                let supplied_normals: Option<Vec<Vec3>> = reader.read_normals().map(|ns| {
                    ns.map(|n| (normal_mat * Vec3::from_array(n)).normalize_or_zero())
                        .collect()
                });
                let supplied_uvs: Option<Vec<Vec2>> = reader
                    .read_tex_coords(0)
                    .map(|uvs| uvs.into_f32().map(Vec2::from_array).collect());

                let has_uv = supplied_uvs.is_some();

                let mut buf = MeshBuf::default();
                if let Some(norms) = supplied_normals {
                    ensure!(norms.len() == positions.len(), "NORMAL length mismatch");
                    if let Some(uvs) = &supplied_uvs {
                        ensure!(uvs.len() == positions.len(), "TEXCOORD_0 length mismatch");
                    }
                    for i in 0..positions.len() {
                        let uv = supplied_uvs.as_ref().map_or(Vec2::ZERO, |u| u[i]);
                        buf.push_vertex(positions[i], norms[i], uv);
                    }
                    buf.indices = indices;
                } else {
                    // Missing normals: flat-split triangles for crisp geometric shading
                    for tri in indices.chunks_exact(3) {
                        let [p0, p1, p2] = [
                            positions[tri[0] as usize],
                            positions[tri[1] as usize],
                            positions[tri[2] as usize],
                        ];
                        let n = (p1 - p0).cross(p2 - p0).normalize_or_zero();
                        let n = if n.length_squared() > 0.5 { n } else { Vec3::Y };
                        for &idx in tri {
                            let uv = supplied_uvs
                                .as_ref()
                                .map_or(Vec2::ZERO, |u| u[idx as usize]);
                            buf.push_vertex(positions[idx as usize], n, uv);
                        }
                    }
                    buf.indices = (0..buf.vertices.len() as u32).collect();
                }

                let m = prim.material();
                let pbr = m.pbr_metallic_roughness();
                let grab_img = |tex: Option<gltf::Texture<'_>>| {
                    tex.map(|t| image_blobs[t.source().index()].clone())
                };
                let alpha_mode = match m.alpha_mode() {
                    gltf::material::AlphaMode::Opaque => "OPAQUE",
                    gltf::material::AlphaMode::Mask => "MASK",
                    gltf::material::AlphaMode::Blend => "BLEND",
                };
                let mat_def = GlbMaterialDef {
                    name: m
                        .name()
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("material_{}", raw_prims.len())),
                    base_color: pbr.base_color_factor(),
                    metallic: pbr.metallic_factor(),
                    roughness: pbr.roughness_factor(),
                    emissive: m.emissive_factor(),
                    normal_scale: m.normal_texture().map_or(1.0, |n| n.scale()),
                    occlusion_strength: m.occlusion_texture().map_or(1.0, |o| o.strength()),
                    double_sided: m.double_sided(),
                    alpha_mode,
                    alpha_cutoff: (alpha_mode == "MASK").then(|| m.alpha_cutoff().unwrap_or(0.5)),
                    unlit: m.unlit(),
                    base_color_image: grab_img(pbr.base_color_texture().map(|t| t.texture())),
                    normal_image: grab_img(m.normal_texture().map(|t| t.texture())),
                    mr_image: grab_img(pbr.metallic_roughness_texture().map(|t| t.texture())),
                    ao_image: grab_img(m.occlusion_texture().map(|t| t.texture())),
                    emissive_image: grab_img(m.emissive_texture().map(|t| t.texture())),
                };

                raw_prims.push((mat_def, buf, has_uv));
            }
        } else if !has_children {
            let (_s, rot, pos) = world.to_scale_rotation_translation();
            raw_sockets.push((node.name().unwrap_or("socket").to_string(), pos, rot));
        }

        for child in node.children().collect::<Vec<_>>().into_iter().rev() {
            stack.push((child, world));
        }
    }

    ensure!(
        !raw_prims.is_empty() && raw_min.is_finite() && raw_max.is_finite(),
        "input GLB contains no triangle geometry"
    );

    let raw_height = raw_max.y - raw_min.y;
    let scale = if let Some(target_h) = target_height_m {
        ensure!(
            raw_height > 1e-6,
            "cannot scale flat mesh with zero Y height to target_height_m"
        );
        target_h / raw_height
    } else {
        1.0
    };
    let shift = Vec3::new(
        (raw_min.x + raw_max.x) * 0.5,
        raw_min.y,
        (raw_min.z + raw_max.z) * 0.5,
    );

    let mut prim_data: Vec<(GlbMaterialDef, MeshBuf)> = Vec::with_capacity(raw_prims.len());
    for (mat_def, mut buf, has_uv) in raw_prims {
        for v in &mut buf.vertices {
            v.pos = (v.pos - shift) * scale;
            if !has_uv {
                v.uv = triplanar_uv(v.pos, v.normal);
            }
        }
        prim_data.push((mat_def, buf));
    }

    let sockets: Vec<GlbSocketDef> = raw_sockets
        .into_iter()
        .map(|(name, pos, rot)| {
            let p = (pos - shift) * scale;
            GlbSocketDef {
                name,
                pos: quantize_vec3_pos(p),
                rotation: canonical_quat_array(rot),
            }
        })
        .collect();

    let root_name = scene
        .name()
        .map(str::to_string)
        .unwrap_or_else(|| "normalized_mesh".into());
    let assembled = assemble_glb(
        &root_name,
        "AGF agf-mesh/0.1 normalize-glb",
        prim_data,
        &sockets,
    )?;

    let mut report = audit_glb(&assembled.glb_bytes)?;
    if let Some(obj) = report.as_object_mut() {
        obj.insert("scale_applied".into(), json!(quantize_attr(scale)));
        obj.insert(
            "target_height_m".into(),
            target_height_m.map_or(Value::Null, |h| json!(quantize_pos(h))),
        );
    }
    Ok((assembled.glb_bytes, report))
}

// -----------------------------------------------------------------------------
// Showcase Preset Builders
// -----------------------------------------------------------------------------

/// Ornate hammered-bronze lathe fire bowl on wrought-iron tripod legs with glowing hot coal
/// mound (HDR emissive `[7.5, 2.2, 0.35]`) and a `flame` glTF empty socket right above the coals.
pub fn preset_brazier(bowl_radius: f32) -> MeshRecipe {
    let r = bowl_radius.max(0.12);

    let mut materials = BTreeMap::new();
    materials.insert(
        "hammered_bronze".into(),
        MeshMaterialSpec {
            base_color: [1.0, 1.0, 1.0, 1.0],
            metallic: 1.0,
            roughness: 1.0,
            emissive: [0.0; 3],
            mat_recipe: Some(MatRecipe {
                preset: MatPreset::HammeredBronze,
                size: 128,
                seed: 101,
                base_tint: None,
                emissive_tint: None,
                roughness_scale: None,
                metallic_override: None,
                tile_scale: Some(2.0),
            }),
        },
    );
    materials.insert(
        "wrought_iron".into(),
        MeshMaterialSpec {
            base_color: [0.18, 0.175, 0.19, 1.0],
            metallic: 0.88,
            roughness: 0.48,
            emissive: [0.0; 3],
            mat_recipe: None,
        },
    );
    materials.insert(
        "glowing_coals".into(),
        MeshMaterialSpec {
            base_color: [1.0, 1.0, 1.0, 1.0],
            metallic: 1.0,
            roughness: 1.0,
            emissive: [7.5, 2.2, 0.35],
            mat_recipe: Some(MatRecipe {
                preset: MatPreset::GlowingCoals,
                size: 128,
                seed: 202,
                base_tint: None,
                emissive_tint: None,
                roughness_scale: None,
                metallic_override: None,
                tile_scale: Some(1.0),
            }),
        },
    );

    // Compute exact tripod leg length & inward tilt so feet rest solidly on y=0 and join the bowl
    let foot_r = 0.72 * r;
    let join_r = 0.42 * r;
    let leg_y0 = 0.025_f32;
    let join_y = 0.38_f32;
    let leg_dx = foot_r - join_r;
    let leg_dy = join_y - leg_y0;
    let leg_len = leg_dx.hypot(leg_dy);
    let leg_tilt_deg = leg_dx.atan2(leg_dy).to_degrees();
    let leg_rad = (r * 0.085).clamp(0.022, 0.055);
    let coal_peak_y = 0.72_f32;

    let parts = vec![
        // Ornate double-walled hammered-bronze lathe fire bowl (exterior + lip + inner dish)
        MeshPart {
            id: "fire_bowl".into(),
            material: "hammered_bronze".into(),
            pos: [0.0, 0.0, 0.0],
            rot_deg: [0.0; 3],
            scale: [1.0; 3],
            repeat: None,
            shape: ShapeOp::Lathe {
                profile: vec![
                    [0.0, 0.24],
                    [0.14 * r, 0.26],
                    [0.36 * r, 0.33],
                    [0.64 * r, 0.42],
                    [0.88 * r, 0.52],
                    [1.00 * r, 0.61],
                    [1.12 * r, 0.66],
                    [1.12 * r, 0.69],
                    [0.95 * r, 0.69],
                    [0.86 * r, 0.59],
                    [0.58 * r, 0.49],
                    [0.0, 0.46],
                ],
                segments: 32,
                close_caps: false,
            },
        },
        // Structural wrought-iron brace ring encircling lower bowl
        MeshPart {
            id: "brace_ring".into(),
            material: "wrought_iron".into(),
            pos: [0.0, 0.0, 0.0],
            rot_deg: [0.0; 3],
            scale: [1.0; 3],
            repeat: None,
            shape: ShapeOp::Lathe {
                profile: vec![
                    [0.44 * r, 0.34],
                    [0.56 * r, 0.34],
                    [0.58 * r, 0.39],
                    [0.46 * r, 0.39],
                ],
                segments: 24,
                close_caps: true,
            },
        },
        // 3 radial wrought-iron tripod legs anchored inside the claw-foot pads
        MeshPart {
            id: "tripod_legs".into(),
            material: "wrought_iron".into(),
            pos: [foot_r, leg_y0, 0.0],
            rot_deg: [0.0, 0.0, leg_tilt_deg],
            scale: [1.0; 3],
            repeat: Some(RepeatSpec {
                count: 3,
                step_pos: [0.0; 3],
                step_rot_deg: [0.0, 120.0, 0.0],
                step_scale: [1.0; 3],
            }),
            shape: ShapeOp::Cylinder {
                radius_top: leg_rad * 0.85,
                radius_bottom: leg_rad * 1.15,
                height: leg_len,
                segments: 12,
            },
        },
        // 3 beveled claw-foot pads grounded solidly at y = 0.0
        MeshPart {
            id: "tripod_feet".into(),
            material: "wrought_iron".into(),
            pos: [foot_r, 0.025, 0.0],
            rot_deg: [0.0; 3],
            scale: [1.0; 3],
            repeat: Some(RepeatSpec {
                count: 3,
                step_pos: [0.0; 3],
                step_rot_deg: [0.0, 120.0, 0.0],
                step_scale: [1.0; 3],
            }),
            shape: ShapeOp::Box {
                size: [leg_rad * 3.2, 0.05, leg_rad * 2.6],
                bevel: 0.008,
            },
        },
        // Glowing hot ember coal mound heaped inside the fire bowl
        MeshPart {
            id: "coal_mound".into(),
            material: "glowing_coals".into(),
            pos: [0.0, 0.0, 0.0],
            rot_deg: [0.0; 3],
            scale: [1.0; 3],
            repeat: None,
            shape: ShapeOp::Lathe {
                profile: vec![
                    [0.86 * r, 0.54],
                    [0.82 * r, 0.61],
                    [0.64 * r, 0.66],
                    [0.36 * r, 0.70],
                    [0.14 * r, 0.715],
                    [0.0, coal_peak_y],
                ],
                segments: 24,
                close_caps: true,
            },
        },
    ];

    MeshRecipe {
        name: "dungeon_brazier".into(),
        materials,
        parts,
        sockets: vec![SocketSpec {
            name: "flame".into(),
            pos: [0.0, coal_peak_y + 0.05, 0.0],
            rot_deg: [0.0, 0.0, 0.0],
        }],
    }
}

/// Carved flagstone beveled plinth + fluted classical/Gothic column shaft + stepped capital +
/// wrought-iron sconce bracket with a `torch_mount` socket.
pub fn preset_gothic_pillar(height: f32) -> MeshRecipe {
    let h = height.max(0.8);
    let r = (h * 0.105).clamp(0.16, 0.45);
    let plinth_h = h * 0.12;
    let cap_h1 = h * 0.06;
    let cap_h2 = h * 0.05;
    let shaft_h = h - plinth_h - cap_h1 - cap_h2;

    let mut materials = BTreeMap::new();
    materials.insert(
        "carved_flagstone".into(),
        MeshMaterialSpec {
            base_color: [1.0, 1.0, 1.0, 1.0],
            metallic: 1.0,
            roughness: 1.0,
            emissive: [0.0; 3],
            mat_recipe: Some(MatRecipe {
                preset: MatPreset::DungeonFlagstone,
                size: 128,
                seed: 303,
                base_tint: None,
                emissive_tint: None,
                roughness_scale: None,
                metallic_override: None,
                tile_scale: Some(2.0),
            }),
        },
    );
    materials.insert(
        "weathered_marble".into(),
        MeshMaterialSpec {
            base_color: [1.0, 1.0, 1.0, 1.0],
            metallic: 1.0,
            roughness: 1.0,
            emissive: [0.0; 3],
            mat_recipe: Some(MatRecipe {
                preset: MatPreset::WeatheredMarble,
                size: 128,
                seed: 304,
                base_tint: Some([0.82, 0.80, 0.77]),
                emissive_tint: None,
                roughness_scale: Some(1.35),
                metallic_override: None,
                tile_scale: Some(1.0),
            }),
        },
    );
    materials.insert(
        "sconce_iron".into(),
        MeshMaterialSpec {
            base_color: [0.16, 0.16, 0.18, 1.0],
            metallic: 0.90,
            roughness: 0.45,
            emissive: [0.0; 3],
            mat_recipe: None,
        },
    );

    let torch_y = h * 0.56;
    let parts = vec![
        // Carved flagstone beveled plinth resting at y = 0.0
        MeshPart {
            id: "plinth_base".into(),
            material: "carved_flagstone".into(),
            pos: [0.0, plinth_h * 0.5, 0.0],
            rot_deg: [0.0; 3],
            scale: [1.0; 3],
            repeat: None,
            shape: ShapeOp::Box {
                size: [r * 3.0, plinth_h, r * 3.0],
                bevel: (plinth_h * 0.15).min(0.04),
            },
        },
        // Sculpted fluted column shaft
        MeshPart {
            id: "fluted_column".into(),
            material: "weathered_marble".into(),
            pos: [0.0, plinth_h, 0.0],
            rot_deg: [0.0; 3],
            scale: [1.0; 3],
            repeat: None,
            shape: ShapeOp::Column {
                radius: r,
                height: shaft_h,
                flutes: 12,
                segments: 48,
            },
        },
        // Stepped Gothic capital lower tier
        MeshPart {
            id: "capital_tier_lower".into(),
            material: "carved_flagstone".into(),
            pos: [0.0, plinth_h + shaft_h + cap_h1 * 0.5, 0.0],
            rot_deg: [0.0; 3],
            scale: [1.0; 3],
            repeat: None,
            shape: ShapeOp::Box {
                size: [r * 2.85, cap_h1, r * 2.85],
                bevel: (cap_h1 * 0.18).min(0.03),
            },
        },
        // Stepped Gothic capital upper crown
        MeshPart {
            id: "capital_tier_upper".into(),
            material: "carved_flagstone".into(),
            pos: [0.0, h - cap_h2 * 0.5, 0.0],
            rot_deg: [0.0; 3],
            scale: [1.0; 3],
            repeat: None,
            shape: ShapeOp::Box {
                size: [r * 3.25, cap_h2, r * 3.25],
                bevel: (cap_h2 * 0.18).min(0.03),
            },
        },
        // Extruded Gothic wrought-iron torch sconce bracket on +Z face
        MeshPart {
            id: "torch_bracket".into(),
            material: "sconce_iron".into(),
            pos: [0.0, torch_y, r * 0.92],
            rot_deg: [0.0, 90.0, 0.0],
            scale: [1.0; 3],
            repeat: None,
            shape: ShapeOp::Extrude {
                polygon: vec![
                    [0.0, -0.14],
                    [0.04, -0.14],
                    [0.18, 0.04],
                    [0.18, 0.09],
                    [0.0, 0.09],
                ],
                depth: 0.05,
            },
        },
    ];

    MeshRecipe {
        name: "gothic_pillar".into(),
        materials,
        parts,
        sockets: vec![SocketSpec {
            name: "torch_mount".into(),
            pos: [0.0, torch_y + 0.10, r * 0.92 + 0.16],
            rot_deg: [18.0, 0.0, 0.0],
        }],
    }
}

/// Obsidian rune-carved spire with gilded collar, glowing cyan/gold crystal apex, and an
/// `aura_center` empty glTF socket.
pub fn preset_arcane_obelisk(height: f32) -> MeshRecipe {
    let h = height.max(0.8);
    let w = (h * 0.14).clamp(0.18, 0.55);
    let ped1_h = h * 0.09;
    let ped2_h = h * 0.07;
    let spire_h = h * 0.62;
    let collar_h = h * 0.04;
    let crystal_h = h * 0.18;
    let spire_y0 = ped1_h + ped2_h;
    let collar_y = spire_y0 + spire_h;
    let crystal_y0 = collar_y + collar_h * 0.5;

    let mut materials = BTreeMap::new();
    materials.insert(
        "obsidian_rune".into(),
        MeshMaterialSpec {
            base_color: [1.0, 1.0, 1.0, 1.0],
            metallic: 1.0,
            roughness: 1.0,
            emissive: [1.6, 2.4, 3.0],
            mat_recipe: Some(MatRecipe {
                preset: MatPreset::ObsidianRune,
                size: 128,
                seed: 404,
                base_tint: None,
                emissive_tint: Some([0.14, 0.88, 1.0]),
                roughness_scale: None,
                metallic_override: None,
                tile_scale: Some(2.0),
            }),
        },
    );
    materials.insert(
        "gilded_bronze".into(),
        MeshMaterialSpec {
            base_color: [1.0, 1.0, 1.0, 1.0],
            metallic: 1.0,
            roughness: 1.0,
            emissive: [0.0; 3],
            mat_recipe: Some(MatRecipe {
                preset: MatPreset::HammeredBronze,
                size: 128,
                seed: 405,
                base_tint: Some([1.18, 1.02, 0.68]),
                emissive_tint: None,
                roughness_scale: Some(0.82),
                metallic_override: None,
                tile_scale: Some(1.0),
            }),
        },
    );
    materials.insert(
        "arcane_crystal".into(),
        MeshMaterialSpec {
            base_color: [0.55, 0.94, 1.0, 1.0],
            metallic: 0.12,
            roughness: 0.12,
            emissive: [1.5, 4.4, 5.2],
            mat_recipe: None,
        },
    );

    let parts = vec![
        // Lower stepped obsidian pedestal
        MeshPart {
            id: "pedestal_lower".into(),
            material: "obsidian_rune".into(),
            pos: [0.0, ped1_h * 0.5, 0.0],
            rot_deg: [0.0; 3],
            scale: [1.0; 3],
            repeat: None,
            shape: ShapeOp::Box {
                size: [w * 2.45, ped1_h, w * 2.45],
                bevel: (ped1_h * 0.16).min(0.03),
            },
        },
        // Upper stepped obsidian pedestal
        MeshPart {
            id: "pedestal_upper".into(),
            material: "obsidian_rune".into(),
            pos: [0.0, ped1_h + ped2_h * 0.5, 0.0],
            rot_deg: [0.0; 3],
            scale: [1.0; 3],
            repeat: None,
            shape: ShapeOp::Box {
                size: [w * 1.95, ped2_h, w * 1.95],
                bevel: (ped2_h * 0.16).min(0.025),
            },
        },
        // 4-sided tapered carved obsidian spire (rotated 45 deg so flats face cardinal axes)
        MeshPart {
            id: "obelisk_spire".into(),
            material: "obsidian_rune".into(),
            pos: [0.0, spire_y0, 0.0],
            rot_deg: [0.0, 45.0, 0.0],
            scale: [1.0; 3],
            repeat: None,
            shape: ShapeOp::Cylinder {
                radius_top: w * 0.64,
                radius_bottom: w * 1.15,
                height: spire_h,
                segments: 4,
            },
        },
        // Gilded rune collar framing the crystal crown
        MeshPart {
            id: "gilded_collar".into(),
            material: "gilded_bronze".into(),
            pos: [0.0, collar_y, 0.0],
            rot_deg: [0.0; 3],
            scale: [1.0; 3],
            repeat: None,
            shape: ShapeOp::Box {
                size: [w * 1.12, collar_h, w * 1.12],
                bevel: (collar_h * 0.2).min(0.02),
            },
        },
        // Faceted glowing hexagonal arcane crystal apex
        MeshPart {
            id: "crystal_apex".into(),
            material: "arcane_crystal".into(),
            pos: [0.0, crystal_y0, 0.0],
            rot_deg: [0.0; 3],
            scale: [1.0; 3],
            repeat: None,
            shape: ShapeOp::Lathe {
                profile: vec![
                    [0.0, 0.0],
                    [w * 0.42, crystal_h * 0.34],
                    [w * 0.30, crystal_h * 0.68],
                    [0.0, crystal_h],
                ],
                segments: 6,
                close_caps: false,
            },
        },
    ];

    MeshRecipe {
        name: "arcane_obelisk".into(),
        materials,
        parts,
        sockets: vec![SocketSpec {
            name: "aura_center".into(),
            pos: [0.0, crystal_y0 + crystal_h * 0.45, 0.0],
            rot_deg: [0.0, 0.0, 0.0],
        }],
    }
}

/// Textured beveled dungeon flagstone floor slab with embedded full PBR albedo + normal +
/// metallic/roughness + AO textures.
pub fn preset_dungeon_floor_slab(width: f32, depth: f32) -> MeshRecipe {
    let w = width.max(0.25);
    let d = depth.max(0.25);
    let thickness = 0.18_f32;

    let mut materials = BTreeMap::new();
    materials.insert(
        "dungeon_flagstone".into(),
        MeshMaterialSpec {
            base_color: [1.0, 1.0, 1.0, 1.0],
            metallic: 1.0,
            roughness: 1.0,
            emissive: [0.0; 3],
            mat_recipe: Some(MatRecipe {
                preset: MatPreset::DungeonFlagstone,
                size: 256,
                seed: 505,
                base_tint: None,
                emissive_tint: None,
                roughness_scale: None,
                metallic_override: None,
                tile_scale: Some(2.0),
            }),
        },
    );

    MeshRecipe {
        name: "dungeon_floor_slab".into(),
        materials,
        parts: vec![MeshPart {
            id: "floor_slab".into(),
            material: "dungeon_flagstone".into(),
            pos: [0.0, thickness * 0.5, 0.0],
            rot_deg: [0.0; 3],
            scale: [1.0; 3],
            repeat: None,
            shape: ShapeOp::Box {
                size: [w, thickness, d],
                bevel: 0.015,
            },
        }],
        sockets: vec![SocketSpec {
            name: "surface_center".into(),
            pos: [0.0, thickness, 0.0],
            rot_deg: [0.0, 0.0, 0.0],
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloth_drapes_with_catenary_sag_folds_and_two_faces() {
        let m = build_cloth(1.0, 1.2, 0.06, 4.0, 0.04, 0.01, 7, [20, 16], 0.004);
        assert_eq!(m.vertices.len(), 2 * 21 * 17);
        assert_eq!(m.indices.len(), 2 * 20 * 16 * 6);
        for side in m.vertices.chunks_exact(21 * 17) {
            assert!(side[..21].iter().all(|v| v.uv1.x == 0.0));
            assert!(side[16 * 21..].iter().all(|v| v.uv1.x == 1.0));
        }
        let top: Vec<Vec3> = m.vertices[..21].iter().map(|v| v.pos).collect();
        // Pins at the ends stay on the line; the middle sags by about `sag`.
        assert!(top[0].y.abs() < 0.01 && top[20].y.abs() < 0.01);
        assert!((top[10].y + 0.06).abs() < 0.015, "{}", top[10].y);
        // Folds: the hem row is displaced in depth much more than the top row.
        let spread = |row: &[GenVertex]| {
            let z: Vec<f32> = row.iter().map(|v| v.pos.z).collect();
            z.iter().cloned().fold(f32::MIN, f32::max) - z.iter().cloned().fold(f32::MAX, f32::min)
        };
        let hem = &m.vertices[16 * 21..17 * 21];
        assert!(spread(hem) > 0.05 && spread(hem) > spread(&m.vertices[..21]) * 2.0);
        assert!(m.vertices.iter().all(|v| v.normal.is_finite() && (v.normal.length() - 1.0).abs() < 1e-3));
        // Determinism.
        let again = build_cloth(1.0, 1.2, 0.06, 4.0, 0.04, 0.01, 7, [20, 16], 0.004);
        assert_eq!(m.vertices[123].pos, again.vertices[123].pos);
        // Validation rejects a sag larger than the drop.
        let bad: MeshRecipe = serde_json::from_value(serde_json::json!({
            "name": "c", "materials": {"m": {"base_color": [1, 1, 1, 1]}},
            "parts": [{"id": "c", "material": "m", "shape": {"op": "cloth", "width": 1.0, "drop": 0.1, "sag": 0.5}}]
        }))
        .unwrap();
        assert!(build_glb(&bad).is_err());
    }

    fn decode_and_verify_mesh(glb: &[u8]) -> agf_core::mesh::Mesh {
        crate::model::load(glb, Some(0), |u| {
            bail!("unexpected external dependency {u}")
        })
        .expect("generated GLB must decode cleanly with agf_assets::model::load")
    }

    #[test]
    fn showcase_presets_decode_cleanly_and_have_deterministic_sha256() {
        let cases: Vec<(&str, MeshRecipe, &str)> = vec![
            ("brazier", preset_brazier(0.42), "flame"),
            ("gothic_pillar", preset_gothic_pillar(3.2), "torch_mount"),
            ("arcane_obelisk", preset_arcane_obelisk(2.8), "aura_center"),
            (
                "dungeon_floor_slab",
                preset_dungeon_floor_slab(4.0, 4.0),
                "surface_center",
            ),
        ];

        for (label, recipe, expected_socket) in cases {
            // JSON IR round-trip fidelity
            let json_text = serde_json::to_string(&recipe).unwrap();
            let parsed: MeshRecipe = serde_json::from_str(&json_text).unwrap();
            assert_eq!(recipe, parsed, "{label} JSON round-trip mismatch");

            let built1 = build_glb(&recipe).unwrap();
            let built2 = build_glb(&parsed).unwrap();
            assert_eq!(
                built1.sha256, built2.sha256,
                "{label} GLB SHA-256 must be deterministic"
            );
            assert_eq!(built1.glb_bytes, built2.glb_bytes);
            assert!(built1.triangles > 0);

            // Decode with agf_assets::model::load
            let decoded = decode_and_verify_mesh(&built1.glb_bytes);
            assert!(!decoded.parts.is_empty());
            for part in &decoded.parts {
                for v in &part.vertices {
                    let n = Vec3::from_array(v.normal);
                    let t = Vec3::new(v.tangent[0], v.tangent[1], v.tangent[2]);
                    assert!(n.is_finite() && n.length() > 0.9, "{label} invalid normal");
                    assert!(t.is_finite() && t.length() > 0.9, "{label} invalid tangent");
                    assert!(
                        v.tangent[3] == 1.0 || v.tangent[3] == -1.0,
                        "{label} tangent handedness must be ±1"
                    );
                }
            }

            // Audit GLB & verify real glTF empty child socket node exists
            let audit = audit_glb(&built1.glb_bytes).unwrap();
            assert_eq!(audit["valid"], json!(true));
            assert_eq!(audit["has_normals"], json!(true));
            assert_eq!(audit["has_uvs"], json!(true));
            assert_eq!(audit["has_tangents"], json!(true));
            assert_eq!(audit["grounded"], json!(true), "{label} should rest at y=0");
            let sock_names: Vec<&str> = audit["sockets"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|s| s["name"].as_str())
                .collect();
            assert!(
                sock_names.contains(&expected_socket),
                "{label} missing glTF socket `{expected_socket}`, found {sock_names:?}"
            );
        }

        // Verify brazier glowing coals have HDR emissive [7.5, 2.2, 0.35]
        let brazier = build_glb(&preset_brazier(0.4)).unwrap();
        let brazier_mesh = decode_and_verify_mesh(&brazier.glb_bytes);
        assert!(
            brazier_mesh
                .parts
                .iter()
                .any(|p| (p.material.emissive[0] - 7.5).abs() < 1e-3
                    && (p.material.emissive[1] - 2.2).abs() < 1e-3
                    && (p.material.emissive[2] - 0.35).abs() < 1e-3),
            "brazier coals must retain HDR emissive [7.5, 2.2, 0.35]"
        );

        // Verify dungeon floor slab embeds full PBR albedo + normal + MR + AO maps
        let slab = build_glb(&preset_dungeon_floor_slab(3.0, 3.0)).unwrap();
        let slab_mesh = decode_and_verify_mesh(&slab.glb_bytes);
        let mat = &slab_mesh.parts[0].material;
        assert!(mat.texture.is_some(), "slab must embed albedo texture");
        assert!(mat.maps[0].is_some(), "slab must embed normal map");
        assert!(mat.maps[1].is_some(), "slab must embed metallic_roughness map");
        assert!(mat.maps[2].is_some(), "slab must embed AO map");
    }

    #[test]
    fn widening_brazier_bowl_radius_updates_bounds_and_preserves_flame_socket() {
        let narrow = build_glb(&preset_brazier(0.32)).unwrap();
        let wide = build_glb(&preset_brazier(0.62)).unwrap();

        let narrow_w = narrow.bounds_max[0] - narrow.bounds_min[0];
        let wide_w = wide.bounds_max[0] - wide.bounds_min[0];
        let narrow_d = narrow.bounds_max[2] - narrow.bounds_min[2];
        let wide_d = wide.bounds_max[2] - wide.bounds_min[2];
        assert!(
            wide_w > narrow_w + 0.5,
            "widening bowl_radius should widen X bounds: {narrow_w} -> {wide_w}"
        );
        assert!(
            wide_d > narrow_d + 0.5,
            "widening bowl_radius should widen Z bounds: {narrow_d} -> {wide_d}"
        );

        let audit_wide = audit_glb(&wide.glb_bytes).unwrap();
        let flame = audit_wide["sockets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == "flame")
            .expect("flame socket must be preserved in glTF scene");
        let flame_y = flame["pos"][1].as_f64().unwrap() as f32;
        assert!(
            flame_y > wide.bounds_max[1] * 0.9,
            "flame socket should sit above the coal mound, got y={flame_y}"
        );
    }

    #[test]
    fn invalid_lathe_profile_returns_exact_json_pointer_diagnostic() {
        let mut materials = BTreeMap::new();
        materials.insert("bronze".into(), MeshMaterialSpec::default());
        let bad = MeshRecipe {
            name: "bad_lathe".into(),
            materials,
            parts: vec![MeshPart {
                id: "bowl".into(),
                material: "bronze".into(),
                pos: [0.0; 3],
                rot_deg: [0.0; 3],
                scale: [1.0; 3],
                repeat: None,
                shape: ShapeOp::Lathe {
                    profile: vec![[0.2, 0.0], [-0.15, 0.3], [0.4, 0.6]],
                    segments: 16,
                    close_caps: true,
                },
            }],
            sockets: vec![],
        };

        let err = build_glb(&bad).expect_err("negative lathe radius must fail");
        let msg = err.to_string();
        assert!(
            msg.contains("/parts/0/shape/profile/1"),
            "error message must contain exact JSON Pointer `/parts/0/shape/profile/1`, got: {msg}"
        );
        let typed = err
            .downcast_ref::<MeshBuildError>()
            .expect("error should downcast to MeshBuildError");
        assert_eq!(typed.diagnostics[0].pointer, "/parts/0/shape/profile/1");
    }

    #[test]
    fn concave_extrude_and_sphere_build_and_decode_cleanly() {
        let mut materials = BTreeMap::new();
        materials.insert("oak".into(), MeshMaterialSpec {
            base_color: [1.0, 1.0, 1.0, 1.0],
            metallic: 1.0,
            roughness: 1.0,
            emissive: [0.0; 3],
            mat_recipe: Some(MatRecipe {
                preset: MatPreset::CharredOak,
                size: 64,
                seed: 77,
                ..MatRecipe::new(MatPreset::CharredOak)
            }),
        });
        // Concave L-shape polygon
        let recipe = MeshRecipe {
            name: "concave_and_sphere".into(),
            materials,
            parts: vec![
                MeshPart {
                    id: "l_bracket".into(),
                    material: "oak".into(),
                    pos: [0.0, 0.0, 0.0],
                    rot_deg: [0.0; 3],
                    scale: [1.0; 3],
                    repeat: None,
                    shape: ShapeOp::Extrude {
                        polygon: vec![
                            [0.0, 0.0],
                            [1.0, 0.0],
                            [1.0, 0.3],
                            [0.3, 0.3],
                            [0.3, 1.0],
                            [0.0, 1.0],
                        ],
                        depth: 0.25,
                    },
                },
                MeshPart {
                    id: "orb".into(),
                    material: "oak".into(),
                    pos: [0.5, 0.6, 0.0],
                    rot_deg: [0.0; 3],
                    scale: [1.0; 3],
                    repeat: None,
                    shape: ShapeOp::Sphere {
                        radius: 0.22,
                        rings: 12,
                        segments: 20,
                    },
                },
            ],
            sockets: vec![],
        };
        let built = build_glb(&recipe).unwrap();
        let decoded = decode_and_verify_mesh(&built.glb_bytes);
        assert!(decoded.parts[0].indices.len() >= 30);
    }

    #[test]
    fn normalize_glb_grounds_centers_scales_and_repairs_missing_attributes() {
        // Construct a raw floating off-center GLB with ONLY POSITION + indices (no normals/UVs/tangents)
        let pts: [[f32; 3]; 8] = [
            [3.0, 2.0, 5.0],
            [5.0, 2.0, 5.0],
            [5.0, 2.0, 7.0],
            [3.0, 2.0, 7.0],
            [3.0, 6.0, 5.0],
            [5.0, 6.0, 5.0],
            [5.0, 6.0, 7.0],
            [3.0, 6.0, 7.0],
        ];
        let tris: [u16; 36] = [
            0, 1, 2, 0, 2, 3, // -Y
            4, 6, 5, 4, 7, 6, // +Y
            0, 5, 1, 0, 4, 5, // -Z
            1, 6, 2, 1, 5, 6, // +X
            2, 7, 3, 2, 6, 7, // +Z
            3, 4, 0, 3, 7, 4, // -X
        ];
        let mut bin = Vec::new();
        for p in pts {
            for c in p {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        let pos_len = bin.len();
        for i in tris {
            bin.extend_from_slice(&i.to_le_bytes());
        }
        let doc = json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": [
                { "name": "raw_block", "mesh": 0, "children": [1] },
                { "name": "top_anchor", "translation": [4.0, 6.0, 6.0], "rotation": [0.0, 0.0, 0.0, 1.0] }
            ],
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "indices": 1 }] }],
            "buffers": [{ "byteLength": bin.len() }],
            "bufferViews": [
                { "buffer": 0, "byteOffset": 0, "byteLength": pos_len },
                { "buffer": 0, "byteOffset": pos_len, "byteLength": tris.len() * 2 }
            ],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 8, "type": "VEC3", "min": [3.0, 2.0, 5.0], "max": [5.0, 6.0, 7.0] },
                { "bufferView": 1, "componentType": 5123, "count": tris.len(), "type": "SCALAR" }
            ]
        });
        let mut j = serde_json::to_vec(&doc).unwrap();
        j.resize(j.len().next_multiple_of(4), b' ');
        bin.resize(bin.len().next_multiple_of(4), 0);
        let mut raw_glb = b"glTF".to_vec();
        raw_glb.extend_from_slice(&2_u32.to_le_bytes());
        raw_glb.extend_from_slice(&((28 + j.len() + bin.len()) as u32).to_le_bytes());
        raw_glb.extend_from_slice(&(j.len() as u32).to_le_bytes());
        raw_glb.extend_from_slice(b"JSON");
        raw_glb.extend_from_slice(&j);
        raw_glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        raw_glb.extend_from_slice(b"BIN\0");
        raw_glb.extend_from_slice(&bin);

        let raw_audit = audit_glb(&raw_glb).unwrap();
        assert_eq!(raw_audit["grounded"], json!(false));
        assert_eq!(raw_audit["centered_xz"], json!(false));
        assert_eq!(raw_audit["has_normals"], json!(false));
        assert_eq!(raw_audit["has_uvs"], json!(false));
        assert_eq!(raw_audit["has_tangents"], json!(false));

        let (norm_glb, report) = normalize_glb(&raw_glb, Some(2.0)).unwrap();
        assert_eq!(report["grounded"], json!(true));
        assert_eq!(report["centered_xz"], json!(true));
        assert_eq!(report["has_normals"], json!(true));
        assert_eq!(report["has_uvs"], json!(true));
        assert_eq!(report["has_tangents"], json!(true));
        assert!((report["bounds_min"][1].as_f64().unwrap()).abs() < 1e-4);
        assert!((report["bounds_max"][1].as_f64().unwrap() - 2.0).abs() < 1e-4);
        // Socket scaled & centered from (4, 6, 6) -> (0, 2, 0)
        let anchor = report["sockets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == "top_anchor")
            .expect("top_anchor socket must survive normalization");
        assert!((anchor["pos"][0].as_f64().unwrap()).abs() < 1e-4);
        assert!((anchor["pos"][1].as_f64().unwrap() - 2.0).abs() < 1e-4);
        assert!((anchor["pos"][2].as_f64().unwrap()).abs() < 1e-4);

        let _decoded = decode_and_verify_mesh(&norm_glb);
    }

    #[test]
    fn all_shape_primitives_have_outward_ccw_winding_and_orthogonal_tangents() {
        let mut materials = BTreeMap::new();
        materials.insert("stone".into(), MeshMaterialSpec::default());

        let shapes: Vec<(&str, ShapeOp)> = vec![
            (
                "lathe",
                ShapeOp::Lathe {
                    profile: vec![[0.2, 0.0], [0.4, 0.3], [0.25, 0.6], [0.0, 0.75]],
                    segments: 16,
                    close_caps: true,
                },
            ),
            (
                "box_sharp",
                ShapeOp::Box {
                    size: [0.8, 0.5, 0.6],
                    bevel: 0.0,
                },
            ),
            (
                "box_beveled",
                ShapeOp::Box {
                    size: [0.8, 0.5, 0.6],
                    bevel: 0.08,
                },
            ),
            (
                "cylinder",
                ShapeOp::Cylinder {
                    radius_top: 0.25,
                    radius_bottom: 0.35,
                    height: 0.9,
                    segments: 18,
                },
            ),
            (
                "sphere",
                ShapeOp::Sphere {
                    radius: 0.4,
                    rings: 10,
                    segments: 16,
                },
            ),
            (
                "column",
                ShapeOp::Column {
                    radius: 0.25,
                    height: 2.2,
                    flutes: 8,
                    segments: 32,
                },
            ),
            (
                "extrude_cw_concave",
                ShapeOp::Extrude {
                    // Intentionally CW concave polygon to verify automatic CCW normalization
                    polygon: vec![
                        [0.0, 0.0],
                        [0.0, 1.0],
                        [0.35, 1.0],
                        [0.35, 0.35],
                        [1.0, 0.35],
                        [1.0, 0.0],
                    ],
                    depth: 0.2,
                },
            ),
        ];

        for (label, shape) in shapes {
            let recipe = MeshRecipe {
                name: label.into(),
                materials: materials.clone(),
                parts: vec![MeshPart {
                    id: label.into(),
                    material: "stone".into(),
                    pos: [0.0; 3],
                    rot_deg: [0.0; 3],
                    scale: [1.0; 3],
                    repeat: None,
                    shape,
                }],
                sockets: vec![],
            };
            let built = build_glb(&recipe).unwrap();
            let g = gltf::Gltf::from_slice(&built.glb_bytes).unwrap();
            let bin = g.blob.as_ref().unwrap();
            let prim = g.meshes().next().unwrap().primitives().next().unwrap();
            let reader = prim.reader(|_| Some(bin.as_slice()));
            let pos: Vec<Vec3> = reader.read_positions().unwrap().map(Vec3::from_array).collect();
            let norm: Vec<Vec3> = reader.read_normals().unwrap().map(Vec3::from_array).collect();
            let tan: Vec<Vec4> = reader.read_tangents().unwrap().map(Vec4::from_array).collect();
            let idx: Vec<u32> = reader.read_indices().unwrap().into_u32().collect();

            // Every vertex normal & tangent must be unit-length and mutually orthogonal
            for i in 0..pos.len() {
                let n = norm[i];
                let t = tan[i].truncate();
                assert!(
                    (n.length() - 1.0).abs() < 1e-3,
                    "{label} vertex {i} non-unit normal {n}"
                );
                assert!(
                    (t.length() - 1.0).abs() < 1e-3,
                    "{label} vertex {i} non-unit tangent {t}"
                );
                assert!(
                    n.dot(t).abs() < 1e-3,
                    "{label} vertex {i} non-orthogonal N·T = {}",
                    n.dot(t)
                );
                assert!(tan[i].w == 1.0 || tan[i].w == -1.0);
            }

            // Every non-degenerate triangle must have CCW winding matching its vertex normals
            for tri in idx.chunks_exact(3) {
                let [a, b, c] = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
                let gn = (pos[b] - pos[a]).cross(pos[c] - pos[a]);
                if gn.length_squared() < 1e-10 {
                    continue;
                }
                let avg_n = (norm[a] + norm[b] + norm[c]).normalize_or_zero();
                assert!(
                    gn.normalize().dot(avg_n) > 0.1,
                    "{label} triangle has inverted winding: gn={:?}, avg_n={:?}",
                    gn.normalize(),
                    avg_n
                );
            }
        }
    }

    #[test]
    fn self_intersecting_extrude_and_short_lathe_report_json_pointers() {
        let mut materials = BTreeMap::new();
        materials.insert("m".into(), MeshMaterialSpec::default());

        // Bowtie self-intersecting polygon
        let bowtie = MeshRecipe {
            name: "bowtie".into(),
            materials: materials.clone(),
            parts: vec![MeshPart {
                id: "bad_poly".into(),
                material: "m".into(),
                pos: [0.0; 3],
                rot_deg: [0.0; 3],
                scale: [1.0; 3],
                repeat: None,
                shape: ShapeOp::Extrude {
                    polygon: vec![[0.0, 0.0], [1.0, 1.0], [1.0, 0.0], [0.0, 1.0]],
                    depth: 0.2,
                },
            }],
            sockets: vec![],
        };
        let err = build_glb(&bowtie).unwrap_err();
        assert!(err.to_string().contains("/parts/0/shape/polygon/"));

        // Lathe with < 2 points
        let short_lathe = MeshRecipe {
            name: "short".into(),
            materials,
            parts: vec![MeshPart {
                id: "p".into(),
                material: "m".into(),
                pos: [0.0; 3],
                rot_deg: [0.0; 3],
                scale: [1.0; 3],
                repeat: None,
                shape: ShapeOp::Lathe {
                    profile: vec![[0.3, 0.0]],
                    segments: 12,
                    close_caps: true,
                },
            }],
            sockets: vec![],
        };
        let err2 = build_glb(&short_lathe).unwrap_err();
        assert!(err2.to_string().contains("/parts/0/shape/profile"));
    }
}
