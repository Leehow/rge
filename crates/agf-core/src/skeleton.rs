//! Skeleton maps (`agf-skeleton-map/0.1`, ADR-026): generic joint names -> semantic roles.
//!
//! Generated rigs name their joints generically (`bone_12`, `tripo::0_Left_Limb_2`) and are not
//! mirrored, so motion code never looks at names. A per-asset map file assigns roles (spine,
//! neck, head, jaw, wings / arms with finger chains, legs, tail); [`auto_map`] proposes one from
//! the topology and the rest positions only, to be saved and reviewed.
//!
//! Auto-mapper (structural, no name matching):
//! 1. The pelvis is the first joint below the root with three or more joint children (else two).
//! 2. The pelvis branch with the most descendants is the upper body. A *hand* is an upper-body
//!    joint off the head path whose two or more children all start plain chains.
//! 3. The head tip is the farthest upper-body leaf outside any hand. The spine path runs pelvis
//!    -> head tip; the last joint on it that carries a hand branch is the chest. Joints after the
//!    chest are the neck; the head is the second-to-last of them (the last is an end marker)
//!    when there are three or more.
//! 4. `up` is +Y (glTF). `forward` is the horizontal pelvis -> head direction; when the body is
//!    upright (a biped) it is the mean horizontal foot -> toe direction of the legs instead.
//!    `left = up x forward`; every hand and leg is sided by the sign of its offset along it.
//! 5. Other pelvis branches: a long chain (at least four joints) pointing backward is the tail;
//!    the rest are legs (longest path to a leaf).
//! 6. Upright bodies are `humanoid` (hands -> arms), others `winged` when they have hands
//!    (hands -> wings), else `quadruped`.
use crate::animation::Rig;
use anyhow::{Context, Result, bail, ensure};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SCHEMA: &str = "agf-skeleton-map/0.1";

/// A wing or arm: the chain from the shoulder (or clavicle) to the wrist, and the finger
/// chains off the wrist (root -> tip).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limb {
    pub arm: Vec<String>,
    #[serde(default)]
    pub fingers: Vec<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkeletonMap {
    pub schema: String,
    #[serde(default)]
    pub asset: String,
    /// `winged` | `humanoid` | `quadruped`.
    pub kind: String,
    /// Model-space facing and up directions in the rest pose.
    pub forward: [f32; 3],
    pub up: [f32; 3],
    #[serde(default)]
    pub root: Option<String>,
    pub pelvis: String,
    #[serde(default)]
    pub spine: Vec<String>,
    #[serde(default)]
    pub neck: Vec<String>,
    #[serde(default)]
    pub head: Option<String>,
    #[serde(default)]
    pub jaw: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wing_l: Option<Limb>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wing_r: Option<Limb>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arm_l: Option<Limb>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arm_r: Option<Limb>,
    #[serde(default)]
    pub leg_l: Vec<String>,
    #[serde(default)]
    pub leg_r: Vec<String>,
    #[serde(default)]
    pub tail: Vec<String>,
    /// Joints the mapper could not place (extra limbs, toes off the main leg path, ...).
    #[serde(default)]
    pub unassigned: Vec<String>,
    /// Who produced the map (`auto-mapper`, a person) and whether it has been reviewed.
    #[serde(default)]
    pub proposed_by: String,
    #[serde(default)]
    pub reviewed: bool,
    #[serde(default)]
    pub notes: Vec<String>,
}

/// A map resolved against a rig: node indices instead of names.
#[derive(Clone, Debug, Default)]
pub struct Resolved {
    pub forward: Vec3,
    pub up: Vec3,
    pub root: Option<usize>,
    pub pelvis: usize,
    pub spine: Vec<usize>,
    pub neck: Vec<usize>,
    pub head: Option<usize>,
    pub jaw: Option<usize>,
    /// `[left, right]` wings (or arms for a humanoid): arm chain and finger chains.
    pub wings: [Option<(Vec<usize>, Vec<Vec<usize>>)>; 2],
    pub arms: [Option<(Vec<usize>, Vec<Vec<usize>>)>; 2],
    pub legs: [Vec<usize>; 2],
    pub tail: Vec<usize>,
}

impl SkeletonMap {
    pub fn from_json(bytes: &[u8]) -> Result<Self> {
        let m: Self = serde_json::from_slice(bytes).context("parse skeleton map")?;
        ensure!(m.schema == SCHEMA, "unsupported skeleton map schema {}", m.schema);
        Ok(m)
    }

