use agf_core::animation::{Clip, Curve, Interpolation, Node, Property, Rig};
use anyhow::{Context, Result, bail, ensure};
use glam::{Mat4, Quat, Vec3, Vec4};
use gltf::animation::util::ReadOutputs;

pub(crate) fn load(g: &gltf::Gltf, buffers: &[Vec<u8>]) -> Result<Option<Rig>> {
    if g.skins().len() == 0 && g.animations().len() == 0 {
        return Ok(None);
    }
    let mut nodes: Vec<_> = g
        .nodes()
        .map(|n| {
            let (t, r, s) = n.transform().decomposed();
            Node {
                name: n.name().unwrap_or("").into(),
                parent: None,
                local: Mat4::from_cols_array_2d(&n.transform().matrix()),
                translation: Vec3::from(t),
                rotation: Quat::from_array(r),
                scale: Vec3::from(s),
            }
        })
        .collect();
    for n in g.nodes() {
        for child in n.children() {
            ensure!(
                nodes[child.index()].parent.replace(n.index()).is_none(),
                "multiple glTF parents"
            );
        }
    }
    let mut order = Vec::new();
    let mut stack: Vec<_> = g
        .nodes()
        .filter(|n| nodes[n.index()].parent.is_none())
        .collect();
    while let Some(n) = stack.pop() {
        order.push(n.index());
        stack.extend(n.children());
    }
    ensure!(order.len() == nodes.len(), "cyclic glTF nodes");
    let mut influences = std::collections::BTreeSet::new();
    for n in g.nodes().filter(|n| n.skin().is_some()) {
        let skin = n.skin().unwrap();
        for bone in std::iter::once(n).chain(skin.joints()) {
            let mut at = Some(bone.index());
            while let Some(i) = at {
                if !influences.insert(i) {
                    break;
                }
                ensure!(
                    uniform_scale(nodes[i].scale),
                    "negative or nonuniform skin scale at node {i}"
                );
                at = nodes[i].parent;
            }
        }
    }
    let mut clips = Vec::new();
    for a in g.animations() {
        let mut duration = 0_f32;
        let mut curves = Vec::new();
        let mut targets = std::collections::BTreeSet::new();
        for ch in a.channels() {
            let target = ch.target().node();
            ensure!(
                !matches!(target.transform(), gltf::scene::Transform::Matrix { .. }),
                "matrix node cannot be animated"
            );
            let r = ch.reader(|b| Some(&buffers[b.index()]));
            let times: Vec<_> = r.read_inputs().context("missing animation time")?.collect();
            ensure!(
                !times.is_empty()
                    && times[0] >= 0.
                    && times.iter().all(|v| v.is_finite())
                    && times.windows(2).all(|t| t[0] < t[1]),
                "invalid animation times"
            );
            duration = duration.max(*times.last().unwrap());
            let interpolation = match ch.sampler().interpolation() {
                gltf::animation::Interpolation::Step => Interpolation::Step,
                gltf::animation::Interpolation::Linear => Interpolation::Linear,
                gltf::animation::Interpolation::CubicSpline => Interpolation::Cubic,
            };
            let (property, values): (Property, Vec<Vec4>) =
                match r.read_outputs().context("missing animation keys")? {
                    ReadOutputs::Translations(v) => (
                        Property::Translation,
                        v.map(|v| Vec3::from(v).extend(0.)).collect(),
                    ),
                    ReadOutputs::Scales(v) => (
                        Property::Scale,
                        v.map(|v| Vec3::from(v).extend(0.)).collect(),
                    ),
                    ReadOutputs::Rotations(v) => {
                        (Property::Rotation, v.into_f32().map(Vec4::from).collect())
                    }
                    _ => bail!("morph animation not supported"),
                };
            ensure!(
                targets.insert((target.index(), property as u8))
                    && values.len()
                        == times.len()
                            * if interpolation == Interpolation::Cubic {
                                3
                            } else {
                                1
                            }
                    && values.iter().all(|v| v.is_finite()),
                "invalid animation channel"
            );
            if property == Property::Rotation {
                let stride = if interpolation == Interpolation::Cubic {
                    3
                } else {
                    1
                };
                ensure!(
                    values
                        .iter()
                        .skip(stride / 2)
                        .step_by(stride)
                        .all(|v| v.length_squared() > 1e-8),
                    "zero quaternion"
                );
            }
            if property == Property::Scale && influences.contains(&target.index()) {
                let stride = if interpolation == Interpolation::Cubic {
                    3
                } else {
                    1
                };
                ensure!(
                    values
                        .iter()
                        .skip(stride / 2)
                        .step_by(stride)
                        .all(|v| uniform_scale(v.truncate())),
                    "negative or nonuniform animated skin scale"
                );
            }
            curves.push(Curve {
                node: target.index(),
                property,
                interpolation,
                times,
                values,
            });
        }
        clips.push(Clip {
            name: a.name().unwrap_or("").into(),
            duration,
            curves,
        });
    }
    Ok(Some(Rig {
        skinned: g.skins().len() > 0,
        nodes,
        order,
        bindings: Vec::new(),
        clips,
        normalize: Mat4::IDENTITY,
        denormalize: Mat4::IDENTITY,
        driver: None,
        soft: None,
    }))
}

fn uniform_scale(s: Vec3) -> bool {
    s.min_element() > 0. && (s.max_element() - s.min_element()) <= 1e-4 * s.max_element()
}
