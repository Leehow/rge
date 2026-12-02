//! Hero pieces placed by the plan: a model from another library (a generated keep, gatehouse,
//! hall, tower) standing in for a whole plan element. The plan decides where the element goes
//! and how big it is; the kit map (`rge-arch-kitmap/0.1` `elements`) names the model, its native
//! size and how to fit it. The kit still supplies the element's footings and everything between
//! the heroes (curtains, stairs, walks).
//!
//! Fit: `height` scales the model to the element's plan height (buildings: eave plus roof;
//! towers: foot to roof apex; gates: walk height plus rise), `footprint` to the smaller of its
//! plan width and depth. [`lint`] (`heroes_fit`) fails when the other dimension misses the plan
//! by more than the tolerance, naming the size the plan (or a new hero) would need: that is the
//! request to whoever makes the hero.
use crate::arch_kit::{self as ak, KitMap};
use crate::arch_lint::LintReport;
use crate::arch_plan::{ArchPlan, RoofKind};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Overflow of the fitted model past the plan footprint (each axis), and the accepted height
/// ratio range.
pub const FOOTPRINT_OVER: f64 = 1.15;
pub const HEIGHT_RATIO: (f64, f64) = (0.8, 1.2);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeroFit {
    #[default]
    Height,
    Footprint,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeroMap {
    pub model: String,
    /// Native model size `[x, y, z]` (m), from the model library entry.
    pub model_size_m: [f64; 3],
    #[serde(default)]
    pub fit: HeroFit,
    /// Model yaw relative to the element frame (element local +X: building long axis, gate along
    /// the wall, tower along the wall tangent; local +Z: building front, gate inward, tower
    /// inward).
    #[serde(default)]
    pub yaw_offset_deg: f64,
    /// Shift of the model centre in the element frame `[x, z]` (m).
    #[serde(default)]
    pub offset_m: [f64; 2],
    #[serde(default)]
    pub note: String,
}

/// An element's plan frame and extent: centre `[x, z]`, bottom y, yaw (kit convention), and
/// `[width along local X, height, depth along local Z]`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Extent {
    pub center: [f64; 2],
    pub base_y: f64,
    pub yaw: f64,
    pub size: [f64; 3],
}

/// Plan extents of every building, tower and gate.
pub fn extents(p: &ArchPlan) -> Result<BTreeMap<String, Extent>> {
    let mut out = BTreeMap::new();
    for (b, l) in p.buildings.iter().zip(ak::building_layout(p)?) {
        let h = l.params["height_m"].as_f64().unwrap_or(b.height_m) + b.roof.height_m;
        out.insert(b.id.clone(), Extent { center: l.center, base_y: l.base_y, yaw: l.yaw, size: [b.footprint_m[0], h, b.footprint_m[1]] });
    }
    for (t, l) in p.towers.iter().zip(ak::tower_layout(p)?) {
        let roof = if t.roof.kind == RoofKind::Crenellated { 0.0 } else { t.roof.height_m };
        let h = l.base_h as f64 + l.segments.iter().sum::<f64>() + l.top_h as f64 + roof;
        let d = 2.0 * t.radius_m;
        out.insert(t.id.clone(), Extent { center: l.center, base_y: l.base_y, yaw: (-l.out[0]).atan2(-l.out[1]), size: [d, h, d] });
    }
    for (g, l) in p.gates.iter().zip(ak::gate_layout(p)?) {
        let b = ak::gate_block(p, g);
        out.insert(g.id.clone(), Extent { center: l.origin, base_y: l.base_y, yaw: l.yaw, size: [b[1], l.height + g.rise_m, b[0]] });
    }
    Ok(out)
}

/// A fitted hero: uniform scale and its size in the element frame.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Fitted {
    pub element: String,
    pub model: String,
    pub scale: f64,
    /// Fitted model size in the element frame `[x, y, z]` and the plan's.
    pub size: [f64; 3],
    pub plan: [f64; 3],
    pub extent: Extent,
}

fn quarter_turned(yaw_offset_deg: f64) -> bool {
    let q = (yaw_offset_deg / 90.0).round() as i64;
    q.rem_euclid(2) == 1
}

pub fn fit(p: &ArchPlan, map: &KitMap) -> Result<Vec<Fitted>> {
    let ext = extents(p)?;
    let mut out = Vec::new();
    for (id, h) in &map.elements {
        let Some(e) = ext.get(id) else { anyhow::bail!("kit map hero `{id}`: no building, tower or gate with that id in the plan") };
        let [mx, my, mz] = h.model_size_m;
        let (mx, mz) = if quarter_turned(h.yaw_offset_deg) { (mz, mx) } else { (mx, mz) };
        let s = match h.fit {
            HeroFit::Height => e.size[1] / my.max(1e-6),
            HeroFit::Footprint => (e.size[0] / mx.max(1e-6)).min(e.size[2] / mz.max(1e-6)),
        };
        out.push(Fitted { element: id.clone(), model: h.model.clone(), scale: s, size: [mx * s, my * s, mz * s], plan: e.size, extent: e.clone() });
    }
    Ok(out)
}

