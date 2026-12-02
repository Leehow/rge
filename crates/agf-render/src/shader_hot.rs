//! Additive WGSL hot-reload registry, dependency graph, CPU naga validator, and file watcher.
//!
//! Runtime disk loading and GPU pipeline hot-swapping in `Renderer` are gated behind the default-off
//! `shader-hot` feature so cold builds use only embedded WGSL. The pure-CPU
//! catalog, dependency resolver, naga validator, and file watcher live here so CPU tests can verify
//! composition, targeted invalidation, and error preservation without a GPU.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, SystemTime},
};
use wgpu::naga;

// Smaa landed at 17 and Fsr1 at 18, so SunShafts appends at 19.
const SUN_SHAFTS_INDEX: usize = 19;
const MODEL_ENTRIES: &[&str] = &[
    "vertex",
    "fragment",
    "fragment_stable",
    "prepass_fragment",
    "gi_voxel_fs",
];
const IMPOSTOR_ENTRIES: &[&str] = &["vertex", "fragment", "fragment_stable", "prepass_fragment"];

/// Every non-UI shader module unit owned by `Renderer` and its passes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ShaderUnit {
    Scene,
    Output,
    Outdoor,
    Models,
    Impostor,
    Motion,
    Post,
    Exposure,
    Atmosphere,
    Clouds,
    Dof,
    Temporal,
    Vfx,
    Surface,
    Realism,
    Gi,
    GpuScatter,
    Smaa,
    Fsr1,
    SunShafts,
    Particles,
}

impl ShaderUnit {
    pub const ALL: [ShaderUnit; 21] = [
        ShaderUnit::Scene,
        ShaderUnit::Output,
        ShaderUnit::Outdoor,
        ShaderUnit::Models,
        ShaderUnit::Impostor,
        ShaderUnit::Motion,
        ShaderUnit::Post,
        ShaderUnit::Exposure,
        ShaderUnit::Atmosphere,
        ShaderUnit::Clouds,
        ShaderUnit::Dof,
        ShaderUnit::Temporal,
        ShaderUnit::Vfx,
        ShaderUnit::Surface,
        ShaderUnit::Realism,
        ShaderUnit::Gi,
        ShaderUnit::GpuScatter,
        ShaderUnit::Smaa,
        ShaderUnit::Fsr1,
        ShaderUnit::SunShafts,
        ShaderUnit::Particles,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Scene => "scene",
            Self::Output => "output",
            Self::Outdoor => "outdoor",
            Self::Models => "models",
            Self::Impostor => "impostor",
            Self::Motion => "motion",
            Self::Post => "post",
            Self::Exposure => "exposure",
            Self::Atmosphere => "atmosphere",
            Self::Clouds => "clouds",
            Self::Dof => "dof",
            Self::Temporal => "temporal",
            Self::Vfx => "vfx",
            Self::Surface => "surface",
            Self::Realism => "realism",
            Self::Gi => "gi",
            Self::GpuScatter => "gpu_scatter",
            Self::Smaa => "smaa",
            Self::Fsr1 => "fsr1",
            Self::SunShafts => "sun_shafts",
            Self::Particles => "particles",
        }
    }

    /// Exact list of WGSL files (relative to `crates/agf-render/src/`) that compose this unit.
    pub const fn source_files(self) -> &'static [&'static str] {
        match self {
            Self::Scene => &[
                "abi.wgsl",
                "realism_types.wgsl",
                "surface_types.wgsl",
                "lighting.wgsl",
                "lighting_vbao.wgsl",
                "surface.wgsl",
                "gi_voxel.wgsl",
                "scene.wgsl",
            ],
            Self::Output => &["output.wgsl"],
            Self::Outdoor => &[
                "abi.wgsl",
                "realism_types.wgsl",
                "surface_types.wgsl",
                "lighting.wgsl",
                "lighting_vbao.wgsl",
                "lighting_foliage.wgsl",
                "surface.wgsl",
                "gi_voxel.wgsl",
                "outdoor.wgsl",
                "terrain_chunks.wgsl",
            ],
            Self::Models => &[
                "abi.wgsl",
                "realism_types.wgsl",
                "surface_types.wgsl",
                "lighting.wgsl",
                "lighting_vbao.wgsl",
                "lighting_foliage.wgsl",
                "surface.wgsl",
                "gi_voxel.wgsl",
                "weather.wgsl",
                "model.wgsl",
            ],
            Self::Impostor => &[
                "abi.wgsl",
                "realism_types.wgsl",
                "surface_types.wgsl",
                "lighting.wgsl",
                "lighting_vbao.wgsl",
                "lighting_foliage.wgsl",
                "surface.wgsl",
                "gi_voxel.wgsl",
                "impostor.wgsl",
            ],
            Self::Motion => &["abi.wgsl", "motion.wgsl"],
            Self::Post => &["post.wgsl"],
            Self::Exposure => &["exposure.wgsl"],
            Self::Atmosphere => &["atmosphere.wgsl"],
            Self::Clouds => &[
                "abi.wgsl",
                "realism_types.wgsl",
                "surface_types.wgsl",
                "lighting.wgsl",
                "surface.wgsl",
                "gi_voxel.wgsl",
                "clouds.wgsl",
            ],
            Self::Dof => &["dof.wgsl"],
            Self::Temporal => &["temporal.wgsl"],
            Self::Vfx => &[
                "abi.wgsl",
                "realism_types.wgsl",
                "surface_types.wgsl",
                "lighting.wgsl",
                "surface.wgsl",
                "gi_voxel.wgsl",
                "vfx.wgsl",
            ],
            Self::Surface => &[
                "abi.wgsl",
                "realism_types.wgsl",
                "surface_types.wgsl",
                "decal_tiles.wgsl",
            ],
            Self::Realism => &[
                "abi.wgsl",
                "realism_types.wgsl",
                "realism.wgsl",
                "realism_vbao.wgsl",
                "gi_sample.wgsl",
            ],
            Self::Gi => &[
                "abi.wgsl",
                "realism_types.wgsl",
                "surface_types.wgsl",
                "lighting.wgsl",
                "surface.wgsl",
                "gi_voxel.wgsl",
                "gi_bake.wgsl",
                "gi_sample.wgsl",
                "gi_resolve.wgsl",
                "gi_combine.wgsl",
            ],
            Self::GpuScatter => &["gpu_scatter.wgsl"],
            Self::Smaa => &["smaa.wgsl"],
            Self::Fsr1 => &["fsr1.wgsl"],
            Self::SunShafts => &[
                "abi.wgsl",
                "realism_types.wgsl",
                "surface_types.wgsl",
                "lighting.wgsl",
                "surface.wgsl",
                "gi_voxel.wgsl",
                "sun_shafts.wgsl",
            ],
            Self::Particles => &[
                "abi.wgsl",
                "realism_types.wgsl",
                "surface_types.wgsl",
                "lighting.wgsl",
                "surface.wgsl",
                "gi_voxel.wgsl",
                "particles.wgsl",
            ],
        }
    }
}

