//! Unified Creative Pipeline bridge: UE5 scene enrichment, procedural 3D/PBR/VFX/Audio
//! candidate building (`rge_build_candidate`), multi-domain previews (`rge_preview`),
//! and live audition (`rge_audio_play`).

use agf_assets::{
    mat_gen::{self, MatRecipe},
    mesh_gen::{self, MeshRecipe},
    synth::{self, ScoreRecipe, SfxRecipe, StereoPcm},
};
use agf_core::{Mode, Placement, Scene, Shape, mesh::Mesh};
use agf_render::{Atmosphere, Environment, PointLight, PostFx, Renderer, SceneLightingExt, VfxEffect};
use anyhow::{Context, Result, bail, ensure};
use glam::{Mat4, Vec3};
use image::{Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

/// Allowlisted mesh preset identifiers for B1 turntable planning.
pub const TURNTABLE_ALLOWED_PRESETS: [&str; 4] = [
    "brazier",
    "gothic_pillar",
    "arcane_obelisk",
    "dungeon_floor",
];

/// Canonical scene identifier for the Archive Room showcase (B2).
pub const ARCHIVE_SCENE_ID: &str = "east-archive";
/// Allowlisted procedural asset names for B2 archive decoration.
pub const DECOR_ALLOWED_ASSETS: [&str; 5] = ["bookcase", "floor", "pillar", "brazier", "obelisk"];
/// Allowlisted lighting/atmosphere rig presets for B2 archive decoration.
pub const DECOR_ALLOWED_RIG_PRESETS: [&str; 1] = ["archive_dungeon"];
/// Allowlisted VFX kinds for B2 archive decoration.
pub const DECOR_ALLOWED_VFX: [&str; 1] = ["brazier_flame"];

/// Repo-relative rule ID for the bundled B1 turntable Luau rule.
pub const BUNDLED_TURNTABLE_RULE_ID: &str = "scripts/gen/turntable_default.luau";
/// Exported Luau entrypoint for the bundled B1 turntable rule.
pub const BUNDLED_TURNTABLE_ENTRYPOINT: &str = "plan_turntable";
/// Bundled B1 turntable Luau rule source.
pub const BUNDLED_TURNTABLE_RULE_SOURCE: &str =
    include_str!("../../../scripts/gen/turntable_default.luau");

/// Repo-relative rule ID for the bundled B2 archive decor Luau rule.
pub const BUNDLED_ARCHIVE_DECOR_RULE_ID: &str = "scripts/gen/archive_decor_default.luau";
/// Exported Luau entrypoint for the bundled B2 archive decor rule.
pub const BUNDLED_ARCHIVE_DECOR_ENTRYPOINT: &str = "plan_decor";
/// Bundled B2 archive decor Luau rule source.
pub const BUNDLED_ARCHIVE_DECOR_RULE_SOURCE: &str =
    include_str!("../../../scripts/gen/archive_decor_default.luau");

/// Luau rule configuration for explicit `CreativeGenSwitch::Luau` invocations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreativeLuauRule {
    pub rule_id: String,
    pub entrypoint: String,
    pub source: Arc<str>,
    pub seed: u64,
    pub memory_limit_bytes: usize,
    pub max_interrupt_steps: u64,
}

impl CreativeLuauRule {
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

    /// Bundled B1 turntable Luau rule equivalent to `plan_mesh_turntable_rust`.
    pub fn bundled_turntable(seed: u64) -> Self {
        Self::new(
            BUNDLED_TURNTABLE_RULE_ID,
            BUNDLED_TURNTABLE_ENTRYPOINT,
            BUNDLED_TURNTABLE_RULE_SOURCE,
            seed,
        )
    }

    /// Bundled B2 archive decor Luau rule equivalent to `plan_archive_decor_rust`.
    pub fn bundled_archive_decor(seed: u64) -> Self {
        Self::new(
            BUNDLED_ARCHIVE_DECOR_RULE_ID,
            BUNDLED_ARCHIVE_DECOR_ENTRYPOINT,
            BUNDLED_ARCHIVE_DECOR_RULE_SOURCE,
            seed,
        )
    }
}

/// Dual-path switch for offline Creative planning (B1/B2).
///
/// Default is [`CreativeGenSwitch::RustDefault`], which runs pure Rust planning and never
/// instantiates `GenHost`. Enabling [`CreativeGenSwitch::Luau`] is fail-closed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum CreativeGenSwitch {
    #[default]
    RustDefault,
    Luau(CreativeLuauRule),
}

/// Rule-hash provenance logged by B1/B2 and ready to feed future WBC stage keys (ARCH-M3B D6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreativeRuleProvenance {
    pub backend: String,
    pub rule_id: String,
    pub entrypoint: String,
    pub content_sha256: String,
    pub gen_host_version: String,
    pub seed: u64,
}

impl CreativeRuleProvenance {
    pub fn rust_default(rule_id: &str, entrypoint: &str) -> Self {
        Self {
            backend: "rust_default".to_string(),
            rule_id: rule_id.to_string(),
            entrypoint: entrypoint.to_string(),
            content_sha256: String::new(),
            gen_host_version: "rust-default".to_string(),
            seed: 0,
        }
    }

    pub fn log_line(&self) -> String {
        format!(
            "backend={} rule_id={} entrypoint={} sha256={} host={} seed={}",
            self.backend,
            self.rule_id,
            self.entrypoint,
            self.content_sha256,
            self.gen_host_version,
            self.seed
        )
    }
}

/// Discrete angle specification (ARCH-M3B D3): Luau expresses quarter-turns as integers or literal
/// radian constants, while Rust computes exact `f32` radians (0 ULP match for `FRAC_PI_2`/`PI`).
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

/// Read-only input passed to B1 turntable planners (no filesystem write access, no Renderer ref).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurntablePlanInput {
    pub requested_glb: Option<String>,
    pub requested_preset: Option<String>,
    pub requested_param: Option<f64>,
    pub allowed_presets: Vec<String>,
}

/// Tagged-union subject choice for B1 turntable rendering.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TurntableSubject {
    Glb { path_id: String },
    Preset { preset: String, param: Option<f64> },
}

/// Contact-sheet layout for B1 turntable rendering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurntableGrid {
    pub cols: u32,
    pub rows: u32,
    pub tile_px: u32,
}

/// Single turntable camera angle specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurntableViewSpec {
    pub name: String,
    pub yaw: AngleSpec,
    pub pitch_rad: f32,
    pub fov_y_rad: f32,
    pub distance_scale: f32,
    pub min_distance_m: f32,
}

/// Raw tagged-union result returned by B1 Luau turntable rules.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum TurntablePlanResult {
    Ok {
        grid: TurntableGrid,
        subject: TurntableSubject,
        views: Vec<TurntableViewSpec>,
    },
    Reject {
        reason: String,
    },
}

/// Validated executable turntable plan (no GPU handles, authorized subject only).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurntablePlan {
    pub grid: TurntableGrid,
    pub subject: TurntableSubject,
    pub views: Vec<TurntableViewSpec>,
}

/// Build a [`TurntablePlanInput`] from `rge_preview` JSON arguments.
pub fn turntable_input_from_args(args: &Value) -> TurntablePlanInput {
    TurntablePlanInput {
        requested_glb: args["glb"].as_str().map(str::to_owned),
        requested_preset: args["preset"].as_str().map(str::to_owned),
        requested_param: args["param"].as_f64(),
        allowed_presets: TURNTABLE_ALLOWED_PRESETS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
    }
}

/// Pure Rust default B1 turntable plan producer (matches legacy `preview_mesh_turntable`).
pub fn plan_mesh_turntable_rust(input: &TurntablePlanInput) -> Result<TurntablePlan> {
    let subject = if let Some(path) = &input.requested_glb {
        ensure!(!path.is_empty(), "requested_glb must not be empty");
        TurntableSubject::Glb {
            path_id: path.clone(),
        }
    } else {
        let preset = input.requested_preset.as_deref().unwrap_or("brazier");
        ensure!(
            input.allowed_presets.iter().any(|p| p == preset)
                && TURNTABLE_ALLOWED_PRESETS.contains(&preset),
            "unknown mesh preset `{preset}`"
        );
        TurntableSubject::Preset {
            preset: preset.to_string(),
            param: input.requested_param,
        }
    };
    let raw = TurntablePlanResult::Ok {
        grid: TurntableGrid {
            cols: 2,
            rows: 2,
            tile_px: 512,
        },
        subject,
        views: vec![
            TurntableViewSpec {
                name: "iso_front".into(),
                yaw: AngleSpec::Rad { rad: 0.65 },
                pitch_rad: -0.45,
                fov_y_rad: 0.72,
                distance_scale: 2.25,
                min_distance_m: 1.8,
            },
            TurntableViewSpec {
                name: "front".into(),
                yaw: AngleSpec::QuarterTurn { turns: 0 },
                pitch_rad: -0.22,
                fov_y_rad: 0.72,
                distance_scale: 2.25,
                min_distance_m: 1.8,
            },
            TurntableViewSpec {
                name: "side".into(),
                yaw: AngleSpec::QuarterTurn { turns: 1 },
                pitch_rad: -0.22,
                fov_y_rad: 0.72,
                distance_scale: 2.25,
                min_distance_m: 1.8,
            },
            TurntableViewSpec {
                name: "iso_back".into(),
                yaw: AngleSpec::Rad { rad: 2.45 },
                pitch_rad: -0.52,
                fov_y_rad: 0.72,
                distance_scale: 2.25,
                min_distance_m: 1.8,
            },
        ],
    };
    validate_turntable_plan(input, raw)
}

