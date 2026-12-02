//! Opening fittings: reveals (masonry), inset frames with mullions, transoms and lead cames,
//! glazing, plank door leaves and shutters, projecting sills and lintels. Openings are real holes:
//! the wall builders leave the rectangle empty and this module fills it at depth.
use crate::kit::{Kit, LeafSpec, OpeningKind, OpeningPiece};
use crate::kit_frame::OpeningRect;
use crate::kit_mesh::{Frame, KitMesh, Rng, Trim, UvXf};
use glam::{Vec2, Vec3};

/// Plank leaf in `f` (x across from the hinge, y up, z out of the face): planks from x = 0..w,
/// y = 0..h, back face at z = 0, outer face at z = thickness, battens and straps in front.
pub fn emit_leaf(
    m: &mut KitMesh,
    leaf: &LeafSpec,
    f: &Frame,
    w: f32,
    h: f32,
    rng: &mut Rng,
    proxy: bool,
) {
    let n = leaf.planks.max(1);
    let gap = leaf.plank_gap_m.max(0.0);
    let pw = ((w - gap * (n - 1) as f32) / n as f32).max(0.02);
    let t = leaf.thickness_m;
    for k in 0..n {
        let slot = m.slot(&leaf.material, rng.u32());
        let x0 = k as f32 * (pw + gap);
        let short = if proxy { 0.0 } else { rng.range(0.0, 0.025) };
        let dz = if proxy { 0.0 } else { rng.sym(0.004) };
        let c = Vec3::new(x0 + pw * 0.5, (h - short) * 0.5, t * 0.5 + dz);
        let pf = Frame {
            o: f.p(c),
            x: f.y,
            y: f.x,
            z: f.z,
        };
        let uv = UvXf::random(rng, 0.6, 2.0, 0.3);
        m.chamfer_box(
            slot,
            &pf,
            Vec3::new((h - short) * 0.5, pw * 0.5, t * 0.5),
            if proxy { 0.0 } else { 0.004 },
            uv,
        );
    }
    if proxy {
        return;
    }
    let ledges = leaf.ledges.min(4);
    for k in 0..ledges {
        let y = if ledges == 1 {
            h * 0.5
        } else {
            h * (0.14 + 0.72 * k as f32 / (ledges - 1) as f32)
        };
        let slot = m.slot(&leaf.material, rng.u32());
        let lf = Frame {
            o: f.p(Vec3::new(w * 0.5, y, t + 0.0125)),
            ..*f
        };
        m.chamfer_box(
            slot,
            &lf,
            Vec3::new(w * 0.5 - 0.01, 0.055, 0.0125),
            0.004,
            UvXf::random(rng, 0.5, 1.0, 0.3),
        );
        if let Some(hw) = &leaf.hardware_material {
            let s = m.slot(hw, 0);
            let hf = Frame {
                o: f.p(Vec3::new(w * 0.36, y, t + 0.028)),
                ..*f
            };
            m.chamfer_box(
                s,
                &hf,
                Vec3::new(w * 0.36, 0.022, 0.004),
                0.0,
                UvXf::default(),
            );
        }
    }
}

/// What an opening may use beyond built geometry: the trim sheet and cut-out card materials
/// that are actually available (bound to textures) for this build.
#[derive(Clone, Copy, Default)]
pub struct Fit<'a> {
    pub trim: Option<&'a Trim>,
    pub available: Option<&'a dyn Fn(&str) -> bool>,
}

impl Fit<'_> {
    fn has(&self, material: &str) -> bool {
        self.available.is_none_or(|f| f(material))
    }
}

/// Slot and UVs of a sill / lintel / frame member: its trim strip when available.
fn trimmed(
    m: &KitMesh,
    fit: &Fit,
    tag: &Option<String>,
    material: &str,
    rng: &mut Rng,
    uv_params: [f32; 3],
) -> (usize, UvXf) {
    let [off, rot, end] = uv_params;
    if let (Some(t), Some(tag)) = (fit.trim, tag)
        && let Some(uv) = t.uv(tag, rng)
    {
        return (t.slot, uv);
    }
    (
        m.slot(material, rng.u32()),
        UvXf::random(rng, off, rot, end),
    )
}

