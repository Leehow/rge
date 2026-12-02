//! Asset role vocabulary and requirements as data (`assets/roles/asset-roles.json`, schema
//! `rge-asset-roles/0.1`; ADR-023, docs/12 §8).
//!
//! A role id is `<kind>:<name>` (`tree:pine`, `prop:barrel`, `ground:flower`). The kind fixes
//! what an asset filling the role must satisfy: accepted formats, up axis and units, plausible
//! height, triangle budget per LOD, texture size, required maps, alpha needs, byte budget and how
//! the importer processes it. The engine names no third-party sources: agents find assets,
//! declare the licence and source, and `agf assets import` validates against these requirements.
//! The licence hook is the project policy (`allow_licenses`, [`crate::asset_resolve::Policy`]).
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::LazyLock};

pub const ROLES_SCHEMA: &str = "rge-asset-roles/0.1";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KindRequirements {
    pub description: String,
    pub formats: Vec<String>,
    #[serde(default)]
    pub up_axis: Option<String>,
    #[serde(default)]
    pub units: Option<String>,
    /// Plausible height range in metres after import (scale check).
    #[serde(default)]
    pub height_m: Option<[f32; 2]>,
    /// Triangle budget per stored LOD, nearest first.
    #[serde(default)]
    pub lod_triangles: Vec<u64>,
    #[serde(default)]
    pub impostor: bool,
    pub texture_max_px: u32,
    pub required_maps: Vec<String>,
    #[serde(default)]
    pub recommended_maps: Vec<String>,
    /// `none`, `optional`, `foliage` (cut-out parts need an opacity source), `required`.
    pub alpha: String,
    #[serde(default)]
    pub rig: Option<String>,
    pub max_bytes_mb: f64,
    /// `vegetation`, `model`, or `unsupported` (this importer version cannot process the kind).
    pub processing: String,
    pub fallback: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleTable {
    pub schema: String,
    #[serde(default)]
    pub note: String,
    pub kinds: BTreeMap<String, KindRequirements>,
}

static TABLE: LazyLock<RoleTable> = LazyLock::new(|| {
    let t: RoleTable = serde_json::from_str(include_str!("../../../assets/roles/asset-roles.json")).expect("bundled asset roles");
    assert_eq!(t.schema, ROLES_SCHEMA);
    t
});

pub fn table() -> &'static RoleTable {
    &TABLE
}

/// Split and check a role id: `(kind, name)`.
pub fn parse_role(role: &str) -> Result<(&str, &str)> {
    let (kind, name) = role.split_once(':').with_context(|| format!("role `{role}` must be `<kind>:<name>`"))?;
    ensure!(!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'), "role `{role}`: name must be [A-Za-z0-9_-]+");
    if !TABLE.kinds.contains_key(kind) {
        bail!("role `{role}`: unknown kind `{kind}` (known: {})", TABLE.kinds.keys().cloned().collect::<Vec<_>>().join(", "));
    }
    Ok((kind, name))
}

pub fn requirements(role: &str) -> Result<&'static KindRequirements> {
    let (kind, _) = parse_role(role)?;
    Ok(&TABLE.kinds[kind])
}

/// One line saying what an asset for `role` must satisfy.
pub fn needs(role: &str, allowed_licenses: &[String]) -> String {
    let Ok(r) = requirements(role) else { return format!("`{role}` is not a known role kind") };
    let mut parts = vec![format!("{} with {}", r.formats.join("/"), r.required_maps.join("+"))];
    match r.alpha.as_str() {
        "foliage" => parts.push("alpha for cut-out foliage".into()),
        "required" => parts.push("alpha".into()),
        _ => {}
    }
    if let Some([lo, hi]) = r.height_m {
        parts.push(format!("height {lo}–{hi} m, +Y up, metres"));
    }
    if let Some(t) = r.lod_triangles.first() {
        parts.push(format!("≤{t} tris LOD0"));
    }
    parts.push(format!("≤{} MB processed", r.max_bytes_mb));
    let lic = if allowed_licenses.is_empty() {
        "licence declared by the importer and allowed by project policy".to_owned()
    } else {
        format!("licence in project allow-list [{}]", allowed_licenses.join(", "))
    };
    parts.push(lic);
    parts.join(", ")
}

/// The unfilled-role diagnostic: what is missing, what it must satisfy, and the fallback used.
/// Names no sources (ADR-023).
pub fn missing_message(role: &str, allowed_licenses: &[String], fallback: Option<&str>) -> String {
    let used = match fallback {
        Some(f) => format!("using {f}"),
        None => "nothing builds; role left empty".to_owned(),
    };
    format!(
        "missing: {role}; needs {}; find a ready-made asset (check its licence) and `agf assets import` it, or generate one; {used}",
        needs(role, allowed_licenses)
    )
}