const _: () = {
    assert!(ShaderUnit::SunShafts as usize == SUN_SHAFTS_INDEX);
    assert!(matches!(ShaderUnit::ALL[SUN_SHAFTS_INDEX], ShaderUnit::SunShafts));
};

/// Every watched WGSL filename relative to `crates/agf-render/src/`.
pub const ALL_SHADER_FILES: &[&str] = &[
    "abi.wgsl",
    "atmosphere.wgsl",
    "clouds.wgsl",
    "decal_tiles.wgsl",
    "dof.wgsl",
    "exposure.wgsl",
    "fsr1.wgsl",
    "gi_bake.wgsl",
    "gi_combine.wgsl",
    "gi_resolve.wgsl",
    "gi_sample.wgsl",
    "gi_voxel.wgsl",
    "gpu_scatter.wgsl",
    "impostor.wgsl",
    "lighting.wgsl",
    "lighting_vbao.wgsl",
    "lighting_foliage.wgsl",
    "model.wgsl",
    "motion.wgsl",
    "outdoor.wgsl",
    "output.wgsl",
    "post.wgsl",
    "realism.wgsl",
    "realism_types.wgsl",
    "realism_vbao.wgsl",
    "scene.wgsl",
    "surface.wgsl",
    "surface_types.wgsl",
    "temporal.wgsl",
    "terrain_chunks.wgsl",
    "vfx.wgsl",
    "smaa.wgsl",
    "weather.wgsl",
    "sun_shafts.wgsl",
    "particles.wgsl",
];

/// Compile-time embedded source for every managed WGSL file (fallback when a file is absent on disk).
pub fn embedded_source(file: &str) -> Option<&'static str> {
    Some(match file {
        "abi.wgsl" => include_str!("abi.wgsl"),
        "atmosphere.wgsl" => include_str!("atmosphere.wgsl"),
        "clouds.wgsl" => include_str!("clouds.wgsl"),
        "decal_tiles.wgsl" => include_str!("decal_tiles.wgsl"),
        "dof.wgsl" => include_str!("dof.wgsl"),
        "exposure.wgsl" => include_str!("exposure.wgsl"),
        "fsr1.wgsl" => include_str!("fsr1.wgsl"),
        "gi_bake.wgsl" => include_str!("gi_bake.wgsl"),
        "gi_combine.wgsl" => include_str!("gi_combine.wgsl"),
        "gi_resolve.wgsl" => include_str!("gi_resolve.wgsl"),
        "gi_sample.wgsl" => include_str!("gi_sample.wgsl"),
        "gi_voxel.wgsl" => include_str!("gi_voxel.wgsl"),
        "gpu_scatter.wgsl" => include_str!("gpu_scatter.wgsl"),
        "impostor.wgsl" => include_str!("impostor.wgsl"),
        "lighting.wgsl" => include_str!("lighting.wgsl"),
        "lighting_vbao.wgsl" => include_str!("lighting_vbao.wgsl"),
        "lighting_foliage.wgsl" => include_str!("lighting_foliage.wgsl"),
        "model.wgsl" => include_str!("model.wgsl"),
        "weather.wgsl" => include_str!("weather.wgsl"),
        "motion.wgsl" => include_str!("motion.wgsl"),
        "outdoor.wgsl" => include_str!("outdoor.wgsl"),
        "output.wgsl" => include_str!("output.wgsl"),
        "post.wgsl" => include_str!("post.wgsl"),
        "realism.wgsl" => include_str!("realism.wgsl"),
        "realism_vbao.wgsl" => include_str!("realism_vbao.wgsl"),
        "realism_types.wgsl" => include_str!("realism_types.wgsl"),
        "scene.wgsl" => include_str!("scene.wgsl"),
        "surface.wgsl" => include_str!("surface.wgsl"),
        "surface_types.wgsl" => include_str!("surface_types.wgsl"),
        "temporal.wgsl" => include_str!("temporal.wgsl"),
        "terrain_chunks.wgsl" => include_str!("terrain_chunks.wgsl"),
        "vfx.wgsl" => include_str!("vfx.wgsl"),
        "smaa.wgsl" => include_str!("smaa.wgsl"),
        "sun_shafts.wgsl" => include_str!("sun_shafts.wgsl"),
        "particles.wgsl" => include_str!("particles.wgsl"),
        _ => return None,
    })
}

