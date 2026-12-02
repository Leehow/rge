//! Offline world-generation Luau planning contracts, strict ARCH-M3B D3 validators,
//! dual-path switches with reject-and-fallback to Rust, WBC stage-key canonicalization,
//! and pure road-polyline helpers (ARCH-M3B B3–B5).
//!
//! Boundary invariant (ARCH-M3B D2 / WBC R1):
//! - Structured so that once WBC 0005 stage crates land on `claude/realism-2`, `road` lifts into
//!   `agf-wb-ground::road` and the DTOs, validators, and stage-key helpers lift into `agf-wb-gen`.
//! - Default execution path is [`GenRuleSwitch::RustDefault`]: pure Rust, zero `GenHost`
//!   instantiation, bit-for-bit identical to the legacy settlement and village builders.
//! - D3 ruling (coordinator 16:43Z): floats returned from Luau (`AngleSpec::Rad`,
//!   `RoadPosSpec::AlongM`, `RoadPosSpec::CenteredSlot::spacing_m`, `setback_m`, and every
//!   `VillageStyleSpec` float field) may only pass through author-given values unchanged with no
//!   arithmetic in Luau. Rust checks `(v as f32) as f64 == v` (and finiteness) on the raw `f64`
//!   before narrowing to `f32`; any violation rejects the Luau plan and falls back to Rust.

use agf_wb_kit::building_style::BuildingStyle;
use agf_assets::mesh_gen::MeshRecipe;
use agf_assets::village_gen::{self, ThatchParams, TintSpec, TudorParams, VillageFamily};
use agf_assets::world::{BuildingDesc, RoadDesc, SettlementDesc};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

/// Hard upper bound on decisions emitted by a single settlement plan.
pub const MAX_SETTLEMENT_DECISIONS_HARD_CAP: usize = 4096;

/// Repo-relative rule ID for the bundled B4 roadside settlement Luau rule.
pub const BUNDLED_SETTLEMENT_RULE_ID: &str = "scripts/gen/settlement_default.luau";
/// Exported Luau entrypoint for the bundled B4 settlement rule.
pub const BUNDLED_SETTLEMENT_ENTRYPOINT: &str = "plan_settlement";
/// Bundled B4 settlement Luau rule source.
pub const BUNDLED_SETTLEMENT_RULE_SOURCE: &str =
    include_str!("../../../scripts/gen/settlement_default.luau");

/// Repo-relative rule ID for the bundled B5 village variant Luau rule.
pub const BUNDLED_VILLAGE_VARIANT_RULE_ID: &str = "scripts/gen/village_variant_default.luau";
/// Exported Luau entrypoint for the bundled B5 village variant rule.
pub const BUNDLED_VILLAGE_VARIANT_ENTRYPOINT: &str = "plan_village_variant";
/// Bundled B5 village variant Luau rule source.
pub const BUNDLED_VILLAGE_VARIANT_RULE_SOURCE: &str =
    include_str!("../../../scripts/gen/village_variant_default.luau");

/// Lowercase 64-hex SHA-256 digest of raw bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// ARCH-M3B D3 exact-`f32` predicate: true iff `v` is finite and `(v as f32) as f64 == v`.
///
/// Any `f32` author value serialized to JSON and passed through Luau unchanged arrives back as
/// `f64::from(x_f32)`, which always satisfies this predicate. Any Luau arithmetic or non-`f32`
/// `f64` literal fails it and is rejected.
#[inline]
pub fn is_d3_exact_f32(v: f64) -> bool {
    v.is_finite() && ((v as f32) as f64) == v
}

/// Enforce ARCH-M3B D3 exact-`f32` pass-through on a raw `f64` returned from Luau and narrow to
/// `f32`.
pub fn check_d3_exact_f32(v: f64, field: &str) -> Result<f32> {
    ensure!(
        is_d3_exact_f32(v),
        "D3 exact-f32 violation on `{field}`: value {v:?} fails `(v as f32) as f64 == v` \
         (floats returned from Luau must pass through author-given values unchanged without arithmetic)"
    );
    Ok(v as f32)
}

/// Deserialize a sequence that may arrive from Luau as an empty table (`{}` -> JSON `{}`).
/// Rejects non-empty maps so malformed tables still fail closed.
pub fn deserialize_luau_vec<'de, D, T>(deserializer: D) -> std::result::Result<Vec<T>, D::Error>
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

// ---------------------------------------------------------------------------
// Pure road-polyline kernel (ready to lift into `agf-wb-ground::road`)
// ---------------------------------------------------------------------------

pub mod road {
    use glam::Vec2;

    /// Total arc length (m) along a 2D road polyline.
    pub fn road_total_length(points: &[[f32; 2]]) -> f32 {
        points
            .windows(2)
            .map(|w| Vec2::from(w[0]).distance(Vec2::from(w[1])))
            .sum()
    }

    /// Nearest arc-length parameter `s` (m) on `points` to 2D point `p`.
    pub fn road_nearest_s(points: &[[f32; 2]], p: [f32; 2]) -> f32 {
        let p = Vec2::from(p);
        let (mut best, mut best_s, mut acc) = (f32::INFINITY, 0.0_f32, 0.0_f32);
        for w in points.windows(2) {
            let a = Vec2::from(w[0]);
            let b = Vec2::from(w[1]);
            let d = b - a;
            let l = d.length().max(1e-6);
            let t = ((p - a).dot(d) / (l * l)).clamp(0.0, 1.0);
            let q = a + d * t;
            if q.distance(p) < best {
                best = q.distance(p);
                best_s = acc + t * l;
            }
            acc += l;
        }
        best_s
    }