/// What an importer measured about an input, checked by [`validate`].
#[derive(Debug, Clone, Default, Serialize)]
pub struct ImportFacts {
    pub format: String,
    pub height_m: f32,
    /// Triangles per produced LOD, nearest first.
    pub lod_triangles: Vec<u64>,
    pub max_texture_px: u32,
    /// Maps present on the asset (`base_color`, `normal`, `orm`, `opacity`).
    pub maps: Vec<String>,
    /// Cut-out (alpha-tested) parts exist and every one has an opacity source.
    pub cutout_parts: usize,
    pub cutout_with_alpha: usize,
    pub rigged: bool,
    pub bytes: u64,
    pub has_impostor: bool,
}

/// Check `facts` against the requirements of `role`; returns the violations (empty = ok).
pub fn validate(role: &str, f: &ImportFacts) -> Result<Vec<String>> {
    let r = requirements(role)?;
    let mut v = Vec::new();
    if !r.formats.iter().any(|x| x == &f.format) {
        v.push(format!("format `{}` not accepted (accepted: {})", f.format, r.formats.join(", ")));
    }
    if let Some([lo, hi]) = r.height_m
        && !(lo..=hi).contains(&f.height_m)
    {
        v.push(format!("height {:.2} m outside {lo}–{hi} m (wrong units or up axis?)", f.height_m));
    }
    for (i, (have, max)) in f.lod_triangles.iter().zip(&r.lod_triangles).enumerate() {
        if have > max {
            v.push(format!("LOD{i} has {have} triangles, budget {max}"));
        }
    }
    if f.lod_triangles.windows(2).any(|w| w[1] >= w[0]) {
        v.push(format!("LOD triangle counts must decrease: {:?}", f.lod_triangles));
    }
    if f.max_texture_px > r.texture_max_px {
        v.push(format!("texture {} px exceeds {} px", f.max_texture_px, r.texture_max_px));
    }
    for m in &r.required_maps {
        if !f.maps.contains(m) {
            v.push(format!("required map `{m}` missing"));
        }
    }
    match r.alpha.as_str() {
        "foliage" if f.cutout_with_alpha < f.cutout_parts => {
            v.push(format!("{} of {} cut-out parts have no opacity source", f.cutout_parts - f.cutout_with_alpha, f.cutout_parts))
        }
        "required" if !f.maps.iter().any(|m| m == "opacity") => v.push("alpha required".into()),
        _ => {}
    }
    if r.rig.as_deref() == Some("required") && !f.rigged {
        v.push("rig required".into());
    }
    if r.impostor && !f.has_impostor {
        v.push("impostor atlas required".into());
    }
    let mb = f.bytes as f64 / 1e6;
    if mb > r.max_bytes_mb {
        v.push(format!("{mb:.1} MB processed exceeds {} MB", r.max_bytes_mb));
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_the_engine_consumes_has_requirements() {
        for k in ["tree", "ground", "rock", "prop", "building", "surface", "decal", "foliage_atlas", "character"] {
            let r = &table().kinds[k];
            assert!(!r.formats.is_empty() && !r.required_maps.is_empty() && r.max_bytes_mb > 0.0, "{k}");
            assert!(r.lod_triangles.windows(2).all(|w| w[1] < w[0]), "{k}");
            assert!(["vegetation", "model", "unsupported"].contains(&r.processing.as_str()), "{k}");
        }
        assert!(parse_role("tree:oak").is_ok());
        assert!(parse_role("oak").is_err());
        assert!(parse_role("vehicle:cart").is_err());
        assert!(parse_role("tree:").is_err());
    }

    #[test]
    fn validation_reports_each_violation() {
        let ok = ImportFacts {
            format: "gltf".into(),
            height_m: 12.0,
            lod_triangles: vec![50_000, 12_000, 3_000],
            max_texture_px: 1024,
            maps: vec!["base_color".into(), "normal".into()],
            cutout_parts: 2,
            cutout_with_alpha: 2,
            rigged: false,
            bytes: 9_000_000,
            has_impostor: true,
        };
        assert!(validate("tree:pine", &ok).unwrap().is_empty());
        let mut bad = ok.clone();
        bad.height_m = 1200.0;
        bad.lod_triangles = vec![90_000, 95_000];
        bad.cutout_with_alpha = 1;
        bad.has_impostor = false;
        bad.bytes = 40_000_000;
        let v = validate("tree:pine", &bad).unwrap().join("; ");
        for s in ["height", "LOD0 has 90000", "must decrease", "no opacity source", "impostor", "exceeds 15 MB"] {
            assert!(v.contains(s), "{s}: {v}");
        }
    }

    #[test]
    fn missing_message_says_what_is_needed_and_the_fallback_without_naming_sources() {
        let m = missing_message("tree:broadleaf", &["CC0-1.0".into()], Some("procedural `oak`"));
        assert!(m.starts_with("missing: tree:broadleaf; needs gltf/glb with base_color"), "{m}");
        for s in ["alpha for cut-out foliage", "≤60000 tris LOD0", "[CC0-1.0]", "using procedural `oak`"] {
            assert!(m.contains(s), "{s}: {m}");
        }
        assert!(!m.contains("http") && !m.to_lowercase().contains("poly haven"));
    }
}