/// Default shader directory on disk: `AGF_SHADER_DIR` env var if set, else this crate's `src/`.
pub fn default_shader_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("AGF_SHADER_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

/// Compute the minimal sorted list of [`ShaderUnit`]s affected by edits to `changed_files`.
pub fn affected_units(changed_files: &[String]) -> Vec<ShaderUnit> {
    let mut out = BTreeSet::new();
    for changed in changed_files {
        let name = Path::new(changed)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(changed.as_str());
        for unit in ShaderUnit::ALL {
            if unit.source_files().contains(&name) {
                out.insert(unit);
            }
        }
    }
    out.into_iter().collect()
}

/// Validate a composed WGSL module on the CPU using `wgpu::naga` before touching GPU pipelines.
pub fn validate_wgsl(label: &str, source: &str) -> Result<(), String> {
    validate_wgsl_entries(label, source, &[])
}

/// Validate a composed WGSL module on the CPU using `wgpu::naga` and verify every required entry
/// point exists before any GPU pipeline creation runs.
pub fn validate_wgsl_entries(
    label: &str,
    source: &str,
    required_entries: &[&str],
) -> Result<(), String> {
    let module = naga::front::wgsl::parse_str(source)
        .map_err(|e| format!("{label}: WGSL parse error:\n{}", e.emit_to_string(source)))?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .map_err(|e| format!("{label}: WGSL validation error:\n{}", e.emit_to_string(source)))?;
    for &entry in required_entries {
        if !module.entry_points.iter().any(|ep| ep.name == entry) {
            return Err(format!("{label}: missing required WGSL entry point `{entry}`"));
        }
    }
    Ok(())
}

/// Composed WGSL source(s) for a [`ShaderUnit`]. Most units are a single module; `Gi` has three.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComposedUnit {
    Single {
        label: &'static str,
        source: String,
        required_entries: &'static [&'static str],
    },
    Gi {
        bake: String,
        resolve: String,
        combine: String,
    },
}

impl ComposedUnit {
    pub(crate) fn into_single_source(self) -> String {
        match self {
            Self::Single { source, .. } => source,
            Self::Gi { .. } => panic!("expected a single WGSL module, got Gi"),
        }
    }

    pub(crate) fn into_gi_sources(self) -> (String, String, String) {
        match self {
            Self::Gi { bake, resolve, combine } => (bake, resolve, combine),
            Self::Single { label, .. } => panic!("expected GI WGSL modules, got {label}"),
        }
    }

    /// Validate every WGSL module in this composed unit via naga.
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Single {
                label,
                source,
                required_entries,
            } => validate_wgsl_entries(label, source, required_entries),
            Self::Gi {
                bake,
                resolve,
                combine,
            } => {
                validate_wgsl_entries("gi_bake", bake, &["gi_trace"])?;
                validate_wgsl_entries("gi_resolve", resolve, &["gi_resolve"])?;
                validate_wgsl_entries("gi_combine", combine, &["gi_combine", "gi_reset"])?;
                Ok(())
            }
        }
    }
}

const GPU_SCATTER_ENTRIES: &[&str] = &["count_tiles", "prefix_sum_tiles", "emit_tiles"];
const SUN_SHAFTS_ENTRIES: &[&str] = &[
    "shaft_vs",
    "shaft_fs",
    "shaft_msaa_fs",
    "shaft_half_fs",
    "shaft_half_msaa_fs",
    "shaft_bilateral_fs",
    "shaft_upsample_fs",
    "shaft_upsample_msaa_fs",
];

const SMAA_ENTRIES: &[&str] = &[
    "edge_detection_vertex_main",
    "luma_edge_detection_fragment_main",
    "blending_weight_calculation_vertex_main",
    "blending_weight_calculation_fragment_main",
    "neighborhood_blending_vertex_main",
    "neighborhood_blending_fragment_main",
];

const FSR1_ENTRIES: &[&str] = &["easu_main", "rcas_main"];

