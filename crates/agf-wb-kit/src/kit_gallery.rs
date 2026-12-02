//! A kit's pieces laid out side by side (one sample per piece) for the contact sheet: beams
//! standing, braces leaning, an infill panel in a small frame, a stretch of each course, roof
//! samples with thatch or tiles, every opening in a wall stub, a chimney stack, a parapet, a
//! buttress, an eave and a banner. Uses the same builders as the assembler.
use crate::kit::{Kit, OpeningKind, Piece};
use crate::kit_frame::{self, OpeningRect, WallPlan};
use crate::kit_masonry::{self, Lay, Run, RunPath};
use crate::kit_mesh::{Frame, KitMesh, Rng, Slot, UvXf};
use crate::kit_openings;
use crate::kit_roof::{self, RoofPlane};
use agf_geom::mesh::Mesh;
use anyhow::Result;
use glam::{Vec2, Vec3};

/// Spacing between samples along X (m).
pub const SLOT_M: f32 = 2.6;

/// The gallery mesh and the piece ids in the order they stand along +X (sample k centred at
/// `x = k * SLOT_M`).
pub fn gallery(kit: &Kit, seed: u32) -> Result<(Mesh, Vec<Slot>, Vec<String>)> {
    let mut m = KitMesh::new(kit);
    let mut rng = Rng::new(seed);
    let mut ids = Vec::new();
    // A masonry course the opening samples can sit in (timber kits use a framed stub).
    let course_id = kit.assembly.masonry.clone().or(kit.assembly.plinth.clone());
    for (id, piece) in &kit.pieces {
        let x = ids.len() as f32 * SLOT_M;
        let f = Frame {
            o: Vec3::new(x - 0.9, 0.0, 0.0),
            x: Vec3::X,
            y: Vec3::Y,
            z: Vec3::Z,
        };
        match piece {
            Piece::Beam(b) | Piece::Brace(b) => {
                let s = m.slot(&b.material, rng.u32());
                let uv = UvXf::random(&mut rng, b.uv_offset_m, b.uv_rotate_deg, b.end_grain_scale);
                let (a, e) = if matches!(piece, Piece::Brace(_)) {
                    (Vec3::new(x - 0.6, 0.1, 0.0), Vec3::new(x + 0.6, 1.9, 0.0))
                } else {
                    (Vec3::new(x, 0.05, 0.0), Vec3::new(x, 2.0, 0.0))
                };
                m.beam(s, [a, e], Vec3::Z, b.section_m, b.chamfer_m, uv);
            }
            Piece::InfillPanel(p) => {
                let Some(pid) = &kit.assembly.post else {
                    continue;
                };
                let post = kit.beam(pid)?.clone();
                let w = post.section_m[0];
                let s = m.slot(&post.material, rng.u32());
                for (a, b) in [
                    ((0.0, 0.0), (0.0, 1.8)),
                    ((1.8, 0.0), (1.8, 1.8)),
                    ((0.0, 0.0), (1.8, 0.0)),
                    ((0.0, 1.8), (1.8, 1.8)),
                ] {
                    let uv = UvXf::random(&mut rng, post.uv_offset_m, 0.0, post.end_grain_scale);
                    m.beam(
                        s,
                        [
                            f.p(Vec3::new(a.0, a.1, -post.section_m[1] * 0.5)),
                            f.p(Vec3::new(b.0, b.1, -post.section_m[1] * 0.5)),
                        ],
                        Vec3::Z,
                        [w, post.section_m[1]],
                        post.chamfer_m,
                        uv,
                    );
                }
                let poly = vec![
                    Vec2::new(w * 0.5, w * 0.5),
                    Vec2::new(1.8 - w * 0.5, w * 0.5),
                    Vec2::new(1.8 - w * 0.5, 1.8 - w * 0.5),
                    Vec2::new(w * 0.5, 1.8 - w * 0.5),
                ];
                let ps = m.slot(&p.material, rng.u32());
                m.panel(
                    ps,
                    &f,
                    &poly,
                    -p.recess_m,
                    p.recess_m * 1.2 + p.edge_noise_m,
                    p.edge_band_m,
                    p.edge_noise_m,
                    p.bulge_m,
                    rng.u32(),
                    UvXf::default(),
                );
            }
            Piece::PlinthCourse(c) | Piece::AshlarCourse(c) => {
                let run = Run {
                    piece: c,
                    path: RunPath::Line(f),
                    len: 1.8,
                    y0: 0.0,
                    y1: 1.4,
                    holes: vec![],
                    ends: [[0.0; 2]; 2],
                    closed: false,
                    two_sided: false,
                    top_cap: true,
                    visible_from: f32::NEG_INFINITY,
                };
                lay(&mut m, kit, c, &run, &mut rng);
            }
            Piece::Thatch(t) => {
                let p = sample_plane(x);
                kit_roof::thatch(&mut m, t, &p, 0.0, 0.2, false, &mut rng);
            }
            Piece::RoofTiles(t) => {
                let p = sample_plane(x);
                kit_roof::tiles(&mut m, t, &p, None, false, &mut rng);
            }
            Piece::Opening(o) => {
                let (w, h) = (o.size_m[0], o.size_m[1]);
                let y0 = if o.kind == OpeningKind::Door {
                    0.0
                } else {
                    0.6
                };
                let len = (w + 1.0).max(1.8);
                let fr = Frame {
                    o: Vec3::new(x - len * 0.5, 0.0, 0.0),
                    ..f
                };
                let r = OpeningRect {
                    x0: (len - w) * 0.5,
                    x1: (len + w) * 0.5,
                    y0,
                    y1: y0 + h,
                };
                match course_id.as_deref().map(|c| kit.course(c)).transpose()? {
                    Some(c) => {
                        let below = if o.sill_material.is_some() && o.kind != OpeningKind::Door {
                            o.sill_m[0]
                        } else {
                            0.0
                        };
                        let above = if o.lintel_material.is_some() {
                            o.lintel_height_m
                        } else {
                            0.0
                        };
                        let hole = OpeningRect {
                            y0: r.y0 - below,
                            y1: r.y1 + above,
                            ..r
                        };
                        let run = Run {
                            piece: c,
                            path: RunPath::Line(fr),
                            len,
                            y0: 0.0,
                            y1: r.y1 + above + 0.5,
                            holes: vec![hole],
                            ends: [[0.0; 2]; 2],
                            closed: false,
                            two_sided: false,
                            top_cap: true,
                            visible_from: f32::NEG_INFINITY,
                        };
                        lay(&mut m, kit, c, &run, &mut rng);
                        let reveal = m.slot(&c.material, rng.u32());
                        kit_openings::emit_opening(
                            &mut m,
                            kit,
                            o,
                            &fr,
                            r,
                            c.depth_m * 1.6,
                            Some(reveal),
                            true,
                            true,
                            &mut rng,
                            false,
                            &kit_openings::Fit::default(),
                        );
                    }
                    None => {
                        timber_stub(&mut m, kit, &fr, len, r.y1 + 0.5, r, &mut rng)?;
                        let depth = kit
                            .assembly
                            .post
                            .as_deref()
                            .map_or(Ok(0.2), |p| kit.beam(p).map(|b| b.section_m[1]))?;
                        kit_openings::emit_opening(
                            &mut m,
                            kit,
                            o,
                            &fr,
                            r,
                            depth,
                            None,
                            true,
                            true,
                            &mut rng,
                            false,
                            &kit_openings::Fit::default(),
                        );
                    }
                }
            }
            Piece::Chimney(c) => {
                let course = kit.course(&c.course)?.clone();
                let course = crate::kit::CoursePiece {
                    depth_m: course.depth_m.min(c.section_m[1] * 0.45),
                    ..course
                };
                let [cw, cd] = c.section_m;
                for (k, (o, xa, za)) in [
                    (Vec3::new(x - cw * 0.5, 0.0, cd * 0.5), Vec3::X, Vec3::Z),
                    (Vec3::new(x + cw * 0.5, 0.0, cd * 0.5), -Vec3::Z, Vec3::X),
                    (Vec3::new(x + cw * 0.5, 0.0, -cd * 0.5), -Vec3::X, -Vec3::Z),
                    (Vec3::new(x - cw * 0.5, 0.0, -cd * 0.5), Vec3::Z, -Vec3::X),
                ]
                .into_iter()
                .enumerate()
                {
                    let len = if k % 2 == 0 { cw } else { cd };
                    let dep = course.depth_m;
                    let ends = if k % 2 == 0 {
                        [[0.0, 0.0], [-dep, -dep]]
                    } else {
                        [[-dep, -dep], [0.0, 0.0]]
                    };
                    let run = Run {
                        piece: &course,
                        path: RunPath::Line(Frame {
                            o,
                            x: xa,
                            y: Vec3::Y,
                            z: za,
                        }),
                        len,
                        y0: 0.0,
                        y1: 2.4,
                        holes: vec![],
                        ends,
                        closed: false,
                        two_sided: false,
                        top_cap: false,
                        visible_from: f32::NEG_INFINITY,
                    };
                    lay(&mut m, kit, &course, &run, &mut rng);
                }
                let cap = m.slot(&c.cap_material, 0);
                m.chamfer_box(
                    cap,
                    &Frame {
                        o: Vec3::new(x, 2.46, 0.0),
                        ..Frame::world()
                    },
                    Vec3::new(cw * 0.5 + 0.06, 0.06, cd * 0.5 + 0.06),
                    0.015,
                    UvXf::default(),
                );
            }
            Piece::Crenellation(c) => {
                let course = kit.course(&c.course)?.clone();
                let mat = course.material.clone();
                let (start, n) = (m.slot(&mat, 0), kit.materials[&mat].variants.max(1));
                let stone = move |k: u32| start + (k % n) as usize;
                let lay = Lay {
                    stone: &stone,
                    mortar: m.slot(&course.mortar_material, 0),
                    moss: None,
                    proxy: false,
                    subdiv: 1,
                };
                let fr = Frame {
                    o: Vec3::new(x - 1.1, 0.0, 0.0),
                    ..f
                };
                let base = Run {
                    piece: &course,
                    path: RunPath::Line(fr),
                    len: 2.2,
                    y0: 0.0,
                    y1: 0.8,
                    holes: vec![],
                    ends: [[0.0; 2]; 2],
                    closed: false,
                    two_sided: true,
                    top_cap: true,
                    visible_from: f32::NEG_INFINITY,
                };
                kit_masonry::lay_run(&mut m, &base, &lay, &mut rng);
                kit_masonry::crenellate(
                    &mut m,
                    c,
                    &course,
                    RunPath::Line(fr),
                    2.2,
                    0.8,
                    false,
                    &lay,
                    &mut rng,
                );
            }
            Piece::Buttress(b) => {
                let mat = b.material.clone();
                let (start, n) = (m.slot(&mat, 0), kit.materials[&mat].variants.max(1));
                let stone = move |k: u32| start + (k % n) as usize;
                kit_masonry::buttress(
                    &mut m,
                    b,
                    &RunPath::Line(f),
                    0.9,
                    0.0,
                    2.2,
                    &stone,
                    false,
                    &mut rng,
                );
            }
            Piece::Eave(e) => {
                let p = sample_plane(x);
                if let Some(t) = kit
                    .assembly
                    .roof
                    .as_deref()
                    .and_then(|r| match kit.piece(r) {
                        Ok(Piece::RoofTiles(t)) => Some(t.clone()),
                        _ => None,
                    })
                {
                    kit_roof::tiles(&mut m, &t, &p, None, false, &mut rng);
                }
                kit_roof::eaves(&mut m, kit, e, &p, 0.06, 0.9, false, None, &mut rng)?;
            }
            Piece::Banner(b) => {
                let s = m.slot(&b.material, 0);
                let fr = Frame {
                    o: Vec3::new(x, 2.4, 0.0),
                    ..Frame::world()
                };
                m.cloth(
                    s,
                    &fr,
                    b.size_m[0].min(1.4),
                    b.size_m[1].min(2.2),
                    b.folds,
                    b.fold_depth_m,
                    rng.u32(),
                    true,
                );
            }
            Piece::Jetty(_) => continue,
        }
        ids.push(id.clone());
    }
    let (mesh, slots) = m.finish();
    Ok((mesh, slots, ids))
}