    /// Position and unit tangent `(pos, tangent)` at arc length `s` (m) along `points`.
    pub fn road_frame(points: &[[f32; 2]], s: f32) -> (Vec2, Vec2) {
        let mut acc = 0.0_f32;
        let last_idx = points.len().saturating_sub(2);
        for (idx, w) in points.windows(2).enumerate() {
            let a = Vec2::from(w[0]);
            let b = Vec2::from(w[1]);
            let l = a.distance(b);
            if acc + l >= s || idx == last_idx {
                let t = ((s - acc) / l.max(1e-6)).clamp(0.0, 1.0);
                return (a.lerp(b, t), (b - a).normalize_or(Vec2::X));
            }
            acc += l;
        }
        (
            points.first().copied().map(Vec2::from).unwrap_or(Vec2::ZERO),
            Vec2::X,
        )
    }
}

// ---------------------------------------------------------------------------
// Dual-path rule switch & provenance
// ---------------------------------------------------------------------------

/// Configuration for a single offline Luau generation rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldGenLuauRule {
    pub rule_id: String,
    pub entrypoint: String,
    pub source: Arc<str>,
    pub seed: u64,
    pub memory_limit_bytes: usize,
    pub max_interrupt_steps: u64,
}

impl WorldGenLuauRule {
    pub fn new(
        rule_id: impl Into<String>,
        entrypoint: impl Into<String>,
        source: impl Into<Arc<str>>,
        seed: u64,
    ) -> Self {
        Self {
            rule_id: rule_id.into(),
            entrypoint: entrypoint.into(),
            source: source.into(),
            seed,
            memory_limit_bytes: 16 * 1024 * 1024,
            max_interrupt_steps: 500_000,
        }
    }

    /// Bundled B4 roadside settlement rule equivalent to [`plan_settlement_rust`].
    pub fn bundled_settlement(seed: u64) -> Self {
        Self::new(
            BUNDLED_SETTLEMENT_RULE_ID,
            BUNDLED_SETTLEMENT_ENTRYPOINT,
            BUNDLED_SETTLEMENT_RULE_SOURCE,
            seed,
        )
    }

    /// Bundled B5 village variant rule equivalent to [`plan_village_variant_rust`].
    pub fn bundled_village_variant(seed: u64) -> Self {
        Self::new(
            BUNDLED_VILLAGE_VARIANT_RULE_ID,
            BUNDLED_VILLAGE_VARIANT_ENTRYPOINT,
            BUNDLED_VILLAGE_VARIANT_RULE_SOURCE,
            seed,
        )
    }
}

/// Dual-path switch for a world-generation stage.
///
/// Default is [`GenRuleSwitch::RustDefault`]. When [`GenRuleSwitch::Luau`] is selected, any
/// D3 exact-`f32` violation, schema/validator rejection, or sandbox failure rejects the Luau
/// output cleanly and falls back to the pure Rust default planner.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum GenRuleSwitch {
    #[default]
    RustDefault,
    Luau(WorldGenLuauRule),
}

/// Per-domain offline generation rule switches for world builds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorldGenRules {
    pub settlement: GenRuleSwitch,
    pub village_variant: GenRuleSwitch,
}

/// Provenance trace recorded for every B3–B5 planning invocation (ARCH-M3B D6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenRuleProvenance {
    /// `"rust_default"`, `"luau"`, or `"rust_fallback"`.
    pub backend: String,
    pub rule_id: String,
    pub entrypoint: String,
    pub content_sha256: String,
    pub gen_host_version: String,
    pub seed: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_reason: Option<String>,
}

impl GenRuleProvenance {
    pub fn rust_default(rule_id: &str, entrypoint: &str) -> Self {
        Self {
            backend: "rust_default".to_string(),
            rule_id: rule_id.to_string(),
            entrypoint: entrypoint.to_string(),
            content_sha256: String::new(),
            gen_host_version: "rust-default".to_string(),
            seed: 0,
            fallback_reason: None,
        }
    }

    pub fn rust_fallback(rule: &WorldGenLuauRule, host_version: &str, reason: String) -> Self {
        Self {
            backend: "rust_fallback".to_string(),
            rule_id: rule.rule_id.clone(),
            entrypoint: rule.entrypoint.clone(),
            content_sha256: sha256_hex(rule.source.as_bytes()),
            gen_host_version: host_version.to_string(),
            seed: rule.seed,
            fallback_reason: Some(reason),
        }
    }

    pub fn log_line(&self) -> String {
        match &self.fallback_reason {
            Some(reason) => format!(
                "backend={} rule_id={} entrypoint={} sha256={} host={} seed={} fallback_reason={}",
                self.backend,
                self.rule_id,
                self.entrypoint,
                self.content_sha256,
                self.gen_host_version,
                self.seed,
                reason
            ),
            None => format!(
                "backend={} rule_id={} entrypoint={} sha256={} host={} seed={}",
                self.backend,
                self.rule_id,
                self.entrypoint,
                self.content_sha256,
                self.gen_host_version,
                self.seed
            ),
        }
    }
}

// ---------------------------------------------------------------------------
// WBC stage-key canonical JSON & finite-float enforcement
// ---------------------------------------------------------------------------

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