/// Compile-time (`include_str!`) WGSL source(s) for a [`ShaderUnit`], shared by cold pipeline
/// creation and the hot-reload cold-parity test.
pub(crate) fn cold_source(unit: ShaderUnit) -> ComposedUnit {
    match unit {
        ShaderUnit::Scene => ComposedUnit::Single {
            label: "scene",
            source: crate::lighting::shader(include_str!("scene.wgsl"), 1),
            required_entries: &["vertex", "fragment", "prepass_fragment", "gi_voxel_fs"],
        },
        ShaderUnit::Output => ComposedUnit::Single {
            label: "output",
            source: include_str!("output.wgsl").to_owned(),
            required_entries: &["vertex", "map", "diorama", "present", "present_srgb"],
        },
        ShaderUnit::Outdoor => ComposedUnit::Single {
            label: "outdoor",
            source: crate::lighting::shader(
                concat!(include_str!("outdoor.wgsl"), "\n", include_str!("terrain_chunks.wgsl")),
                1,
            ),
            required_entries: &[
                "sky_vs",
                "sky_fs",
                "sky_cube_vs",
                "sky_cube_fs",
                "terrain_vs",
                "terrain_fs",
                "terrain_prepass_fs",
                "terrain_shadow_vs",
                "terrain_gi_fs",
                "water_vs",
                "water_fs",
                "water_opaque_fs",
                "water_edge_fs",
                "grass_vs",
                "grass_fs",
                "terrain_chunk_vs",
                "terrain_chunk_fs",
                "terrain_chunk_prepass_fs",
                "terrain_far_fs",
                "terrain_far_prepass_fs",
                "terrain_chunk_shadow_vs",
                "terrain_chunk_gi_fs",
                "river_water_vs",
                "flow_water_fs",
            ],
        },
        ShaderUnit::Models => ComposedUnit::Single {
            label: "models",
            source: crate::lighting::shader(include_str!("model.wgsl"), 2),
            required_entries: MODEL_ENTRIES,
        },
        ShaderUnit::Impostor => ComposedUnit::Single {
            label: "impostor",
            source: crate::lighting::shader(include_str!("impostor.wgsl"), 2),
            required_entries: IMPOSTOR_ENTRIES,
        },
        ShaderUnit::Motion => ComposedUnit::Single {
            label: "motion",
            source: format!("{}\n{}", include_str!("abi.wgsl"), include_str!("motion.wgsl")),
            required_entries: &["vertex", "fragment"],
        },
        ShaderUnit::Post => ComposedUnit::Single {
            label: "post",
            source: include_str!("post.wgsl").to_owned(),
            required_entries: &[
                "vs_fullscreen",
                "bright_pass",
                "downsample",
                "upsample",
                "composite",
            ],
        },
        ShaderUnit::Exposure => ComposedUnit::Single {
            label: "exposure",
            source: include_str!("exposure.wgsl").to_owned(),
            required_entries: &["histogram", "adapt"],
        },
        ShaderUnit::Atmosphere => ComposedUnit::Single {
            label: "atmosphere",
            source: include_str!("atmosphere.wgsl").to_owned(),
            required_entries: &[
                "transmittance_main",
                "multiscattering_main",
                "sky_view_main",
                "aerial_main",
            ],
        },
        ShaderUnit::Clouds => ComposedUnit::Single {
            label: "clouds",
            source: crate::lighting::shader(include_str!("clouds.wgsl"), 1),
            required_entries: &["march_fs", "resolve_fs", "composite_fs", "shadow_fs"],
        },
        ShaderUnit::Dof => ComposedUnit::Single {
            label: "dof",
            source: include_str!("dof.wgsl").to_owned(),
            required_entries: &["fullscreen_vs", "coc_fs", "gather_fs", "blend_fs"],
        },
        ShaderUnit::Temporal => ComposedUnit::Single {
            label: "temporal",
            source: include_str!("temporal.wgsl").to_owned(),
            required_entries: &["vs_fullscreen", "resolve", "rcas"],
        },
        ShaderUnit::Vfx => ComposedUnit::Single {
            label: "vfx",
            source: crate::lighting::shader(include_str!("vfx.wgsl"), 1),
            required_entries: &["vertex", "fragment"],
        },
        ShaderUnit::Surface => ComposedUnit::Single {
            label: "surface",
            source: format!(
                "{}\n{}\n{}\n{}",
                include_str!("abi.wgsl"),
                include_str!("realism_types.wgsl"),
                include_str!("surface_types.wgsl"),
                include_str!("decal_tiles.wgsl")
            ),
            required_entries: &["build_tiles"],
        },
        ShaderUnit::Realism => ComposedUnit::Single {
            label: "realism",
            source: format!(
                "{}\n{}\n{}\n{}",
                include_str!("abi.wgsl"),
                include_str!("realism_types.wgsl"),
                include_str!("realism.wgsl"),
                include_str!("gi_sample.wgsl").replace("GI_GROUP", "1")
            ),
            required_entries: &[
                "gtao_fs",
                "blur_fs",
                "downsample_fs",
                "prefilter_fs",
                "copy_down_fs",
                "sh_project",
            ],
        },
        ShaderUnit::Gi => ComposedUnit::Gi {
            bake: format!(
                "{}\n{}",
                crate::lighting::shader(include_str!("gi_bake.wgsl"), 0),
                include_str!("gi_sample.wgsl").replace("GI_GROUP", "2")
            ),
            resolve: include_str!("gi_resolve.wgsl").to_owned(),
            combine: include_str!("gi_combine.wgsl").to_owned(),
        },
        ShaderUnit::GpuScatter => ComposedUnit::Single {
            label: "gpu_scatter",
            source: include_str!("gpu_scatter.wgsl").to_owned(),
            required_entries: GPU_SCATTER_ENTRIES,
        },
        ShaderUnit::Smaa => ComposedUnit::Single {
            label: "smaa",
            source: include_str!("smaa.wgsl").to_owned(),
            required_entries: SMAA_ENTRIES,
        },
        ShaderUnit::Fsr1 => ComposedUnit::Single {
            label: "fsr1",
            source: include_str!("fsr1.wgsl").to_owned(),
            required_entries: FSR1_ENTRIES,
        },
        ShaderUnit::SunShafts => ComposedUnit::Single {
            label: "sun_shafts",
            source: crate::lighting::shader(include_str!("sun_shafts.wgsl"), 1),
            required_entries: SUN_SHAFTS_ENTRIES,
        },
        ShaderUnit::Particles => ComposedUnit::Single {
            label: "particles",
            source: crate::lighting::shader(include_str!("particles.wgsl"), 1),
            required_entries: &["vertex", "fragment"],
        },
    }
}

/// Reads WGSL sources from a directory on disk (with automatic fallback to compile-time
/// `include_str!` for any file absent on disk) and composes them identically to the renderer.
#[derive(Clone, Debug)]
pub struct ShaderSourceStore {
    dir: PathBuf,
}

impl ShaderSourceStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn default_dir() -> Self {
        Self::new(default_shader_dir())
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Read a WGSL file from disk if present; otherwise return the compile-time embedded source.
    pub fn read_file(&self, file: &str) -> Result<String, String> {
        let path = self.dir.join(file);
        if path.is_file() {
            fs::read_to_string(&path)
                .map_err(|e| format!("read shader `{}`: {e}", path.display()))
        } else {
            embedded_source(file)
                .map(str::to_owned)
                .ok_or_else(|| format!("unknown shader file `{file}`"))
        }
    }

    fn compose_lighting(&self, body: &str, group: u32) -> Result<String, String> {
        let abi = self.read_file("abi.wgsl")?;
        let realism_types = self.read_file("realism_types.wgsl")?;
        let surface_types = self.read_file("surface_types.wgsl")?;
        let lighting = self.read_file("lighting.wgsl")?;
        let surface = self.read_file("surface.wgsl")?;
        let gi_voxel = self.read_file("gi_voxel.wgsl")?;
        let prelude = format!("{surface_types}\n{lighting}\n{surface}\n{gi_voxel}")
            .replace("LIGHT_GROUP", &group.to_string());
        Ok(format!("{abi}\n{realism_types}\n{prelude}\n{body}"))
    }