/// A 2 m wide roof sample sloping toward +Z, eave at y = 0.4.
fn sample_plane(x: f32) -> RoofPlane {
    RoofPlane {
        eave_l: Vec3::new(x - 1.0, 0.4, 0.9),
        eave_r: Vec3::new(x + 1.0, 0.4, 0.9),
        ridge_l: Vec3::new(x - 1.0, 1.9, -0.6),
        ridge_r: Vec3::new(x + 1.0, 1.9, -0.6),
        verge: true,
        t_wall: 0.25,
    }
}

fn lay(m: &mut KitMesh, kit: &Kit, c: &crate::kit::CoursePiece, run: &Run, rng: &mut Rng) {
    let mat = c.material.clone();
    let (start, n) = (m.slot(&mat, 0), kit.materials[&mat].variants.max(1));
    let stone = move |k: u32| start + (k % n) as usize;
    let lay = Lay {
        stone: &stone,
        mortar: m.slot(&c.mortar_material, 0),
        moss: None,
        proxy: false,
        subdiv: if c.displacement_m > 0.0 { 2 } else { 1 },
    };
    kit_masonry::lay_run(m, run, &lay, rng);
}

/// A small framed wall around one opening (timber kits).
fn timber_stub(
    m: &mut KitMesh,
    kit: &Kit,
    f: &Frame,
    len: f32,
    h: f32,
    r: OpeningRect,
    rng: &mut Rng,
) -> Result<()> {
    let a = &kit.assembly;
    let (Some(post), Some(rail), Some(infill)) =
        (a.post.as_deref(), a.rail.as_deref(), a.infill.as_deref())
    else {
        return Ok(());
    };
    let Some(framing) = &kit.framing else {
        return Ok(());
    };
    let post = kit.beam(post)?.clone();
    let rail = kit.beam(rail)?.clone();
    let stud = a
        .stud
        .as_deref()
        .map(|s| kit.beam(s).map(|b| b.section_m))
        .transpose()?
        .unwrap_or(post.section_m);
    let s = kit_frame::Sections {
        post: post.section_m,
        rail: rail.section_m,
        stud,
        brace: stud,
    };
    let region = kit_frame::WallRegion {
        len,
        h,
        gable: None,
        own_corners: true,
        corner_w: post.section_m[1],
    };
    let plan: WallPlan = kit_frame::plan_timber_wall(framing, &s, &region, &[r], 1.0, 0.0, rng);
    let Ok(Piece::InfillPanel(ip)) = kit.piece(infill) else {
        return Ok(());
    };
    let members: Vec<_> = plan
        .members
        .iter()
        .map(|_| {
            (
                m.slot(&post.material, rng.u32()),
                [post.section_m[0], post.section_m[1]],
                post.chamfer_m,
                UvXf::random(
                    rng,
                    post.uv_offset_m,
                    post.uv_rotate_deg,
                    post.end_grain_scale,
                ),
            )
        })
        .collect();
    let panels: Vec<usize> = (0..plan.panels.len().max(1))
        .map(|_| m.slot(&ip.material, rng.u32()))
        .collect();
    kit_frame::emit_wall(m, &plan, f, &members, &panels, ip, false, rng, 0.0);
    Ok(())
}