    /// Resolve names against `rig` (every named joint must exist exactly once).
    pub fn resolve(&self, rig: &Rig) -> Result<Resolved> {
        let mut by_name: BTreeMap<&str, usize> = BTreeMap::new();
        for (i, n) in rig.nodes.iter().enumerate() {
            if !n.name.is_empty() && by_name.insert(n.name.as_str(), i).is_some() {
                bail!("rig has duplicate joint name `{}`", n.name);
            }
        }
        let one = |s: &str| by_name.get(s).copied().with_context(|| format!("skeleton map joint `{s}` not in the rig"));
        let many = |v: &[String]| v.iter().map(|s| one(s)).collect::<Result<Vec<_>>>();
        let limb = |l: &Option<Limb>| -> Result<Option<(Vec<usize>, Vec<Vec<usize>>)>> {
            l.as_ref()
                .map(|l| Ok((many(&l.arm)?, l.fingers.iter().map(|f| many(f)).collect::<Result<Vec<_>>>()?)))
                .transpose()
        };
        let v = |a: [f32; 3]| Vec3::from(a).normalize_or_zero();
        let (forward, up) = (v(self.forward), v(self.up));
        ensure!(forward.length_squared() > 0.5 && up.length_squared() > 0.5 && forward.dot(up).abs() < 0.2, "skeleton map forward/up must be unit and roughly orthogonal");
        Ok(Resolved {
            forward,
            up,
            root: self.root.as_deref().map(one).transpose()?,
            pelvis: one(&self.pelvis)?,
            spine: many(&self.spine)?,
            neck: many(&self.neck)?,
            head: self.head.as_deref().map(one).transpose()?,
            jaw: self.jaw.as_deref().map(one).transpose()?,
            wings: [limb(&self.wing_l)?, limb(&self.wing_r)?],
            arms: [limb(&self.arm_l)?, limb(&self.arm_r)?],
            legs: [many(&self.leg_l)?, many(&self.leg_r)?],
            tail: many(&self.tail)?,
        })
    }
}

/// Joint graph of a rig: skin joints (all nodes when unskinned) with joint-only parents.
struct Graph {
    joints: Vec<usize>,
    parent: BTreeMap<usize, usize>,
    children: BTreeMap<usize, Vec<usize>>,
    pos: Vec<Vec3>,
}
impl Graph {
    fn new(rig: &Rig) -> Self {
        let mut joints: Vec<usize> = rig.bindings.iter().map(|(n, _)| *n).collect();
        if !rig.skinned || joints.is_empty() {
            joints = (0..rig.nodes.len()).collect();
        }
        joints.sort_unstable();
        joints.dedup();
        let is_joint = |n: usize| joints.binary_search(&n).is_ok();
        let mut parent = BTreeMap::new();
        let mut children: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for &j in &joints {
            let mut at = rig.nodes[j].parent;
            while let Some(p) = at {
                if is_joint(p) {
                    parent.insert(j, p);
                    children.entry(p).or_default().push(j);
                    break;
                }
                at = rig.nodes[p].parent;
            }
        }
        let world = rig.world(&rig.rest_pose());
        let pos = world.iter().map(|m| m.w_axis.truncate()).collect();
        Self { joints, parent, children, pos }
    }
    fn kids(&self, j: usize) -> &[usize] {
        self.children.get(&j).map_or(&[], Vec::as_slice)
    }
    fn subtree(&self, j: usize) -> Vec<usize> {
        let mut out = vec![j];
        let mut i = 0;
        while i < out.len() {
            out.extend_from_slice(self.kids(out[i]));
            i += 1;
        }
        out
    }
    fn is_chain(&self, j: usize) -> bool {
        let mut at = j;
        loop {
            match self.kids(at) {
                [] => return true,
                [c] => at = *c,
                _ => return false,
            }
        }
    }
    fn chain(&self, j: usize) -> Vec<usize> {
        let mut out = vec![j];
        while let [c] = self.kids(*out.last().unwrap()) {
            out.push(*c);
        }
        out
    }
    /// Path from `j` down to its farthest (by distance from `j`) leaf.
    fn longest(&self, j: usize) -> Vec<usize> {
        let leaf = self
            .subtree(j)
            .into_iter()
            .filter(|n| self.kids(*n).is_empty())
            .max_by(|a, b| self.pos[*a].distance(self.pos[j]).total_cmp(&self.pos[*b].distance(self.pos[j])))
            .unwrap_or(j);
        self.path(j, leaf)
    }
    /// Ancestor path `from` -> `to` (inclusive); `to` must be in `from`'s subtree.
    fn path(&self, from: usize, to: usize) -> Vec<usize> {
        let mut out = vec![to];
        let mut at = to;
        while at != from {
            match self.parent.get(&at) {
                Some(p) => {
                    at = *p;
                    out.push(at);
                }
                None => break,
            }
        }
        out.reverse();
        out
    }
}

