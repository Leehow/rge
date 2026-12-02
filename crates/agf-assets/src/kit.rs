//! Modular building kit disk loading and JSON-Schema validation (`rge-kit/0.1`).
//!
//! Pure kit data types and semantic validation live in `agf-wb-kit::kit` and are
//! re-exported here so all `agf_assets::kit::` paths remain unchanged.
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
};

pub use agf_wb_kit::kit::{
    BracePattern, CardMode, ChimneyPlace, OpeningKind, Piece, RoofType, TowerRoof, WallKind,
    merge_patch, validate, validate_form,
};

#[deprecated(note = "moved to agf_wb_kit::kit::KIT_SCHEMA; removed at WBC s6 or showcase S03, whichever comes first")]
pub const KIT_SCHEMA: &str = agf_wb_kit::kit::KIT_SCHEMA;

#[deprecated(note = "moved to agf_wb_kit::kit::KIT_OVERRIDE_SCHEMA; removed at WBC s6 or showcase S03, whichever comes first")]
pub const KIT_OVERRIDE_SCHEMA: &str = agf_wb_kit::kit::KIT_OVERRIDE_SCHEMA;

#[deprecated(note = "moved to agf_wb_kit::kit::KitMaterial; removed at WBC s6 or showcase S03, whichever comes first")]
pub type KitMaterial = agf_wb_kit::kit::KitMaterial;

#[deprecated(note = "moved to agf_wb_kit::kit::BeamPiece; removed at WBC s6 or showcase S03, whichever comes first")]
pub type BeamPiece = agf_wb_kit::kit::BeamPiece;

#[deprecated(note = "moved to agf_wb_kit::kit::InfillPiece; removed at WBC s6 or showcase S03, whichever comes first")]
pub type InfillPiece = agf_wb_kit::kit::InfillPiece;

#[deprecated(note = "moved to agf_wb_kit::kit::CoursePiece; removed at WBC s6 or showcase S03, whichever comes first")]
pub type CoursePiece = agf_wb_kit::kit::CoursePiece;

#[deprecated(note = "moved to agf_wb_kit::kit::ThatchPiece; removed at WBC s6 or showcase S03, whichever comes first")]
pub type ThatchPiece = agf_wb_kit::kit::ThatchPiece;

#[deprecated(note = "moved to agf_wb_kit::kit::TilesPiece; removed at WBC s6 or showcase S03, whichever comes first")]
pub type TilesPiece = agf_wb_kit::kit::TilesPiece;

#[deprecated(note = "moved to agf_wb_kit::kit::LeafSpec; removed at WBC s6 or showcase S03, whichever comes first")]
pub type LeafSpec = agf_wb_kit::kit::LeafSpec;

#[deprecated(note = "moved to agf_wb_kit::kit::ShutterSpec; removed at WBC s6 or showcase S03, whichever comes first")]
pub type ShutterSpec = agf_wb_kit::kit::ShutterSpec;

#[deprecated(note = "moved to agf_wb_kit::kit::OpeningPiece; removed at WBC s6 or showcase S03, whichever comes first")]
pub type OpeningPiece = agf_wb_kit::kit::OpeningPiece;

#[deprecated(note = "moved to agf_wb_kit::kit::InteriorSpec; removed at WBC s6 or showcase S03, whichever comes first")]
pub type InteriorSpec = agf_wb_kit::kit::InteriorSpec;

#[deprecated(note = "moved to agf_wb_kit::kit::SpillLight; removed at WBC s6 or showcase S03, whichever comes first")]
pub type SpillLight = agf_wb_kit::kit::SpillLight;

#[deprecated(note = "moved to agf_wb_kit::kit::CardSpec; removed at WBC s6 or showcase S03, whichever comes first")]
pub type CardSpec = agf_wb_kit::kit::CardSpec;

#[deprecated(note = "moved to agf_wb_kit::kit::TrimStrip; removed at WBC s6 or showcase S03, whichever comes first")]
pub type TrimStrip = agf_wb_kit::kit::TrimStrip;

#[deprecated(note = "moved to agf_wb_kit::kit::TrimSheet; removed at WBC s6 or showcase S03, whichever comes first")]
pub type TrimSheet = agf_wb_kit::kit::TrimSheet;

#[deprecated(note = "moved to agf_wb_kit::kit::JettyPiece; removed at WBC s6 or showcase S03, whichever comes first")]
pub type JettyPiece = agf_wb_kit::kit::JettyPiece;

#[deprecated(note = "moved to agf_wb_kit::kit::ChimneyPiece; removed at WBC s6 or showcase S03, whichever comes first")]
pub type ChimneyPiece = agf_wb_kit::kit::ChimneyPiece;