/// Validate a raw B1 [`TurntablePlanResult`] against security and rendering invariants.
pub fn validate_turntable_plan(
    input: &TurntablePlanInput,
    raw: TurntablePlanResult,
) -> Result<TurntablePlan> {
    let (grid, subject, views) = match raw {
        TurntablePlanResult::Ok {
            grid,
            subject,
            views,
        } => (grid, subject, views),
        TurntablePlanResult::Reject { reason } => {
            bail!("turntable plan rejected: {reason}");
        }
    };

    match &subject {
        TurntableSubject::Glb { path_id } => {
            ensure!(!path_id.is_empty(), "turntable GLB path_id must not be empty");
            ensure!(
                input.requested_glb.as_deref() == Some(path_id.as_str()),
                "turntable rule attempted unauthorized GLB path `{path_id}`"
            );
        }
        TurntableSubject::Preset { preset, param } => {
            ensure!(
                input.allowed_presets.iter().any(|p| p == preset)
                    && TURNTABLE_ALLOWED_PRESETS.contains(&preset.as_str()),
                "unknown mesh preset `{preset}`"
            );
            if let Some(v) = *param {
                ensure!(
                    v.is_finite() && v > 0.0 && v <= 100.0,
                    "turntable preset param `{v}` must be finite and within (0, 100]"
                );
            }
        }
    }

    ensure!(
        (1..=8).contains(&grid.cols) && (1..=8).contains(&grid.rows),
        "turntable grid {}x{} outside 1..=8",
        grid.cols,
        grid.rows
    );
    ensure!(
        (64..=1024).contains(&grid.tile_px),
        "turntable tile_px {} outside 64..=1024",
        grid.tile_px
    );
    ensure!(
        (1..=16).contains(&views.len()),
        "turntable views count {} outside 1..=16",
        views.len()
    );
    ensure!(
        (grid.cols as usize) * (grid.rows as usize) >= views.len(),
        "turntable grid {}x{} cannot hold {} views",
        grid.cols,
        grid.rows,
        views.len()
    );

    let mut seen_names = BTreeSet::new();
    for view in &views {
        ensure!(!view.name.is_empty(), "turntable view name must not be empty");
        ensure!(
            seen_names.insert(view.name.clone()),
            "duplicate turntable view name `{}`",
            view.name
        );
        view.yaw
            .validate()
            .with_context(|| format!("invalid yaw for view `{}`", view.name))?;
        ensure!(
            view.pitch_rad.is_finite() && (-1.55..=1.55).contains(&view.pitch_rad),
            "invalid pitch_rad {} for view `{}`",
            view.pitch_rad,
            view.name
        );
        ensure!(
            view.fov_y_rad.is_finite() && (0.1..=2.8).contains(&view.fov_y_rad),
            "invalid fov_y_rad {} for view `{}`",
            view.fov_y_rad,
            view.name
        );
        ensure!(
            view.distance_scale.is_finite() && (0.2..=20.0).contains(&view.distance_scale),
            "invalid distance_scale {} for view `{}`",
            view.distance_scale,
            view.name
        );
        ensure!(
            view.min_distance_m.is_finite() && (0.05..=100.0).contains(&view.min_distance_m),
            "invalid min_distance_m {} for view `{}`",
            view.min_distance_m,
            view.name
        );
    }

    Ok(TurntablePlan {
        grid,
        subject,
        views,
    })
}

#[cfg(feature = "script")]
fn run_creative_luau_rule<I, O>(
    rule: &CreativeLuauRule,
    input: &I,
) -> Result<(O, CreativeRuleProvenance)>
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
    let provenance = CreativeRuleProvenance {
        backend: "luau".to_string(),
        rule_id: trace.rule.rule_id,
        entrypoint: trace.rule.entrypoint,
        content_sha256: trace.rule.content_sha256,
        gen_host_version: trace.rule.host_version.gen_host_version,
        seed: trace.seed,
    };
    Ok((raw, provenance))
}

/// Produce a validated B1 [`TurntablePlan`] via either the default Rust path or an explicit Luau rule.
pub fn plan_mesh_turntable_with_switch(
    input: &TurntablePlanInput,
    switch: &CreativeGenSwitch,
) -> Result<(TurntablePlan, CreativeRuleProvenance)> {
    match switch {
        CreativeGenSwitch::RustDefault => {
            let plan = plan_mesh_turntable_rust(input)?;
            let provenance = CreativeRuleProvenance::rust_default(
                "rust:turntable_default",
                "plan_mesh_turntable_rust",
            );
            Ok((plan, provenance))
        }
        CreativeGenSwitch::Luau(_rule) => {
            #[cfg(feature = "script")]
            {
                let (raw, provenance) =
                    run_creative_luau_rule::<TurntablePlanInput, TurntablePlanResult>(_rule, input)?;
                let plan = validate_turntable_plan(input, raw)?;
                eprintln!("[rge-creative] b1_turntable {}", provenance.log_line());
                Ok((plan, provenance))
            }
            #[cfg(not(feature = "script"))]
            {
                bail!(
                    "CreativeGenSwitch::Luau requires building `agf-client` with `--features script`"
                );
            }
        }
    }
}

/// Cached procedural meshes for the flagship UE5 cathedral dungeon showcase.
struct CachedDungeonMeshes {
    floor: Arc<Mesh>,
    brazier: Arc<Mesh>,
    brazier_flame_y: f32,
    pillar: Arc<Mesh>,
    obelisk: Arc<Mesh>,
    bookcase: Arc<Mesh>,
}

static DUNGEON_MESHES: OnceLock<CachedDungeonMeshes> = OnceLock::new();

fn decode_procedural_mesh(recipe: &MeshRecipe) -> Result<(Arc<Mesh>, mesh_gen::BuiltMesh)> {
    let built = mesh_gen::build_glb(recipe)?;
    let mesh = agf_assets::model::load(&built.glb_bytes, Some(0), |_| {
        bail!("unexpected external buffer in procedural GLB")
    })?;
    Ok((Arc::new(mesh), built))
}

fn preset_archive_bookcase() -> MeshRecipe {
    let mut materials = std::collections::BTreeMap::new();
    materials.insert(
        "oak".into(),
        mesh_gen::MeshMaterialSpec {
            base_color: [1.0, 1.0, 1.0, 1.0],
            metallic: 1.0,
            roughness: 1.0,
            emissive: [0.0; 3],
            mat_recipe: Some(MatRecipe {
                preset: mat_gen::MatPreset::CharredOak,
                size: 256,
                seed: 311,
                base_tint: Some([0.46, 0.30, 0.19]),
                emissive_tint: None,
                roughness_scale: Some(1.45),
                metallic_override: Some(0.0),
                tile_scale: Some(1.0),
            }),
        },
    );
    materials.insert(
        "bronze".into(),
        mesh_gen::MeshMaterialSpec {
            base_color: [1.0, 1.0, 1.0, 1.0],
            metallic: 1.0,
            roughness: 1.0,
            emissive: [0.0; 3],
            mat_recipe: Some(MatRecipe {
                preset: mat_gen::MatPreset::HammeredBronze,
                size: 128,
                seed: 312,
                base_tint: Some([0.82, 0.62, 0.30]),
                emissive_tint: None,
                roughness_scale: Some(0.75),
                metallic_override: Some(0.92),
                tile_scale: Some(1.0),
            }),
        },
    );
    MeshRecipe {
        name: "archive_bookcase".into(),
        materials,
        parts: vec![
            // Heavy oak plinth
            mesh_gen::MeshPart {
                id: "plinth".into(),
                material: "oak".into(),
                pos: [0.0, 0.10, 0.0],
                rot_deg: [0.0; 3],
                scale: [1.0; 3],
                repeat: None,
                shape: mesh_gen::ShapeOp::Box {
                    size: [2.72, 0.20, 1.16],
                    bevel: 0.03,
                },
            },
            // Main oak archive body
            mesh_gen::MeshPart {
                id: "body".into(),
                material: "oak".into(),
                pos: [0.0, 0.72, 0.0],
                rot_deg: [0.0; 3],
                scale: [1.0; 3],
                repeat: None,
                shape: mesh_gen::ShapeOp::Box {
                    size: [2.56, 1.06, 1.02],
                    bevel: 0.03,
                },
            },
            // Carved cornice crown
            mesh_gen::MeshPart {
                id: "crown".into(),
                material: "oak".into(),
                pos: [0.0, 1.32, 0.0],
                rot_deg: [0.0; 3],
                scale: [1.0; 3],
                repeat: None,
                shape: mesh_gen::ShapeOp::Box {
                    size: [2.78, 0.16, 1.22],
                    bevel: 0.035,
                },
            },
            // Gilded bronze clasp band around waist
            mesh_gen::MeshPart {
                id: "bronze_band".into(),
                material: "bronze".into(),
                pos: [0.0, 0.72, 0.0],
                rot_deg: [0.0; 3],
                scale: [1.0; 3],
                repeat: None,
                shape: mesh_gen::ShapeOp::Box {
                    size: [2.62, 0.08, 1.08],
                    bevel: 0.015,
                },
            },
            // Sleek twin bronze corner clasps on the oak cornice
            mesh_gen::MeshPart {
                id: "bronze_clasp_l".into(),
                material: "bronze".into(),
                pos: [-1.24, 1.32, 0.0],
                rot_deg: [0.0; 3],
                scale: [1.0; 3],
                repeat: None,
                shape: mesh_gen::ShapeOp::Box {
                    size: [0.14, 0.17, 1.24],
                    bevel: 0.015,
                },
            },
            mesh_gen::MeshPart {
                id: "bronze_clasp_r".into(),
                material: "bronze".into(),
                pos: [1.24, 1.32, 0.0],
                rot_deg: [0.0; 3],
                scale: [1.0; 3],
                repeat: None,
                shape: mesh_gen::ShapeOp::Box {
                    size: [0.14, 0.17, 1.24],
                    bevel: 0.015,
                },
            },
        ],
        sockets: Vec::new(),
    }
}

fn dungeon_meshes() -> Result<&'static CachedDungeonMeshes> {
    if let Some(m) = DUNGEON_MESHES.get() {
        return Ok(m);
    }
    let mut floor_recipe = mesh_gen::preset_dungeon_floor_slab(16.2, 10.2);
    if let Some(mat) = floor_recipe.materials.get_mut("dungeon_flagstone")
        && let Some(mr) = mat.mat_recipe.as_mut()
    {
        mr.base_tint = Some([0.62, 0.56, 0.48]);
        mr.roughness_scale = Some(0.68);
        mr.tile_scale = Some(1.0);
    }
    let (floor, _) = decode_procedural_mesh(&floor_recipe)?;
    let (brazier, brazier_built) = decode_procedural_mesh(&mesh_gen::preset_brazier(0.46))?;
    let brazier_flame_y = brazier_built
        .sockets
        .iter()
        .find(|s| s.name == "flame")
        .map(|s| s.pos[1])
        .unwrap_or(0.95);
    let (pillar, _) = decode_procedural_mesh(&mesh_gen::preset_gothic_pillar(3.8))?;
    let (obelisk, _) = decode_procedural_mesh(&mesh_gen::preset_arcane_obelisk(3.1))?;
    let (bookcase, _) = decode_procedural_mesh(&preset_archive_bookcase())?;
    let _ = DUNGEON_MESHES.set(CachedDungeonMeshes {
        floor,
        brazier,
        brazier_flame_y,
        pillar,
        obelisk,
        bookcase,
    });
    Ok(DUNGEON_MESHES.get().unwrap())
}