/// Canonical JSON with sorted object keys; returns `None` if any `NaN`/`Inf` float is present
/// (WBC cache contract: non-finite values never produce a cache key).
pub fn canonical_json_no_nan<T: Serialize>(value: &T) -> Option<String> {
    value.serialize(FiniteFloatValidator).ok()?;
    let v = serde_json::to_value(value).ok()?;
    let mut out = String::new();
    write_canonical_json(&v, &mut out).ok()?;
    Some(out)
}

/// Compute a WBC stage block key (`SHA-256(code_key/block_kind/SHA-256(canonical_json))`).
/// Returns `None` if any float in `stage_input` is non-finite.
pub fn canonical_stage_block_key<T: Serialize>(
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

/// Compute a content digest over a validated plan for WBC early cutoff.
pub fn plan_content_digest<T: Serialize>(plan: &T) -> Option<String> {
    let canonical = canonical_json_no_nan(plan)?;
    Some(sha256_hex(canonical.as_bytes()))
}

// ---------------------------------------------------------------------------
// B3–B4 Settlement Planning Contract (with raw f64 D3 validation boundary)
// ---------------------------------------------------------------------------

/// Validated discrete angle specification (ARCH-M3B D3).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AngleSpec {
    QuarterTurn { turns: i32 },
    Rad { rad: f32 },
}

impl AngleSpec {
    pub fn validate(&self) -> Result<()> {
        match *self {
            Self::QuarterTurn { turns } => {
                ensure!(
                    (-16..=16).contains(&turns),
                    "quarter_turn turns={turns} outside [-16, 16]"
                );
                Ok(())
            }
            Self::Rad { rad } => {
                ensure!(
                    rad.is_finite() && (-100.0..=100.0).contains(&rad),
                    "rad={rad} must be finite and within [-100, 100]"
                );
                Ok(())
            }
        }
    }

    pub fn to_rad(self) -> f32 {
        match self {
            Self::QuarterTurn { turns: 0 } => 0.0,
            Self::QuarterTurn { turns: 1 } => std::f32::consts::FRAC_PI_2,
            Self::QuarterTurn { turns: -1 } => -std::f32::consts::FRAC_PI_2,
            Self::QuarterTurn { turns: 2 } => std::f32::consts::PI,
            Self::QuarterTurn { turns: -2 } => -std::f32::consts::PI,
            Self::QuarterTurn { turns } => (turns as f32) * std::f32::consts::FRAC_PI_2,
            Self::Rad { rad } => rad,
        }
    }
}

/// Raw angle returned across the Luau `f64` boundary before D3 exact-`f32` validation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AngleSpecRaw {
    QuarterTurn { turns: i32 },
    Rad { rad: f64 },
}

