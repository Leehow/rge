//! ARCH-M3B B3–B5 contract, validator, WBC stage-key, early-cutoff, and parity test scaffolding.
//!
//! Per ARCH-M3B D1/D2 (060000-B3-B5-prep):
//! - Does NOT touch root `Cargo.toml`, crate `Cargo.toml`, `Cargo.lock`, or production `src/` files.
//! - Exercises the real `rge_script::GenHost` against the committed `--!strict` Luau rules
//!   (`scripts/gen/settlement_default.luau` and `scripts/gen/village_variant_default.luau`),
//!   real `examples/worlds/snow-monastery.world.json`, and real `agf_assets::village_gen` /
//!   `agf_assets::building_style` golden presets.
//! - Once WBC 0005 stage crates (`agf-geom`, `agf-wb-ground`, `agf-wb-kit`) land on
//!   `claude/realism-2`, the DTOs, validators, and stage-key helpers exercised here lift directly
//!   into `agf-wb-gen`.

use agf_wb_kit::building_style::BuildingStyle;
use agf_assets::kit;
use agf_wb_kit::kit_build;
use agf_assets::mesh_gen::build_glb;
use agf_assets::village_gen::{
    preset_thatched_cottage, preset_thatched_cottage_styled, preset_tudor_house,
    preset_tudor_house_styled,
};
use agf_assets::world::{BuildingDesc, RoadDesc, SettlementDesc, WorldDesc};
use anyhow::{Result, bail, ensure};
use rge_script::{
    GEN_HOST_VERSION, GenHost, GenLimits, LuauRuleRef, LuauRuleSource, MAX_SAFE_LUAU_INT,
    ScriptHostVersion, checked_d3_exact_f32, is_exact_f32,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const MAX_SETTLEMENT_DECISIONS_HARD_CAP: usize = 4096;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Reject any non-finite `f32`/`f64` anywhere in a `Serialize` value BEFORE `serde_json`
/// (note: `serde_json::to_value` silently maps `NaN`/`Inf` to `Value::Null`, which would
/// otherwise violate the WBC contract that non-finite floats must never produce a cache key).
struct FiniteFloatValidator;

#[derive(Debug)]
struct NonFiniteError(String);

impl std::fmt::Display for NonFiniteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NonFiniteError {}

impl serde::ser::Error for NonFiniteError {
    fn custom<T: std::fmt::Display>(msg: T) -> Self {
        Self(msg.to_string())
    }
}

impl serde::Serializer for FiniteFloatValidator {
    type Ok = ();
    type Error = NonFiniteError;
    type SerializeSeq = Self;
    type SerializeTuple = Self;
    type SerializeTupleStruct = Self;
    type SerializeTupleVariant = Self;
    type SerializeMap = Self;
    type SerializeStruct = Self;
    type SerializeStructVariant = Self;

    fn serialize_bool(self, _: bool) -> std::result::Result<(), Self::Error> { Ok(()) }
    fn serialize_i8(self, _: i8) -> std::result::Result<(), Self::Error> { Ok(()) }
    fn serialize_i16(self, _: i16) -> std::result::Result<(), Self::Error> { Ok(()) }
    fn serialize_i32(self, _: i32) -> std::result::Result<(), Self::Error> { Ok(()) }
    fn serialize_i64(self, _: i64) -> std::result::Result<(), Self::Error> { Ok(()) }
    fn serialize_u8(self, _: u8) -> std::result::Result<(), Self::Error> { Ok(()) }
    fn serialize_u16(self, _: u16) -> std::result::Result<(), Self::Error> { Ok(()) }
    fn serialize_u32(self, _: u32) -> std::result::Result<(), Self::Error> { Ok(()) }
    fn serialize_u64(self, _: u64) -> std::result::Result<(), Self::Error> { Ok(()) }
    fn serialize_f32(self, v: f32) -> std::result::Result<(), Self::Error> {
        if v.is_finite() { Ok(()) } else { Err(NonFiniteError(format!("non-finite f32: {v}"))) }
    }
    fn serialize_f64(self, v: f64) -> std::result::Result<(), Self::Error> {
        if v.is_finite() { Ok(()) } else { Err(NonFiniteError(format!("non-finite f64: {v}"))) }
    }
    fn serialize_char(self, _: char) -> std::result::Result<(), Self::Error> { Ok(()) }
    fn serialize_str(self, _: &str) -> std::result::Result<(), Self::Error> { Ok(()) }
    fn serialize_bytes(self, _: &[u8]) -> std::result::Result<(), Self::Error> { Ok(()) }
    fn serialize_none(self) -> std::result::Result<(), Self::Error> { Ok(()) }
    fn serialize_some<T: ?Sized + Serialize>(self, v: &T) -> std::result::Result<(), Self::Error> {
        v.serialize(self)
    }
    fn serialize_unit(self) -> std::result::Result<(), Self::Error> { Ok(()) }
    fn serialize_unit_struct(self, _: &'static str) -> std::result::Result<(), Self::Error> { Ok(()) }
    fn serialize_unit_variant(self, _: &'static str, _: u32, _: &'static str) -> std::result::Result<(), Self::Error> { Ok(()) }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(self, _: &'static str, v: &T) -> std::result::Result<(), Self::Error> {
        v.serialize(self)
    }
    fn serialize_newtype_variant<T: ?Sized + Serialize>(self, _: &'static str, _: u32, _: &'static str, v: &T) -> std::result::Result<(), Self::Error> {
        v.serialize(self)
    }
    fn serialize_seq(self, _: Option<usize>) -> std::result::Result<Self::SerializeSeq, Self::Error> { Ok(self) }
    fn serialize_tuple(self, _: usize) -> std::result::Result<Self::SerializeTuple, Self::Error> { Ok(self) }
    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> std::result::Result<Self::SerializeTupleStruct, Self::Error> { Ok(self) }
    fn serialize_tuple_variant(self, _: &'static str, _: u32, _: &'static str, _: usize) -> std::result::Result<Self::SerializeTupleVariant, Self::Error> { Ok(self) }
    fn serialize_map(self, _: Option<usize>) -> std::result::Result<Self::SerializeMap, Self::Error> { Ok(self) }
    fn serialize_struct(self, _: &'static str, _: usize) -> std::result::Result<Self::SerializeStruct, Self::Error> { Ok(self) }
    fn serialize_struct_variant(self, _: &'static str, _: u32, _: &'static str, _: usize) -> std::result::Result<Self::SerializeStructVariant, Self::Error> { Ok(self) }
}

impl serde::ser::SerializeSeq for FiniteFloatValidator {
    type Ok = ();
    type Error = NonFiniteError;
    fn serialize_element<T: ?Sized + Serialize>(&mut self, v: &T) -> std::result::Result<(), Self::Error> {
        v.serialize(FiniteFloatValidator)
    }
    fn end(self) -> std::result::Result<(), Self::Error> { Ok(()) }
}

impl serde::ser::SerializeTuple for FiniteFloatValidator {
    type Ok = ();
    type Error = NonFiniteError;
    fn serialize_element<T: ?Sized + Serialize>(&mut self, v: &T) -> std::result::Result<(), Self::Error> {
        v.serialize(FiniteFloatValidator)
    }
    fn end(self) -> std::result::Result<(), Self::Error> { Ok(()) }
}

impl serde::ser::SerializeTupleStruct for FiniteFloatValidator {
    type Ok = ();
    type Error = NonFiniteError;
    fn serialize_field<T: ?Sized + Serialize>(&mut self, v: &T) -> std::result::Result<(), Self::Error> {
        v.serialize(FiniteFloatValidator)
    }
    fn end(self) -> std::result::Result<(), Self::Error> { Ok(()) }
}

impl serde::ser::SerializeTupleVariant for FiniteFloatValidator {
    type Ok = ();
    type Error = NonFiniteError;
    fn serialize_field<T: ?Sized + Serialize>(&mut self, v: &T) -> std::result::Result<(), Self::Error> {
        v.serialize(FiniteFloatValidator)
    }
    fn end(self) -> std::result::Result<(), Self::Error> { Ok(()) }
}

impl serde::ser::SerializeMap for FiniteFloatValidator {
    type Ok = ();
    type Error = NonFiniteError;
    fn serialize_key<T: ?Sized + Serialize>(&mut self, k: &T) -> std::result::Result<(), Self::Error> {
        k.serialize(FiniteFloatValidator)
    }
    fn serialize_value<T: ?Sized + Serialize>(&mut self, v: &T) -> std::result::Result<(), Self::Error> {
        v.serialize(FiniteFloatValidator)
    }
    fn end(self) -> std::result::Result<(), Self::Error> { Ok(()) }
}

impl serde::ser::SerializeStruct for FiniteFloatValidator {
    type Ok = ();
    type Error = NonFiniteError;
    fn serialize_field<T: ?Sized + Serialize>(&mut self, _: &'static str, v: &T) -> std::result::Result<(), Self::Error> {
        v.serialize(FiniteFloatValidator)
    }
    fn end(self) -> std::result::Result<(), Self::Error> { Ok(()) }
}

impl serde::ser::SerializeStructVariant for FiniteFloatValidator {
    type Ok = ();
    type Error = NonFiniteError;
    fn serialize_field<T: ?Sized + Serialize>(&mut self, _: &'static str, v: &T) -> std::result::Result<(), Self::Error> {
        v.serialize(FiniteFloatValidator)
    }
    fn end(self) -> std::result::Result<(), Self::Error> { Ok(()) }
}

/// Canonical JSON serialization with sorted object keys; returns `None` if any non-finite float
/// is present anywhere in `value` (WBC cache contract: NaN/Inf never writes a cache entry).
fn canonical_json_no_nan<T: Serialize>(value: &T) -> Option<String> {
    value.serialize(FiniteFloatValidator).ok()?;
    let v = serde_json::to_value(value).ok()?;
    let mut out = String::new();
    write_canonical_json(&v, &mut out).ok()?;
    Some(out)
}

/// Deserialize a sequence that may arrive from Luau as an empty table (`{}` -> JSON `{}`).
/// Rejects non-empty maps so unknown/malformed objects still fail closed.
fn deserialize_luau_vec<'de, D, T>(deserializer: D) -> std::result::Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let val = Value::deserialize(deserializer)?;
    match val {
        Value::Array(items) => items
            .into_iter()
            .map(serde_json::from_value)
            .collect::<std::result::Result<Vec<T>, _>>()
            .map_err(serde::de::Error::custom),
        Value::Object(map) if map.is_empty() => Ok(Vec::new()),
        other => Err(serde::de::Error::custom(format!(
            "expected sequence or empty Luau table, got {other}"
        ))),
    }
}

fn write_canonical_json(v: &Value, out: &mut String) -> Result<()> {
    match v {
        Value::Null | Value::Bool(_) | Value::String(_) => {
            out.push_str(&serde_json::to_string(v)?);
        }
        Value::Number(n) => {
            if let Some(f) = n.as_f64() {
                ensure!(f.is_finite(), "non-finite float in canonical JSON");
            }
            out.push_str(&serde_json::to_string(n)?);
        }
        Value::Array(items) => {
            out.push('[');
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_canonical_json(item, out)?;
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
            keys.sort_unstable();
            for (idx, k) in keys.into_iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k)?);
                out.push(':');
                write_canonical_json(&map[k], out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

fn canonical_stage_block_key<T: Serialize>(
    code_key: &str,
    block_kind: &str,
    stage_input: &T,
) -> Option<String> {
    let canonical = canonical_json_no_nan(stage_input)?;
    let input_hash = sha256_hex(canonical.as_bytes());
    Some(sha256_hex(
        format!("{code_key}/{block_kind}/{input_hash}").as_bytes(),
    ))
}

fn plan_content_digest<T: Serialize>(plan: &T) -> Option<String> {
    let canonical = canonical_json_no_nan(plan)?;
    Some(sha256_hex(canonical.as_bytes()))
}

// ---------------------------------------------------------------------------
// B3–B4 Contract DTOs (matches docs/research/arch-m3b-b3-b5-interface.md §3)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum AngleSpec {
    QuarterTurn { turns: i32 },
    Rad { rad: f64 },
}

impl AngleSpec {
    fn validate(&self) -> Result<()> {
        match *self {
            Self::QuarterTurn { turns } => {
                ensure!(
                    (-16..=16).contains(&turns),
                    "quarter_turn turns={turns} outside [-16, 16]"
                );
                Ok(())
            }
            Self::Rad { rad } => {
                let rad32 = checked_d3_exact_f32(rad, "AngleSpec::Rad.rad")?;
                ensure!(
                    (-100.0..=100.0).contains(&rad32),
                    "rad={rad32} must be finite and within [-100, 100]"
                );
                Ok(())
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RoadSummary {
    id: String,
    points: Vec<[f32; 2]>,
    width_m: f32,
    total_length_m: f32,
    center_s_m: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BuildingAssetSummary {
    id: String,
    has_kit: bool,
    footprint_m: Option<[f32; 2]>,
    base_style_seed: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SettlementPlanInput {
    settlement_id: String,
    count: u32,
    spacing_m: f32,
    default_setback_m: f32,
    settlement_seed: u32,
    assets: Vec<String>,
    road: RoadSummary,
    buildings: BTreeMap<String, BuildingAssetSummary>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SettlementStageInput {
    rule: LuauRuleRef,
    seed: u64,
    limits: GenLimits,
    os_arch: (String, String),
    payload: SettlementPlanInput,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum RoadPosSpec {
    CenteredSlot {
        slot_index: u32,
        slot_count: u32,
        spacing_m: f64,
    },
    AlongM {
        s_m: f64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RoadSide {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum FacingSpec {
    TowardRoad,
    AwayFromRoad,
    CustomYaw { yaw: AngleSpec },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SettlementSkipReason {
    UnknownAsset,
    MissingKit,
    RuleFiltered,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum SettlementDecision {
    Place {
        instance_index: u32,
        object_id: String,
        asset_id: String,
        road_pos: RoadPosSpec,
        side: RoadSide,
        setback_m: f64,
        facing: FacingSpec,
        style_seed: u32,
    },
    Skip {
        instance_index: u32,
        asset_id: String,
        reason: SettlementSkipReason,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
enum SettlementPlanResult {
    Ok {
        settlement_id: String,
        #[serde(deserialize_with = "deserialize_luau_vec")]
        decisions: Vec<SettlementDecision>,
    },
    Reject {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SettlementPlan {
    settlement_id: String,
    requested: u32,
    decisions: Vec<SettlementDecision>,
}

fn road_total_length(points: &[[f32; 2]]) -> f32 {
    points
        .windows(2)
        .map(|w| {
            let dx = w[1][0] - w[0][0];
            let dz = w[1][1] - w[0][1];
            (dx * dx + dz * dz).sqrt()
        })
        .sum()
}

fn road_nearest_s(points: &[[f32; 2]], p: [f32; 2]) -> f32 {
    let (mut best, mut best_s, mut acc) = (f32::INFINITY, 0.0_f32, 0.0_f32);
    for w in points.windows(2) {
        let dx = w[1][0] - w[0][0];
        let dz = w[1][1] - w[0][1];
        let l = (dx * dx + dz * dz).sqrt().max(1e-6);
        let t = (((p[0] - w[0][0]) * dx + (p[1] - w[0][1]) * dz) / (l * l)).clamp(0.0, 1.0);
        let qx = w[0][0] + dx * t;
        let qz = w[0][1] + dz * t;
        let dist = ((qx - p[0]).powi(2) + (qz - p[1]).powi(2)).sqrt();
        if dist < best {
            best = dist;
            best_s = acc + t * l;
        }
        acc += l;
    }
    best_s
}

fn build_settlement_input(
    s: &SettlementDesc,
    road: &RoadDesc,
    buildings: &[BuildingDesc],
    kits_dir: &Path,
) -> Result<SettlementPlanInput> {
    let pts: Vec<[f32; 2]> = road.points.iter().map(|p| [p[0] as f32, p[1] as f32]).collect();
    let total = road_total_length(&pts);
    let center_s_m = s
        .center_m
        .map_or(total * 0.5, |c| road_nearest_s(&pts, [c[0] as f32, c[1] as f32]));

    let mut map = BTreeMap::new();
    for b in buildings {
        let footprint_m = match &b.kit {
            Some(kit_id) => {
                let k = kit::load_kit_in(kits_dir, kit_id)?;
                let form = kit_build::resolve(&k, &b.form.clone().unwrap_or_default())?;
                Some([form.w, form.d])
            }
            None => None,
        };
        map.insert(
            b.id.clone(),
            BuildingAssetSummary {
                id: b.id.clone(),
                has_kit: b.kit.is_some(),
                footprint_m,
                base_style_seed: b.style.seed,
            },
        );
    }

    Ok(SettlementPlanInput {
        settlement_id: s.id.clone(),
        count: s.count,
        spacing_m: s.spacing_m as f32,
        default_setback_m: s.setback_m.unwrap_or(3.0) as f32,
        settlement_seed: s.seed,
        assets: s.assets.clone(),
        road: RoadSummary {
            id: road.id.clone(),
            points: pts,
            width_m: road.width_m as f32,
            total_length_m: total,
            center_s_m,
        },
        buildings: map,
    })
}

fn plan_settlement_rust(input: &SettlementPlanInput) -> Result<SettlementPlan> {
    ensure!(
        input.count == 0 || !input.assets.is_empty(),
        "settlement `{}` has count > 0 but empty assets list",
        input.settlement_id
    );
    let mut decisions = Vec::with_capacity(input.count as usize);
    for k in 0..input.count {
        let asset_id = &input.assets[k as usize % input.assets.len()];
        let Some(b) = input.buildings.get(asset_id) else {
            decisions.push(SettlementDecision::Skip {
                instance_index: k,
                asset_id: asset_id.clone(),
                reason: SettlementSkipReason::UnknownAsset,
            });
            continue;
        };
        if !b.has_kit {
            decisions.push(SettlementDecision::Skip {
                instance_index: k,
                asset_id: asset_id.clone(),
                reason: SettlementSkipReason::MissingKit,
            });
            continue;
        }
        let side = if k % 2 == 0 {
            RoadSide::Left
        } else {
            RoadSide::Right
        };
        let style_seed = b
            .base_style_seed
            .wrapping_add(input.settlement_seed)
            .wrapping_add(k.wrapping_mul(7919));
        decisions.push(SettlementDecision::Place {
            instance_index: k,
            object_id: format!("{asset_id}#{k}"),
            asset_id: asset_id.clone(),
            road_pos: RoadPosSpec::CenteredSlot {
                slot_index: k,
                slot_count: input.count,
                spacing_m: f64::from(input.spacing_m),
            },
            side,
            setback_m: f64::from(input.default_setback_m),
            facing: FacingSpec::TowardRoad,
            style_seed,
        });
    }
    validate_settlement_plan(
        input,
        SettlementPlanResult::Ok {
            settlement_id: input.settlement_id.clone(),
            decisions,
        },
    )
}

fn validate_settlement_plan(
    input: &SettlementPlanInput,
    raw: SettlementPlanResult,
) -> Result<SettlementPlan> {
    ensure!(
        input.count == 0 || !input.assets.is_empty(),
        "settlement `{}` has count > 0 but empty assets list",
        input.settlement_id
    );
    let (settlement_id, decisions) = match raw {
        SettlementPlanResult::Ok {
            settlement_id,
            decisions,
        } => (settlement_id, decisions),
        SettlementPlanResult::Reject { reason } => {
            bail!("settlement `{}` rejected by rule: {reason}", input.settlement_id);
        }
    };
    ensure!(
        settlement_id == input.settlement_id,
        "settlement_id mismatch: expected `{}`, got `{settlement_id}`",
        input.settlement_id
    );
    let max_decisions = (input.count.max(1) as usize)
        .saturating_mul(4)
        .min(MAX_SETTLEMENT_DECISIONS_HARD_CAP);
    ensure!(
        decisions.len() <= max_decisions,
        "settlement `{settlement_id}` emitted {} decisions (limit {max_decisions})",
        decisions.len()
    );

    let mut seen_ids = HashSet::new();
    for dec in &decisions {
        match dec {
            SettlementDecision::Place {
                object_id,
                asset_id,
                road_pos,
                setback_m,
                facing,
                ..
            } => {
                ensure!(
                    !object_id.is_empty() && object_id.len() <= 128,
                    "invalid settlement object_id `{object_id}`"
                );
                ensure!(
                    seen_ids.insert(object_id.as_str()),
                    "duplicate settlement object_id `{object_id}`"
                );
                let b = input.buildings.get(asset_id).ok_or_else(|| {
                    anyhow::anyhow!("settlement Place references unknown asset_id `{asset_id}`")
                })?;
                ensure!(
                    b.has_kit,
                    "settlement Place references non-kit building `{asset_id}`"
                );
                let setback32 = checked_d3_exact_f32(*setback_m, "settlement.setback_m")?;
                ensure!(
                    (0.0..=200.0).contains(&setback32),
                    "settlement `{object_id}` setback_m={setback32} outside [0, 200]"
                );
                match road_pos {
                    RoadPosSpec::CenteredSlot {
                        slot_index,
                        slot_count,
                        spacing_m,
                    } => {
                        ensure!(*slot_count >= 1, "CenteredSlot slot_count must be >= 1");
                        ensure!(
                            slot_index < slot_count,
                            "CenteredSlot slot_index ({slot_index}) >= slot_count ({slot_count})"
                        );
                        let spacing32 =
                            checked_d3_exact_f32(*spacing_m, "RoadPosSpec::CenteredSlot.spacing_m")?;
                        ensure!(
                            (0.0..=1000.0).contains(&spacing32),
                            "CenteredSlot spacing_m={spacing32} outside [0, 1000]"
                        );
                    }
                    RoadPosSpec::AlongM { s_m } => {
                        let s_m32 = checked_d3_exact_f32(*s_m, "RoadPosSpec::AlongM.s_m")?;
                        ensure!(
                            s_m32 >= -1000.0 && s_m32 <= input.road.total_length_m + 1000.0,
                            "AlongM s_m={s_m32} outside valid road range"
                        );
                    }
                }
                if let FacingSpec::CustomYaw { yaw } = facing {
                    yaw.validate()?;
                }
            }
            SettlementDecision::Skip { asset_id, .. } => {
                ensure!(!asset_id.is_empty(), "settlement Skip asset_id must not be empty");
            }
        }
    }

    Ok(SettlementPlan {
        settlement_id,
        requested: input.count,
        decisions,
    })
}

// ---------------------------------------------------------------------------
// B5 Contract DTOs (matches docs/research/arch-m3b-b3-b5-interface.md §4)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ChimneySide {
    Left,
    Right,
}

impl ChimneySide {
    fn sign(self) -> f32 {
        match self {
            Self::Left => -1.0,
            Self::Right => 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum TintSpec {
    Default,
    Rgb { rgb: [f32; 3] },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum VillageFamily {
    TudorHouse,
    ThatchedCottage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TudorDoorLayout {
    Center,
    OffsetLeft,
}

impl TudorDoorLayout {
    fn door_x(self) -> f32 {
        match self {
            Self::Center => 0.0,
            Self::OffsetLeft => -0.75,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TudorGableAccent {
    StandardAtticWindow,
    FinialDormerWindow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TudorGroundWindowLayout {
    TwinFlanking,
    SingleRight,
}

/// R1-safe pure-data mirror of `agf_wb_kit::building_style::BuildingStyle` (zero `agf-wb-kit` dep).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VillageStyleSpec {
    sag_m: f64,
    lean_deg: f64,
    timber_jitter_m: f64,
    timber_count_scale: f64,
    overhang_m: f64,
    thatch_thickness_m: f64,
    thatch_edge_noise: f64,
    moss: f64,
    bevel_m: f64,
    plaster_tint_jitter: f64,
    plaster_wall_variation: f64,
    seed: u32,
}

impl From<&BuildingStyle> for VillageStyleSpec {
    fn from(s: &BuildingStyle) -> Self {
        Self {
            sag_m: f64::from(s.sag_m),
            lean_deg: f64::from(s.lean_deg),
            timber_jitter_m: f64::from(s.timber_jitter_m),
            timber_count_scale: f64::from(s.timber_count_scale),
            overhang_m: f64::from(s.overhang_m),
            thatch_thickness_m: f64::from(s.thatch_thickness_m),
            thatch_edge_noise: f64::from(s.thatch_edge_noise),
            moss: f64::from(s.moss),
            bevel_m: f64::from(s.bevel_m),
            plaster_tint_jitter: f64::from(s.plaster_tint_jitter),
            plaster_wall_variation: f64::from(s.plaster_wall_variation),
            seed: s.seed,
        }
    }
}

impl From<&VillageStyleSpec> for BuildingStyle {
    fn from(s: &VillageStyleSpec) -> Self {
        Self {
            sag_m: s.sag_m as f32,
            lean_deg: s.lean_deg as f32,
            timber_jitter_m: s.timber_jitter_m as f32,
            timber_count_scale: s.timber_count_scale as f32,
            overhang_m: s.overhang_m as f32,
            thatch_thickness_m: s.thatch_thickness_m as f32,
            thatch_edge_noise: s.thatch_edge_noise as f32,
            moss: s.moss as f32,
            bevel_m: s.bevel_m as f32,
            plaster_tint_jitter: s.plaster_tint_jitter as f32,
            plaster_wall_variation: s.plaster_wall_variation as f32,
            seed: s.seed,
        }
    }
}

fn fin_clamp_f32_as_f64(v: f64, lo: f32, hi: f32, default: f32) -> f64 {
    let v32 = v as f32;
    if v.is_finite() && v32.is_finite() {
        f64::from(v32.clamp(lo, hi))
    } else {
        f64::from(default)
    }
}

impl VillageStyleSpec {
    fn sanitized(&self) -> Self {
        Self {
            sag_m: fin_clamp_f32_as_f64(self.sag_m, 0.0, 0.6, 0.0),
            lean_deg: fin_clamp_f32_as_f64(self.lean_deg, 0.0, 8.0, 0.0),
            timber_jitter_m: fin_clamp_f32_as_f64(self.timber_jitter_m, 0.0, 0.12, 0.0),
            timber_count_scale: fin_clamp_f32_as_f64(self.timber_count_scale, 0.25, 2.5, 1.0),
            overhang_m: fin_clamp_f32_as_f64(self.overhang_m, 0.0, 0.6, 0.0),
            thatch_thickness_m: fin_clamp_f32_as_f64(self.thatch_thickness_m, 0.0, 0.5, 0.0),
            thatch_edge_noise: fin_clamp_f32_as_f64(self.thatch_edge_noise, 0.0, 0.5, 0.0),
            moss: fin_clamp_f32_as_f64(self.moss, 0.0, 1.0, 0.0),
            bevel_m: fin_clamp_f32_as_f64(self.bevel_m, 0.0, 0.08, 0.0),
            plaster_tint_jitter: fin_clamp_f32_as_f64(self.plaster_tint_jitter, 0.0, 0.25, 0.0),
            plaster_wall_variation: fin_clamp_f32_as_f64(self.plaster_wall_variation, 0.0, 0.25, 0.0),
            seed: self.seed,
        }
    }

    fn validate_strict(&self) -> Result<()> {
        let checks = [
            ("sag_m", self.sag_m, 0.0_f32, 0.6_f32),
            ("lean_deg", self.lean_deg, 0.0, 8.0),
            ("timber_jitter_m", self.timber_jitter_m, 0.0, 0.12),
            ("timber_count_scale", self.timber_count_scale, 0.25, 2.5),
            ("overhang_m", self.overhang_m, 0.0, 0.6),
            ("thatch_thickness_m", self.thatch_thickness_m, 0.0, 0.5),
            ("thatch_edge_noise", self.thatch_edge_noise, 0.0, 0.5),
            ("moss", self.moss, 0.0, 1.0),
            ("bevel_m", self.bevel_m, 0.0, 0.08),
            ("plaster_tint_jitter", self.plaster_tint_jitter, 0.0, 0.25),
            ("plaster_wall_variation", self.plaster_wall_variation, 0.0, 0.25),
        ];
        for (name, val, lo, hi) in checks {
            let v32 = checked_d3_exact_f32(val, &format!("VillageStyleSpec.{name}"))?;
            ensure!(
                (lo..=hi).contains(&v32),
                "VillageStyleSpec.{name}={v32} outside [{lo}, {hi}]"
            );
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TudorParams {
    recipe_name: String,
    width_m: f32,
    depth_m: f32,
    plinth_h_m: f32,
    ground_floor_h_m: f32,
    upper_floor_h_m: f32,
    gable_h_m: f32,
    jetty_overhang_m: f32,
    chimney_side: ChimneySide,
    door_layout: TudorDoorLayout,
    gable_accent: TudorGableAccent,
    ground_window_layout: TudorGroundWindowLayout,
    plaster_tint: TintSpec,
    seed_base: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ThatchParams {
    recipe_name: String,
    width_m: f32,
    depth_m: f32,
    plinth_h_m: f32,
    wall_h_m: f32,
    gable_h_m: f32,
    chimney_side: ChimneySide,
    thatch_tint: TintSpec,
    seed_base: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VillageVariantInput {
    building_id: String,
    family: VillageFamily,
    variant: u8,
    base_style: VillageStyleSpec,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VillageVariantStageInput {
    rule: LuauRuleRef,
    seed: u64,
    limits: GenLimits,
    os_arch: (String, String),
    payload: VillageVariantInput,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum VillageVariantSpec {
    TudorHouse {
        params: TudorParams,
        style: VillageStyleSpec,
    },
    ThatchedCottage {
        params: ThatchParams,
        style: VillageStyleSpec,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
enum VillageVariantResult {
    Ok { spec: VillageVariantSpec },
    Reject { reason: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VillageVariantPlan {
    building_id: String,
    spec: VillageVariantSpec,
}

fn is_safe_recipe_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn validate_tint(tint: TintSpec) -> Result<()> {
    if let TintSpec::Rgb { rgb } = tint {
        for c in rgb {
            ensure!(
                c.is_finite() && (0.2..=2.0).contains(&c),
                "tint channel {c} outside [0.2, 2.0]"
            );
        }
    }
    Ok(())
}

fn plan_village_variant_rust(input: &VillageVariantInput) -> VillageVariantPlan {
    let style = input.base_style.sanitized();
    let spec = match input.family {
        VillageFamily::TudorHouse => {
            let v = input.variant % 3;
            let params = match v {
                0 => TudorParams {
                    recipe_name: "tudor_house_v0".into(),
                    width_m: 6.2,
                    depth_m: 5.2,
                    plinth_h_m: 0.72,
                    ground_floor_h_m: 2.45,
                    upper_floor_h_m: 2.30,
                    gable_h_m: 2.35,
                    jetty_overhang_m: 0.35,
                    chimney_side: ChimneySide::Right,
                    door_layout: TudorDoorLayout::Center,
                    gable_accent: TudorGableAccent::StandardAtticWindow,
                    ground_window_layout: TudorGroundWindowLayout::TwinFlanking,
                    plaster_tint: TintSpec::Default,
                    seed_base: 1100,
                },
                1 => TudorParams {
                    recipe_name: "tudor_house_v1".into(),
                    width_m: 6.7,
                    depth_m: 5.0,
                    plinth_h_m: 0.68,
                    ground_floor_h_m: 2.50,
                    upper_floor_h_m: 2.35,
                    gable_h_m: 2.55,
                    jetty_overhang_m: 0.38,
                    chimney_side: ChimneySide::Left,
                    door_layout: TudorDoorLayout::Center,
                    gable_accent: TudorGableAccent::FinialDormerWindow,
                    ground_window_layout: TudorGroundWindowLayout::TwinFlanking,
                    plaster_tint: TintSpec::Rgb {
                        rgb: [1.03, 0.98, 0.90],
                    },
                    seed_base: 1137,
                },
                _ => TudorParams {
                    recipe_name: "tudor_house_v2".into(),
                    width_m: 5.6,
                    depth_m: 5.4,
                    plinth_h_m: 0.78,
                    ground_floor_h_m: 2.35,
                    upper_floor_h_m: 2.25,
                    gable_h_m: 2.25,
                    jetty_overhang_m: 0.34,
                    chimney_side: ChimneySide::Right,
                    door_layout: TudorDoorLayout::OffsetLeft,
                    gable_accent: TudorGableAccent::StandardAtticWindow,
                    ground_window_layout: TudorGroundWindowLayout::SingleRight,
                    plaster_tint: TintSpec::Rgb {
                        rgb: [0.96, 0.95, 0.92],
                    },
                    seed_base: 1174,
                },
            };
            VillageVariantSpec::TudorHouse { params, style }
        }
        VillageFamily::ThatchedCottage => {
            let v = input.variant % 2;
            let params = if v == 0 {
                ThatchParams {
                    recipe_name: "thatched_cottage_v0".into(),
                    width_m: 5.4,
                    depth_m: 4.2,
                    plinth_h_m: 0.48,
                    wall_h_m: 1.92,
                    gable_h_m: 2.20,
                    chimney_side: ChimneySide::Right,
                    thatch_tint: TintSpec::Default,
                    seed_base: 1400,
                }
            } else {
                ThatchParams {
                    recipe_name: "thatched_cottage_v1".into(),
                    width_m: 5.8,
                    depth_m: 4.0,
                    plinth_h_m: 0.52,
                    wall_h_m: 1.96,
                    gable_h_m: 2.26,
                    chimney_side: ChimneySide::Left,
                    thatch_tint: TintSpec::Rgb {
                        rgb: [1.06, 1.01, 0.90],
                    },
                    seed_base: 1441,
                }
            };
            VillageVariantSpec::ThatchedCottage { params, style }
        }
    };
    VillageVariantPlan {
        building_id: input.building_id.clone(),
        spec,
    }
}

fn validate_village_variant_plan(
    input: &VillageVariantInput,
    raw: VillageVariantResult,
) -> Result<VillageVariantPlan> {
    let spec = match raw {
        VillageVariantResult::Ok { spec } => spec,
        VillageVariantResult::Reject { reason } => {
            bail!(
                "village variant `{}` rejected by rule: {reason}",
                input.building_id
            );
        }
    };

    match (&input.family, &spec) {
        (VillageFamily::TudorHouse, VillageVariantSpec::TudorHouse { params, style }) => {
            ensure!(
                is_safe_recipe_name(&params.recipe_name),
                "invalid Tudor recipe_name `{}`",
                params.recipe_name
            );
            ensure!(
                params.width_m.is_finite() && (3.0..=16.0).contains(&params.width_m),
                "width_m={} outside [3.0, 16.0]",
                params.width_m
            );
            ensure!(
                params.depth_m.is_finite() && (3.0..=14.0).contains(&params.depth_m),
                "depth_m={} outside [3.0, 14.0]",
                params.depth_m
            );
            ensure!(
                params.plinth_h_m.is_finite() && (0.2..=2.0).contains(&params.plinth_h_m),
                "plinth_h_m={} outside [0.2, 2.0]",
                params.plinth_h_m
            );
            ensure!(
                params.ground_floor_h_m.is_finite()
                    && (1.6..=5.0).contains(&params.ground_floor_h_m),
                "ground_floor_h_m={} outside [1.6, 5.0]",
                params.ground_floor_h_m
            );
            ensure!(
                params.upper_floor_h_m.is_finite() && (1.6..=5.0).contains(&params.upper_floor_h_m),
                "upper_floor_h_m={} outside [1.6, 5.0]",
                params.upper_floor_h_m
            );
            ensure!(
                params.gable_h_m.is_finite() && (0.8..=6.0).contains(&params.gable_h_m),
                "gable_h_m={} outside [0.8, 6.0]",
                params.gable_h_m
            );
            let max_jetty = params.width_m.min(params.depth_m) * 0.2;
            ensure!(
                params.jetty_overhang_m.is_finite()
                    && (0.0..=max_jetty).contains(&params.jetty_overhang_m),
                "jetty_overhang_m={} outside [0.0, {max_jetty}]",
                params.jetty_overhang_m
            );
            validate_tint(params.plaster_tint)?;
            style.validate_strict()?;
        }
        (VillageFamily::ThatchedCottage, VillageVariantSpec::ThatchedCottage { params, style }) => {
            ensure!(
                is_safe_recipe_name(&params.recipe_name),
                "invalid Thatch recipe_name `{}`",
                params.recipe_name
            );
            ensure!(
                params.width_m.is_finite() && (3.0..=16.0).contains(&params.width_m),
                "width_m={} outside [3.0, 16.0]",
                params.width_m
            );
            ensure!(
                params.depth_m.is_finite() && (3.0..=14.0).contains(&params.depth_m),
                "depth_m={} outside [3.0, 14.0]",
                params.depth_m
            );
            ensure!(
                params.plinth_h_m.is_finite() && (0.2..=2.0).contains(&params.plinth_h_m),
                "plinth_h_m={} outside [0.2, 2.0]",
                params.plinth_h_m
            );
            ensure!(
                params.wall_h_m.is_finite() && (1.6..=5.0).contains(&params.wall_h_m),
                "wall_h_m={} outside [1.6, 5.0]",
                params.wall_h_m
            );
            ensure!(
                params.gable_h_m.is_finite() && (0.8..=6.0).contains(&params.gable_h_m),
                "gable_h_m={} outside [0.8, 6.0]",
                params.gable_h_m
            );
            validate_tint(params.thatch_tint)?;
            style.validate_strict()?;
        }
        (expected, got) => {
            bail!(
                "village variant `{}` family mismatch: expected {expected:?}, got {got:?}",
                input.building_id
            );
        }
    }

    Ok(VillageVariantPlan {
        building_id: input.building_id.clone(),
        spec,
    })
}

fn load_rule(rel_path: &str, entrypoint: &str) -> Result<LuauRuleSource> {
    let full = repo_root().join(rel_path);
    let src = std::fs::read_to_string(&full)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", full.display()));
    LuauRuleSource::new(rel_path, entrypoint, src)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn b4_bundled_settlement_luau_matches_rust_plan_on_snow_monastery_and_edge_seeds() -> Result<()> {
    let host = GenHost::new(GenLimits::default())?;
    let rule = load_rule("scripts/gen/settlement_default.luau", "plan_settlement")?;

    // 1. Real world fixture: examples/worlds/snow-monastery.world.json
    let world_text =
        std::fs::read_to_string(repo_root().join("examples/worlds/snow-monastery.world.json"))?;
    let world: WorldDesc = serde_json::from_str(&world_text)?;
    assert!(!world.settlements.is_empty());
    let s = &world.settlements[0];
    let road = world
        .roads
        .iter()
        .find(|r| r.id == s.along_road)
        .expect("pilgrim-path road");
    let kits_dir = repo_root().join("assets/kits");
    let input = build_settlement_input(s, road, &world.buildings, &kits_dir)?;

    let rust_plan = plan_settlement_rust(&input)?;
    let (raw_luau, trace): (SettlementPlanResult, _) =
        host.run_rule_traced(&rule, 0xCAFE_BABE_1234_5678, &input)?;
    let luau_plan = validate_settlement_plan(&input, raw_luau)?;

    assert_eq!(luau_plan, rust_plan);
    assert_eq!(luau_plan.requested, 9);
    assert_eq!(luau_plan.decisions.len(), 9);
    assert_eq!(trace.rule.rule_id, "scripts/gen/settlement_default.luau");
    assert_eq!(trace.rule.host_version.gen_host_version, GEN_HOST_VERSION);

    // 2. Mixed unknown_asset + missing_kit + u32::MAX seed wrap-around boundary test (D4).
    let mut buildings = BTreeMap::new();
    buildings.insert(
        "hall".into(),
        BuildingAssetSummary {
            id: "hall".into(),
            has_kit: true,
            footprint_m: Some([10.0, 6.0]),
            base_style_seed: u32::MAX - 5,
        },
    );
    buildings.insert(
        "barn".into(),
        BuildingAssetSummary {
            id: "barn".into(),
            has_kit: false,
            footprint_m: None,
            base_style_seed: 12,
        },
    );
    let edge_input = SettlementPlanInput {
        settlement_id: "edge-wrap".into(),
        count: 6,
        spacing_m: 14.5,
        default_setback_m: 3.5,
        settlement_seed: u32::MAX - 2,
        assets: vec!["hall".into(), "barn".into(), "ghost".into()],
        road: RoadSummary {
            id: "r".into(),
            points: vec![[-100.0, 0.0], [100.0, 0.0]],
            width_m: 4.0,
            total_length_m: 200.0,
            center_s_m: 100.0,
        },
        buildings,
    };

    let rust_edge = plan_settlement_rust(&edge_input)?;
    let raw_edge: SettlementPlanResult = host.run_rule(&rule, u64::MAX, &edge_input)?;
    let luau_edge = validate_settlement_plan(&edge_input, raw_edge)?;
    assert_eq!(luau_edge, rust_edge);

    // Confirm wrap_u32 matched Rust wrapping_add/wrapping_mul at k=0 and k=3.
    match &luau_edge.decisions[0] {
        SettlementDecision::Place { style_seed, .. } => {
            let expected = (u32::MAX - 5).wrapping_add(u32::MAX - 2);
            assert_eq!(*style_seed, expected);
        }
        other => panic!("expected Place at k=0, got {other:?}"),
    }
    match &luau_edge.decisions[1] {
        SettlementDecision::Skip { reason, .. } => {
            assert_eq!(*reason, SettlementSkipReason::MissingKit);
        }
        other => panic!("expected MissingKit at k=1, got {other:?}"),
    }
    match &luau_edge.decisions[2] {
        SettlementDecision::Skip { reason, .. } => {
            assert_eq!(*reason, SettlementSkipReason::UnknownAsset);
        }
        other => panic!("expected UnknownAsset at k=2, got {other:?}"),
    }
    // 3. Zero-count settlement: Luau returns empty table `{}` -> JSON `{}` -> empty Vec.
    let mut zero_input = edge_input;
    zero_input.count = 0;
    let rust_zero = plan_settlement_rust(&zero_input)?;
    let raw_zero: SettlementPlanResult = host.run_rule(&rule, 42, &zero_input)?;
    let luau_zero = validate_settlement_plan(&zero_input, raw_zero)?;
    assert_eq!(luau_zero, rust_zero);
    assert!(luau_zero.decisions.is_empty());

    Ok(())
}

#[test]
fn b4_settlement_validator_rejects_malformed_and_hostile_luau_plans() -> Result<()> {
    let host = GenHost::new(GenLimits::default())?;
    let mut buildings = BTreeMap::new();
    buildings.insert(
        "hall".into(),
        BuildingAssetSummary {
            id: "hall".into(),
            has_kit: true,
            footprint_m: Some([8.0, 6.0]),
            base_style_seed: 1,
        },
    );
    buildings.insert(
        "plain".into(),
        BuildingAssetSummary {
            id: "plain".into(),
            has_kit: false,
            footprint_m: None,
            base_style_seed: 2,
        },
    );
    let input = SettlementPlanInput {
        settlement_id: "s1".into(),
        count: 2,
        spacing_m: 16.0,
        default_setback_m: 3.0,
        settlement_seed: 9,
        assets: vec!["hall".into()],
        road: RoadSummary {
            id: "r1".into(),
            points: vec![[0.0, 0.0], [100.0, 0.0]],
            width_m: 4.0,
            total_length_m: 100.0,
            center_s_m: 50.0,
        },
        buildings,
    };

    // 1. Unknown field rejected at serde boundary (`deny_unknown_fields`).
    let extra_field = LuauRuleSource::new(
        "builtin:extra_field",
        "plan_settlement",
        r#"
local M = {}
function M.plan_settlement(input, _rng)
    return { status = "ok", settlement_id = input.settlement_id, decisions = {}, sneaky = 1 }
end
return M
"#,
    )?;
    assert!(
        host.run_rule::<_, SettlementPlanResult>(&extra_field, 1, &input)
            .is_err()
    );

    // 2. Hostile semantic cases fail closed in `validate_settlement_plan`.
    let hostile_cases: [(&str, &str); 6] = [
        (
            "wrong_settlement_id",
            r#"return { status = "ok", settlement_id = "other", decisions = {} }"#,
        ),
        (
            "duplicate_object_id",
            r#"
            local p = { kind = "place", instance_index = 0, object_id = "dup", asset_id = "hall",
                road_pos = { kind = "centered_slot", slot_index = 0, slot_count = 2, spacing_m = 16 },
                side = "left", setback_m = 3.0, facing = { kind = "toward_road" }, style_seed = 1 }
            return { status = "ok", settlement_id = input.settlement_id, decisions = { p, p } }
            "#,
        ),
        (
            "non_kit_building_placed",
            r#"
            return { status = "ok", settlement_id = input.settlement_id, decisions = {{
                kind = "place", instance_index = 0, object_id = "plain#0", asset_id = "plain",
                road_pos = { kind = "centered_slot", slot_index = 0, slot_count = 1, spacing_m = 16 },
                side = "left", setback_m = 3.0, facing = { kind = "toward_road" }, style_seed = 1
            }}}
            "#,
        ),
        (
            "slot_index_oob",
            r#"
            return { status = "ok", settlement_id = input.settlement_id, decisions = {{
                kind = "place", instance_index = 0, object_id = "hall#0", asset_id = "hall",
                road_pos = { kind = "centered_slot", slot_index = 2, slot_count = 2, spacing_m = 16 },
                side = "left", setback_m = 3.0, facing = { kind = "toward_road" }, style_seed = 1
            }}}
            "#,
        ),
        (
            "negative_setback",
            r#"
            return { status = "ok", settlement_id = input.settlement_id, decisions = {{
                kind = "place", instance_index = 0, object_id = "hall#0", asset_id = "hall",
                road_pos = { kind = "along_m", s_m = 10.0 },
                side = "right", setback_m = -2.0, facing = { kind = "away_from_road" }, style_seed = 1
            }}}
            "#,
        ),
        (
            "explicit_reject",
            r#"return { status = "reject", reason = "blocked by rule" }"#,
        ),
    ];

    for (name, body) in hostile_cases {
        let src = format!("local M = {{}}\nfunction M.plan_settlement(input, _rng)\n{body}\nend\nreturn M");
        let rule = LuauRuleSource::new(format!("builtin:{name}"), "plan_settlement", src)?;
        let raw: SettlementPlanResult = host.run_rule(&rule, 1, &input)?;
        assert!(
            validate_settlement_plan(&input, raw).is_err(),
            "hostile case `{name}` must fail validation"
        );
    }

    // 3. Empty assets list with count > 0 must reject in bundled rule & validator.
    let bundled = load_rule("scripts/gen/settlement_default.luau", "plan_settlement")?;
    let mut empty_assets = input;
    empty_assets.assets.clear();
    let raw: SettlementPlanResult = host.run_rule(&bundled, 1, &empty_assets)?;
    assert!(matches!(raw, SettlementPlanResult::Reject { .. }));
    assert!(validate_settlement_plan(&empty_assets, raw).is_err());

    Ok(())
}

#[test]
fn b5_bundled_village_variant_luau_matches_rust_and_golden_glb_hashes() -> Result<()> {
    let host = GenHost::new(GenLimits::default())?;
    let rule = load_rule(
        "scripts/gen/village_variant_default.luau",
        "plan_village_variant",
    )?;

    // 1. Verify VillageStyleSpec::sanitized matches BuildingStyle::sanitized on normal & hostile values.
    let hostile_bs = BuildingStyle {
        sag_m: f32::NAN,
        lean_deg: 99.0,
        timber_jitter_m: -1.0,
        timber_count_scale: 0.01,
        overhang_m: f32::INFINITY,
        thatch_thickness_m: 1.5,
        thatch_edge_noise: -0.2,
        moss: 2.0,
        bevel_m: 0.5,
        plaster_tint_jitter: 0.9,
        plaster_wall_variation: f32::NEG_INFINITY,
        seed: 77,
    };
    let spec_sanitized = VillageStyleSpec::from(&hostile_bs).sanitized();
    let bs_sanitized = hostile_bs.sanitized();
    assert_eq!(BuildingStyle::from(&spec_sanitized), bs_sanitized);

    // 2. Verify all Tudor (v0..v5) and Cottage (v0..v4) variants match Rust planner under default
    //    and weathered BuildingStyle, and match the live village_gen recipes + golden GLB hashes.
    let weathered = BuildingStyle {
        sag_m: 0.14,
        lean_deg: 1.6,
        timber_jitter_m: 0.04,
        timber_count_scale: 1.5,
        overhang_m: 0.18,
        thatch_thickness_m: 0.2,
        thatch_edge_noise: 0.2,
        moss: 0.6,
        bevel_m: 0.02,
        plaster_tint_jitter: 0.12,
        plaster_wall_variation: 0.08,
        seed: 7,
    };

    let gold_tudor = [
        "sha256:06541e8c1605d069133785a66d084d5d7f09d44f127db13e2d34ab7266b1aa61",
        "sha256:9e694de3b286f1899dc76c7e327e6ddcd744b0b10d5afb12980325e1f3357611",
        "sha256:36593bc227526e2da36875ee209f9cba1886658b304e95eef50d177b624fec4a",
    ];
    let gold_cottage = [
        "sha256:a2d7017e069cc18c357a4f93ac4bab401ed0e79143ff26bfac296d7101659bb1",
        "sha256:2b8affc27bc7d26790f03c099cbbf0d24351f29697f9c31da329d97979928091",
    ];

    for style in [&BuildingStyle::default(), &weathered] {
        for variant in 0..6u8 {
            let input = VillageVariantInput {
                building_id: format!("tudor-{variant}"),
                family: VillageFamily::TudorHouse,
                variant,
                base_style: VillageStyleSpec::from(style),
            };
            let rust_plan = plan_village_variant_rust(&input);
            let raw: VillageVariantResult = host.run_rule(&rule, 100 + u64::from(variant), &input)?;
            let luau_plan = validate_village_variant_plan(&input, raw)?;
            assert_eq!(luau_plan, rust_plan);

            // Cross-check structural params against actual `village_gen::preset_tudor_house_styled`.
            let recipe = preset_tudor_house_styled(variant, style);
            let VillageVariantSpec::TudorHouse { params, style: out_style } = &luau_plan.spec else {
                unreachable!()
            };
            assert_eq!(recipe.name, params.recipe_name);
            assert_eq!(BuildingStyle::from(out_style), style.sanitized());
            assert_eq!(
                recipe.parts.iter().any(|p| p.id == "gable_finial_post"),
                params.gable_accent == TudorGableAccent::FinialDormerWindow
            );
            assert_eq!(
                recipe.parts.iter().any(|p| p.id.starts_with("gf_win_front_l")),
                params.ground_window_layout == TudorGroundWindowLayout::TwinFlanking
            );
            if style.is_identity() {
                let door = recipe
                    .parts
                    .iter()
                    .find(|p| p.id == "front_door_panel")
                    .expect("front_door_panel");
                assert!(
                    (door.pos[0] - params.door_layout.door_x()).abs() < 1e-3,
                    "v={variant}: door_x mismatch: {} vs {}",
                    door.pos[0],
                    params.door_layout.door_x()
                );
                let chim = recipe
                    .sockets
                    .iter()
                    .find(|s| s.name == "chimney_top")
                    .expect("chimney_top socket");
                assert_eq!(chim.pos[0].signum(), params.chimney_side.sign());
                if variant < 3 {
                    assert_eq!(
                        build_glb(&preset_tudor_house(variant))?.sha256,
                        gold_tudor[variant as usize]
                    );
                }
            }
        }

        for variant in 0..4u8 {
            let input = VillageVariantInput {
                building_id: format!("cottage-{variant}"),
                family: VillageFamily::ThatchedCottage,
                variant,
                base_style: VillageStyleSpec::from(style),
            };
            let rust_plan = plan_village_variant_rust(&input);
            let raw: VillageVariantResult = host.run_rule(&rule, 200 + u64::from(variant), &input)?;
            let luau_plan = validate_village_variant_plan(&input, raw)?;
            assert_eq!(luau_plan, rust_plan);

            let recipe = preset_thatched_cottage_styled(variant, style);
            let VillageVariantSpec::ThatchedCottage { params, style: out_style } = &luau_plan.spec
            else {
                unreachable!()
            };
            assert_eq!(recipe.name, params.recipe_name);
            assert_eq!(BuildingStyle::from(out_style), style.sanitized());
            if style.is_identity() {
                let chim = recipe
                    .sockets
                    .iter()
                    .find(|s| s.name == "chimney_top")
                    .expect("chimney_top socket");
                assert_eq!(chim.pos[0].signum(), params.chimney_side.sign());
                if variant < 2 {
                    assert_eq!(
                        build_glb(&preset_thatched_cottage(variant))?.sha256,
                        gold_cottage[variant as usize]
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn b5_village_variant_validator_rejects_cross_family_and_oob_specs() -> Result<()> {
    let host = GenHost::new(GenLimits::default())?;
    let input = VillageVariantInput {
        building_id: "tudor-tavern".into(),
        family: VillageFamily::TudorHouse,
        variant: 0,
        base_style: VillageStyleSpec::from(&BuildingStyle::default()),
    };

    let hostile_cases: [(&str, &str); 6] = [
        (
            "cross_family",
            r#"
            return { status = "ok", spec = {
                kind = "thatched_cottage",
                params = {
                    recipe_name = "thatched_cottage_v0", width_m = 5.4, depth_m = 4.2,
                    plinth_h_m = 0.48, wall_h_m = 1.92, gable_h_m = 2.2,
                    chimney_side = "right", thatch_tint = { kind = "default" }, seed_base = 1400
                },
                style = input.base_style
            }}
            "#,
        ),
        (
            "oob_width",
            r#"
            return { status = "ok", spec = {
                kind = "tudor_house",
                params = {
                    recipe_name = "tudor_house_v0", width_m = 1.0, depth_m = 5.2,
                    plinth_h_m = 0.72, ground_floor_h_m = 2.45, upper_floor_h_m = 2.30,
                    gable_h_m = 2.35, jetty_overhang_m = 0.1, chimney_side = "right",
                    door_layout = "center", gable_accent = "standard_attic_window",
                    ground_window_layout = "twin_flanking", plaster_tint = { kind = "default" },
                    seed_base = 1100
                },
                style = input.base_style
            }}
            "#,
        ),
        (
            "oob_jetty",
            r#"
            return { status = "ok", spec = {
                kind = "tudor_house",
                params = {
                    recipe_name = "tudor_house_v0", width_m = 5.0, depth_m = 5.0,
                    plinth_h_m = 0.72, ground_floor_h_m = 2.45, upper_floor_h_m = 2.30,
                    gable_h_m = 2.35, jetty_overhang_m = 1.5, chimney_side = "right",
                    door_layout = "center", gable_accent = "standard_attic_window",
                    ground_window_layout = "twin_flanking", plaster_tint = { kind = "default" },
                    seed_base = 1100
                },
                style = input.base_style
            }}
            "#,
        ),
        (
            "bad_recipe_name",
            r#"
            return { status = "ok", spec = {
                kind = "tudor_house",
                params = {
                    recipe_name = "../escape", width_m = 6.2, depth_m = 5.2,
                    plinth_h_m = 0.72, ground_floor_h_m = 2.45, upper_floor_h_m = 2.30,
                    gable_h_m = 2.35, jetty_overhang_m = 0.35, chimney_side = "right",
                    door_layout = "center", gable_accent = "standard_attic_window",
                    ground_window_layout = "twin_flanking", plaster_tint = { kind = "default" },
                    seed_base = 1100
                },
                style = input.base_style
            }}
            "#,
        ),
        (
            "oob_tint",
            r#"
            return { status = "ok", spec = {
                kind = "tudor_house",
                params = {
                    recipe_name = "tudor_house_v0", width_m = 6.2, depth_m = 5.2,
                    plinth_h_m = 0.72, ground_floor_h_m = 2.45, upper_floor_h_m = 2.30,
                    gable_h_m = 2.35, jetty_overhang_m = 0.35, chimney_side = "right",
                    door_layout = "center", gable_accent = "standard_attic_window",
                    ground_window_layout = "twin_flanking",
                    plaster_tint = { kind = "rgb", rgb = { 3.5, 1.0, 1.0 } },
                    seed_base = 1100
                },
                style = input.base_style
            }}
            "#,
        ),
        (
            "oob_style_sag",
            r#"
            local bad_style = {
                sag_m = 5.0, lean_deg = 0, timber_jitter_m = 0, timber_count_scale = 1.0,
                overhang_m = 0, thatch_thickness_m = 0, thatch_edge_noise = 0, moss = 0,
                bevel_m = 0, plaster_tint_jitter = 0, plaster_wall_variation = 0, seed = 0
            }
            return { status = "ok", spec = {
                kind = "tudor_house",
                params = {
                    recipe_name = "tudor_house_v0", width_m = 6.2, depth_m = 5.2,
                    plinth_h_m = 0.72, ground_floor_h_m = 2.45, upper_floor_h_m = 2.30,
                    gable_h_m = 2.35, jetty_overhang_m = 0.35, chimney_side = "right",
                    door_layout = "center", gable_accent = "standard_attic_window",
                    ground_window_layout = "twin_flanking", plaster_tint = { kind = "default" },
                    seed_base = 1100
                },
                style = bad_style
            }}
            "#,
        ),
    ];

    for (name, body) in hostile_cases {
        let src = format!(
            "local M = {{}}\nfunction M.plan_village_variant(input, _rng)\n{body}\nend\nreturn M"
        );
        let rule = LuauRuleSource::new(format!("builtin:{name}"), "plan_village_variant", src)?;
        let raw: VillageVariantResult = host.run_rule(&rule, 1, &input)?;
        assert!(
            validate_village_variant_plan(&input, raw).is_err(),
            "hostile B5 case `{name}` must fail validation"
        );
    }
    Ok(())
}

#[test]
fn wbc_stage_key_sensitivity_early_cutoff_and_two_thread_determinism() -> Result<()> {
    let host = GenHost::new(GenLimits::default())?;
    let s_rule_a = load_rule("scripts/gen/settlement_default.luau", "plan_settlement")?;
    let s_rule_b = LuauRuleSource::new(
        "scripts/gen/settlement_default.luau",
        "plan_settlement",
        format!("{}\n-- 1-byte comment edit for early cutoff test\n", s_rule_a.source),
    )?;
    assert_ne!(
        s_rule_a.rule_ref.content_sha256,
        s_rule_b.rule_ref.content_sha256
    );

    let v_rule_a = load_rule(
        "scripts/gen/village_variant_default.luau",
        "plan_village_variant",
    )?;
    let v_rule_b = LuauRuleSource::new(
        "scripts/gen/village_variant_default.luau",
        "plan_village_variant",
        format!("{}\n-- comment edit\n", v_rule_a.source),
    )?;
    assert_ne!(
        v_rule_a.rule_ref.content_sha256,
        v_rule_b.rule_ref.content_sha256
    );

    let mut buildings = BTreeMap::new();
    buildings.insert(
        "hall".into(),
        BuildingAssetSummary {
            id: "hall".into(),
            has_kit: true,
            footprint_m: Some([12.0, 7.5]),
            base_style_seed: 7,
        },
    );
    let s_payload = SettlementPlanInput {
        settlement_id: "monastery".into(),
        count: 3,
        spacing_m: 28.0,
        default_setback_m: 5.0,
        settlement_seed: 41,
        assets: vec!["hall".into()],
        road: RoadSummary {
            id: "pilgrim-path".into(),
            points: vec![[0.0, 0.0], [200.0, 0.0]],
            width_m: 4.0,
            total_length_m: 200.0,
            center_s_m: 100.0,
        },
        buildings,
    };
    let v_payload = VillageVariantInput {
        building_id: "tudor-tavern".into(),
        family: VillageFamily::TudorHouse,
        variant: 1,
        base_style: VillageStyleSpec::from(&BuildingStyle::default()),
    };

    let code_key = "wbc-code-key-agf-wb-gen-v1";
    let os_arch = (std::env::consts::OS.to_string(), std::env::consts::ARCH.to_string());
    let full_u64_seed = (MAX_SAFE_LUAU_INT as u64) + 123_456_789;

    // 1. 1-byte Luau comment edit -> stage block_key changes (miss), downstream plan_digest identical (early cutoff!).
    let s_in_a = SettlementStageInput {
        rule: s_rule_a.rule_ref.clone(),
        seed: full_u64_seed,
        limits: host.limits(),
        os_arch: os_arch.clone(),
        payload: s_payload.clone(),
    };
    let s_in_b = SettlementStageInput {
        rule: s_rule_b.rule_ref.clone(),
        ..s_in_a.clone()
    };
    let s_key_a = canonical_stage_block_key(code_key, "gen-settlement", &s_in_a).unwrap();
    let s_key_b = canonical_stage_block_key(code_key, "gen-settlement", &s_in_b).unwrap();
    assert_ne!(s_key_a, s_key_b, "rule SHA-256 edit must miss gen-settlement");

    let s_plan_a = validate_settlement_plan(&s_payload, host.run_rule(&s_rule_a, full_u64_seed, &s_payload)?)?;
    let s_plan_b = validate_settlement_plan(&s_payload, host.run_rule(&s_rule_b, full_u64_seed, &s_payload)?)?;
    assert_eq!(
        plan_content_digest(&s_plan_a),
        plan_content_digest(&s_plan_b),
        "early cutoff: identical validated SettlementPlan keeps downstream digest identical"
    );

    // Same for gen-village-variant.
    let v_in_a = VillageVariantStageInput {
        rule: v_rule_a.rule_ref.clone(),
        seed: full_u64_seed,
        limits: host.limits(),
        os_arch: os_arch.clone(),
        payload: v_payload.clone(),
    };
    let v_in_b = VillageVariantStageInput {
        rule: v_rule_b.rule_ref.clone(),
        ..v_in_a.clone()
    };
    assert_ne!(
        canonical_stage_block_key(code_key, "gen-village-variant", &v_in_a),
        canonical_stage_block_key(code_key, "gen-village-variant", &v_in_b),
    );
    let v_plan_a = validate_village_variant_plan(&v_payload, host.run_rule(&v_rule_a, full_u64_seed, &v_payload)?)?;
    let v_plan_b = validate_village_variant_plan(&v_payload, host.run_rule(&v_rule_b, full_u64_seed, &v_payload)?)?;
    assert_eq!(
        plan_content_digest(&v_plan_a),
        plan_content_digest(&v_plan_b),
        "early cutoff: identical validated VillageVariantPlan keeps downstream digest identical"
    );

    // 2. Host version bump, seed change, and limits change all invalidate stage block_key.
    let mut bumped_host = s_in_a.clone();
    bumped_host.rule.host_version = ScriptHostVersion {
        gen_host_version: "rge-script-gen/0.2".into(),
        ..ScriptHostVersion::current()
    };
    assert_ne!(
        Some(s_key_a.clone()),
        canonical_stage_block_key(code_key, "gen-settlement", &bumped_host)
    );

    let mut diff_seed = s_in_a.clone();
    diff_seed.seed ^= 1;
    assert_ne!(
        Some(s_key_a.clone()),
        canonical_stage_block_key(code_key, "gen-settlement", &diff_seed)
    );

    let mut diff_limits = s_in_a.clone();
    diff_limits.limits.max_interrupt_steps += 1;
    assert_ne!(
        Some(s_key_a),
        canonical_stage_block_key(code_key, "gen-settlement", &diff_limits)
    );

    // 3. NaN in input refuses to produce a cache key (WBC contract).
    let mut nan_input = v_in_a.clone();
    nan_input.payload.base_style.sag_m = f64::NAN;
    assert!(canonical_stage_block_key(code_key, "gen-village-variant", &nan_input).is_none());

    // 4. WBC D6: same Input computed concurrently on two threads is byte-identical.
    let (t1, t2) = std::thread::scope(|scope| {
        let run = || -> (String, String) {
            let h = GenHost::new(GenLimits::default()).unwrap();
            let sp = validate_settlement_plan(
                &s_payload,
                h.run_rule(&s_rule_a, full_u64_seed, &s_payload).unwrap(),
            )
            .unwrap();
            let vp = validate_village_variant_plan(
                &v_payload,
                h.run_rule(&v_rule_a, full_u64_seed, &v_payload).unwrap(),
            )
            .unwrap();
            (
                canonical_json_no_nan(&sp).unwrap(),
                canonical_json_no_nan(&vp).unwrap(),
            )
        };
        let a = scope.spawn(run);
        let b = scope.spawn(run);
        (a.join().unwrap(), b.join().unwrap())
    });
    assert_eq!(t1, t2);
    assert!(!t1.0.is_empty() && !t1.1.is_empty());

    // 5. D4: verify raw u64 in payload JSON is still rejected even when stage seed is full u64.
    let raw_u64_probe = json!({ "bad_u64": (MAX_SAFE_LUAU_INT as u64) + 1 });
    assert!(
        host.run_rule::<_, Value>(&s_rule_a, full_u64_seed, &raw_u64_probe)
            .is_err()
    );

    Ok(())
}

#[test]
fn d3_exact_f32_passthrough_accepts_author_floats_and_rejects_luau_arithmetic() -> Result<()> {
    // 1. Primitive predicate checks.
    for ok_f32 in [0.0_f32, -0.0, 0.14, 0.65, 3.2, 14.3, 1.6, 0.04, 1.5, 0.18, 0.2, 0.6, 0.02, 0.12, 0.08] {
        let v = f64::from(ok_f32);
        assert!(is_exact_f32(v), "f64::from({ok_f32}_f32) must pass D3");
        assert_eq!(checked_d3_exact_f32(v, "ok")?.to_bits(), ok_f32.to_bits());
    }
    for bad_f64 in [0.1_f64, 0.14, 0.65, 3.1, 3.2, 10.3, std::f64::consts::PI, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(!is_exact_f32(bad_f64), "{bad_f64:?} must fail D3");
        assert!(checked_d3_exact_f32(bad_f64, "bad").is_err());
    }

    let host = GenHost::new(GenLimits::default())?;

    // 2. B4 Settlement: author-given non-dyadic f32 values passed through Luau unchanged -> ACCEPT.
    let mut buildings = BTreeMap::new();
    buildings.insert(
        "hall".into(),
        BuildingAssetSummary {
            id: "hall".into(),
            has_kit: true,
            footprint_m: Some([8.0, 6.0]),
            base_style_seed: 1,
        },
    );
    let input = SettlementPlanInput {
        settlement_id: "d3-probe".into(),
        count: 1,
        spacing_m: 14.3_f32,
        default_setback_m: 3.2_f32,
        settlement_seed: 7,
        assets: vec!["hall".into()],
        road: RoadSummary {
            id: "r1".into(),
            points: vec![[0.0, 0.0], [100.0, 0.0]],
            width_m: 4.0,
            total_length_m: 100.0,
            center_s_m: 42.3_f32,
        },
        buildings,
    };

    let accept_along_and_rad = LuauRuleSource::new(
        "builtin:d3_accept_settlement",
        "plan_settlement",
        r#"
local M = {}
function M.plan_settlement(input, _rng)
    return {
        status = "ok",
        settlement_id = input.settlement_id,
        decisions = {{
            kind = "place",
            instance_index = 0,
            object_id = "hall#0",
            asset_id = "hall",
            road_pos = { kind = "along_m", s_m = input.road.center_s_m },
            side = "left",
            setback_m = input.default_setback_m,
            facing = { kind = "custom_yaw", yaw = { kind = "rad", rad = 0.5 } },
            style_seed = 1,
        }}
    }
end
return M
"#,
    )?;
    let raw_ok: SettlementPlanResult = host.run_rule(&accept_along_and_rad, 1, &input)?;
    let validated_ok = validate_settlement_plan(&input, raw_ok)?;
    assert_eq!(validated_ok.decisions.len(), 1);

    // 3. B4 Settlement D3 REJECT cases: AngleSpec::Rad, AlongM, setback_m, CenteredSlot.spacing_m.
    let reject_settlement_cases: [(&str, &str); 4] = [
        (
            "d3_reject_angle_rad",
            r#"
            return { status = "ok", settlement_id = input.settlement_id, decisions = {{
                kind = "place", instance_index = 0, object_id = "hall#0", asset_id = "hall",
                road_pos = { kind = "along_m", s_m = input.road.center_s_m },
                side = "left", setback_m = input.default_setback_m,
                facing = { kind = "custom_yaw", yaw = { kind = "rad", rad = 0.65 } }, style_seed = 1
            }}}
            "#,
        ),
        (
            "d3_reject_along_m_arith",
            r#"
            return { status = "ok", settlement_id = input.settlement_id, decisions = {{
                kind = "place", instance_index = 0, object_id = "hall#0", asset_id = "hall",
                road_pos = { kind = "along_m", s_m = input.road.center_s_m + 0.1 },
                side = "left", setback_m = input.default_setback_m,
                facing = { kind = "toward_road" }, style_seed = 1
            }}}
            "#,
        ),
        (
            "d3_reject_setback_arith",
            r#"
            return { status = "ok", settlement_id = input.settlement_id, decisions = {{
                kind = "place", instance_index = 0, object_id = "hall#0", asset_id = "hall",
                road_pos = { kind = "centered_slot", slot_index = 0, slot_count = 1, spacing_m = input.spacing_m },
                side = "left", setback_m = input.default_setback_m + 0.1,
                facing = { kind = "toward_road" }, style_seed = 1
            }}}
            "#,
        ),
        (
            "d3_reject_spacing_arith",
            r#"
            return { status = "ok", settlement_id = input.settlement_id, decisions = {{
                kind = "place", instance_index = 0, object_id = "hall#0", asset_id = "hall",
                road_pos = { kind = "centered_slot", slot_index = 0, slot_count = 1, spacing_m = input.spacing_m + 0.1 },
                side = "left", setback_m = input.default_setback_m,
                facing = { kind = "toward_road" }, style_seed = 1
            }}}
            "#,
        ),
    ];
    for (name, body) in reject_settlement_cases {
        let src = format!("local M = {{}}\nfunction M.plan_settlement(input, _rng)\n{body}\nend\nreturn M");
        let rule = LuauRuleSource::new(format!("builtin:{name}"), "plan_settlement", src)?;
        let raw: SettlementPlanResult = host.run_rule(&rule, 1, &input)?;
        let err = validate_settlement_plan(&input, raw)
            .expect_err(&format!("D3 case `{name}` must be rejected"));
        assert!(
            format!("{err:#}").contains("D3 exact-f32"),
            "case `{name}` expected D3 error, got: {err:#}"
        );
    }

    // 4. B5 VillageStyleSpec: every one of the 11 float fields rejects Luau arithmetic under D3.
    let weathered = BuildingStyle {
        sag_m: 0.14,
        lean_deg: 1.6,
        timber_jitter_m: 0.04,
        timber_count_scale: 1.5,
        overhang_m: 0.18,
        thatch_thickness_m: 0.2,
        thatch_edge_noise: 0.2,
        moss: 0.6,
        bevel_m: 0.02,
        plaster_tint_jitter: 0.12,
        plaster_wall_variation: 0.08,
        seed: 7,
    };
    let v_input = VillageVariantInput {
        building_id: "tudor-d3".into(),
        family: VillageFamily::TudorHouse,
        variant: 0,
        base_style: VillageStyleSpec::from(&weathered),
    };
    let style_fields = [
        "sag_m",
        "lean_deg",
        "timber_jitter_m",
        "timber_count_scale",
        "overhang_m",
        "thatch_thickness_m",
        "thatch_edge_noise",
        "moss",
        "bevel_m",
        "plaster_tint_jitter",
        "plaster_wall_variation",
    ];
    for field in style_fields {
        let src = format!(
            r#"
local M = {{}}
function M.plan_village_variant(input, _rng)
    local st = {{
        sag_m = input.base_style.sag_m,
        lean_deg = input.base_style.lean_deg,
        timber_jitter_m = input.base_style.timber_jitter_m,
        timber_count_scale = input.base_style.timber_count_scale,
        overhang_m = input.base_style.overhang_m,
        thatch_thickness_m = input.base_style.thatch_thickness_m,
        thatch_edge_noise = input.base_style.thatch_edge_noise,
        moss = input.base_style.moss,
        bevel_m = input.base_style.bevel_m,
        plaster_tint_jitter = input.base_style.plaster_tint_jitter,
        plaster_wall_variation = input.base_style.plaster_wall_variation,
        seed = input.base_style.seed,
    }}
    st.{field} = st.{field} + 0.01
    return {{
        status = "ok",
        spec = {{
            kind = "tudor_house",
            params = {{
                recipe_name = "tudor_house_v0", width_m = 6.2, depth_m = 5.2,
                plinth_h_m = 0.72, ground_floor_h_m = 2.45, upper_floor_h_m = 2.30,
                gable_h_m = 2.35, jetty_overhang_m = 0.35, chimney_side = "right",
                door_layout = "center", gable_accent = "standard_attic_window",
                ground_window_layout = "twin_flanking", plaster_tint = {{ kind = "default" }},
                seed_base = 1100
            }},
            style = st,
        }}
    }}
end
return M
"#
        );
        let rule = LuauRuleSource::new(
            format!("builtin:d3_reject_style_{field}"),
            "plan_village_variant",
            src,
        )?;
        let raw: VillageVariantResult = host.run_rule(&rule, 1, &v_input)?;
        let err = validate_village_variant_plan(&v_input, raw)
            .expect_err(&format!("D3 VillageStyleSpec.{field} arithmetic must be rejected"));
        let msg = format!("{err:#}");
        assert!(
            msg.contains("D3 exact-f32") && msg.contains(field),
            "expected D3 error naming `{field}`, got: {msg}"
        );
    }

    Ok(())
}