    /// Compose the exact WGSL source(s) for `unit`.
    pub fn compose(&self, unit: ShaderUnit) -> Result<ComposedUnit, String> {
        match unit {
            ShaderUnit::Scene => {
                let body = self.read_file("scene.wgsl")?;
                Ok(ComposedUnit::Single {
                    label: "scene",
                    source: self.compose_lighting(&body, 1)?,
                    required_entries: &["vertex", "fragment", "prepass_fragment", "gi_voxel_fs"],
                })
            }
            ShaderUnit::Output => Ok(ComposedUnit::Single {
                label: "output",
                source: self.read_file("output.wgsl")?,
                required_entries: &["vertex", "map", "diorama", "present", "present_srgb"],
            }),
            ShaderUnit::Outdoor => {
                let body = format!(
                    "{}\n{}",
                    self.read_file("outdoor.wgsl")?,
                    self.read_file("terrain_chunks.wgsl")?
                );
                Ok(ComposedUnit::Single {
                    label: "outdoor",
                    source: self.compose_lighting(&body, 1)?,
                    required_entries: &[
                        "sky_vs",
                        "sky_fs",
                        "sky_cube_vs",
                        "sky_cube_fs",
                        "terrain_vs",
                        "terrain_fs",
                        "terrain_prepass_fs",
                        "terrain_shadow_vs",
                        "terrain_gi_fs",
                        "water_vs",
                        "water_fs",
                        "water_opaque_fs",
                        "water_edge_fs",
                        "grass_vs",
                        "grass_fs",
                        "terrain_chunk_vs",
                        "terrain_chunk_fs",
                        "terrain_chunk_prepass_fs",
                        "terrain_far_fs",
                        "terrain_far_prepass_fs",
                        "terrain_chunk_shadow_vs",
                        "terrain_chunk_gi_fs",
                        "river_water_vs",
                        "flow_water_fs",
                    ],
                })
            }
            ShaderUnit::Models => {
                let body = self.read_file("model.wgsl")?;
                Ok(ComposedUnit::Single {
                    label: "models",
                    source: self.compose_lighting(&body, 2)?,
                    required_entries: MODEL_ENTRIES,
                })
            }
            ShaderUnit::Impostor => {
                let body = self.read_file("impostor.wgsl")?;
                Ok(ComposedUnit::Single {
                    label: "impostor",
                    source: self.compose_lighting(&body, 2)?,
                    required_entries: IMPOSTOR_ENTRIES,
                })
            }
            ShaderUnit::Motion => Ok(ComposedUnit::Single {
                label: "motion",
                source: format!(
                    "{}\n{}",
                    self.read_file("abi.wgsl")?,
                    self.read_file("motion.wgsl")?
                ),
                required_entries: &["vertex", "fragment"],
            }),
            ShaderUnit::Post => Ok(ComposedUnit::Single {
                label: "post",
                source: self.read_file("post.wgsl")?,
                required_entries: &[
                    "vs_fullscreen",
                    "bright_pass",
                    "downsample",
                    "upsample",
                    "composite",
                ],
            }),
            ShaderUnit::Exposure => Ok(ComposedUnit::Single {
                label: "exposure",
                source: self.read_file("exposure.wgsl")?,
                required_entries: &["histogram", "adapt"],
            }),
            ShaderUnit::Atmosphere => Ok(ComposedUnit::Single {
                label: "atmosphere",
                source: self.read_file("atmosphere.wgsl")?,
                required_entries: &[
                    "transmittance_main",
                    "multiscattering_main",
                    "sky_view_main",
                    "aerial_main",
                ],
            }),
            ShaderUnit::Clouds => {
                let body = self.read_file("clouds.wgsl")?;
                Ok(ComposedUnit::Single {
                    label: "clouds",
                    source: self.compose_lighting(&body, 1)?,
                    required_entries: &["march_fs", "resolve_fs", "composite_fs", "shadow_fs"],
                })
            }
            ShaderUnit::Dof => Ok(ComposedUnit::Single {
                label: "dof",
                source: self.read_file("dof.wgsl")?,
                required_entries: &["fullscreen_vs", "coc_fs", "gather_fs", "blend_fs"],
            }),
            ShaderUnit::Temporal => Ok(ComposedUnit::Single {
                label: "temporal",
                source: self.read_file("temporal.wgsl")?,
                required_entries: &["vs_fullscreen", "resolve", "rcas"],
            }),
            ShaderUnit::Vfx => {
                let body = self.read_file("vfx.wgsl")?;
                Ok(ComposedUnit::Single {
                    label: "vfx",
                    source: self.compose_lighting(&body, 1)?,
                    required_entries: &["vertex", "fragment"],
                })
            }
            ShaderUnit::Surface => Ok(ComposedUnit::Single {
                label: "surface",
                source: format!(
                    "{}\n{}\n{}\n{}",
                    self.read_file("abi.wgsl")?,
                    self.read_file("realism_types.wgsl")?,
                    self.read_file("surface_types.wgsl")?,
                    self.read_file("decal_tiles.wgsl")?
                ),
                required_entries: &["build_tiles"],
            }),
            ShaderUnit::Realism => Ok(ComposedUnit::Single {
                label: "realism",
                source: format!(
                    "{}\n{}\n{}\n{}",
                    self.read_file("abi.wgsl")?,
                    self.read_file("realism_types.wgsl")?,
                    self.read_file("realism.wgsl")?,
                    self.read_file("gi_sample.wgsl")?.replace("GI_GROUP", "1")
                ),
                required_entries: &[
                    "gtao_fs",
                    "blur_fs",
                    "downsample_fs",
                    "prefilter_fs",
                    "copy_down_fs",
                    "sh_project",
                ],
            }),
            ShaderUnit::Gi => {
                let bake_body = self.read_file("gi_bake.wgsl")?;
                let bake = format!(
                    "{}\n{}",
                    self.compose_lighting(&bake_body, 0)?,
                    self.read_file("gi_sample.wgsl")?.replace("GI_GROUP", "2")
                );
                let resolve = self.read_file("gi_resolve.wgsl")?;
                let combine = self.read_file("gi_combine.wgsl")?;
                Ok(ComposedUnit::Gi {
                    bake,
                    resolve,
                    combine,
                })
            }
            ShaderUnit::GpuScatter => Ok(ComposedUnit::Single {
                label: "gpu_scatter",
                source: self.read_file("gpu_scatter.wgsl")?,
                required_entries: GPU_SCATTER_ENTRIES,
            }),
            ShaderUnit::Smaa => Ok(ComposedUnit::Single {
                label: "smaa",
                source: self.read_file("smaa.wgsl")?,
                required_entries: SMAA_ENTRIES,
            }),
            ShaderUnit::Fsr1 => Ok(ComposedUnit::Single {
                label: "fsr1",
                source: self.read_file("fsr1.wgsl")?,
                required_entries: FSR1_ENTRIES,
            }),
            ShaderUnit::SunShafts => {
                let body = self.read_file("sun_shafts.wgsl")?;
                Ok(ComposedUnit::Single {
                    label: "sun_shafts",
                    source: self.compose_lighting(&body, 1)?,
                    required_entries: SUN_SHAFTS_ENTRIES,
                })
            }
            ShaderUnit::Particles => {
                let body = self.read_file("particles.wgsl")?;
                Ok(ComposedUnit::Single {
                    label: "particles",
                    source: self.compose_lighting(&body, 1)?,
                    required_entries: &["vertex", "fragment"],
                })
            }
        }
    }