/// Alpha card filling `r` at depth `z` (cut-out image, metres -> 0..1 UVs).
fn card(m: &mut KitMesh, slot: usize, wf: &Frame, r: OpeningRect, z: f32, u: [f32; 2]) {
    let at = |x: f32, y: f32| wf.p(Vec3::new(x, y, z));
    let (w, h) = (r.x1 - r.x0, r.y1 - r.y0);
    m.quad_uv(
        slot,
        [
            at(r.x0, r.y0),
            at(r.x1, r.y0),
            at(r.x1, r.y1),
            at(r.x0, r.y1),
        ],
        wf.z,
        |p| {
            let l = p - wf.o;
            Vec2::new(
                u[0] + (u[1] - u[0]) * (l.dot(wf.x) - r.x0) / w,
                1.0 - (l.dot(wf.y) - r.y0) / h,
            )
        },
    );
}

/// Fill the opening `r` of a wall (frame `wf`, outer face z = 0, wall `depth` deep). With a
/// `card` whose image is available, the leaf / frame / glazing is a cut-out card in the reveal
/// instead of built geometry; the hole and its reveal depth are the same either way. Returns
/// true when a card was used.
#[allow(clippy::too_many_arguments)]
pub fn emit_opening(
    m: &mut KitMesh,
    kit: &Kit,
    piece: &OpeningPiece,
    wf: &Frame,
    r: OpeningRect,
    depth: f32,
    masonry: Option<usize>,
    lit: bool,
    shutters: bool,
    rng: &mut Rng,
    proxy: bool,
    fit: &Fit,
) -> bool {
    let (w, h) = (r.x1 - r.x0, r.y1 - r.y0);
    let at = |x: f32, y: f32, z: f32| wf.p(Vec3::new(x, y, z));
    let wall_uv = |p: Vec3| {
        let l = p - wf.o;
        Vec2::new(l.dot(wf.x) + l.dot(wf.z), l.dot(wf.y))
    };
    // Reveals: masonry holes get four faces from the wall face to the back.
    if let Some(rs) = masonry {
        let sp = piece.splay_m;
        let zb = -depth;
        let (bx0, bx1) = (r.x0 - sp, r.x1 + sp);
        m.quad_uv(
            rs,
            [
                at(r.x0, r.y0, 0.0),
                at(bx0, r.y0, zb),
                at(bx0, r.y1, zb),
                at(r.x0, r.y1, 0.0),
            ],
            wf.x,
            wall_uv,
        );
        m.quad_uv(
            rs,
            [
                at(r.x1, r.y0, 0.0),
                at(bx1, r.y0, zb),
                at(bx1, r.y1, zb),
                at(r.x1, r.y1, 0.0),
            ],
            -wf.x,
            wall_uv,
        );
        m.quad_uv(
            rs,
            [
                at(r.x0, r.y1, 0.0),
                at(bx0, r.y1, zb),
                at(bx1, r.y1, zb),
                at(r.x1, r.y1, 0.0),
            ],
            -wf.y,
            wall_uv,
        );
        m.quad_uv(
            rs,
            [
                at(r.x0, r.y0, 0.0),
                at(bx0, r.y0, zb),
                at(bx1, r.y0, zb),
                at(r.x1, r.y0, 0.0),
            ],
            wf.y,
            wall_uv,
        );
    }
    let inset = piece.inset_m.min(depth * 0.8);
    // Lintel and sill.
    if let (Some(lm), true) = (&piece.lintel_material, piece.lintel_height_m > 0.0) {
        let (s, uv) = trimmed(m, fit, &piece.lintel_trim, lm, rng, [0.5, 3.0, m.end_grain(lm)]);
        let lh = piece.lintel_height_m;
        let f = Frame {
            o: at((r.x0 + r.x1) * 0.5, r.y1 + lh * 0.5, -depth * 0.35 + 0.01),
            ..*wf
        };
        m.chamfer_box(
            s,
            &f,
            Vec3::new(w * 0.5, lh * 0.5, depth * 0.35 + 0.01),
            if proxy { 0.0 } else { 0.02 },
            uv,
        );
    }
    if let (Some(sm), true) = (
        &piece.sill_material,
        piece.sill_m[0] > 0.0 && piece.kind != OpeningKind::Door,
    ) {
        let (s, uv) = trimmed(m, fit, &piece.sill_trim, sm, rng, [0.5, 3.0, m.end_grain(sm)]);
        let [sh, proj] = piece.sill_m;
        let (e, zb) = if masonry.is_some() {
            (0.0, depth * 0.7)
        } else {
            (0.06, 0.03)
        };
        let f = Frame {
            o: at((r.x0 + r.x1) * 0.5, r.y0 - sh * 0.5, (proj - zb) * 0.5),
            ..*wf
        };
        m.chamfer_box(
            s,
            &f,
            Vec3::new(w * 0.5 + e, sh * 0.5, (proj + zb) * 0.5),
            if proxy { 0.0 } else { 0.012 },
            uv,
        );
    }
    // Cut-out card instead of the built leaf / glazing (the frame stays when there is one).
    if let Some(c) = piece
        .card
        .as_ref()
        .filter(|c| fit.has(&c.material) && (c.when_lit || !lit || piece.interior.is_none()))
    {
        let s = m.slot(&c.material, 0);
        let z = -inset - piece.frame_section_m[1].max(0.0) * 0.5;
        card(m, s, wf, r, z, [0.0, 1.0]);
        emit_frame(m, piece, wf, r, inset, 0, 0, rng, proxy, fit);
        if shutters
            && let (Some(sh), Some(smat)) = (
                &piece.shutters,
                c.shutter_material.as_ref().filter(|s| fit.has(s)),
            )
        {
            let s = m.slot(smat, 0);
            let half = w * 0.5;
            for (k, (x0, x1)) in [(r.x0 - half, r.x0), (r.x1, r.x1 + half)]
                .into_iter()
                .enumerate()
            {
                let u = if c.shutter_halves {
                    [k as f32 * 0.5, k as f32 * 0.5 + 0.5]
                } else {
                    [0.0, 1.0]
                };
                card(
                    m,
                    s,
                    wf,
                    OpeningRect {
                        x0,
                        x1,
                        y0: r.y0 - 0.02,
                        y1: r.y1 + 0.02,
                    },
                    0.012 + sh.leaf.thickness_m * 0.5,
                    u,
                );
            }
        }
        return true;
    }
    match piece.kind {
        OpeningKind::Door => {
            if let Some(leaf) = &piece.leaf {
                let z = -inset - leaf.thickness_m;
                let lf = Frame {
                    o: at(r.x0 + 0.005, r.y0, z),
                    ..*wf
                };
                emit_leaf(m, leaf, &lf, w - 0.01, h - 0.005, rng, proxy);
            }
            emit_frame(m, piece, wf, r, inset, 0, 0, rng, proxy, fit);
        }
        OpeningKind::Window | OpeningKind::Slit => {
            if let Some(int) = &piece.interior {
                // Room box behind the wall, seen through translucent glass.
                let s = m.slot(
                    if lit {
                        &int.lit_material
                    } else {
                        &int.dark_material
                    },
                    0,
                );
                let (z0, z1) = (-depth, -depth - int.depth_m);
                let (x0, x1, y0, y1) = (r.x0 - 0.3, r.x1 + 0.3, r.y0 - 0.35, r.y1 + 0.3);
                let room_uv = |p: Vec3| {
                    let l = p - wf.o;
                    Vec2::new(l.dot(wf.x) + l.dot(wf.z), l.dot(wf.y))
                };
                m.quad_uv(
                    s,
                    [
                        at(x0, y0, z1),
                        at(x1, y0, z1),
                        at(x1, y1, z1),
                        at(x0, y1, z1),
                    ],
                    wf.z,
                    room_uv,
                );
                m.quad_uv(
                    s,
                    [
                        at(x0, y0, z0),
                        at(x0, y0, z1),
                        at(x0, y1, z1),
                        at(x0, y1, z0),
                    ],
                    wf.x,
                    room_uv,
                );
                m.quad_uv(
                    s,
                    [
                        at(x1, y0, z0),
                        at(x1, y0, z1),
                        at(x1, y1, z1),
                        at(x1, y1, z0),
                    ],
                    -wf.x,
                    room_uv,
                );
                m.quad_uv(
                    s,
                    [
                        at(x0, y0, z0),
                        at(x1, y0, z0),
                        at(x1, y0, z1),
                        at(x0, y0, z1),
                    ],
                    wf.y,
                    room_uv,
                );
                m.quad_uv(
                    s,
                    [
                        at(x0, y1, z0),
                        at(x1, y1, z0),
                        at(x1, y1, z1),
                        at(x0, y1, z1),
                    ],
                    -wf.y,
                    room_uv,
                );
            }
            // With an interior the room is seen through the open lights between the cames
            // (no glass sheet: it would hide the room).
            let glass = if piece.interior.is_some() {
                None
            } else if lit {
                piece
                    .lit_material
                    .as_ref()
                    .or(piece.glass_material.as_ref())
            } else {
                piece.glass_material.as_ref()
            };
            let fd = piece.frame_section_m[1].max(0.0);
            if let Some(g) = glass {
                let s = m.slot(g, 0);
                let z = -inset - fd * 0.5;
                m.quad_uv(
                    s,
                    [
                        at(r.x0, r.y0, z),
                        at(r.x1, r.y0, z),
                        at(r.x1, r.y1, z),
                        at(r.x0, r.y1, z),
                    ],
                    wf.z,
                    wall_uv,
                );
            } else if let Some(v) = &piece.void_material {
                let s = m.slot(v, 0);
                let (sp, z) = (piece.splay_m, -depth + 0.002);
                m.quad_uv(
                    s,
                    [
                        at(r.x0 - sp, r.y0, z),
                        at(r.x1 + sp, r.y0, z),
                        at(r.x1 + sp, r.y1, z),
                        at(r.x0 - sp, r.y1, z),
                    ],
                    wf.z,
                    wall_uv,
                );
            }
            emit_frame(
                m,
                piece,
                wf,
                r,
                inset,
                piece.mullions,
                piece.transoms,
                rng,
                proxy,
                fit,
            );
            if !proxy && piece.came_spacing_m > 0.0 && (glass.is_some() || piece.interior.is_some())
            {
                emit_cames(m, kit, piece, wf, r, inset + fd * 0.5 - 0.004);
            }
            if shutters && let Some(sh) = &piece.shutters {
                let half = w * 0.5;
                let a = sh.open_deg.to_radians();
                for (hx, sign) in [(r.x0, 1.0f32), (r.x1, -1.0)] {
                    let dir = wf.x * (a.cos() * sign) + wf.z * a.sin();
                    let o = at(hx, r.y0 - 0.02, 0.012);
                    // Outer face toward the street when folded back (180 degrees).
                    let lf = Frame {
                        o,
                        x: dir,
                        y: wf.y,
                        z: wf.y.cross(dir) * sign,
                    };
                    emit_leaf(m, &sh.leaf, &lf, half - 0.01, h + 0.04, rng, proxy);
                }
            }
        }
    }
    false
}