#[deprecated(note = "moved to agf_wb_kit::kit::CrenellationPiece; removed at WBC s6 or showcase S03, whichever comes first")]
pub type CrenellationPiece = agf_wb_kit::kit::CrenellationPiece;

#[deprecated(note = "moved to agf_wb_kit::kit::ButtressPiece; removed at WBC s6 or showcase S03, whichever comes first")]
pub type ButtressPiece = agf_wb_kit::kit::ButtressPiece;

#[deprecated(note = "moved to agf_wb_kit::kit::EavePiece; removed at WBC s6 or showcase S03, whichever comes first")]
pub type EavePiece = agf_wb_kit::kit::EavePiece;

#[deprecated(note = "moved to agf_wb_kit::kit::BannerPiece; removed at WBC s6 or showcase S03, whichever comes first")]
pub type BannerPiece = agf_wb_kit::kit::BannerPiece;

#[deprecated(note = "moved to agf_wb_kit::kit::Assembly; removed at WBC s6 or showcase S03, whichever comes first")]
pub type Assembly = agf_wb_kit::kit::Assembly;

#[deprecated(note = "moved to agf_wb_kit::kit::Framing; removed at WBC s6 or showcase S03, whichever comes first")]
pub type Framing = agf_wb_kit::kit::Framing;

#[deprecated(note = "moved to agf_wb_kit::kit::TowerForm; removed at WBC s6 or showcase S03, whichever comes first")]
pub type TowerForm = agf_wb_kit::kit::TowerForm;

#[deprecated(note = "moved to agf_wb_kit::kit::BaileyForm; removed at WBC s6 or showcase S03, whichever comes first")]
pub type BaileyForm = agf_wb_kit::kit::BaileyForm;

#[deprecated(note = "moved to agf_wb_kit::kit::BuildingForm; removed at WBC s6 or showcase S03, whichever comes first")]
pub type BuildingForm = agf_wb_kit::kit::BuildingForm;

#[deprecated(note = "moved to agf_wb_kit::kit::KitLod; removed at WBC s6 or showcase S03, whichever comes first")]
pub type KitLod = agf_wb_kit::kit::KitLod;

#[deprecated(note = "moved to agf_wb_kit::kit::Kit; removed at WBC s6 or showcase S03, whichever comes first")]
pub type Kit = agf_wb_kit::kit::Kit;

static SCHEMA: LazyLock<jsonschema::Validator> = LazyLock::new(|| {
    let schema =
        serde_json::from_str(include_str!("../../../schemas/rge-kit-v0.1.schema.json")).unwrap();
    jsonschema::options()
        .build(&schema)
        .expect("bundled kit schema")
});

/// Parse and validate kit JSON (schema, then semantics).
pub fn parse_kit(bytes: &[u8]) -> Result<agf_wb_kit::kit::Kit> {
    let v: Value = serde_json::from_slice(bytes).context("kit is not valid JSON")?;
    let errors: Vec<String> = SCHEMA
        .iter_errors(&v)
        .take(5)
        .map(|e| format!("{} (at {})", e, e.instance_path()))
        .collect();
    if !errors.is_empty() {
        bail!("kit schema mismatch: {}", errors.join("; "));
    }
    let kit: agf_wb_kit::kit::Kit = serde_json::from_value(v).context("decode kit")?;
    agf_wb_kit::kit::validate(&kit)?;
    Ok(kit)
}

pub fn kits_dir() -> PathBuf {
    crate::tools_root().join("assets/kits")
}


/// Apply an override file (`{"schema": "rge-kit-override/0.1", "kits": {"<id>": <merge patch>}}`)
/// to kit `id`'s JSON. The kits in assets/ stay unchanged; the override is opted into with
/// `AGF_KIT_OVERRIDE=<file>` (e.g. to bind generated trim sheets and cut-outs from an overlay
/// library).
pub fn apply_override(kit_json: &[u8], id: &str, file: &Path) -> Result<Vec<u8>> {
    let over: Value = serde_json::from_slice(
        &std::fs::read(file).with_context(|| format!("read kit override {}", file.display()))?,
    )
    .with_context(|| format!("parse kit override {}", file.display()))?;
    let schema = agf_wb_kit::kit::KIT_OVERRIDE_SCHEMA;
    ensure!(
        over["schema"] == schema,
        "kit override {} must declare schema {schema}",
        file.display()
    );
    let Some(patch) = over["kits"].get(id) else {
        return Ok(kit_json.to_vec());
    };
    let mut v: Value = serde_json::from_slice(kit_json).context("kit is not valid JSON")?;
    agf_wb_kit::kit::merge_patch(&mut v, patch);
    Ok(serde_json::to_vec(&v)?)
}