/// Propose a skeleton map for `rig` (see the module docs). `asset` is recorded in the map.
pub fn auto_map(rig: &Rig, asset: &str) -> Result<SkeletonMap> {
    let g = Graph::new(rig);
    ensure!(g.joints.len() >= 4, "too few joints to map");
    let roots: Vec<usize> = g.joints.iter().copied().filter(|j| !g.parent.contains_key(j)).collect();
    let root = *roots.iter().max_by_key(|r| g.subtree(**r).len()).context("rig has no root joint")?;
    let mut pelvis = root;
    for min in [3, 2] {
        let mut at = root;
        loop {
            if g.kids(at).len() >= min {
                pelvis = at;
                break;
            }
            match g.kids(at) {
                [c] => at = *c,
                _ => break,
            }
        }
        if g.kids(pelvis).len() >= min {
            break;
        }
    }
    ensure!(g.kids(pelvis).len() >= 2, "no branching joint below the root");
    let branches = g.kids(pelvis).to_vec();
    let upper = *branches.iter().max_by_key(|b| g.subtree(**b).len()).unwrap();
    let upper_set = g.subtree(upper);

    // Hands: two or more children, each starting a plain chain.
    let hands: Vec<usize> = upper_set
        .iter()
        .copied()
        .filter(|&j| g.kids(j).len() >= 2 && g.kids(j).iter().all(|c| g.is_chain(*c)))
        .collect();
    let in_hand = |n: usize| hands.iter().any(|h| *h != n && g.subtree(*h).contains(&n));
    let head_tip = upper_set
        .iter()
        .copied()
        .filter(|n| g.kids(*n).is_empty() && !in_hand(*n))
        .max_by(|a, b| g.pos[*a].distance(g.pos[pelvis]).total_cmp(&g.pos[*b].distance(g.pos[pelvis])))
        .context("no head chain in the upper body")?;
    let spine_path = g.path(pelvis, head_tip);
    // Hands that sit on the head path are not hands (a branching neck); drop them.
    let hands: Vec<usize> = hands.into_iter().filter(|h| !spine_path.contains(h)).collect();
    let attach = |h: usize| -> usize {
        let mut at = h;
        while let Some(p) = g.parent.get(&at) {
            if spine_path.contains(p) {
                return *p;
            }
            at = *p;
        }
        pelvis
    };
    let chest_idx = hands.iter().map(|h| spine_path.iter().position(|n| *n == attach(*h)).unwrap_or(0)).max().unwrap_or(1.min(spine_path.len() - 1));
    let spine: Vec<usize> = spine_path[..=chest_idx].to_vec();
    let after: Vec<usize> = spine_path[chest_idx + 1..].to_vec();
    let (neck, head) = match after.len() {
        0 => (vec![], None),
        1 | 2 => (after[..after.len() - 1].to_vec(), Some(after[after.len() - 1])),
        n => (after[..n - 2].to_vec(), Some(after[n - 2])),
    };
    let jaw = head.and_then(|h| g.kids(h).iter().copied().find(|c| !spine_path.contains(c)));

    let up = Vec3::Y;
    let flat = |v: Vec3| v - up * v.dot(up);
    let to_head = g.pos[head_tip] - g.pos[pelvis];
    let upright = to_head.dot(up) > flat(to_head).length();

    // Non-upper pelvis branches: tail or legs.
    let mut rest: Vec<usize> = branches.iter().copied().filter(|b| *b != upper).collect();
    let mut forward = flat(to_head).normalize_or_zero();
    let mut tail = Vec::new();
    if !upright {
        let tail_branch = rest
            .iter()
            .copied()
            .filter(|b| {
                let c = g.longest(*b);
                let d = flat(g.pos[*c.last().unwrap()] - g.pos[pelvis]);
                c.len() >= 4 && d.dot(forward) < -0.3 * d.length()
            })
            .max_by_key(|b| g.longest(*b).len());
        if let Some(t) = tail_branch {
            tail = g.longest(t);
            rest.retain(|b| *b != t);
        }
    }
    let legs: Vec<Vec<usize>> = rest.iter().map(|b| g.longest(*b)).collect();
    if upright || forward.length_squared() < 0.5 {
        // Biped: facing from the feet (last two joints of each leg path, foot -> toe).
        let mut f = Vec3::ZERO;
        for l in &legs {
            if l.len() >= 2 {
                f += flat(g.pos[l[l.len() - 1]] - g.pos[l[l.len() - 2]]);
            }
        }
        forward = f.normalize_or_zero();
        if forward.length_squared() < 0.5 {
            forward = Vec3::Z;
        }
    }
    let left = up.cross(forward).normalize();
    let side = |j: usize| (g.pos[j] - g.pos[pelvis]).dot(left);
    let name = |j: usize| rig.nodes[j].name.clone();
    let names = |v: &[usize]| v.iter().map(|j| name(*j)).collect::<Vec<_>>();

    let mut notes = Vec::new();
    let mut limbs: [Option<Limb>; 2] = [None, None];
    for &h in &hands {
        let start = attach(h);
        let arm: Vec<usize> = g.path(start, h).into_iter().skip(1).collect();
        let fingers = g.kids(h).iter().map(|c| names(&g.chain(*c))).collect();
        let s = if side(h) >= 0. { 0 } else { 1 };
        let limb = Limb { arm: names(&arm), fingers };
        if limbs[s].is_some() {
            notes.push(format!("extra hand at `{}` left unassigned", name(h)));
            continue;
        }
        limbs[s] = Some(limb);
    }
    let mut leg_lr: [Vec<String>; 2] = [vec![], vec![]];
    let mut unassigned = Vec::new();
    for l in &legs {
        let s = if side(*l.last().unwrap()) >= 0. { 0 } else { 1 };
        if leg_lr[s].is_empty() {
            leg_lr[s] = names(l);
        } else {
            notes.push(format!("extra leg at `{}` left unassigned", name(l[0])));
            unassigned.extend(names(l));
        }
    }
    // Joints in no role (toe branches, connectors) are listed for review.
    let mut used: Vec<String> = Vec::new();
    used.extend(names(&spine));
    used.extend(names(&neck));
    used.extend(head.map(name));
    used.extend(jaw.map(name));
    used.extend(names(&tail));
    for l in limbs.iter().flatten() {
        used.extend(l.arm.iter().cloned());
        used.extend(l.fingers.iter().flatten().cloned());
    }
    used.extend(leg_lr.iter().flatten().cloned());
    for &j in &g.joints {
        let n = name(j);
        if j != root && !used.contains(&n) && !unassigned.contains(&n) {
            unassigned.push(n);
        }
    }
    let kind = if upright {
        "humanoid"
    } else if limbs.iter().any(Option::is_some) {
        "winged"
    } else {
        "quadruped"
    };
    if limbs[0].is_some() != limbs[1].is_some() {
        notes.push("only one side has a hand/wing".into());
    }
    let [l, r] = limbs;
    let (wing_l, wing_r, arm_l, arm_r) = if kind == "winged" { (l, r, None, None) } else { (None, None, l, r) };
    let [leg_l, leg_r] = leg_lr;
    Ok(SkeletonMap {
        schema: SCHEMA.into(),
        asset: asset.into(),
        kind: kind.into(),
        forward: forward.to_array(),
        up: up.to_array(),
        root: Some(name(root)),
        pelvis: name(pelvis),
        spine: names(&spine),
        neck: names(&neck),
        head: head.map(name),
        jaw: jaw.map(name),
        wing_l,
        wing_r,
        arm_l,
        arm_r,
        leg_l,
        leg_r,
        tail: names(&tail),
        unassigned,
        proposed_by: "auto-mapper (agf_core::skeleton::auto_map, topology + rest positions)".into(),
        reviewed: false,
        notes,
    })
}

#[cfg(test)]
mod tests;