/// Inset frame around the opening plus mullions and transoms.
#[allow(clippy::too_many_arguments)]
fn emit_frame(
    m: &mut KitMesh,
    piece: &OpeningPiece,
    wf: &Frame,
    r: OpeningRect,
    inset: f32,
    mullions: u32,
    transoms: u32,
    rng: &mut Rng,
    proxy: bool,
    fit: &Fit,
) {
    let Some(fm) = &piece.frame_material else {
        return;
    };
    let [fw, fd] = piece.frame_section_m;
    if fw <= 0.0 || fd <= 0.0 {
        return;
    }
    let z = -inset - fd * 0.5;
    let ch = if proxy {
        0.0
    } else {
        (fw.min(fd) * 0.15).min(0.008)
    };
    let mut beam = |m: &mut KitMesh, a: Vec2, b: Vec2| {
        let (s, uv) = trimmed(m, fit, &piece.frame_trim, fm, rng, [0.4, 2.0, 0.3]);
        m.beam(
            s,
            [wf.p(Vec3::new(a.x, a.y, z)), wf.p(Vec3::new(b.x, b.y, z))],
            wf.z,
            [fw, fd],
            ch,
            uv,
        );
    };
    let (x0, x1, y0, y1) = (
        r.x0 + fw * 0.5,
        r.x1 - fw * 0.5,
        r.y0 + fw * 0.5,
        r.y1 - fw * 0.5,
    );
    beam(m, Vec2::new(r.x0, y0), Vec2::new(r.x1, y0));
    beam(m, Vec2::new(r.x0, y1), Vec2::new(r.x1, y1));
    beam(m, Vec2::new(x0, y0), Vec2::new(x0, y1));
    beam(m, Vec2::new(x1, y0), Vec2::new(x1, y1));
    for k in 1..=mullions {
        let x = r.x0 + (r.x1 - r.x0) * k as f32 / (mullions + 1) as f32;
        beam(m, Vec2::new(x, y0), Vec2::new(x, y1));
    }
    for k in 1..=transoms {
        let y = r.y0 + (r.y1 - r.y0) * k as f32 / (transoms + 1) as f32;
        beam(m, Vec2::new(x0, y), Vec2::new(x1, y));
    }
}