    /// Compose and naga-validate `unit`.
    pub fn compose_and_validate(&self, unit: ShaderUnit) -> Result<ComposedUnit, String> {
        let composed = self.compose(unit)?;
        composed.validate()?;
        Ok(composed)
    }
}

/// Build a separate color-fragment module. The OFF source is used verbatim and never sees
/// the extra function or a specialization constant. Redirect ambient calls in the ON module
/// by replacing the declaration, not by rewriting individual world/material call sites.
pub(crate) fn multibounce_source(source: &str, extra: &str) -> Result<String, String> {
    const DECL: &str = "fn shade_pbr_ambient(";
    if source.matches(DECL).count() != 1 {
        return Err(
            "cannot specialize lighting: expected exactly one shade_pbr_ambient declaration".into(),
        );
    }
    let source = source.replacen(DECL, "fn shade_pbr_ambient_legacy(", 1);
    let on = format!("{source}\n{extra}");
    if on.matches(DECL).count() != 1 {
        return Err("specialized lighting must declare shade_pbr_ambient exactly once".into());
    }
    Ok(on)
}

pub(crate) type LazyShader = std::sync::Arc<crate::lazy::LazyPipeline<wgpu::ShaderModule>>;

pub(crate) fn lazy_shader(d: &wgpu::Device, name: &'static str, source: String) -> LazyShader {
    let d = d.clone();
    std::sync::Arc::new(crate::lazy::LazyPipeline::new(name, move || {
        d.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(name),
            source: wgpu::ShaderSource::Wgsl(source.as_str().into()),
        })
    }))
}

fn cold_lighting_sources(unit: ShaderUnit) -> (String, String) {
    let off = cold_source(unit).into_single_source();
    let on = multibounce_source(&off, include_str!("lighting_vbao.wgsl"))
        .expect("embedded multibounce shader combination");
    (off, on)
}

pub(crate) fn cold_lighting_pair(
    d: &wgpu::Device,
    unit: ShaderUnit,
) -> (wgpu::ShaderModule, LazyShader) {
    let (off, on) = cold_lighting_sources(unit);
    let module = d.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(unit.name()),
        source: wgpu::ShaderSource::Wgsl(off.into()),
    });
    (module, lazy_shader(d, unit.name(), on))
}

pub(crate) fn cold_vbao_source() -> String {
    let source = cold_source(ShaderUnit::Realism).into_single_source();
    format!("{source}\n{}", include_str!("realism_vbao.wgsl"))
}

#[cfg(any(feature = "shader-hot", test))]
impl ShaderSourceStore {
    pub(crate) fn compose_vbao(&self, source: &str) -> Result<String, String> {
        Ok(format!("{source}\n{}", self.read_file("realism_vbao.wgsl")?))
    }

    pub(crate) fn compose_multibounce(&self, source: &str) -> Result<String, String> {
        multibounce_source(source, &self.read_file("lighting_vbao.wgsl")?)
    }
}

/// FNV-1a 64-bit hash of file contents so identical rewrites / mtime touches are ignored.
fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileFingerprint {
    len: u64,
    modified: Option<SystemTime>,
    content_hash: u64,
}

fn fingerprint_file(path: &Path, fallback: Option<&str>) -> Option<FileFingerprint> {
    if let Ok(meta) = fs::metadata(path) {
        let bytes = fs::read(path).ok()?;
        Some(FileFingerprint {
            len: meta.len(),
            modified: meta.modified().ok(),
            content_hash: fnv1a_64(&bytes),
        })
    } else {
        fallback.map(|src| FileFingerprint {
            len: src.len() as u64,
            modified: None,
            content_hash: fnv1a_64(src.as_bytes()),
        })
    }
}

fn snapshot_dir(dir: &Path) -> BTreeMap<&'static str, FileFingerprint> {
    let mut map = BTreeMap::new();
    for &file in ALL_SHADER_FILES {
        if let Some(fp) = fingerprint_file(&dir.join(file), embedded_source(file)) {
            map.insert(file, fp);
        }
    }
    map
}

fn diff_snapshots(
    prev: &mut BTreeMap<&'static str, FileFingerprint>,
    dir: &Path,
) -> Vec<String> {
    let mut changed = Vec::new();
    for &file in ALL_SHADER_FILES {
        let path = dir.join(file);
        // Fast metadata check first; only read bytes when size/mtime changed or entry is new.
        let meta_changed = match (prev.get(file), fs::metadata(&path).ok()) {
            (Some(old), Some(meta)) => {
                old.len != meta.len() || old.modified != meta.modified().ok()
            }
            (Some(old), None) => old.modified.is_some(),
            (None, _) => true,
        };
        if !meta_changed {
            continue;
        }
        if let Some(next_fp) = fingerprint_file(&path, embedded_source(file)) {
            let content_changed = prev
                .get(file)
                .is_none_or(|old| old.content_hash != next_fp.content_hash);
            prev.insert(file, next_fp);
            if content_changed {
                changed.push(file.to_owned());
            }
        }
    }
    changed
}

/// Polling watcher for WGSL files in a directory (zero external crates; safe across atomic saves).
pub struct ShaderWatch {
    store: ShaderSourceStore,
    stop: Option<mpsc::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
    rx: mpsc::Receiver<Vec<String>>,
    /// Synchronous fallback state so `scan_now()` can also catch edits immediately without waiting
    /// for the next background tick.
    sync_state: BTreeMap<&'static str, FileFingerprint>,
}