/// Read-only view of an existing scene shape slot exposed to B2 decor planners (no GPU/mesh handles).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SceneSlotView {
    pub shape_index: usize,
    pub object_id: Option<String>,
    pub has_mesh: bool,
    pub size_m: [f32; 3],
    pub shelf_placeholder: bool,
}

/// Read-only input passed to B2 archive decoration planners.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecorPlanInput {
    pub scene_id: String,
    pub slots: Vec<SceneSlotView>,
    pub allowed_assets: Vec<String>,
}

/// Tagged-union decoration operation emitted by B2 planners.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DecorOp {
    ReplaceSlot {
        shape_index: usize,
        asset: String,
        color: [f32; 4],
    },
    PlaceMesh {
        object_id: Option<String>,
        asset: String,
        pos: [f32; 3],
        scale: f32,
        yaw: AngleSpec,
        color: [f32; 4],
        passthrough: bool,
        align_top_y: Option<f32>,
    },
    SpawnVfx {
        vfx: String,
        anchor_object_id: String,
        offset_y_m: f32,
        scale: f32,
        seed: u32,
    },
}

/// Raw tagged-union result returned by B2 Luau decor rules.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum DecorPlanResult {
    Apply {
        rig_preset: String,
        ops: Vec<DecorOp>,
    },
    Skip {
        reason: String,
    },
    Reject {
        reason: String,
    },
}

/// Validated executable B2 decoration plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecorPlan {
    pub rig_preset: String,
    pub ops: Vec<DecorOp>,
}

/// Build a read-only B2 [`DecorPlanInput`] from an explicit `scene_id` and `Scene`.
pub fn decor_input_from_scene(scene_id: impl Into<String>, scene: &Scene) -> DecorPlanInput {
    let slots = scene
        .shapes
        .iter()
        .enumerate()
        .map(|(shape_index, sh)| {
            let sx = sh.max[0] - sh.min[0];
            let sy = sh.max[1] - sh.min[1];
            let sz = sh.max[2] - sh.min[2];
            let has_mesh = sh.placement.mesh.is_some();
            let shelf_placeholder =
                !has_mesh && sh.object.is_none() && sy > 0.5 && sx > 1.0 && sx < 5.0;
            SceneSlotView {
                shape_index,
                object_id: sh.object.clone(),
                has_mesh,
                size_m: [sx, sy, sz],
                shelf_placeholder,
            }
        })
        .collect();
    DecorPlanInput {
        scene_id: scene_id.into(),
        slots,
        allowed_assets: DECOR_ALLOWED_ASSETS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
    }
}

/// Pure Rust default B2 archive decoration planner.
pub fn plan_archive_decor_rust(input: &DecorPlanInput) -> Result<Option<DecorPlan>> {
    if input.scene_id != ARCHIVE_SCENE_ID {
        return Ok(None);
    }
    let mut ops = Vec::new();
    for slot in &input.slots {
        if slot.shelf_placeholder {
            ops.push(DecorOp::ReplaceSlot {
                shape_index: slot.shape_index,
                asset: "bookcase".into(),
                color: [1.0, 1.0, 1.0, 1.0],
            });
        }
    }
    ops.push(DecorOp::PlaceMesh {
        object_id: None,
        asset: "floor".into(),
        pos: [18.0, 0.0, 25.0],
        scale: 1.0,
        yaw: AngleSpec::QuarterTurn { turns: 0 },
        color: [1.18, 1.08, 0.94, 1.0],
        passthrough: true,
        align_top_y: Some(0.02),
    });
    for (idx, (u, v, turns)) in [
        (10.65f32, 20.65f32, 0i32),
        (25.35, 20.65, 1),
        (10.65, 29.35, -1),
        (25.35, 29.35, 2),
    ]
    .into_iter()
    .enumerate()
    {
        ops.push(DecorOp::PlaceMesh {
            object_id: Some(format!("gothic-pillar-{idx}")),
            asset: "pillar".into(),
            pos: [u, 0.0, v],
            scale: 0.96,
            yaw: AngleSpec::QuarterTurn { turns },
            color: [1.0, 1.0, 1.0, 1.0],
            passthrough: false,
            align_top_y: None,
        });
    }
    for (idx, (pos, yaw_rad, seed)) in [
        ([16.0f32, 0.0, 25.4], 0.0f32, 101u32),
        ([20.5, 0.0, 25.4], 1.1, 202u32),
    ]
    .into_iter()
    .enumerate()
    {
        let object_id = format!("dungeon-brazier-{idx}");
        ops.push(DecorOp::PlaceMesh {
            object_id: Some(object_id.clone()),
            asset: "brazier".into(),
            pos,
            scale: 1.35,
            yaw: AngleSpec::Rad { rad: yaw_rad },
            color: [1.0, 1.0, 1.0, 1.0],
            passthrough: false,
            align_top_y: None,
        });
        ops.push(DecorOp::SpawnVfx {
            vfx: "brazier_flame".into(),
            anchor_object_id: object_id,
            offset_y_m: 0.04,
            scale: 1.25,
            seed,
        });
    }
    ops.push(DecorOp::PlaceMesh {
        object_id: Some("arcane-obelisk".into()),
        asset: "obelisk".into(),
        pos: [24.4, 0.0, 24.4],
        scale: 1.08,
        yaw: AngleSpec::Rad { rad: 0.35 },
        color: [1.0, 1.0, 1.0, 1.0],
        passthrough: false,
        align_top_y: None,
    });
    validate_decor_plan(
        input,
        DecorPlanResult::Apply {
            rig_preset: "archive_dungeon".into(),
            ops,
        },
    )
}

/// Validate a raw B2 [`DecorPlanResult`] atomically before touching any `Scene`.
pub fn validate_decor_plan(
    input: &DecorPlanInput,
    raw: DecorPlanResult,
) -> Result<Option<DecorPlan>> {
    let (rig_preset, ops) = match raw {
        DecorPlanResult::Skip { .. } => return Ok(None),
        DecorPlanResult::Reject { reason } => bail!("decor plan rejected: {reason}"),
        DecorPlanResult::Apply { rig_preset, ops } => (rig_preset, ops),
    };
    ensure!(
        DECOR_ALLOWED_RIG_PRESETS.contains(&rig_preset.as_str()),
        "unknown decor rig_preset `{rig_preset}`"
    );
    ensure!(
        ops.len() <= 256,
        "decor plan op count {} exceeds limit (256)",
        ops.len()
    );

    let mut replaced_slots = BTreeSet::new();
    let mut placed_assets: BTreeMap<String, String> = BTreeMap::new();
    for (idx, op) in ops.iter().enumerate() {
        match op {
            DecorOp::ReplaceSlot {
                shape_index,
                asset,
                color,
            } => {
                ensure!(
                    *shape_index < input.slots.len(),
                    "decor op[{idx}] replace_slot shape_index={shape_index} out of bounds (slots={})",
                    input.slots.len()
                );
                ensure!(
                    replaced_slots.insert(*shape_index),
                    "decor op[{idx}] duplicate replace_slot for shape_index={shape_index}"
                );
                ensure!(
                    asset == "bookcase" && input.allowed_assets.iter().any(|a| a == asset),
                    "decor op[{idx}] replace_slot asset `{asset}` is not allowlisted"
                );
                validate_rgba(color, idx)?;
            }
            DecorOp::PlaceMesh {
                object_id,
                asset,
                pos,
                scale,
                yaw,
                color,
                align_top_y,
                ..
            } => {
                ensure!(
                    matches!(asset.as_str(), "floor" | "pillar" | "brazier" | "obelisk")
                        && input.allowed_assets.iter().any(|a| a == asset),
                    "decor op[{idx}] place_mesh asset `{asset}` is not allowlisted"
                );
                if let Some(oid) = object_id {
                    ensure!(!oid.is_empty(), "decor op[{idx}] object_id must not be empty");
                    ensure!(
                        placed_assets.insert(oid.clone(), asset.clone()).is_none(),
                        "decor op[{idx}] duplicate placed object_id `{oid}`"
                    );
                }
                for (c_idx, v) in pos.iter().enumerate() {
                    ensure!(
                        v.is_finite() && (-1000.0..=1000.0).contains(v),
                        "decor op[{idx}] pos[{c_idx}]={v} out of bounds"
                    );
                }
                ensure!(
                    scale.is_finite() && *scale > 0.0 && *scale <= 50.0,
                    "decor op[{idx}] scale={scale} must be in (0, 50]"
                );
                yaw.validate()
                    .with_context(|| format!("decor op[{idx}] invalid yaw"))?;
                validate_rgba(color, idx)?;
                if let Some(top_y) = align_top_y {
                    ensure!(
                        top_y.is_finite() && (-100.0..=100.0).contains(top_y),
                        "decor op[{idx}] align_top_y={top_y} out of bounds"
                    );
                }
            }
            DecorOp::SpawnVfx {
                vfx,
                anchor_object_id,
                offset_y_m,
                scale,
                ..
            } => {
                ensure!(
                    DECOR_ALLOWED_VFX.contains(&vfx.as_str()),
                    "decor op[{idx}] unknown vfx `{vfx}`"
                );
                let anchor_asset = placed_assets.get(anchor_object_id).with_context(|| {
                    format!(
                        "decor op[{idx}] spawn_vfx anchor `{anchor_object_id}` was not placed in this plan"
                    )
                })?;
                ensure!(
                    anchor_asset == "brazier",
                    "decor op[{idx}] spawn_vfx `{vfx}` requires a `brazier` anchor (got `{anchor_asset}`)"
                );
                ensure!(
                    offset_y_m.is_finite() && (-10.0..=10.0).contains(offset_y_m),
                    "decor op[{idx}] offset_y_m={offset_y_m} out of bounds"
                );
                ensure!(
                    scale.is_finite() && *scale > 0.0 && *scale <= 20.0,
                    "decor op[{idx}] vfx scale={scale} must be in (0, 20]"
                );
            }
        }
    }

    Ok(Some(DecorPlan { rig_preset, ops }))
}

