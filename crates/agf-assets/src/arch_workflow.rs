//! Pure orchestration for architecture plan commands. Files, argument parsing and the
//! construction of a terrain sampler belong to the caller.
use crate::{
    arch_hero,
    arch_kit::{self, ArchKit, KitMap},
    arch_lint, arch_nav,
    arch_plan::{self, ArchPlan},
    arch_silhouette, arch_site,
    world::WorldDesc,
};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

pub fn resolved_summary(plan: &ArchPlan, output: &str) -> Value {
    json!({
        "kind": "arch_resolve", "plan": plan.id, "out": output,
        "walls": plan.walls.iter().map(|w| json!({"id": w.id, "walk_m": w.walk_m, "edge_ground_min_m": w.edge_ground_min_m})).collect::<Vec<_>>(),
        "towers": plan.towers.iter().map(|t| json!({"id": t.id, "ground_m": t.ground_m, "at_m": arch_plan::tower_at(plan, t)})).collect::<Vec<_>>(),
        "anchors": plan.anchors,
    })
}

pub fn ensure_resolved(
    plan: &mut ArchPlan,
    terrain: Option<(&dyn Fn(f64, f64) -> f64, &str)>,
    missing_ground: &str,
) -> Result<()> {
    if plan.resolved.is_none() {
        let (ground, world) = terrain.context(missing_ground.to_owned())?;
        arch_plan::resolve(plan, ground, world);
    }
    Ok(())
}

pub fn assembled_props(plan: &ArchPlan, kit: &ArchKit, map: Option<&KitMap>) -> Result<Vec<Value>> {
    let placements = arch_kit::assemble(plan)?;
    let mut props = arch_kit::props_mapped(kit, map, &placements)?;
    props.extend(arch_hero::props(plan, map)?);
    Ok(props)
}

pub struct LintInputs<'a> {
    pub world_desc: Option<&'a WorldDesc>,
    pub world_name: Option<&'a str>,
    pub ground: Option<&'a dyn Fn(f64, f64) -> f64>,
    pub kit: Option<&'a ArchKit>,
    pub map: Option<&'a KitMap>,
    pub massing_mode: Option<bool>,
    pub cameras: Option<&'a [String]>,
}

pub fn lint(plan: &mut ArchPlan, inputs: LintInputs<'_>) -> Result<Value> {
    let LintInputs {
        world_desc,
        world_name,
        ground,
        kit,
        map,
        massing_mode,
        cameras,
    } = inputs;
    if plan.resolved.is_none()
        && let Some(ground) = ground
    {
        arch_plan::resolve(plan, ground, world_name.unwrap_or("<unnamed>"));
    }
    let plan: &ArchPlan = plan;
    let mut report = arch_lint::lint_plan(plan, &arch_kit::TOWER_RADIUS_TIERS_M);
    if plan
        .walls
        .iter()
        .all(|w| w.walk_m.is_some() && w.edge_ground_min_m.is_some())
    {
        arch_nav::lint_reachability(plan, &mut report)?;
    } else {
        report.not_run("reachable_from_road", "ground unresolved (give --world)");
    }
    let massing_from_world = world_desc
        .and_then(|d| d.render.as_ref())
        .and_then(|r| r.massing.as_ref())
        .is_some_and(|m| m.enabled);
    let massing = massing_mode.unwrap_or(massing_from_world);
    match kit {
        Some(kit) => {
            let placements = arch_kit::assemble(plan)?;
            arch_kit::lint_kit_with(plan, kit, &placements, ground, massing, &mut report)?;
        }
        None => {
            for rule in ["kit_covers_plan", "seams", "grounded"] {
                report.not_run(rule, "no kit given (--kit)");
            }
            if massing {
                report.not_run(
                    "texel_density_uniform",
                    "massing mode: material and texel lints skipped",
                );
            } else {
                report.not_run("texel_density_uniform", "no kit given (--kit)");
            }
        }
    }
    arch_hero::lint(plan, map, &mut report)?;
    match (ground, world_desc) {
        (Some(g), Some(desc)) => {
            let mut cliff_regions = Vec::new();
            for c in &desc.compounds {
                if let Some(cd) = &c.cliff_dressing
                    && let Some(sl) = &cd.slope
                    && let Some(reg) = sl.region_m
                {
                    cliff_regions.push(reg);
                }
            }
            for sc in &desc.scatter {
                if sc
                    .tags
                    .iter()
                    .any(|t| t.contains("rock") || t.contains("cliff"))
                    && let Some(reg) = sc.region_m
                {
                    cliff_regions.push(reg);
                }
            }
            let mut rock_points = Vec::new();
            for pr in &desc.props {
                if pr.model.as_deref().is_some_and(|model| {
                    model.contains("rock") || model.contains("cliff") || model.contains("crag")
                }) {
                    rock_points.push([pr.at_m[0], pr.at_m[1], 4.5 * pr.scale.max(0.5)]);
                }
            }
            let site_inputs = arch_site::SiteLintInputs {
                ground: g,
                relief: &desc.relief,
                cliff_regions,
                rock_points,
            };
            arch_site::lint_site(plan, Some(&site_inputs), &mut report);
        }
        _ => {
            arch_site::lint_site(plan, None, &mut report);
        }
    }
    let sil_rules = plan.rules.silhouette.clone();
    let cam_names: Vec<String> = if let Some(names) = cameras {
        names.to_vec()
    } else if let Some(sr) = &sil_rules {
        sr.cameras.clone()
    } else {
        Vec::new()
    };
    let mut silhouette_out = None;
    if !cam_names.is_empty() || sil_rules.is_some() {
        let rules = sil_rules.unwrap_or_default();
        let mut showcase_cams = Vec::new();
        if let Some(desc) = world_desc {
            for name in &cam_names {
                let Some(c) = desc.cameras.iter().find(|c| &c.name == name) else {
                    bail!(
                        "silhouette camera `{name}` not found in world {}",
                        world_name.unwrap_or("<unnamed>")
                    );
                };
                let ex = c.eye[0].context("camera eye[0]")?;
                let ez = c.eye[2].context("camera eye[2]")?;
                let ey = match c.eye[1] {
                    Some(y) => y,
                    None => ground.map_or(0.0, |g| g(ex, ez)) + c.eye_height_m.unwrap_or(1.7),
                };
                showcase_cams.push(arch_silhouette::ShowcaseCamera {
                    name: c.name.clone(),
                    eye: [ex, ey, ez],
                    target: c.target,
                    fov_y_rad: c.fov_y_rad(),
                    aspect: 16.0 / 9.0,
                });
            }
        }
        let srep = arch_silhouette::lint_silhouette(plan, &showcase_cams, &rules, &mut report);
        silhouette_out = Some(serde_json::to_value(&srep)?);
    }
    let mut v = arch_kit::report_json(&report);
    v["mode"] = json!(if massing { "massing" } else { "textured" });
    if let Some(s) = silhouette_out {
        v["silhouette"] = s;
    }
    if !plan.anchors.is_empty() {
        v["anchors"] = serde_json::to_value(&plan.anchors)?;
    }
    if let Ok(n) = arch_kit::requests(plan) {
        v["pending"] = json!(n.pending);
    }
    Ok(v)
}