impl ShaderWatch {
    /// Start watching `dir` with the given poll interval (default 100 ms in `Renderer`).
    pub fn start(dir: impl Into<PathBuf>, poll_interval: Duration) -> Self {
        let store = ShaderSourceStore::new(dir);
        let initial = snapshot_dir(store.dir());
        let mut bg_state = initial.clone();
        let bg_dir = store.dir().to_path_buf();
        let (stop_tx, stop_rx) = mpsc::channel();
        let (tx, rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("agf-shader-watch".into())
            .spawn(move || loop {
                if !matches!(
                    stop_rx.recv_timeout(poll_interval),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    break;
                }
                let changed = diff_snapshots(&mut bg_state, &bg_dir);
                if !changed.is_empty() && tx.send(changed).is_err() {
                    break;
                }
            })
            .ok();
        Self {
            store,
            stop: Some(stop_tx),
            thread,
            rx,
            sync_state: initial,
        }
    }

    pub fn store(&self) -> &ShaderSourceStore {
        &self.store
    }

    /// Drain background notifications AND run an immediate synchronous diff so edits made moments
    /// before `reload` / `capture` are never missed.
    pub fn poll_changed(&mut self) -> Vec<String> {
        let mut merged = BTreeSet::new();
        while let Ok(batch) = self.rx.try_recv() {
            merged.extend(batch);
        }
        for file in diff_snapshots(&mut self.sync_state, self.store.dir()) {
            merged.insert(file);
        }
        merged.into_iter().collect()
    }
}

impl Drop for ShaderWatch {
    fn drop(&mut self) {
        self.stop.take();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

/// One failed shader reload (old pipeline was preserved).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderReloadError {
    pub unit: ShaderUnit,
    pub message: String,
}

/// Structured result of a shader hot-reload pass.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShaderReloadReport {
    pub shader_dir: String,
    pub changed_files: Vec<String>,
    pub affected_units: Vec<ShaderUnit>,
    pub rebuilt_units: Vec<ShaderUnit>,
    pub failed_units: Vec<ShaderReloadError>,
    pub pipeline_generation: u64,
    pub elapsed_ms: f64,
}

impl ShaderReloadReport {
    pub fn ok(&self) -> bool {
        self.failed_units.is_empty()
    }

    pub fn any_rebuilt(&self) -> bool {
        !self.rebuilt_units.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vbao_default_off_source_is_unmodified() {
        let store = ShaderSourceStore::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
        for unit in [
            ShaderUnit::Scene,
            ShaderUnit::Outdoor,
            ShaderUnit::Models,
            ShaderUnit::Impostor,
        ] {
            let (cold, _) = cold_lighting_sources(unit);
            assert_eq!(
                cold.as_bytes(),
                cold_source(unit).into_single_source().as_bytes()
            );
            assert_eq!(store.compose(unit).unwrap(), cold_source(unit));
        }
        for unit in [
            ShaderUnit::Clouds,
            ShaderUnit::Vfx,
            ShaderUnit::Gi,
            ShaderUnit::Realism,
        ] {
            assert_eq!(store.compose(unit).unwrap(), cold_source(unit));
        }
    }

    #[test]
    fn vbao_requires_one_ambient_declaration() {
        let decl = "fn shade_pbr_ambient() {}";
        assert!(multibounce_source("", decl).is_err());
        assert!(multibounce_source(&format!("{decl}\n{decl}"), decl).is_err());
        assert!(multibounce_source(decl, "").is_err());
        assert_eq!(
            multibounce_source(decl, decl)
                .unwrap()
                .matches("fn shade_pbr_ambient(")
                .count(),
            1
        );
    }

    #[test]
    fn vbao_enabled_sources_match_hot_and_cold_and_validate() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let stores = [
            ShaderSourceStore::new(src.as_path()),
            ShaderSourceStore::new(src.join("__shader_hot_no_disk_sources__")),
        ];
        for unit in [ShaderUnit::Scene, ShaderUnit::Outdoor, ShaderUnit::Models, ShaderUnit::Impostor] {
            let (off, cold) = cold_lighting_sources(unit);
            assert!(!off.contains("ssao_multibounce"));
            let ComposedUnit::Single {
                required_entries, ..
            } = cold_source(unit)
            else {
                unreachable!("expected color material shader");
            };
            // Models and impostors require both fragment entry points, even when
            // validating the ON source or when stable foliage is disabled at runtime.
            validate_wgsl_entries(unit.name(), &off, required_entries).unwrap();
            validate_wgsl_entries(unit.name(), &cold, required_entries).unwrap();
            for store in &stores {
                let hot_off = store.compose(unit).unwrap().into_single_source();
                assert_eq!(store.compose_multibounce(&hot_off).unwrap(), cold);
            }
        }

        let cold = cold_vbao_source();
        validate_wgsl_entries("VBAO", &cold, &["vbao_fs", "vbao_blur_fs"]).unwrap();
        for store in &stores {
            let hot_off = store.compose(ShaderUnit::Realism).unwrap().into_single_source();
            assert_eq!(store.compose_vbao(&hot_off).unwrap(), cold);
        }
        assert_eq!(
            affected_units(&["lighting_vbao.wgsl".into()]),
            [ShaderUnit::Scene, ShaderUnit::Outdoor, ShaderUnit::Models, ShaderUnit::Impostor],
        );
        assert_eq!(affected_units(&["realism_vbao.wgsl".into()]), [ShaderUnit::Realism]);
    }

    #[test]
    fn all_units_compose_and_validate_with_naga() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let disk = ShaderSourceStore::new(src.as_path());
        let embedded = ShaderSourceStore::new(src.join("__shader_hot_no_disk_sources__"));
        assert!(!embedded.dir().exists());