fn validate_rgba(color: &[f32; 4], op_idx: usize) -> Result<()> {
    for (i, c) in color.iter().enumerate() {
        ensure!(
            c.is_finite() && (0.0..=4.0).contains(c),
            "decor op[{op_idx}] color[{i}]={c} must be finite within [0, 4]"
        );
    }
    Ok(())
}

/// Produce an optional validated B2 [`DecorPlan`] via either the Rust default or an explicit Luau rule.
pub fn plan_archive_decor_with_switch(
    input: &DecorPlanInput,
    switch: &CreativeGenSwitch,
) -> Result<(Option<DecorPlan>, CreativeRuleProvenance)> {
    match switch {
        CreativeGenSwitch::RustDefault => {
            let plan = plan_archive_decor_rust(input)?;
            let provenance = CreativeRuleProvenance::rust_default(
                "rust:archive_decor_default",
                "plan_archive_decor_rust",
            );
            Ok((plan, provenance))
        }
        CreativeGenSwitch::Luau(_rule) => {
            #[cfg(feature = "script")]
            {
                let (raw, provenance) =
                    run_creative_luau_rule::<DecorPlanInput, DecorPlanResult>(_rule, input)?;
                let plan = validate_decor_plan(input, raw)?;
                eprintln!("[rge-creative] b2_archive_decor {}", provenance.log_line());
                Ok((plan, provenance))
            }
            #[cfg(not(feature = "script"))]
            {
                bail!(
                    "CreativeGenSwitch::Luau requires building `agf-client` with `--features script`"
                );
            }
        }
    }
}

/// Complete UE5-grade lighting, atmosphere, post-FX, and persistent VFX rig for the dungeon showcase.
#[derive(Clone, Debug)]
pub struct DungeonCreativeRig {
    pub base_vfx: Vec<VfxEffect>,
    pub lighting_ext: SceneLightingExt,
    pub post_fx: PostFx,
    pub environment: Environment,
    pub clear_rgba: [f64; 4],
    pub gen_rule: CreativeRuleProvenance,
}

/// Atomically apply a validated B2 [`DecorPlan`] to `scene` and construct its [`DungeonCreativeRig`].
pub fn apply_decor_plan(
    scene: &mut Scene,
    plan: &DecorPlan,
    provenance: CreativeRuleProvenance,
) -> Result<DungeonCreativeRig> {
    ensure!(
        plan.rig_preset == "archive_dungeon",
        "unsupported decor rig_preset `{}`",
        plan.rig_preset
    );
    let meshes = dungeon_meshes()?;
    let mut shapes: Vec<Shape> = scene.shapes.to_vec();
    let mut base_vfx = Vec::new();
    let mut brazier_anchors: BTreeMap<String, ([f32; 3], f32)> = BTreeMap::new();
    let mut obelisk_pos = [24.4f32, 0.0, 24.4];

    for op in &plan.ops {
        match op {
            DecorOp::ReplaceSlot {
                shape_index,
                asset,
                color,
            } => {
                ensure!(
                    *shape_index < shapes.len(),
                    "replace_slot shape_index={shape_index} out of bounds"
                );
                let mesh = match asset.as_str() {
                    "bookcase" => Arc::clone(&meshes.bookcase),
                    other => bail!("unsupported replace_slot asset `{other}`"),
                };
                let [bmin, bmax] = mesh.bounds;
                let sh = &mut shapes[*shape_index];
                sh.placement.mesh = Some(mesh);
                sh.min = bmin;
                sh.max = bmax;
                sh.color = *color;
            }
            DecorOp::PlaceMesh {
                object_id,
                asset,
                pos,
                scale,
                yaw,
                color,
                passthrough,
                align_top_y,
            } => {
                let mesh = match asset.as_str() {
                    "floor" => Arc::clone(&meshes.floor),
                    "pillar" => Arc::clone(&meshes.pillar),
                    "brazier" => Arc::clone(&meshes.brazier),
                    "obelisk" => Arc::clone(&meshes.obelisk),
                    other => bail!("unsupported place_mesh asset `{other}`"),
                };
                let [min, max] = mesh.bounds;
                let yaw_rad = yaw.to_rad();
                let mut adjusted_pos = *pos;
                if let Some(top_y) = align_top_y {
                    adjusted_pos[1] = top_y - max[1] * *scale;
                }
                let model = if yaw_rad == 0.0 && (*scale - 1.0).abs() == 0.0 {
                    Mat4::from_translation(Vec3::from(adjusted_pos))
                } else {
                    Mat4::from_translation(Vec3::from(adjusted_pos))
                        * Mat4::from_rotation_y(yaw_rad)
                        * Mat4::from_scale(Vec3::splat(*scale))
                };
                if asset == "brazier"
                    && let Some(oid) = object_id
                {
                    brazier_anchors.insert(oid.clone(), (adjusted_pos, *scale));
                }
                if asset == "obelisk" {
                    obelisk_pos = adjusted_pos;
                }
                shapes.push(Shape {
                    placement: Placement {
                        mesh: Some(mesh),
                        model,
                        passthrough: *passthrough,
                        ..Default::default()
                    },
                    min,
                    max,
                    color: *color,
                    object: object_id.clone(),
                    cell: None,
                });
            }
            DecorOp::SpawnVfx {
                vfx,
                anchor_object_id,
                offset_y_m,
                scale,
                seed,
            } => {
                ensure!(vfx == "brazier_flame", "unsupported decor vfx `{vfx}`");
                let (anchor_pos, anchor_scale) = brazier_anchors
                    .get(anchor_object_id)
                    .copied()
                    .with_context(|| {
                        format!("spawn_vfx anchor `{anchor_object_id}` missing from placed braziers")
                    })?;
                let flame_pos = [
                    anchor_pos[0],
                    anchor_pos[1] + meshes.brazier_flame_y * anchor_scale + *offset_y_m,
                    anchor_pos[2],
                ];
                base_vfx.push(VfxEffect::BrazierFlame {
                    pos: flame_pos,
                    scale: *scale,
                    seed: *seed,
                });
            }
        }
    }

    // Commit atomically only after every op succeeded.
    scene.shapes = Arc::from(shapes);

    // 5. UE5-grade warm-firelight vs. cool-arcane-moonlight lighting rig + atmosphere + Dual-Kawase Bloom + ACES
    let static_lights = vec![
        // Cool arcane sapphire light radiating from the runic obelisk crystal apex
        PointLight {
            pos: [obelisk_pos[0], 3.15, obelisk_pos[2]],
            range: 13.5,
            color: [0.18, 0.72, 1.0],
            intensity: 28.0,
            flicker_hz: 1.4,
            flicker_amp: 0.14,
            seed: 707,
            spot_dir: [0., -1., 0.],
            spot_cos_outer: -1.0,
            spot_cos_inner: -1.0,
        },
        // Warm lantern accent over the red archive gate
        PointLight {
            pos: [22.9, 2.5, 27.1],
            range: 10.5,
            color: [1.0, 0.62, 0.24],
            intensity: 18.0,
            flicker_hz: 4.2,
            flicker_amp: 0.12,
            seed: 404,
            spot_dir: [0., -1., 0.],
            spot_cos_outer: -1.0,
            spot_cos_inner: -1.0,
        },
        // Dramatic cool overhead moonbeam spotlight onto the knight's starting clearing
        PointLight {
            pos: [13.6, 6.2, 24.6],
            range: 16.0,
            color: [0.52, 0.72, 1.0],
            intensity: 24.0,
            flicker_hz: 0.0,
            flicker_amp: 0.0,
            seed: 11,
            spot_dir: [0.06, -0.99, 0.08],
            spot_cos_outer: 0.72,
            spot_cos_inner: 0.88,
        },
    ];

    let lighting_ext = SceneLightingExt {
        lights: static_lights,
        atmosphere: Atmosphere {
            hemi_enabled: true,
            sky_color: [0.10, 0.16, 0.30],
            ground_color: [0.16, 0.09, 0.05],
            env_spec_strength: 1.05,
            fog_color: [0.025, 0.032, 0.058],
            fog_density: 0.012,
            fog_height_falloff: 0.32,
            fog_start: 18.0,
            ..Default::default()
        },
    };

    let post_fx = PostFx {
        enabled: true,
        exposure: 1.35,
        bloom_threshold: 0.78,
        bloom_intensity: 0.62,
        contrast: 1.10,
        saturation: 1.14,
        temperature: 0.06,
        vignette: 0.24,
        ..Default::default()
    };

    // Moody moonlit directional sun so flickering braziers & arcane obelisk carve dramatic UE5 pools of light
    let environment = Environment {
        azimuth: 0.72,
        elevation: -0.78,
        illuminance: 2200.0,
        ambient: 45.0,
        shadows: true,
    };

    Ok(DungeonCreativeRig {
        base_vfx,
        lighting_ext,
        post_fx,
        environment,
        clear_rgba: [0.016, 0.019, 0.030, 1.0],
        gen_rule: provenance,
    })
}

/// Enrich a scene using an explicit `scene_id` and [`CreativeGenSwitch`]. Returns `Ok(None)` and
/// leaves `scene` completely untouched when the planner skips the scene.
pub fn enrich_dungeon_scene_with_switch(
    scene_id: &str,
    scene: &mut Scene,
    switch: &CreativeGenSwitch,
) -> Result<Option<DungeonCreativeRig>> {
    let input = decor_input_from_scene(scene_id, scene);
    let (Some(plan), provenance) = plan_archive_decor_with_switch(&input, switch)? else {
        return Ok(None);
    };
    apply_decor_plan(scene, &plan, provenance).map(Some)
}

/// Enrich the `archive-room` showcase scene with procedural 3D PBR flagstone floor,
/// 4 sculpted fluted Gothic pillars, 2 hammered-bronze braziers with socket-mounted flames,
/// and 1 glowing arcane obsidian obelisk + UE5 warm/cool multi-light & HDR Bloom rig.
pub fn enrich_dungeon_scene(scene: &mut Scene) -> Result<DungeonCreativeRig> {
    enrich_dungeon_scene_with_switch(ARCHIVE_SCENE_ID, scene, &CreativeGenSwitch::RustDefault)?
        .context("default archive decor rule unexpectedly skipped east-archive")
}