/// `heroes_fit`: every mapped hero matches its element within the tolerances.
pub fn lint(p: &ArchPlan, map: Option<&KitMap>, r: &mut LintReport) -> Result<()> {
    let Some(map) = map.filter(|m| !m.elements.is_empty()) else {
        r.not_run("heroes_fit", "no hero elements in the kit map");
        return Ok(());
    };
    let mut bad = Vec::new();
    let fitted = fit(p, map)?;
    for f in &fitted {
        let over = (f.size[0] / f.plan[0]).max(f.size[2] / f.plan[2]);
        let hr = f.size[1] / f.plan[1];
        if over > FOOTPRINT_OVER || !(HEIGHT_RATIO.0..=HEIGHT_RATIO.1).contains(&hr) {
            bad.push(format!(
                "hero `{}` ({}) at scale {:.2} is {:.1} x {:.1} x {:.1} m (w x h x d) for a plan element of {:.1} x {:.1} x {:.1} m: footprint x{over:.2}, height x{hr:.2}",
                f.element, f.model, f.scale, f.size[0], f.size[1], f.size[2], f.plan[0], f.plan[1], f.plan[2]
            ));
        }
    }
    r.push("heroes_fit", bad, format!("{} hero(es) within x{FOOTPRINT_OVER} footprint and {:?} height", fitted.len(), HEIGHT_RATIO));
    Ok(())
}

/// World props for the heroes (the element's kit pieces other than footings are left out by
/// [`ak::props_mapped`]). A box hull of the fitted size, in the prop frame.
pub fn props(p: &ArchPlan, map: Option<&KitMap>) -> Result<Vec<Value>> {
    let Some(map) = map else { return Ok(Vec::new()) };
    let fitted = fit(p, map)?;
    Ok(fitted
        .iter()
        .map(|f| {
            let h = &map.elements[&f.element];
            let (s, c) = f.extent.yaw.sin_cos();
            // Element local (x, z) -> world: +X = (cos, -sin), +Z = (sin, cos).
            let [ox, oz] = h.offset_m;
            let at = [f.extent.center[0] + ox * c + oz * s, f.extent.center[1] - ox * s + oz * c];
            let [mx, my, mz] = h.model_size_m.map(|v| v * f.scale);
            json!({
                "id": format!("{}.{}.hero", p.id, f.element),
                "model": f.model,
                "at_m": [r3(at[0]), r3(at[1])],
                "y_m": r3(f.extent.base_y),
                "yaw_deg": r3(f.extent.yaw.to_degrees() + h.yaw_offset_deg),
                "scale": (f.scale * 10000.0).round() / 10000.0,
                "hulls": [{"box": {"min": [r3(-mx / 2.0), 0.0, r3(-mz / 2.0)], "max": [r3(mx / 2.0), r3(my), r3(mz / 2.0)]}}],
            })
        })
        .collect())
}

fn r3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> ArchPlan {
        let mut p = crate::arch_plan::from_bytes(include_bytes!("../../../examples/arch/rivervale-castle.arch.json")).unwrap();
        crate::arch_plan::resolve(&mut p, &|_x, _z| 20.0, "flat");
        p
    }

    #[test]
    fn a_hero_fits_by_height_and_the_lint_names_the_size_it_needs() {
        let p = plan();
        let e = extents(&p).unwrap();
        let keep = &e["keep"];
        let ok = HeroMap {
            model: "m".into(),
            model_size_m: [keep.size[0] * 2.0, keep.size[1] * 2.0, keep.size[2] * 2.0],
            fit: HeroFit::Height,
            yaw_offset_deg: 0.0,
            offset_m: [0.0, 0.0],
            note: String::new(),
        };
        let mut map = KitMap { schema: "rge-arch-kitmap/0.1".into(), pieces: BTreeMap::new(), elements: BTreeMap::from([("keep".to_string(), ok.clone())]) };
        let f = fit(&p, &map).unwrap();
        assert!((f[0].scale - 0.5).abs() < 1e-9);
        let mut r = LintReport::new(&p.id);
        lint(&p, Some(&map), &mut r).unwrap();
        assert!(r.pass, "{:?}", r.checks);
        // A model twice as wide for its height overflows the footprint; a quarter turn swaps it.
        let wide = HeroMap { model_size_m: [keep.size[2] * 2.0, keep.size[1], keep.size[0]], ..ok };
        map.elements.insert("keep".into(), wide.clone());
        let mut r = LintReport::new(&p.id);
        lint(&p, Some(&map), &mut r).unwrap();
        assert!(!r.pass);
        map.elements.insert("keep".into(), HeroMap { yaw_offset_deg: 90.0, model_size_m: [keep.size[2], keep.size[1], keep.size[0]], ..wide });
        let mut r = LintReport::new(&p.id);
        lint(&p, Some(&map), &mut r).unwrap();
        assert!(r.pass, "{:?}", r.checks);
        let props = props(&p, Some(&map)).unwrap();
        assert_eq!(props.len(), 1);
        assert_eq!(props[0]["y_m"].as_f64().unwrap(), keep.base_y);
    }
}