        for unit in ShaderUnit::ALL {
            for &file in unit.source_files() {
                assert!(
                    ALL_SHADER_FILES.contains(&file) && embedded_source(file).is_some(),
                    "{unit:?}: missing embedded registration for {file}"
                );
                assert!(src.join(file).is_file(), "{unit:?}: missing disk source {file}");
            }

            let cold = cold_source(unit);
            cold.validate()
                .unwrap_or_else(|e| panic!("{unit:?} cold-build WGSL failed validation:\n{e}"));
            for (mode, store) in [("disk", &disk), ("embedded fallback", &embedded)] {
                let hot = store.compose_and_validate(unit).unwrap_or_else(|e| {
                    panic!("{unit:?} {mode} hot WGSL failed validation:\n{e}")
                });
                // ComposedUnit equality compares all WGSL strings byte-for-byte, including
                // all three GI modules, as well as the variant and entry-point metadata.
                assert!(hot == cold, "{unit:?} {mode}: hot/cold WGSL or metadata differ");
            }
        }
    }

    #[test]
    fn dependency_graph_targets_minimal_affected_units() {
        assert_eq!(
            affected_units(&["post.wgsl".into()]),
            vec![ShaderUnit::Post]
        );
        assert_eq!(
            affected_units(&["outdoor.wgsl".into()]),
            vec![ShaderUnit::Outdoor]
        );
        assert_eq!(
            affected_units(&["terrain_chunks.wgsl".into()]),
            vec![ShaderUnit::Outdoor]
        );
        assert_eq!(
            affected_units(&["model.wgsl".into()]),
            vec![ShaderUnit::Models]
        );
        assert_eq!(affected_units(&["weather.wgsl".into()]), vec![ShaderUnit::Models]);
        assert_eq!(
            affected_units(&["impostor.wgsl".into()]),
            vec![ShaderUnit::Impostor]
        );
        assert_eq!(
            affected_units(&["clouds.wgsl".into()]),
            vec![ShaderUnit::Clouds]
        );
        assert_eq!(
            affected_units(&["gi_sample.wgsl".into()]),
            vec![ShaderUnit::Realism, ShaderUnit::Gi]
        );
        assert_eq!(
            affected_units(&["lighting.wgsl".into()]),
            vec![
                ShaderUnit::Scene,
                ShaderUnit::Outdoor,
                ShaderUnit::Models,
                ShaderUnit::Impostor,
                ShaderUnit::Clouds,
                ShaderUnit::Vfx,
                ShaderUnit::Gi,
                ShaderUnit::SunShafts,
                ShaderUnit::Particles,
            ]
        );
        // Path prefixes are stripped cleanly.
        assert_eq!(
            affected_units(&["crates/agf-render/src/dof.wgsl".into()]),
            vec![ShaderUnit::Dof]
        );
        assert_eq!(
            affected_units(&["gpu_scatter.wgsl".into()]),
            vec![ShaderUnit::GpuScatter]
        );
        assert_eq!(
            affected_units(&["smaa.wgsl".into()]),
            vec![ShaderUnit::Smaa]
        );
        assert_eq!(
            affected_units(&["fsr1.wgsl".into()]),
            vec![ShaderUnit::Fsr1]
        );
        assert_eq!(
            affected_units(&["particles.wgsl".into()]),
            vec![ShaderUnit::Particles]
        );
    }

    #[test]
    fn hot_composed_sources_match_cold_embedded_and_validate_with_naga() {
        let disk_store = ShaderSourceStore::default_dir();
        let cold_store = ShaderSourceStore::new(
            std::env::temp_dir().join(format!("agf-shader-hot-cold-empty-{}", std::process::id())),
        );
        for unit in ShaderUnit::ALL {
            let hot = disk_store
                .compose_and_validate(unit)
                .unwrap_or_else(|e| panic!("hot unit {:?} failed validation:\n{e}", unit));
            let cold = cold_store
                .compose_and_validate(unit)
                .unwrap_or_else(|e| panic!("cold unit {:?} failed validation:\n{e}", unit));
            assert_eq!(
                hot, cold,
                "hot-assembled WGSL for {:?} must be byte-identical to cold include_str!",
                unit
            );
        }
        // Explicitly verify GpuScatter matches the raw embedded gpu_scatter.wgsl byte-for-byte.
        match disk_store.compose(ShaderUnit::GpuScatter).unwrap() {
            ComposedUnit::Single { source, .. } => {
                assert_eq!(source, include_str!("gpu_scatter.wgsl"));
            }
            _ => panic!("expected Single composed unit for GpuScatter"),
        }
    }

    #[test]
    fn disk_override_and_naga_error_rejection_work_on_cpu() {
        let dir = std::env::temp_dir().join(format!(
            "agf-shader-hot-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // Start watcher on empty overlay dir (falls back to embedded sources).
        let mut watch = ShaderWatch::start(&dir, Duration::from_millis(40));
        assert!(watch.poll_changed().is_empty());

        // Writing identical content as embedded should NOT trigger a change.
        let post_path = dir.join("post.wgsl");
        fs::write(&post_path, embedded_source("post.wgsl").unwrap()).unwrap();
        assert!(watch.poll_changed().is_empty());

        // Writing broken WGSL is detected and rejected by naga validation.
        fs::write(&post_path, "@fragment fn broken( -> vec4<f32> { syntax error }").unwrap();
        let changed = watch.poll_changed();
        assert_eq!(changed, vec!["post.wgsl".to_owned()]);
        assert_eq!(affected_units(&changed), vec![ShaderUnit::Post]);
        let err = watch
            .store()
            .compose_and_validate(ShaderUnit::Post)
            .unwrap_err();
        assert!(err.contains("WGSL parse error"), "unexpected error: {err}");

        // Writing a valid modified post.wgsl is detected and passes naga validation.
        let valid_mod = format!(
            "// hot-reload test comment\n{}",
            embedded_source("post.wgsl").unwrap()
        );
        fs::write(&post_path, &valid_mod).unwrap();
        let changed = watch.poll_changed();
        assert_eq!(changed, vec!["post.wgsl".to_owned()]);
        assert!(watch.store().compose_and_validate(ShaderUnit::Post).is_ok());

        drop(watch);
        let _ = fs::remove_dir_all(&dir);
    }
}