/// Build an immutable content-addressed candidate artifact for `rge_build_candidate`.
pub fn build_candidate(args: &Value) -> Result<Value> {
    let kind = args["kind"]
        .as_str()
        .context("rge_build_candidate requires `kind` (`mesh`, `material`, `sfx`, `score`)")?;
    let out_dir = args["out_dir"]
        .as_str()
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("rge-candidates"));
    std::fs::create_dir_all(&out_dir)?;

    match kind {
        "mesh" => {
            let recipe: MeshRecipe = if let Some(preset) = args["preset"].as_str() {
                let param = args["param"].as_f64().unwrap_or(0.46) as f32;
                match preset {
                    "brazier" => mesh_gen::preset_brazier(param),
                    "gothic_pillar" => mesh_gen::preset_gothic_pillar(args["param"].as_f64().unwrap_or(3.8) as f32),
                    "arcane_obelisk" => mesh_gen::preset_arcane_obelisk(args["param"].as_f64().unwrap_or(3.1) as f32),
                    "dungeon_floor" => mesh_gen::preset_dungeon_floor_slab(16.0, 10.0),
                    other => bail!("unknown mesh preset `{other}`"),
                }
            } else {
                serde_json::from_value(args["recipe"].clone())
                    .context("mesh candidate requires `preset` or `recipe`")?
            };
            match mesh_gen::build_glb(&recipe) {
                Ok(built) => {
                    let short = &built.sha256[..built.sha256.len().min(19)].replace(':', "_");
                    let glb_path = out_dir.join(format!("{}_{}.glb", recipe.name, short));
                    std::fs::write(&glb_path, &built.glb_bytes)?;
                    let audit = mesh_gen::audit_glb(&built.glb_bytes)?;
                    let manifest = json!({
                        "candidate_revision": built.sha256,
                        "kind": "mesh",
                        "name": recipe.name,
                        "path": glb_path,
                        "triangles": built.triangles,
                        "bounds_min": built.bounds_min,
                        "bounds_max": built.bounds_max,
                        "sockets": built.sockets,
                        "audit": audit,
                        "diagnostics": built.diagnostics,
                    });
                    let mpath = out_dir.join(format!("{}_{}.manifest.json", recipe.name, short));
                    std::fs::write(&mpath, serde_json::to_vec_pretty(&manifest)?)?;
                    Ok(json!({ "ok": true, "manifest_path": mpath, "candidate": manifest }))
                }
                Err(err) => Ok(json!({
                    "ok": false,
                    "kind": "mesh",
                    "error": format!("{err:#}"),
                })),
            }
        }
        "material" => {
            let recipe: MatRecipe = serde_json::from_value(args["recipe"].clone())
                .context("material candidate requires `recipe`")?;
            let baked = mat_gen::bake_material(&recipe)?;
            let mut hasher = Sha256::new();
            hasher.update(&baked.albedo_png);
            hasher.update(&baked.normal_png);
            hasher.update(&baked.metallic_roughness_png);
            hasher.update(&baked.ao_png);
            let rev = format!("sha256:{:x}", hasher.finalize());
            let tag = &rev[7..19];
            let p_albedo = out_dir.join(format!("mat_{tag}_albedo.png"));
            let p_normal = out_dir.join(format!("mat_{tag}_normal.png"));
            let p_orm = out_dir.join(format!("mat_{tag}_mr.png"));
            let p_ao = out_dir.join(format!("mat_{tag}_ao.png"));
            std::fs::write(&p_albedo, &baked.albedo_png)?;
            std::fs::write(&p_normal, &baked.normal_png)?;
            std::fs::write(&p_orm, &baked.metallic_roughness_png)?;
            std::fs::write(&p_ao, &baked.ao_png)?;
            let mut out = json!({
                "ok": true,
                "candidate_revision": rev,
                "kind": "material",
                "size": baked.size,
                "artifacts": {
                    "albedo": p_albedo,
                    "normal": p_normal,
                    "metallic_roughness": p_orm,
                    "ao": p_ao,
                }
            });
            if let Some(em) = &baked.emissive_png {
                let p_em = out_dir.join(format!("mat_{tag}_emissive.png"));
                std::fs::write(&p_em, em)?;
                out["artifacts"]["emissive"] = json!(p_em);
            }
            Ok(out)
        }
        "sfx" => {
            let rate = args["rate"].as_u64().unwrap_or(44_100) as u32;
            let seed = args["seed"].as_u64().unwrap_or(42);
            let recipe: SfxRecipe = if let Some(preset) = args["preset"].as_str() {
                match preset {
                    "coc_revolver_shot" => synth::preset_coc_revolver_shot(seed),
                    "arcane_fireball" => synth::preset_arcane_fireball(seed),
                    "brazier_crackle" => synth::preset_brazier_crackle(seed),
                    "steel_sword_clash" => synth::preset_steel_sword_clash(seed),
                    other => bail!("unknown sfx preset `{other}`"),
                }
            } else {
                serde_json::from_value(args["recipe"].clone())
                    .context("sfx candidate requires `preset` or `recipe`")?
            };
            let pcm = synth::render_sfx(&recipe, rate)?;
            let wav = pcm.encode_wav();
            let rev = format!("sha256:{:x}", Sha256::digest(&wav));
            let tag = &rev[7..19];
            let wav_path = out_dir.join(format!("{}_{tag}.wav", recipe.name));
            let spec_path = args["out"]
                .as_str()
                .map(PathBuf::from)
                .unwrap_or_else(|| out_dir.join(format!("{}_{tag}_spectrogram.png", recipe.name)));
            if let Some(p) = spec_path.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(p)?;
            }
            std::fs::write(&wav_path, &wav)?;
            let probe = synth::probe_pcm(&pcm, &recipe.name);
            synth::render_spectrogram_png(&pcm, &spec_path, &recipe.name)?;
            Ok(json!({
                "ok": true,
                "candidate_revision": rev,
                "kind": "sfx",
                "wav_path": wav_path,
                "path": spec_path,
                "probe": probe,
            }))
        }
        "score" => {
            let rate = args["rate"].as_u64().unwrap_or(44_100) as u32;
            let recipe: ScoreRecipe = if args["preset"].as_str() == Some("dungeon_score")
                || args.get("recipe").is_none()
            {
                synth::preset_dungeon_score()
            } else {
                serde_json::from_value(args["recipe"].clone())
                    .context("invalid score `recipe`")?
            };
            let rendered = synth::render_score(&recipe, rate)?;
            let wav = rendered.mix.encode_wav();
            let rev = format!("sha256:{:x}", Sha256::digest(&wav));
            let tag = &rev[7..19];
            let wav_path = out_dir.join(format!("score_{tag}_mix.wav"));
            let spec_path = args["out"]
                .as_str()
                .map(PathBuf::from)
                .unwrap_or_else(|| out_dir.join(format!("score_{tag}_spectrogram.png")));
            if let Some(p) = spec_path.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(p)?;
            }
            std::fs::write(&wav_path, &wav)?;
            let probe = synth::probe_pcm(&rendered.mix, &recipe.title);
            synth::render_spectrogram_png(&rendered.mix, &spec_path, &recipe.title)?;
            let mut stem_paths = serde_json::Map::new();
            for (sname, spcm) in &rendered.stems {
                let sp = out_dir.join(format!("score_{tag}_stem_{sname}.wav"));
                std::fs::write(&sp, spcm.encode_wav())?;
                stem_paths.insert(sname.clone(), json!(sp));
            }
            Ok(json!({
                "ok": true,
                "candidate_revision": rev,
                "kind": "score",
                "wav_path": wav_path,
                "stems": stem_paths,
                "path": spec_path,
                "probe": probe,
            }))
        }
        other => bail!("unsupported candidate kind `{other}`"),
    }
}

/// Render a 2×2 3D turntable contact sheet (Iso / Front / Side / Rear-Iso) for a GLB or procedural
/// mesh preset using the default Rust planning path.
pub fn preview_mesh_turntable(renderer: &mut Renderer, args: &Value) -> Result<Value> {
    preview_mesh_turntable_with_switch(renderer, args, &CreativeGenSwitch::RustDefault)
}

/// Render a 3D turntable contact sheet using an explicit [`CreativeGenSwitch`] (Rust default or
/// Luau rule). Logs rule provenance (D6) and records it in the returned JSON.
pub fn preview_mesh_turntable_with_switch(
    renderer: &mut Renderer,
    args: &Value,
    switch: &CreativeGenSwitch,
) -> Result<Value> {
    let input = turntable_input_from_args(args);
    let (plan, provenance) = plan_mesh_turntable_with_switch(&input, switch)?;
    let out_path = args["out"]
        .as_str()
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("rge-mesh-turntable.png"));
    execute_mesh_turntable(renderer, &plan, &out_path, &provenance)
}