impl AngleSpecRaw {
    pub fn validate_d3(self) -> Result<AngleSpec> {
        let validated = match self {
            Self::QuarterTurn { turns } => AngleSpec::QuarterTurn { turns },
            Self::Rad { rad } => AngleSpec::Rad {
                rad: check_d3_exact_f32(rad, "AngleSpec::Rad.rad")?,
            },
        };
        validated.validate()?;
        Ok(validated)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoadSummary {
    pub id: String,
    pub points: Vec<[f32; 2]>,
    pub width_m: f32,
    pub total_length_m: f32,
    pub center_s_m: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildingAssetSummary {
    pub id: String,
    pub has_kit: bool,
    pub footprint_m: Option<[f32; 2]>,
    pub base_style_seed: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettlementPlanInput {
    pub settlement_id: String,
    pub count: u32,
    pub spacing_m: f32,
    pub default_setback_m: f32,
    pub settlement_seed: u32,
    pub assets: Vec<String>,
    pub road: RoadSummary,
    pub buildings: BTreeMap<String, BuildingAssetSummary>,
}

/// Validated along-road placement position (`CenteredSlot` uses integer slot indices; D3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RoadPosSpec {
    CenteredSlot {
        slot_index: u32,
        slot_count: u32,
        spacing_m: f32,
    },
    AlongM {
        s_m: f32,
    },
}

/// Raw along-road position returned across the Luau `f64` boundary before D3 exact-`f32` check.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RoadPosSpecRaw {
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
pub enum RoadSide {
    Left,
    Right,
}

impl RoadSide {
    #[inline]
    pub fn sign(self) -> f32 {
        match self {
            Self::Left => 1.0,
            Self::Right => -1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FacingSpec {
    TowardRoad,
    AwayFromRoad,
    CustomYaw { yaw: AngleSpec },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FacingSpecRaw {
    TowardRoad,
    AwayFromRoad,
    CustomYaw { yaw: AngleSpecRaw },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettlementSkipReason {
    UnknownAsset,
    MissingKit,
    RuleFiltered,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SettlementDecision {
    Place {
        instance_index: u32,
        object_id: String,
        asset_id: String,
        road_pos: RoadPosSpec,
        side: RoadSide,
        setback_m: f32,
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
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SettlementDecisionRaw {
    Place {
        instance_index: u32,
        object_id: String,
        asset_id: String,
        road_pos: RoadPosSpecRaw,
        side: RoadSide,
        setback_m: f64,
        facing: FacingSpecRaw,
        style_seed: u32,
    },
    Skip {
        instance_index: u32,
        asset_id: String,
        reason: SettlementSkipReason,
    },
}

/// Raw tagged-union result returned by B4 Luau settlement rules.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum SettlementPlanResult {
    Ok {
        settlement_id: String,
        #[serde(deserialize_with = "deserialize_luau_vec")]
        decisions: Vec<SettlementDecisionRaw>,
    },
    Reject {
        reason: String,
    },
}

/// Validated executable settlement plan consumed by the pure Rust execution kernel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettlementPlan {
    pub settlement_id: String,
    pub road_id: String,
    pub requested: u32,
    pub decisions: Vec<SettlementDecision>,
}

/// Construct a read-only [`SettlementPlanInput`] from world data.
pub fn settlement_input_from_world(
    s: &SettlementDesc,
    roads: &[RoadDesc],
    buildings: &[BuildingDesc],
) -> Result<SettlementPlanInput> {
    let road_desc = roads
        .iter()
        .find(|r| r.id == s.along_road)
        .context("settlement road")?;
    let pts: Vec<[f32; 2]> = road_desc
        .points
        .iter()
        .map(|p| [p[0] as f32, p[1] as f32])
        .collect();
    let total = road::road_total_length(&pts);
    let center_s_m = s.center_m.map_or(total * 0.5, |c| {
        road::road_nearest_s(&pts, [c[0] as f32, c[1] as f32])
    });

    let mut map = BTreeMap::new();
    for b in buildings {
        map.insert(
            b.id.clone(),
            BuildingAssetSummary {
                id: b.id.clone(),
                has_kit: b.kit.is_some(),
                footprint_m: b.form.as_ref().and_then(|f| f.footprint_m),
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
            id: road_desc.id.clone(),
            points: pts,
            width_m: road_desc.width_m as f32,
            total_length_m: total,
            center_s_m,
        },
        buildings: map,
    })
}

/// Validate a raw [`SettlementPlanResult`] against all semantic invariants and ARCH-M3B D3
/// exact-`f32` checks (`(v as f32) as f64 == v`) on `AngleSpec::Rad`, `AlongM`, `spacing_m`, and
/// `setback_m`.
pub fn validate_settlement_plan(
    input: &SettlementPlanInput,
    raw: SettlementPlanResult,
) -> Result<SettlementPlan> {
    ensure!(
        input.count == 0 || !input.assets.is_empty(),
        "settlement `{}` has count > 0 but empty assets list",
        input.settlement_id
    );
    let (settlement_id, raw_decisions) = match raw {
        SettlementPlanResult::Ok {
            settlement_id,
            decisions,
        } => (settlement_id, decisions),
        SettlementPlanResult::Reject { reason } => {
            bail!(
                "settlement `{}` rejected by rule: {reason}",
                input.settlement_id
            );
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
        raw_decisions.len() <= max_decisions,
        "settlement `{settlement_id}` emitted {} decisions (limit {max_decisions})",
        raw_decisions.len()
    );

    let mut seen_ids = HashSet::new();
    let mut decisions = Vec::with_capacity(raw_decisions.len());
    for dec in raw_decisions {
        match dec {
            SettlementDecisionRaw::Place {
                instance_index,
                object_id,
                asset_id,
                road_pos,
                side,
                setback_m,
                facing,
                style_seed,
            } => {
                ensure!(
                    !object_id.is_empty() && object_id.len() <= 128,
                    "invalid settlement object_id `{object_id}`"
                );
                ensure!(
                    seen_ids.insert(object_id.clone()),
                    "duplicate settlement object_id `{object_id}`"
                );
                let b = input.buildings.get(&asset_id).with_context(|| {
                    format!("settlement Place references unknown asset_id `{asset_id}`")
                })?;
                ensure!(
                    b.has_kit,
                    "settlement Place references non-kit building `{asset_id}`"
                );

                // D3 exact-f32 check on `setback_m`.
                let setback_m = check_d3_exact_f32(setback_m, "settlement.setback_m")?;
                ensure!(
                    (0.0..=200.0).contains(&setback_m),
                    "settlement `{object_id}` setback_m={setback_m} outside [0, 200]"
                );

                // D3 exact-f32 check on `AlongM.s_m` and `CenteredSlot.spacing_m`.
                let road_pos = match road_pos {
                    RoadPosSpecRaw::CenteredSlot {
                        slot_index,
                        slot_count,
                        spacing_m,
                    } => {
                        ensure!(slot_count >= 1, "CenteredSlot slot_count must be >= 1");
                        ensure!(
                            slot_index < slot_count,
                            "CenteredSlot slot_index ({slot_index}) >= slot_count ({slot_count})"
                        );
                        let spacing_m =
                            check_d3_exact_f32(spacing_m, "RoadPosSpec::CenteredSlot.spacing_m")?;
                        ensure!(
                            (0.0..=1000.0).contains(&spacing_m),
                            "CenteredSlot spacing_m={spacing_m} outside [0, 1000]"
                        );
                        RoadPosSpec::CenteredSlot {
                            slot_index,
                            slot_count,
                            spacing_m,
                        }
                    }
                    RoadPosSpecRaw::AlongM { s_m } => {
                        let s_m = check_d3_exact_f32(s_m, "RoadPosSpec::AlongM.s_m")?;
                        ensure!(
                            s_m >= -1000.0 && s_m <= input.road.total_length_m + 1000.0,
                            "AlongM s_m={s_m} outside valid road range"
                        );
                        RoadPosSpec::AlongM { s_m }
                    }
                };

                // D3 exact-f32 check on `FacingSpec::CustomYaw { yaw: AngleSpec::Rad { rad } }`.
                let facing = match facing {
                    FacingSpecRaw::TowardRoad => FacingSpec::TowardRoad,
                    FacingSpecRaw::AwayFromRoad => FacingSpec::AwayFromRoad,
                    FacingSpecRaw::CustomYaw { yaw } => FacingSpec::CustomYaw {
                        yaw: yaw.validate_d3()?,
                    },
                };

                decisions.push(SettlementDecision::Place {
                    instance_index,
                    object_id,
                    asset_id,
                    road_pos,
                    side,
                    setback_m,
                    facing,
                    style_seed,
                });
            }
            SettlementDecisionRaw::Skip {
                instance_index,
                asset_id,
                reason,
            } => {
                ensure!(
                    !asset_id.is_empty(),
                    "settlement Skip asset_id must not be empty"
                );
                decisions.push(SettlementDecision::Skip {
                    instance_index,
                    asset_id,
                    reason,
                });
            }
        }
    }

    Ok(SettlementPlan {
        settlement_id,
        road_id: input.road.id.clone(),
        requested: input.count,
        decisions,
    })
}

/// Pure Rust default B3 settlement planner (bit-identical to legacy `place_settlements_with`).
pub fn plan_settlement_rust(input: &SettlementPlanInput) -> Result<SettlementPlan> {
    ensure!(
        input.count == 0 || !input.assets.is_empty(),
        "settlement `{}` has count > 0 but empty assets list",
        input.settlement_id
    );
    let mut decisions = Vec::with_capacity(input.count as usize);
    for k in 0..input.count {
        let asset_id = &input.assets[k as usize % input.assets.len()];
        let Some(b) = input.buildings.get(asset_id) else {
            decisions.push(SettlementDecisionRaw::Skip {
                instance_index: k,
                asset_id: asset_id.clone(),
                reason: SettlementSkipReason::UnknownAsset,
            });
            continue;
        };
        if !b.has_kit {
            decisions.push(SettlementDecisionRaw::Skip {
                instance_index: k,
                asset_id: asset_id.clone(),
                reason: SettlementSkipReason::MissingKit,
            });
            continue;
        }
        decisions.push(SettlementDecisionRaw::Place {
            instance_index: k,
            object_id: format!("{asset_id}#{k}"),
            asset_id: asset_id.clone(),
            road_pos: RoadPosSpecRaw::CenteredSlot {
                slot_index: k,
                slot_count: input.count,
                spacing_m: f64::from(input.spacing_m),
            },
            side: if k % 2 == 0 {
                RoadSide::Left
            } else {
                RoadSide::Right
            },
            setback_m: f64::from(input.default_setback_m),
            facing: FacingSpecRaw::TowardRoad,
            style_seed: b
                .base_style_seed
                .wrapping_add(input.settlement_seed)
                .wrapping_add(k.wrapping_mul(7919)),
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

#[cfg(feature = "script")]
fn run_world_gen_luau_rule<I, O>(
    rule: &WorldGenLuauRule,
    input: &I,
) -> Result<(O, GenRuleProvenance)>
where
    I: Serialize,
    O: for<'de> Deserialize<'de>,
{
    let source = rge_script::LuauRuleSource::new(
        rule.rule_id.clone(),
        rule.entrypoint.clone(),
        Arc::clone(&rule.source),
    )?;
    let limits = rge_script::GenLimits {
        memory_limit_bytes: rule.memory_limit_bytes,
        max_interrupt_steps: rule.max_interrupt_steps,
        ..rge_script::GenLimits::default()
    };
    let host = rge_script::GenHost::new(limits)?;
    let (raw, trace) = host.run_rule_traced::<I, O>(&source, rule.seed, input)?;
    let provenance = GenRuleProvenance {
        backend: "luau".to_string(),
        rule_id: trace.rule.rule_id,
        entrypoint: trace.rule.entrypoint,
        content_sha256: trace.rule.content_sha256,
        gen_host_version: trace.rule.host_version.gen_host_version,
        seed: trace.seed,
        fallback_reason: None,
    };
    Ok((raw, provenance))
}

/// Run a B4 Luau settlement rule strictly (returns `Err` on D3 violation, validation failure,
/// explicit rule reject, or sandbox error — no silent fallback).
#[cfg(feature = "script")]
pub fn try_plan_settlement_luau(
    input: &SettlementPlanInput,
    rule: &WorldGenLuauRule,
) -> Result<(SettlementPlan, GenRuleProvenance)> {
    let (raw, provenance) =
        run_world_gen_luau_rule::<SettlementPlanInput, SettlementPlanResult>(rule, input)?;
    let plan = validate_settlement_plan(input, raw)?;
    Ok((plan, provenance))
}

/// Produce a validated B3–B4 [`SettlementPlan`] via `switch`.
///
/// Under ARCH-M3B D3: if `switch` is [`GenRuleSwitch::Luau`] and the Luau rule violates D3
/// (`(v as f32) as f64 != v`), fails validation, rejects, or errors, the Luau result is rejected,
/// a diagnostic is recorded, and planning falls back to [`plan_settlement_rust`].
pub fn plan_settlement_with_switch(
    input: &SettlementPlanInput,
    switch: &GenRuleSwitch,
    diagnostics: &mut Vec<String>,
) -> Result<(SettlementPlan, GenRuleProvenance)> {
    match switch {
        GenRuleSwitch::RustDefault => {
            let plan = plan_settlement_rust(input)?;
            Ok((
                plan,
                GenRuleProvenance::rust_default("rust:settlement_default", "plan_settlement_rust"),
            ))
        }
        GenRuleSwitch::Luau(rule) => {
            #[cfg(feature = "script")]
            {
                match try_plan_settlement_luau(input, rule) {
                    Ok((plan, prov)) => Ok((plan, prov)),
                    Err(err) => {
                        let reason = format!("{err:#}");
                        diagnostics.push(format!(
                            "gen-settlement `{}`: Luau rule `{}` rejected ({reason}); falling back to Rust",
                            input.settlement_id, rule.rule_id
                        ));
                        let fallback = plan_settlement_rust(input)?;
                        let prov = GenRuleProvenance::rust_fallback(
                            rule,
                            rge_script::GEN_HOST_VERSION,
                            reason,
                        );
                        Ok((fallback, prov))
                    }
                }
            }
            #[cfg(not(feature = "script"))]
            {
                let reason =
                    "agf-client built without `script` feature; falling back to Rust".to_string();
                diagnostics.push(format!(
                    "gen-settlement `{}`: Luau rule `{}` unavailable ({reason})",
                    input.settlement_id, rule.rule_id
                ));
                let fallback = plan_settlement_rust(input)?;
                let prov = GenRuleProvenance::rust_fallback(rule, "script-disabled", reason);
                Ok((fallback, prov))
            }
        }
    }
}

// ---------------------------------------------------------------------------
// B5 Village Variant & Style Contract (with raw f64 D3 validation boundary)
// ---------------------------------------------------------------------------

/// R1-isolated pure-data mirror of [`BuildingStyle`] (12 scalar fields, zero `agf-wb-kit` dep).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VillageStyleSpec {
    pub sag_m: f32,
    pub lean_deg: f32,
    pub timber_jitter_m: f32,
    pub timber_count_scale: f32,
    pub overhang_m: f32,
    pub thatch_thickness_m: f32,
    pub thatch_edge_noise: f32,
    pub moss: f32,
    pub bevel_m: f32,
    pub plaster_tint_jitter: f32,
    pub plaster_wall_variation: f32,
    pub seed: u32,
}

impl From<&BuildingStyle> for VillageStyleSpec {
    fn from(s: &BuildingStyle) -> Self {
        Self {
            sag_m: s.sag_m,
            lean_deg: s.lean_deg,
            timber_jitter_m: s.timber_jitter_m,
            timber_count_scale: s.timber_count_scale,
            overhang_m: s.overhang_m,
            thatch_thickness_m: s.thatch_thickness_m,
            thatch_edge_noise: s.thatch_edge_noise,
            moss: s.moss,
            bevel_m: s.bevel_m,
            plaster_tint_jitter: s.plaster_tint_jitter,
            plaster_wall_variation: s.plaster_wall_variation,
            seed: s.seed,
        }
    }
}

impl From<&VillageStyleSpec> for BuildingStyle {
    fn from(s: &VillageStyleSpec) -> Self {
        Self {
            sag_m: s.sag_m,
            lean_deg: s.lean_deg,
            timber_jitter_m: s.timber_jitter_m,
            timber_count_scale: s.timber_count_scale,
            overhang_m: s.overhang_m,
            thatch_thickness_m: s.thatch_thickness_m,
            thatch_edge_noise: s.thatch_edge_noise,
            moss: s.moss,
            bevel_m: s.bevel_m,
            plaster_tint_jitter: s.plaster_tint_jitter,
            plaster_wall_variation: s.plaster_wall_variation,
            seed: s.seed,
        }
    }
}

fn fin_clamp(v: f32, lo: f32, hi: f32, default: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        default
    }
}

impl VillageStyleSpec {
    /// Clamp every field to the exact same supported range as [`BuildingStyle::sanitized`].
    pub fn sanitized(&self) -> Self {
        Self {
            sag_m: fin_clamp(self.sag_m, 0.0, 0.6, 0.0),
            lean_deg: fin_clamp(self.lean_deg, 0.0, 8.0, 0.0),
            timber_jitter_m: fin_clamp(self.timber_jitter_m, 0.0, 0.12, 0.0),
            timber_count_scale: fin_clamp(self.timber_count_scale, 0.25, 2.5, 1.0),
            overhang_m: fin_clamp(self.overhang_m, 0.0, 0.6, 0.0),
            thatch_thickness_m: fin_clamp(self.thatch_thickness_m, 0.0, 0.5, 0.0),
            thatch_edge_noise: fin_clamp(self.thatch_edge_noise, 0.0, 0.5, 0.0),
            moss: fin_clamp(self.moss, 0.0, 1.0, 0.0),
            bevel_m: fin_clamp(self.bevel_m, 0.0, 0.08, 0.0),
            plaster_tint_jitter: fin_clamp(self.plaster_tint_jitter, 0.0, 0.25, 0.0),
            plaster_wall_variation: fin_clamp(self.plaster_wall_variation, 0.0, 0.25, 0.0),
            seed: self.seed,
        }
    }

    pub fn validate_strict(&self) -> Result<()> {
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
            ensure!(
                val.is_finite() && (lo..=hi).contains(&val),
                "VillageStyleSpec.{name}={val} outside [{lo}, {hi}]"
            );
        }
        Ok(())
    }

    /// Lift into raw `f64` form via exact `f64::from(f32)` widening (guaranteed D3-exact).
    pub fn to_raw(&self) -> VillageStyleSpecRaw {
        VillageStyleSpecRaw {
            sag_m: f64::from(self.sag_m),
            lean_deg: f64::from(self.lean_deg),
            timber_jitter_m: f64::from(self.timber_jitter_m),
            timber_count_scale: f64::from(self.timber_count_scale),
            overhang_m: f64::from(self.overhang_m),
            thatch_thickness_m: f64::from(self.thatch_thickness_m),
            thatch_edge_noise: f64::from(self.thatch_edge_noise),
            moss: f64::from(self.moss),
            bevel_m: f64::from(self.bevel_m),
            plaster_tint_jitter: f64::from(self.plaster_tint_jitter),
            plaster_wall_variation: f64::from(self.plaster_wall_variation),
            seed: self.seed,
        }
    }
}

/// Raw `VillageStyleSpec` returned across the Luau `f64` boundary before D3 exact-`f32` checks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VillageStyleSpecRaw {
    pub sag_m: f64,
    pub lean_deg: f64,
    pub timber_jitter_m: f64,
    pub timber_count_scale: f64,
    pub overhang_m: f64,
    pub thatch_thickness_m: f64,
    pub thatch_edge_noise: f64,
    pub moss: f64,
    pub bevel_m: f64,
    pub plaster_tint_jitter: f64,
    pub plaster_wall_variation: f64,
    pub seed: u32,
}

impl VillageStyleSpecRaw {
    /// Enforce ARCH-M3B D3 `(v as f32) as f64 == v` AND range bounds on every float field.
    pub fn validate_d3(&self) -> Result<VillageStyleSpec> {
        let spec = VillageStyleSpec {
            sag_m: check_d3_exact_f32(self.sag_m, "VillageStyleSpec.sag_m")?,
            lean_deg: check_d3_exact_f32(self.lean_deg, "VillageStyleSpec.lean_deg")?,
            timber_jitter_m: check_d3_exact_f32(
                self.timber_jitter_m,
                "VillageStyleSpec.timber_jitter_m",
            )?,
            timber_count_scale: check_d3_exact_f32(
                self.timber_count_scale,
                "VillageStyleSpec.timber_count_scale",
            )?,
            overhang_m: check_d3_exact_f32(self.overhang_m, "VillageStyleSpec.overhang_m")?,
            thatch_thickness_m: check_d3_exact_f32(
                self.thatch_thickness_m,
                "VillageStyleSpec.thatch_thickness_m",
            )?,
            thatch_edge_noise: check_d3_exact_f32(
                self.thatch_edge_noise,
                "VillageStyleSpec.thatch_edge_noise",
            )?,
            moss: check_d3_exact_f32(self.moss, "VillageStyleSpec.moss")?,
            bevel_m: check_d3_exact_f32(self.bevel_m, "VillageStyleSpec.bevel_m")?,
            plaster_tint_jitter: check_d3_exact_f32(
                self.plaster_tint_jitter,
                "VillageStyleSpec.plaster_tint_jitter",
            )?,
            plaster_wall_variation: check_d3_exact_f32(
                self.plaster_wall_variation,
                "VillageStyleSpec.plaster_wall_variation",
            )?,
            seed: self.seed,
        };
        spec.validate_strict()?;
        Ok(spec)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VillageVariantInput {
    pub building_id: String,
    pub family: VillageFamily,
    pub variant: u8,
    pub base_style: VillageStyleSpec,
}

impl VillageVariantInput {
    /// Construct a sanitized B5 input from a building id, family, variant index, and style.
    pub fn new(
        building_id: impl Into<String>,
        family: VillageFamily,
        variant: u8,
        style: &BuildingStyle,
    ) -> Self {
        Self {
            building_id: building_id.into(),
            family,
            variant,
            base_style: VillageStyleSpec::from(style).sanitized(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VillageVariantSpec {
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
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VillageVariantSpecRaw {
    TudorHouse {
        params: TudorParams,
        style: VillageStyleSpecRaw,
    },
    ThatchedCottage {
        params: ThatchParams,
        style: VillageStyleSpecRaw,
    },
}

/// Raw tagged-union result returned by B5 Luau village variant rules.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum VillageVariantResult {
    Ok { spec: VillageVariantSpecRaw },
    Reject { reason: String },
}

/// Validated executable B5 village variant plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VillageVariantPlan {
    pub building_id: String,
    pub spec: VillageVariantSpec,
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

/// Pure Rust default B5 village variant planner.
pub fn plan_village_variant_rust(input: &VillageVariantInput) -> VillageVariantPlan {
    let style = input.base_style.sanitized();
    let spec = match input.family {
        VillageFamily::TudorHouse => VillageVariantSpec::TudorHouse {
            params: village_gen::default_tudor_params(input.variant),
            style,
        },
        VillageFamily::ThatchedCottage => VillageVariantSpec::ThatchedCottage {
            params: village_gen::default_thatch_params(input.variant),
            style,
        },
    };
    VillageVariantPlan {
        building_id: input.building_id.clone(),
        spec,
    }
}

/// Validate a raw [`VillageVariantResult`] against family match, physical bounds, and ARCH-M3B D3
/// exact-`f32` checks on every [`VillageStyleSpec`] field.
pub fn validate_village_variant_plan(
    input: &VillageVariantInput,
    raw: VillageVariantResult,
) -> Result<VillageVariantPlan> {
    let raw_spec = match raw {
        VillageVariantResult::Ok { spec } => spec,
        VillageVariantResult::Reject { reason } => {
            bail!(
                "village variant `{}` rejected by rule: {reason}",
                input.building_id
            );
        }
    };

    let spec = match (&input.family, raw_spec) {
        (
            VillageFamily::TudorHouse,
            VillageVariantSpecRaw::TudorHouse {
                params,
                style: raw_style,
            },
        ) => {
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
                params.upper_floor_h_m.is_finite()
                    && (1.6..=5.0).contains(&params.upper_floor_h_m),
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
            let style = raw_style.validate_d3()?;
            VillageVariantSpec::TudorHouse { params, style }
        }
        (
            VillageFamily::ThatchedCottage,
            VillageVariantSpecRaw::ThatchedCottage {
                params,
                style: raw_style,
            },
        ) => {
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
            let style = raw_style.validate_d3()?;
            VillageVariantSpec::ThatchedCottage { params, style }
        }
        (expected, got) => {
            bail!(
                "village variant `{}` family mismatch: expected {expected:?}, got {got:?}",
                input.building_id
            );
        }
    };

    Ok(VillageVariantPlan {
        building_id: input.building_id.clone(),
        spec,
    })
}

/// Run a B5 Luau village variant rule strictly (returns `Err` on D3 violation, validation failure,
/// explicit rule reject, or sandbox error — no silent fallback).
#[cfg(feature = "script")]
pub fn try_plan_village_variant_luau(
    input: &VillageVariantInput,
    rule: &WorldGenLuauRule,
) -> Result<(VillageVariantPlan, GenRuleProvenance)> {
    let (raw, provenance) =
        run_world_gen_luau_rule::<VillageVariantInput, VillageVariantResult>(rule, input)?;
    let plan = validate_village_variant_plan(input, raw)?;
    Ok((plan, provenance))
}

/// Produce a validated B5 [`VillageVariantPlan`] via `switch`.
///
/// Under ARCH-M3B D3: if `switch` is [`GenRuleSwitch::Luau`] and the Luau rule violates D3
/// (`(v as f32) as f64 != v` on any `VillageStyleSpec` field), fails validation, rejects, or
/// errors, the Luau result is rejected, a diagnostic is recorded, and planning falls back to
/// [`plan_village_variant_rust`].
pub fn plan_village_variant_with_switch(
    input: &VillageVariantInput,
    switch: &GenRuleSwitch,
    diagnostics: &mut Vec<String>,
) -> (VillageVariantPlan, GenRuleProvenance) {
    match switch {
        GenRuleSwitch::RustDefault => (
            plan_village_variant_rust(input),
            GenRuleProvenance::rust_default(
                "rust:village_variant_default",
                "plan_village_variant_rust",
            ),
        ),
        GenRuleSwitch::Luau(rule) => {
            #[cfg(feature = "script")]
            {
                match try_plan_village_variant_luau(input, rule) {
                    Ok((plan, prov)) => (plan, prov),
                    Err(err) => {
                        let reason = format!("{err:#}");
                        diagnostics.push(format!(
                            "gen-village-variant `{}`: Luau rule `{}` rejected ({reason}); falling back to Rust",
                            input.building_id, rule.rule_id
                        ));
                        let fallback = plan_village_variant_rust(input);
                        let prov = GenRuleProvenance::rust_fallback(
                            rule,
                            rge_script::GEN_HOST_VERSION,
                            reason,
                        );
                        (fallback, prov)
                    }
                }
            }
            #[cfg(not(feature = "script"))]
            {
                let reason =
                    "agf-client built without `script` feature; falling back to Rust".to_string();
                diagnostics.push(format!(
                    "gen-village-variant `{}`: Luau rule `{}` unavailable ({reason})",
                    input.building_id, rule.rule_id
                ));
                let fallback = plan_village_variant_rust(input);
                let prov = GenRuleProvenance::rust_fallback(rule, "script-disabled", reason);
                (fallback, prov)
            }
        }
    }
}

/// Execute a validated B5 [`VillageVariantPlan`] through the pure Rust geometry kernel.
pub fn execute_village_variant_plan(plan: &VillageVariantPlan) -> MeshRecipe {
    match &plan.spec {
        VillageVariantSpec::TudorHouse { params, style } => {
            let bs = BuildingStyle::from(style);
            village_gen::build_tudor_house_kernel(params, &bs)
        }
        VillageVariantSpec::ThatchedCottage { params, style } => {
            let bs = BuildingStyle::from(style);
            village_gen::build_thatched_cottage_kernel(params, &bs)
        }
    }
}

// Re-export B5 enums/params from `agf_assets::village_gen` for ergonomic consumers.
pub use agf_assets::village_gen::{
    ChimneySide as VillageChimneySide, ThatchParams as VillageThatchParams,
    TintSpec as VillageTintSpec, TudorDoorLayout as VillageTudorDoorLayout,
    TudorGableAccent as VillageTudorGableAccent,
    TudorGroundWindowLayout as VillageTudorGroundWindowLayout,
    TudorParams as VillageTudorParams, VillageFamily as VillagePresetFamily,
};