/// Load `<dir>/<id>.kit.json`; the file's `id` must match.
pub fn load_kit_in(dir: &Path, id: &str) -> Result<agf_wb_kit::kit::Kit> {
    ensure!(
        !id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
        "kit id `{id}` must be [A-Za-z0-9_-]+"
    );
    let path = dir.join(format!("{id}.kit.json"));
    let mut bytes = std::fs::read(&path).with_context(|| format!("read kit {}", path.display()))?;
    if let Some(over) = std::env::var_os("AGF_KIT_OVERRIDE") {
        bytes = apply_override(&bytes, id, Path::new(&over))?;
    }
    let kit = parse_kit(&bytes).with_context(|| format!("kit {}", path.display()))?;
    ensure!(
        kit.id == id,
        "kit file {} declares id `{}`",
        path.display(),
        kit.id
    );
    Ok(kit)
}

pub fn load_kit(id: &str) -> Result<agf_wb_kit::kit::Kit> {
    load_kit_in(&kits_dir(), id)
}

/// Every kit shipped in `assets/kits` (sorted by id).
pub fn shipped_kit_ids() -> Result<Vec<String>> {
    let mut ids = Vec::new();
    for e in std::fs::read_dir(kits_dir())? {
        let name = e?.file_name().to_string_lossy().into_owned();
        if let Some(id) = name.strip_suffix(".kit.json") {
            ids.push(id.to_owned());
        }
    }
    ids.sort();
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_kits_parse_and_validate() -> Result<()> {
        let ids = shipped_kit_ids()?;
        for want in ["timber_village", "thatched_cottage", "castle", "monastery"] {
            assert!(ids.iter().any(|i| i == want), "missing kit {want}: {ids:?}");
        }
        for id in &ids {
            load_kit(id)?;
        }
        Ok(())
    }

    #[test]
    fn schema_and_semantic_errors_are_reported() -> Result<()> {
        let raw = std::fs::read(kits_dir().join("timber_village.kit.json"))?;
        let base: Value = serde_json::from_slice(&raw)?;
        let err = |v: &Value| {
            format!(
                "{:#}",
                parse_kit(&serde_json::to_vec(v).unwrap()).unwrap_err()
            )
        };
        let mut v = base.clone();
        v["schema"] = "rge-kit/9".into();
        assert!(err(&v).contains("schema mismatch"), "{}", err(&v));
        let mut v = base.clone();
        v["pieces"]["post"]["type"] = "girder".into();
        assert!(err(&v).contains("schema mismatch"));
        let mut v = base.clone();
        v["pieces"]["post"]["material"] = "unobtainium".into();
        assert!(err(&v).contains("unknown material"), "{}", err(&v));
        let mut v = base.clone();
        v["assembly"]["roof"] = "post".into();
        assert!(err(&v).contains("expected one of"), "{}", err(&v));
        let mut v = base.clone();
        v["pieces"]["post"]["chamfer_m"] = 1.0.into();
        assert!(err(&v).contains("chamfer"), "{}", err(&v));
        let mut v = base;
        v["defaults"]["floors"] = 40.into();
        assert!(
            err(&v).contains("floors") || err(&v).contains("schema"),
            "{}",
            err(&v)
        );
        Ok(())
    }

    #[test]
    fn override_file_merge_patches_a_kit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let f = dir.path().join("o.json");
        std::fs::write(
            &f,
            serde_json::to_vec(
                &serde_json::json!({"schema": agf_wb_kit::kit::KIT_OVERRIDE_SCHEMA, "kits": {"timber_village": {
            "materials": {"trim_sheet": {"set": "gx_trim", "color": [0.3, 0.2, 0.1]}},
            "trim": {"material": "trim_sheet", "u_repeat_m": 1.5, "strips": [{"index": 2, "v": [0.35, 0.51], "tag": "beam"}]},
            "pieces": {"post": {"trim": "beam"}, "window": {"came_spacing_m": null}}}}}),
            )?,
        )?;
        let raw = std::fs::read(kits_dir().join("timber_village.kit.json"))?;
        let kit = parse_kit(&apply_override(&raw, "timber_village", &f)?)?;
        assert_eq!(kit.trim.as_ref().unwrap().strips[0].tag, "beam");
        assert!(
            matches!(&kit.pieces["post"], agf_wb_kit::kit::Piece::Beam(b) if b.trim.as_deref() == Some("beam") && b.section_m[0] > 0.2)
        );
        assert!(matches!(&kit.pieces["window"], agf_wb_kit::kit::Piece::Opening(o) if o.came_spacing_m == 0.0));
        // Other kits are untouched.
        let raw = std::fs::read(kits_dir().join("castle.kit.json"))?;
        assert_eq!(apply_override(&raw, "castle", &f)?, raw);
        Ok(())
    }

}