/// Pure Rust execution kernel for a validated B1 [`TurntablePlan`].
pub fn execute_mesh_turntable(
    renderer: &mut Renderer,
    plan: &TurntablePlan,
    out_path: &Path,
    provenance: &CreativeRuleProvenance,
) -> Result<Value> {
    let glb_bytes = match &plan.subject {
        TurntableSubject::Glb { path_id } => {
            std::fs::read(path_id).with_context(|| format!("read GLB {path_id}"))?
        }
        TurntableSubject::Preset { preset, param } => {
            let recipe = match preset.as_str() {
                "brazier" => mesh_gen::preset_brazier(param.unwrap_or(0.46) as f32),
                "gothic_pillar" => mesh_gen::preset_gothic_pillar(param.unwrap_or(3.8) as f32),
                "arcane_obelisk" => mesh_gen::preset_arcane_obelisk(param.unwrap_or(3.1) as f32),
                "dungeon_floor" => mesh_gen::preset_dungeon_floor_slab(4.0, 4.0),
                other => bail!("unknown mesh preset `{other}`"),
            };
            mesh_gen::build_glb(&recipe)?.glb_bytes
        }
    };
    let audit = mesh_gen::audit_glb(&glb_bytes)?;
    let mesh = Arc::new(agf_assets::model::load(&glb_bytes, Some(0), |_| {
        bail!("external GLB buffer unsupported")
    })?);
    let [bmin, bmax] = mesh.bounds;
    let center = (Vec3::from(bmin) + Vec3::from(bmax)) * 0.5;
    let extent = (Vec3::from(bmax) - Vec3::from(bmin)).max(Vec3::splat(0.5));
    let span = extent.x.max(extent.y).max(extent.z);

    // Build turntable stage with subtle pedestal + the inspected mesh
    let stage = Scene {
        visibility: None,
        bounds: [-span * 1.5, -span * 1.5, span * 1.5, span * 1.5],
        shapes: Arc::from([
            Shape {
                placement: Placement {
                    model: Mat4::from_translation(Vec3::new(-span * 1.1, -0.08, -span * 1.1))
                        * Mat4::from_scale(Vec3::new(span * 2.2, 0.08, span * 2.2)),
                    ..Default::default()
                },
                min: [0., 0., 0.],
                max: [1., 1., 1.],
                color: [0.06, 0.06, 0.075, 1.0],
                object: None,
                cell: None,
            },
            Shape {
                placement: Placement {
                    mesh: Some(Arc::clone(&mesh)),
                    model: Mat4::IDENTITY,
                    ..Default::default()
                },
                min: bmin,
                max: bmax,
                color: [1., 1., 1., 1.],
                object: Some("subject".into()),
                cell: None,
            },
        ]),
    };

    let tile_w = plan.grid.tile_px;
    let tile_h = plan.grid.tile_px;
    let cols = plan.grid.cols;
    let rows = plan.grid.rows;
    renderer.resize([tile_w, tile_h])?;
    renderer.clear_rgba = [0.025, 0.028, 0.040, 1.0];
    renderer.environment = Some(Environment {
        azimuth: 0.75,
        elevation: -0.65,
        illuminance: 10500.0,
        ambient: 140.0,
        shadows: true,
    });
    renderer.set_lighting_ext(SceneLightingExt {
        lights: vec![
            PointLight {
                pos: [center.x + span * 1.6, center.y + span * 0.9, center.z + span * 1.3],
                range: span * 6.0,
                color: [1.0, 0.72, 0.40],
                intensity: 6.5,
                flicker_hz: 0.0,
                flicker_amp: 0.0,
                seed: 1,
                spot_dir: [0., -1., 0.],
                spot_cos_outer: -1.0,
                spot_cos_inner: -1.0,
            },
            PointLight {
                pos: [center.x - span * 1.7, center.y + span * 1.1, center.z - span * 1.2],
                range: span * 6.0,
                color: [0.38, 0.65, 1.0],
                intensity: 4.5,
                flicker_hz: 0.0,
                flicker_amp: 0.0,
                seed: 2,
                spot_dir: [0., -1., 0.],
                spot_cos_outer: -1.0,
                spot_cos_inner: -1.0,
            },
        ],
        atmosphere: Atmosphere {
            hemi_enabled: true,
            sky_color: [0.22, 0.28, 0.42],
            ground_color: [0.14, 0.10, 0.07],
            env_spec_strength: 0.9,
            fog_color: [0.025, 0.028, 0.04],
            fog_density: 0.0,
            fog_height_falloff: 0.0,
            fog_start: 100.0,
            ..Default::default()
        },
    });
    renderer.set_post_fx(PostFx::diorama_hdr());
    renderer.set_vfx(Vec::new());

    let mut sheet = RgbaImage::from_pixel(tile_w * cols, tile_h * rows, Rgba([16, 16, 20, 255]));
    let mut view_names = Vec::with_capacity(plan.views.len());
    for (idx, view) in plan.views.iter().enumerate() {
        view_names.push(view.name.clone());
        let pose = agf_core::camera::Pose {
            projection: agf_core::camera::Projection::Perspective,
            focus: agf_core::camera::Focus {
                u: center.x,
                v: center.z,
                h: center.y,
            },
            distance: (span * view.distance_scale).max(view.min_distance_m),
            yaw_rad: view.yaw.to_rad(),
            pitch_rad: view.pitch_rad,
            ortho_height: span * 1.7,
            fov_y_rad: view.fov_y_rad,
            near: 0.08,
            far: span * 16.0 + 40.0,
            controls: agf_core::camera::Controls {
                min_distance: 0.5,
                max_distance: 100.0,
                min_ortho_height: 0.5,
                max_ortho_height: 100.0,
                min_pitch_rad: -1.4,
                max_pitch_rad: -0.05,
            },
        };
        let cam = pose.camera(Mode::Diorama, [tile_w, tile_h]);
        renderer.camera = Some(cam);
        let sub = renderer.draw(&stage, Mode::Diorama, [0, 0, tile_w, tile_h], false, None, None)?;
        renderer.gpu.wait(sub)?;
        let cap = renderer.capture()?;
        let gx = (idx as u32 % cols) * tile_w;
        let gy = (idx as u32 / cols) * tile_h;
        let row_bytes = (cap.size[0] * 4) as usize;
        for y in 0..tile_h {
            let row = (y as usize) * row_bytes;
            for x in 0..tile_w {
                let off = row + (x * 4) as usize;
                sheet.put_pixel(
                    gx + x,
                    gy + y,
                    Rgba([cap.pixels[off], cap.pixels[off + 1], cap.pixels[off + 2], 255]),
                );
            }
        }
    }

    if let Some(p) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(p)?;
    }
    sheet.save(out_path)?;
    Ok(json!({
        "ok": true,
        "kind": "mesh_turntable",
        "path": out_path,
        "views": view_names,
        "bounds_max": bmax,
        "render_profile": "diorama_hdr",
        "audit": audit,
        "gen_rule": provenance,
    }))
}

/// Render a 2×3 deterministic temporal VFX storyboard (muted audio, O(1) `seek(t)`) on our UE5 dungeon hall!
pub fn preview_vfx_storyboard(renderer: &mut Renderer, args: &Value) -> Result<Value> {
    let preset = args["preset"].as_str().unwrap_or("arcane_fireball");
    let proj_path = Path::new("examples/archive-room/project.agf.json");
    let snap_path = Path::new("examples/archive-room/initial-view.json");
    let (mut scene, _, _) =
        crate::ui_host::load_optional_scene(Some(proj_path), Some(snap_path), Mode::Diorama)?
            .context("failed to load archive-room scene")?;
    let rig = enrich_dungeon_scene(&mut scene)?;

    let (times, effects_builder): (Vec<f32>, Box<dyn Fn() -> Vec<VfxEffect>>) = match preset {
        "arcane_fireball" => (
            vec![0.10, 0.30, 0.58, 0.88, 1.00, 1.40],
            Box::new(|| {
                vec![VfxEffect::ArcaneFireball {
                    origin: [14.2, 1.05, 25.0],
                    target: [22.2, 0.55, 26.2],
                    start_sec: 0.0,
                    flight_dur: 0.65,
                    seed: 42,
                }]
            }),
        ),
        "coc_gunshot" => (
            vec![0.014, 0.045, 0.095, 0.24, 0.58, 1.15],
            Box::new(|| {
                vec![VfxEffect::CocGunshot {
                    origin: [14.4, 1.22, 25.1],
                    target: [22.4, 1.05, 26.4],
                    start_sec: 0.0,
                    seed: 1924,
                }]
            }),
        ),
        "brazier_flame" => (
            vec![0.0, 0.25, 0.50, 0.85, 1.25, 1.80],
            Box::new(Vec::new),
        ),
        other => bail!("unknown vfx preset `{other}`"),
    };

    let tile_w = 560u32;
    let tile_h = 340u32;
    renderer.resize([tile_w, tile_h])?;
    renderer.clear_rgba = rig.clear_rgba;
    renderer.environment = Some(rig.environment);
    renderer.set_lighting_ext(rig.lighting_ext.clone());
    renderer.set_post_fx(rig.post_fx);

    let mut all_vfx = rig.base_vfx.clone();
    all_vfx.extend(effects_builder());
    renderer.set_vfx(all_vfx);

    let cam_pose = agf_core::camera::Pose {
        projection: agf_core::camera::Projection::Perspective,
        focus: agf_core::camera::Focus {
            u: 18.2,
            v: 25.4,
            h: 0.9,
        },
        distance: 13.8,
        yaw_rad: 0.42,
        pitch_rad: -0.50,
        ortho_height: 12.0,
        fov_y_rad: 0.68,
        near: 0.1,
        far: 120.0,
        controls: agf_core::camera::Controls {
            min_distance: 2.0,
            max_distance: 80.0,
            min_ortho_height: 2.0,
            max_ortho_height: 80.0,
            min_pitch_rad: -1.4,
            max_pitch_rad: -0.1,
        },
    };
    let cam = cam_pose.camera(Mode::Diorama, [tile_w, tile_h]);
    renderer.camera = Some(cam);

    let mut sheet = RgbaImage::from_pixel(tile_w * 3, tile_h * 2, Rgba([12, 12, 16, 255]));
    let mut frames_meta = Vec::new();
    for (idx, &t) in times.iter().enumerate() {
        renderer.time_seconds = t;
        let sub = renderer.draw(&scene, Mode::Diorama, [0, 0, tile_w, tile_h], false, None, None)?;
        renderer.gpu.wait(sub)?;
        let cap = renderer.capture()?;
        let mut mean_luma = 0.0f64;
        let mut peak_luma = 0.0f64;
        let mut bright_px = 0u64;
        let gx = (idx as u32 % 3) * tile_w;
        let gy = (idx as u32 / 3) * tile_h;
        let row_bytes = (cap.size[0] * 4) as usize;
        for y in 0..tile_h {
            let row = (y as usize) * row_bytes;
            for x in 0..tile_w {
                let off = row + (x * 4) as usize;
                let (r, g, b) = (cap.pixels[off], cap.pixels[off + 1], cap.pixels[off + 2]);
                let l = (0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b)) / 255.0;
                mean_luma += l;
                if l > peak_luma {
                    peak_luma = l;
                }
                if l > 0.75 {
                    bright_px += 1;
                }
                sheet.put_pixel(gx + x, gy + y, Rgba([r, g, b, 255]));
            }
        }
        let total = f64::from(tile_w * tile_h);
        frames_meta.push(json!({
            "time_s": t,
            "mean_luma": ((mean_luma / total) * 1000.0).round() / 1000.0,
            "peak_luma": (peak_luma * 1000.0).round() / 1000.0,
            "bright_pct": ((bright_px as f64 / total) * 10000.0).round() / 100.0,
        }));
    }

    let out_path = args["out"]
        .as_str()
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join(format!("rge-vfx-{preset}-storyboard.png")));
    if let Some(p) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(p)?;
    }
    sheet.save(&out_path)?;
    Ok(json!({
        "ok": true,
        "kind": "vfx_storyboard",
        "preset": preset,
        "audio_muted": true,
        "render_profile": "diorama_hdr",
        "path": out_path,
        "frames": frames_meta,
        "gen_rule": rig.gen_rule,
    }))
}