/// Diagonal lead cames over the glass (diamond quarries), clipped to the opening.
fn emit_cames(
    m: &mut KitMesh,
    kit: &Kit,
    piece: &OpeningPiece,
    wf: &Frame,
    r: OpeningRect,
    z_back: f32,
) {
    let mat = piece
        .leaf
        .as_ref()
        .and_then(|l| l.hardware_material.clone())
        .or_else(|| {
            piece
                .shutters
                .as_ref()
                .and_then(|s| s.leaf.hardware_material.clone())
        })
        .or_else(|| piece.frame_material.clone());
    let Some(mat) = mat.filter(|m| kit.materials.contains_key(m)) else {
        return;
    };
    let s = m.slot(&mat, 0);
    let sp = piece.came_spacing_m;
    let z = -z_back;
    let (w, h) = (r.x1 - r.x0, r.y1 - r.y0);
    let dc = sp * std::f32::consts::SQRT_2;
    let n = ((w + h) / dc).ceil() as i32 + 1;
    for dir in [1.0f32, -1.0] {
        for k in -n..=n {
            // Line x - dir*y = c, clipped to the rect.
            let c = k as f32 * dc + if dir > 0.0 { 0.0 } else { w };
            let mut pts = Vec::new();
            for (x, y) in [
                (0.0, -c * dir),
                (w, (w - c) * dir),
                (c, 0.0),
                (c + dir * h, h),
            ] {
                let (x, y): (f32, f32) = (x, y);
                if (-1e-4..=w + 1e-4).contains(&x)
                    && (-1e-4..=h + 1e-4).contains(&y)
                    && x - dir * y - c < 1e-3
                    && x - dir * y - c > -1e-3
                {
                    pts.push(Vec2::new(x, y));
                }
            }
            pts.sort_by(|a, b| a.x.total_cmp(&b.x));
            pts.dedup_by(|a, b| a.distance(*b) < 1e-3);
            if pts.len() >= 2 {
                let (a, b) = (pts[0], pts[pts.len() - 1]);
                if a.distance(b) > 0.03 {
                    m.beam(
                        s,
                        [
                            wf.p(Vec3::new(r.x0 + a.x, r.y0 + a.y, z)),
                            wf.p(Vec3::new(r.x0 + b.x, r.y0 + b.y, z)),
                        ],
                        wf.z,
                        [0.011, 0.008],
                        0.0,
                        UvXf::default(),
                    );
                }
            }
        }
    }
}