/// Audition a WAV file or built-in pure-math preset via `AdaptiveAudioEngine` for human review.
pub fn audio_play(audio: &mut crate::music::AdaptiveAudioEngine, args: &Value) -> Result<Value> {
    if let Some(wav_path) = args["path"].as_str() {
        audio.play_wav_file(Path::new(wav_path))?;
        return Ok(json!({ "ok": true, "played": wav_path }));
    }
    let preset = args["preset"].as_str().unwrap_or("coc_revolver_shot");
    let seed = args["seed"].as_u64().unwrap_or(42);
    let pcm: StereoPcm = match preset {
        "coc_revolver_shot" => synth::render_sfx(&synth::preset_coc_revolver_shot(seed), 44_100)?,
        "arcane_fireball" => synth::render_sfx(&synth::preset_arcane_fireball(seed), 44_100)?,
        "brazier_crackle" => synth::render_sfx(&synth::preset_brazier_crackle(seed), 44_100)?,
        "steel_sword_clash" => synth::render_sfx(&synth::preset_steel_sword_clash(seed), 44_100)?,
        "dungeon_score" => synth::render_score(&synth::preset_dungeon_score(), 44_100)?.mix,
        other => bail!("unknown audio preset `{other}`"),
    };
    let probe = synth::probe_pcm(&pcm, preset);
    audio.play_sfx(&pcm)?;
    Ok(json!({
        "ok": true,
        "played_preset": preset,
        "probe": probe,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b1_turntable_rust_plan_matches_legacy_defaults_and_angle_bits() {
        let input = turntable_input_from_args(&json!({}));
        let (plan, prov) =
            plan_mesh_turntable_with_switch(&input, &CreativeGenSwitch::RustDefault).unwrap();
        assert_eq!(prov.backend, "rust_default");
        assert_eq!(
            plan.subject,
            TurntableSubject::Preset {
                preset: "brazier".into(),
                param: None,
            }
        );
        assert_eq!(
            plan.grid,
            TurntableGrid {
                cols: 2,
                rows: 2,
                tile_px: 512,
            }
        );
        let names: Vec<&str> = plan.views.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, vec!["iso_front", "front", "side", "iso_back"]);
        assert_eq!(
            plan.views[2].yaw.to_rad().to_bits(),
            std::f32::consts::FRAC_PI_2.to_bits()
        );
    }

    #[test]
    fn b1_turntable_validator_rejects_forged_glb_and_invalid_specs() {
        let input = turntable_input_from_args(&json!({ "preset": "brazier" }));
        let valid = plan_mesh_turntable_rust(&input).unwrap();

        // Forged GLB path when none was requested must be rejected.
        let forged = TurntablePlanResult::Ok {
            grid: valid.grid.clone(),
            subject: TurntableSubject::Glb {
                path_id: "/etc/passwd".into(),
            },
            views: valid.views.clone(),
        };
        assert!(validate_turntable_plan(&input, forged).is_err());

        // Different GLB path than requested must be rejected.
        let glb_input = turntable_input_from_args(&json!({ "glb": "a.glb" }));
        let wrong_glb = TurntablePlanResult::Ok {
            grid: valid.grid.clone(),
            subject: TurntableSubject::Glb {
                path_id: "b.glb".into(),
            },
            views: valid.views.clone(),
        };
        assert!(validate_turntable_plan(&glb_input, wrong_glb).is_err());

        // Unknown preset rejected.
        let bad_preset = TurntablePlanResult::Ok {
            grid: valid.grid.clone(),
            subject: TurntableSubject::Preset {
                preset: "dragon".into(),
                param: None,
            },
            views: valid.views.clone(),
        };
        assert!(validate_turntable_plan(&input, bad_preset).is_err());

        // Out-of-range tile_px rejected.
        let bad_grid = TurntablePlanResult::Ok {
            grid: TurntableGrid {
                cols: 2,
                rows: 2,
                tile_px: 4096,
            },
            subject: valid.subject.clone(),
            views: valid.views.clone(),
        };
        assert!(validate_turntable_plan(&input, bad_grid).is_err());

        // Duplicate view names rejected.
        let mut dup_views = valid.views.clone();
        dup_views[1].name = dup_views[0].name.clone();
        let dup = TurntablePlanResult::Ok {
            grid: valid.grid.clone(),
            subject: valid.subject.clone(),
            views: dup_views,
        };
        assert!(validate_turntable_plan(&input, dup).is_err());
    }

    #[cfg(feature = "script")]
    #[test]
    fn b1_turntable_luau_matches_rust_plan_and_records_rule_hash() {
        let switch = CreativeGenSwitch::Luau(CreativeLuauRule::bundled_turntable(42));
        for args in [
            json!({}),
            json!({ "preset": "gothic_pillar", "param": 4.2 }),
            json!({ "preset": "arcane_obelisk", "param": 3.1 }),
            json!({ "preset": "dungeon_floor" }),
            json!({ "glb": "examples/archive-room/models/Knight.glb" }),
        ] {
            let input = turntable_input_from_args(&args);
            let (rust_plan, _) =
                plan_mesh_turntable_with_switch(&input, &CreativeGenSwitch::RustDefault).unwrap();
            let (luau_plan, prov) = plan_mesh_turntable_with_switch(&input, &switch).unwrap();
            assert_eq!(luau_plan, rust_plan, "mismatch for args={args}");
            assert_eq!(prov.backend, "luau");
            assert_eq!(prov.rule_id, BUNDLED_TURNTABLE_RULE_ID);
            assert_eq!(prov.entrypoint, BUNDLED_TURNTABLE_ENTRYPOINT);
            assert_eq!(prov.content_sha256.len(), 64);
            assert_eq!(prov.gen_host_version, rge_script::GEN_HOST_VERSION);
            assert_eq!(prov.seed, 42);
        }

        // Fail-closed on unknown preset and forged GLB path (no silent Rust fallback).
        let bad_input = turntable_input_from_args(&json!({ "preset": "not_a_preset" }));
        assert!(plan_mesh_turntable_with_switch(&bad_input, &switch).is_err());

        let evil_rule = CreativeGenSwitch::Luau(CreativeLuauRule::new(
            "builtin:evil_turntable",
            "plan_turntable",
            r#"
local M = {}
function M.plan_turntable(_input, _rng)
    return {
        status = "ok",
        grid = { cols = 1, rows = 1, tile_px = 256 },
        subject = { kind = "glb", path_id = "secrets/key.glb" },
        views = {
            {
                name = "front",
                yaw = { kind = "quarter_turn", turns = 0 },
                pitch_rad = -0.2,
                fov_y_rad = 0.72,
                distance_scale = 2.0,
                min_distance_m = 1.0,
            }
        }
    }
end
return M
"#,
            1,
        ));
        let ok_input = turntable_input_from_args(&json!({ "preset": "brazier" }));
        assert!(plan_mesh_turntable_with_switch(&ok_input, &evil_rule).is_err());
    }

    #[cfg(not(feature = "script"))]
    #[test]
    fn b1_turntable_luau_switch_fails_closed_without_script_feature() {
        let input = turntable_input_from_args(&json!({}));
        let switch = CreativeGenSwitch::Luau(CreativeLuauRule::bundled_turntable(1));
        assert!(plan_mesh_turntable_with_switch(&input, &switch).is_err());
    }

    fn load_archive_room_scene() -> Scene {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let proj = root.join("examples/archive-room/project.agf.json");
        let snap = root.join("examples/archive-room/initial-view.json");
        let (scene, _, _) =
            crate::ui_host::load_optional_scene(Some(&proj), Some(&snap), Mode::Diorama)
                .unwrap()
                .expect("archive-room scene");
        scene
    }

    fn shape_fingerprint(sh: &Shape) -> String {
        let cols: Vec<u32> = sh
            .placement
            .model
            .to_cols_array()
            .into_iter()
            .map(f32::to_bits)
            .collect();
        let min_b: Vec<u32> = sh.min.into_iter().map(f32::to_bits).collect();
        let max_b: Vec<u32> = sh.max.into_iter().map(f32::to_bits).collect();
        let col_b: Vec<u32> = sh.color.into_iter().map(f32::to_bits).collect();
        format!(
            "obj={:?}|cell={:?}|mesh={}|pass={}|model={cols:?}|min={min_b:?}|max={max_b:?}|color={col_b:?}",
            sh.object,
            sh.cell,
            sh.placement.mesh.is_some(),
            sh.placement.passthrough
        )
    }

    #[cfg(feature = "script")]
    fn scene_and_rig_digest(scene: &Scene, rig: &DungeonCreativeRig) -> String {
        let mut h = Sha256::new();
        for sh in scene.shapes.iter() {
            h.update(shape_fingerprint(sh).as_bytes());
            if let Some(m) = &sh.placement.mesh {
                h.update((m.parts.len() as u64).to_le_bytes());
                for p in &m.parts {
                    h.update((p.vertices.len() as u64).to_le_bytes());
                    for v in &p.vertices {
                        for x in v.position {
                            h.update(x.to_bits().to_le_bytes());
                        }
                        for x in v.normal {
                            h.update(x.to_bits().to_le_bytes());
                        }
                        for x in v.uv {
                            h.update(x.to_bits().to_le_bytes());
                        }
                    }
                    h.update((p.indices.len() as u64).to_le_bytes());
                    for i in &p.indices {
                        h.update(i.to_le_bytes());
                    }
                }
            } else {
                h.update([0u8]);
            }
        }
        h.update(format!("{:?}", rig.base_vfx).as_bytes());
        h.update(format!("{:?}", rig.lighting_ext).as_bytes());
        h.update(format!("{:?}", rig.post_fx).as_bytes());
        h.update(format!("{:?}", rig.environment).as_bytes());
        for c in rig.clear_rgba {
            h.update(c.to_bits().to_le_bytes());
        }
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn b2_archive_decor_rust_applies_to_archive_and_skips_other_scenes() {
        let base = load_archive_room_scene();
        let base_count = base.shapes.len();
        let input = decor_input_from_scene(ARCHIVE_SCENE_ID, &base);
        let shelf_count = input.slots.iter().filter(|s| s.shelf_placeholder).count();
        assert_eq!(shelf_count, 5, "archive-room should expose 5 shelf placeholders");

        let mut archive = base.clone();
        let rig = enrich_dungeon_scene_with_switch(
            ARCHIVE_SCENE_ID,
            &mut archive,
            &CreativeGenSwitch::RustDefault,
        )
        .unwrap()
        .expect("east-archive should be enriched");
        assert_eq!(rig.gen_rule.backend, "rust_default");
        // Floor + 4 pillars + 2 braziers + 1 obelisk = 8 added shapes.
        assert_eq!(archive.shapes.len(), base_count + 8);
        for slot in input.slots.iter().filter(|s| s.shelf_placeholder) {
            assert!(
                archive.shapes[slot.shape_index].placement.mesh.is_some(),
                "shelf slot {} should be replaced with bookcase mesh",
                slot.shape_index
            );
        }
        assert_eq!(rig.base_vfx.len(), 2);
        assert_eq!(rig.lighting_ext.lights.len(), 3);

        // Negative control: non-archive scene is skipped with zero mutation.
        let mut courtyard = base.clone();
        let before: Vec<String> = courtyard.shapes.iter().map(shape_fingerprint).collect();
        let skipped = enrich_dungeon_scene_with_switch(
            "courtyard",
            &mut courtyard,
            &CreativeGenSwitch::RustDefault,
        )
        .unwrap();
        assert!(skipped.is_none());
        let after: Vec<String> = courtyard.shapes.iter().map(shape_fingerprint).collect();
        assert_eq!(before, after);
    }

    #[test]
    fn b2_archive_decor_validator_rejects_bad_ops_atomically() {
        let base = load_archive_room_scene();
        let input = decor_input_from_scene(ARCHIVE_SCENE_ID, &base);

        // Out-of-bounds slot replacement.
        let oob = DecorPlanResult::Apply {
            rig_preset: "archive_dungeon".into(),
            ops: vec![DecorOp::ReplaceSlot {
                shape_index: input.slots.len() + 10,
                asset: "bookcase".into(),
                color: [1.0; 4],
            }],
        };
        assert!(validate_decor_plan(&input, oob).is_err());

        // SpawnVfx referencing a non-brazier anchor.
        let bad_vfx = DecorPlanResult::Apply {
            rig_preset: "archive_dungeon".into(),
            ops: vec![
                DecorOp::PlaceMesh {
                    object_id: Some("pillar-a".into()),
                    asset: "pillar".into(),
                    pos: [0.0; 3],
                    scale: 1.0,
                    yaw: AngleSpec::QuarterTurn { turns: 0 },
                    color: [1.0; 4],
                    passthrough: false,
                    align_top_y: None,
                },
                DecorOp::SpawnVfx {
                    vfx: "brazier_flame".into(),
                    anchor_object_id: "pillar-a".into(),
                    offset_y_m: 0.04,
                    scale: 1.0,
                    seed: 1,
                },
            ],
        };
        assert!(validate_decor_plan(&input, bad_vfx).is_err());
    }

    #[cfg(feature = "script")]
    #[test]
    fn b2_archive_decor_luau_matches_rust_bit_for_bit_and_logs_rule_hash() {
        let base = load_archive_room_scene();
        let input = decor_input_from_scene(ARCHIVE_SCENE_ID, &base);
        let switch = CreativeGenSwitch::Luau(CreativeLuauRule::bundled_archive_decor(77));

        let (rust_plan, _) =
            plan_archive_decor_with_switch(&input, &CreativeGenSwitch::RustDefault).unwrap();
        let (luau_plan, prov) = plan_archive_decor_with_switch(&input, &switch).unwrap();
        assert_eq!(luau_plan, rust_plan);
        assert_eq!(prov.backend, "luau");
        assert_eq!(prov.rule_id, BUNDLED_ARCHIVE_DECOR_RULE_ID);
        assert_eq!(prov.entrypoint, BUNDLED_ARCHIVE_DECOR_ENTRYPOINT);
        assert_eq!(prov.content_sha256.len(), 64);
        assert_eq!(prov.gen_host_version, rge_script::GEN_HOST_VERSION);
        assert_eq!(prov.seed, 77);

        let mut rust_scene = base.clone();
        let rust_rig = enrich_dungeon_scene_with_switch(
            ARCHIVE_SCENE_ID,
            &mut rust_scene,
            &CreativeGenSwitch::RustDefault,
        )
        .unwrap()
        .unwrap();

        let mut luau_scene = base.clone();
        let luau_rig =
            enrich_dungeon_scene_with_switch(ARCHIVE_SCENE_ID, &mut luau_scene, &switch)
                .unwrap()
                .unwrap();

        assert_eq!(luau_scene.shapes.len(), rust_scene.shapes.len());
        for (i, (ls, rs)) in luau_scene
            .shapes
            .iter()
            .zip(rust_scene.shapes.iter())
            .enumerate()
        {
            assert_eq!(
                shape_fingerprint(ls),
                shape_fingerprint(rs),
                "shape[{i}] diverged between Luau and Rust"
            );
            match (&ls.placement.mesh, &rs.placement.mesh) {
                (Some(lm), Some(rm)) => assert!(
                    Arc::ptr_eq(lm, rm),
                    "shape[{i}] mesh Arc should point to same cached mesh"
                ),
                (None, None) => {}
                _ => panic!("shape[{i}] mesh presence mismatch"),
            }
        }
        assert_eq!(format!("{:?}", luau_rig.base_vfx), format!("{:?}", rust_rig.base_vfx));
        assert_eq!(
            format!("{:?}", luau_rig.lighting_ext),
            format!("{:?}", rust_rig.lighting_ext)
        );
        assert_eq!(format!("{:?}", luau_rig.post_fx), format!("{:?}", rust_rig.post_fx));
        assert_eq!(
            format!("{:?}", luau_rig.environment),
            format!("{:?}", rust_rig.environment)
        );
        assert_eq!(luau_rig.clear_rgba, rust_rig.clear_rgba);
        assert_eq!(luau_rig.gen_rule, prov);
        assert_eq!(
            scene_and_rig_digest(&luau_scene, &luau_rig),
            scene_and_rig_digest(&rust_scene, &rust_rig),
            "archive-room scene + rig SHA-256 digest must be byte-identical across Rust and Luau"
        );

        // D6: changing the Luau rule source by 1 comment byte changes content_sha256 while
        // keeping the produced scene digest identical.
        let tweaked_src = format!("{BUNDLED_ARCHIVE_DECOR_RULE_SOURCE}\n-- d6 hash probe\n");
        let tweaked_switch = CreativeGenSwitch::Luau(CreativeLuauRule::new(
            BUNDLED_ARCHIVE_DECOR_RULE_ID,
            BUNDLED_ARCHIVE_DECOR_ENTRYPOINT,
            tweaked_src,
            77,
        ));
        let mut tweaked_scene = base.clone();
        let tweaked_rig =
            enrich_dungeon_scene_with_switch(ARCHIVE_SCENE_ID, &mut tweaked_scene, &tweaked_switch)
                .unwrap()
                .unwrap();
        assert_ne!(
            tweaked_rig.gen_rule.content_sha256, prov.content_sha256,
            "1-byte rule change must alter logged content_sha256 (D6)"
        );
        assert_eq!(
            scene_and_rig_digest(&tweaked_scene, &tweaked_rig),
            scene_and_rig_digest(&rust_scene, &rust_rig)
        );

        // Negative control: non-archive scene skipped cleanly by Luau with zero scene mutation.
        let mut other = base.clone();
        let before: Vec<String> = other.shapes.iter().map(shape_fingerprint).collect();
        let skipped = enrich_dungeon_scene_with_switch("courtyard", &mut other, &switch).unwrap();
        assert!(skipped.is_none());
        let after: Vec<String> = other.shapes.iter().map(shape_fingerprint).collect();
        assert_eq!(before, after);

        // Fail-closed atomicity: a valid replace_slot op followed by an invalid op must abort
        // without mutating any slot in `scene`.
        let first_shelf = input
            .slots
            .iter()
            .find(|s| s.shelf_placeholder)
            .expect("shelf placeholder")
            .shape_index;
        let bad_luau = CreativeGenSwitch::Luau(CreativeLuauRule::new(
            "builtin:bad_decor",
            "plan_decor",
            format!(
                r#"
local M = {{}}
function M.plan_decor(_input, _rng)
    return {{
        status = "apply",
        rig_preset = "archive_dungeon",
        ops = {{
            {{
                kind = "replace_slot",
                shape_index = {first_shelf},
                asset = "bookcase",
                color = {{ 1.0, 1.0, 1.0, 1.0 }},
            }},
            {{
                kind = "spawn_vfx",
                vfx = "brazier_flame",
                anchor_object_id = "missing-brazier",
                offset_y_m = 0.04,
                scale = 1.0,
                seed = 1,
            }},
        }},
    }}
end
return M
"#
            ),
            1,
        ));
        let mut untouched = base.clone();
        assert!(
            enrich_dungeon_scene_with_switch(ARCHIVE_SCENE_ID, &mut untouched, &bad_luau).is_err()
        );
        let after_err: Vec<String> = untouched.shapes.iter().map(shape_fingerprint).collect();
        assert_eq!(before, after_err);
    }

    #[cfg(not(feature = "script"))]
    #[test]
    fn b2_archive_decor_luau_switch_fails_closed_without_script_feature() {
        let mut scene = load_archive_room_scene();
        let switch = CreativeGenSwitch::Luau(CreativeLuauRule::bundled_archive_decor(1));
        assert!(enrich_dungeon_scene_with_switch(ARCHIVE_SCENE_ID, &mut scene, &switch).is_err());
    }
}
