mod abi;
mod atmosphere;
mod cloud_noise;
mod clouds;
mod dof;
mod smaa;
#[cfg(feature = "gpu-tests")]
mod abi_probe;
#[cfg(feature = "gpu-tests")]
pub use abi_probe::verify_buffer_layout;
mod forest;
mod gi;
mod gpu_profile;
pub use agf_core::perf::{FrameStats, GpuPassSample};
pub use gpu_profile::{PipelineCreations, pipeline_creations};
use gpu_profile::PipelineDeviceExt;
mod gpu_scatter;
pub mod gpu_ticket;
mod grade;
mod lighting;
mod foliage_light;
mod mips;
pub const GPU_LAYOUT_VERSION: u32 = abi::VERSION;
mod models;
mod lazy;
mod motion;
mod outdoor;
pub mod pipeline_cache;
mod particles;
mod post;
mod realism;
mod residency;
pub mod shader_hot;
mod surface;
mod sun_shafts;
mod tactical;
pub use tactical::{OutlineGroup, TacticalOverlay};
pub mod temporal;
mod terrain_chunks;
mod timing;
pub mod tone;
pub mod ui;
pub mod upscale;
mod vfx;
mod wind;
mod weather;
use agf_core::{Camera, Mode, Scene, Shape};
use anyhow::{Context, Result, ensure};
use bytemuck::{Pod, Zeroable};
pub use agf_core::season::{Season, SeasonState};
pub use atmosphere::{AERIAL_SIZE, AtmosphereScattering, AtmosphereSun, SKY_VIEW_SIZE, SunReference, TRANSMITTANCE_SIZE, transmittance_uv};
pub use lighting::{AerialPerspective, Atmosphere, Environment, FoliageLighting, MAX_DYNAMIC_LIGHTS, PointLight, SceneLightingExt, SoftShadows};
pub use outdoor::{
    GrassInstance, OutdoorDigestChunk, OutdoorScene, OutdoorSky, OutdoorWater, SkyHdri,
    TERRAIN_LAYER_COUNT, TerrainLayers,
    RiverWaterMesh, RiverWaterVertex, TerrainVertex, WaterVertex,
};
pub use gpu_scatter::{DrawIndexedIndirectGpu, GpuGrassParams, GpuScatterField};
pub use forest::{ForestInstance, ForestLayer, ForestStats, ForestTile};
pub use gi::{GI_MAX_CASCADES, GI_MAX_DIM, GI_MAX_VOXELS, GiCascade, GiSettings, GiStats, VoxelBox};
pub use grade::{AutoExposure, Grade, Lut3d};

/// What `Renderer::gi_converge` did (wall-clock with a wait per frame, GPU possibly shared).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GiBakeReport {
    pub frames: usize,
    pub wall_ms: f64,
    /// Median of three frames drawn right after the bake (no bake work, same wait pattern).
    pub frame_ms_after: f64,
    pub converged: bool,
    pub probes_traced: u64,
    pub voxelizations: u64,
}
impl GiBakeReport {
    /// Bake cost estimate: the converging frames minus the same number of plain frames.
    pub fn bake_ms(&self) -> f64 {
        (self.wall_ms - self.frames as f64 * self.frame_ms_after).max(0.0)
    }
}
pub use post::{AgxLook, PostFx};
pub use clouds::CloudLayer;
pub use dof::DepthOfField;
pub use realism::Realism;
pub use smaa::SmaaPreset;
pub use sun_shafts::{SunShafts, ValleyFog, VolumetricDebugView};
pub use surface::{
    DECAL_TILE_PX, Decal, DecalAtlas, DecalBlend, DecalLayer, DecalSet, Grime, Growth, MAX_DECALS_PER_TILE,
    MAX_VISIBLE_DECALS, Moss, Parallax, RECEIVE_MODELS, RECEIVE_TERRAIN, Surface, Weathering,
    Wetness,
};
pub use temporal::{RENDER_SCALES, Temporal, TemporalBackend, TemporalStatus};
pub use upscale::{
    MetalFxScalerMode, ResolvedUpscaler, UpscaleConfig, UpscaleFallback, UpscaleFrameInputs,
    UpscaleMode, UpscaleQuality, UpscaleStatus, UpscalerAdapterInfo, UpscalerAvailability,
    UpscalerCapabilities, VendorHookProbe, VendorUpscalerProbes, probe_all_upscalers,
    probe_upscaler, probe_vendor_hooks, resolve_upscaler,
};
pub use terrain_chunks::{
    FarMaterialLayer, TERRAIN_CHUNK_GRID, TERRAIN_FLAT_SHADING, TERRAIN_NO_LAYER_TEXTURES,
    TERRAIN_NO_NOISE, TERRAIN_SIMPLE_LIGHTING, TERRAIN_SKIP_FAR, TERRAIN_SKIP_FAR_PREPASS,
    TERRAIN_SKIP_FAR_SHADOW, TERRAIN_SKIP_NEAR, TERRAIN_SKIP_PREPASS, TERRAIN_SKIP_SHADOW,
    TERRAIN_FOREST_DEBUG, TERRAIN_SKIP_CANOPY, TERRAIN_SKIP_FOREST_IMPOSTORS,
    TerrainCanopy, TerrainChunkStats, TerrainFarMaterial, TerrainFarRing, TerrainHeightfield,
    TerrainLod, TerrainRiverWetness, TerrainSnowRule, TerrainSurfaceRule,
};
pub use residency::MeshHandle;
pub use vfx::VfxEffect;
use std::{
    io::BufWriter,
    path::Path,
    sync::{Arc, Mutex, OnceLock, mpsc},
    time::Duration,
};
use w::{TextureFormat as Format, TextureUsages as Usage};
use wgpu::{self as w, util::DeviceExt};

const LINEAR: Format = Format::Rgba16Float;
const FINAL: Format = Format::Rgba8Unorm;
const DEPTH: Format = Format::Depth32Float;
struct Instances {
    shapes: Arc<[Shape]>,
    objects: w::Buffer,
    tints: w::Buffer,
    /// Previous upload's object transforms (same shape count) for motion vectors, bound as
    /// storage in instance order; the current buffer when the scene changed shape.
    motion_objects: w::BindGroup,
}

/// Canonical lowercase backend tag for a `wgpu::Backend` (`dx12`, `vulkan`, `metal`, `gl`, ...).
pub fn backend_tag(backend: w::Backend) -> &'static str {
    match backend {
        w::Backend::Dx12 => "dx12",
        w::Backend::Vulkan => "vulkan",
        w::Backend::Metal => "metal",
        w::Backend::Gl => "gl",
        w::Backend::BrowserWebGpu => "webgpu",
        w::Backend::Noop => "noop",
    }
}

/// Normalize a user/env backend string (`d3d12` -> `dx12`, `vk` -> `vulkan`, etc.).
pub fn normalize_backend_name(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "dx12" | "d3d12" => "dx12".to_owned(),
        "vulkan" | "vk" => "vulkan".to_owned(),
        "metal" | "mtl" => "metal".to_owned(),
        "gl" | "opengl" => "gl".to_owned(),
        other => other.to_owned(),
    }
}

/// Platform default backend tag (`dx12` on Windows, `metal` on macOS, `vulkan` on Linux/Android).
pub const fn default_backend_tag() -> &'static str {
    if cfg!(target_os = "windows") {
        "dx12"
    } else if cfg!(target_os = "macos") {
        "metal"
    } else {
        "vulkan"
    }
}

/// Backend tag that [`instance`] will select given the current `WGPU_BACKEND` environment.
pub fn planned_backend_tag() -> String {
    if let Ok(v) = std::env::var("WGPU_BACKEND") {
        let first = v.split(',').next().unwrap_or("").trim();
        if !first.is_empty() && !first.eq_ignore_ascii_case("primary") && !first.eq_ignore_ascii_case("all") {
            return normalize_backend_name(first);
        }
    }
    default_backend_tag().to_owned()
}

/// Select the native qualification API by default. WGPU_BACKEND explicitly overrides it.
pub fn instance(mut desc: w::InstanceDescriptor) -> w::Instance {
    if cfg!(target_os = "windows") {
        desc.backends = w::Backends::DX12;
    } else if cfg!(target_os = "macos") {
        desc.backends = w::Backends::METAL;
    } else if cfg!(any(target_os = "linux", target_os = "android")) {
        desc.backends = w::Backends::VULKAN;
    }
    let mut desc = desc.with_env();
    if cfg!(target_os = "windows") && desc.backends.contains(w::Backends::DX12) {
        let choice = dx12_compiler_validated();
        let _ = DX12_COMPILER.set(dx12_compiler_name(&choice));
        desc.backend_options.dx12.shader_compiler = choice;
    } else {
        let _ = DX12_COMPILER.set("n/a".to_owned());
    }
    w::Instance::new(desc)
}

/// Sampled textures per shader stage requested from the device when the adapter has them
/// (see `Graphics::request`).
pub const SAMPLED_TEXTURES_PER_STAGE: u32 = 24;
/// Sampled textures per fragment stage the largest pipeline needs today: the chunked terrain
/// (lighting group 9 incl. the aerial-view LUT, field group 6 incl. P-14 forest mask + canopy
/// arrays and the ATMOS sky view, terrain layers 3). Budget owner: LIGHT-2; target 16.
pub const SAMPLED_TEXTURES_NEEDED: u32 = 18;

/// The per-stage sampled-texture limit to request for an adapter that offers `adapter_max`:
/// up to [`SAMPLED_TEXTURES_PER_STAGE`], never below WebGPU's default 16. An adapter below
/// [`SAMPLED_TEXTURES_NEEDED`] is refused with a clear start-up error instead of a pipeline
/// validation failure later.
pub fn sampled_textures_to_request(adapter_max: u32) -> Result<u32> {
    anyhow::ensure!(
        adapter_max >= SAMPLED_TEXTURES_NEEDED,
        "GPU_LIMIT: this adapter allows {adapter_max} sampled textures per shader stage; the renderer needs {SAMPLED_TEXTURES_NEEDED} (chunked terrain with forest canopy and atmosphere, docs/handoff/INTEGRATION.md)"
    );
    Ok(SAMPLED_TEXTURES_PER_STAGE.min(adapter_max).max(w::Limits::default().max_sampled_textures_per_shader_stage))
}

#[cfg(test)]
mod sampled_texture_limit_tests {
    use super::*;
    #[test]
    fn sixteen_texture_adapters_get_a_clear_error_and_larger_ones_a_bounded_request() {
        let e = sampled_textures_to_request(16).unwrap_err().to_string();
        assert!(e.starts_with("GPU_LIMIT:") && e.contains("allows 16") && e.contains("needs 18"), "{e}");
        assert_eq!(sampled_textures_to_request(18).unwrap(), 18);
        assert_eq!(sampled_textures_to_request(20).unwrap(), 20);
        assert_eq!(sampled_textures_to_request(1_000_000).unwrap(), SAMPLED_TEXTURES_PER_STAGE);
    }
}

static DX12_COMPILER: OnceLock<String> = OnceLock::new();

/// Result of probing wgpu `Features::PIPELINE_CACHE` support on the active adapter without
/// switching backends.
#[derive(Clone, Debug)]
pub struct PipelineCacheProbe {
    pub adapter_name: String,
    pub backend: String,
    pub driver: String,
    pub driver_info: String,
    pub feature_supported: bool,
    pub device_request_ok: bool,
    pub note: String,
}

/// Probe whether `wgpu::Features::PIPELINE_CACHE` is advertised and requestable on `adapter`
/// using the current native backend (never switches backends).
pub fn probe_pipeline_cache(adapter: &w::Adapter) -> PipelineCacheProbe {
    let info = adapter.get_info();
    let feature_supported = adapter.features().contains(w::Features::PIPELINE_CACHE);
    let (device_request_ok, note) = if feature_supported {
        match pollster::block_on(adapter.request_device(&w::DeviceDescriptor {
            label: Some("pipeline-cache-probe"),
            required_features: w::Features::PIPELINE_CACHE,
            ..Default::default()
        })) {
            Ok((_dev, _q)) => (
                true,
                format!(
                    "Features::PIPELINE_CACHE is supported and device creation succeeded on {:?}",
                    info.backend
                ),
            ),
            Err(e) => (
                false,
                format!(
                    "Features::PIPELINE_CACHE advertised on {:?}, but request_device failed: {e}",
                    info.backend
                ),
            ),
        }
    } else {
        (
            false,
            format!(
                "Features::PIPELINE_CACHE is NOT advertised by wgpu on {:?} (Vulkan-only in wgpu-hal)",
                info.backend
            ),
        )
    };
    PipelineCacheProbe {
        adapter_name: info.name,
        backend: format!("{:?}", info.backend),
        driver: info.driver,
        driver_info: info.driver_info,
        feature_supported,
        device_request_ok,
        note,
    }
}

/// Request the default native adapter (without switching backends) and probe `Features::PIPELINE_CACHE`.
pub fn probe_default_pipeline_cache() -> Result<PipelineCacheProbe> {
    let inst = instance(w::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(inst.request_adapter(&w::RequestAdapterOptions {
        compatible_surface: None,
        ..Default::default()
    }))
    .context("no compatible GPU adapter")?;
    Ok(probe_pipeline_cache(&adapter))
}

/// The DX12 shader compiler the last [`instance`] was created with (`"n/a"` off Windows), for
/// reports: a compiler change is an execution-path change for pixel comparisons.
pub fn dx12_shader_compiler() -> &'static str {
    DX12_COMPILER.get().map_or("unset", String::as_str)
}

/// The DX12 shader compiler [`instance`] uses. wgpu's `Auto` falls back to FXC when
/// `dxcompiler.dll` is not on PATH, and FXC needs about 100 s for our pipelines on every start
/// (docs/09 start-up), so DXC is chosen when [`find_dxc`] finds it. `WGPU_DX12_COMPILER=fxc|auto`
/// (or `agf --dx12-compiler`) overrides; without DXC the engine logs one line and uses FXC.
pub fn dx12_compiler_choice() -> w::Dx12Compiler {
    if !cfg!(target_os = "windows") {
        return w::Dx12Compiler::default();
    }
    let asked = std::env::var("WGPU_DX12_COMPILER").ok().map(|v| v.to_ascii_lowercase());
    if let Some(v) = asked.as_deref().filter(|v| !matches!(*v, "dxc" | "dynamicdxc")) {
        return v.parse().unwrap_or_default();
    }
    match find_dxc() {
        Some(dll) => w::Dx12Compiler::DynamicDxc { dxc_path: dll.display().to_string() },
        None => {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                eprintln!(
                    "agf: DX12 shader compiler: FXC (dxcompiler.dll not found next to the executable or in a Windows SDK; start-up is ~100 s slower)"
                )
            });
            w::Dx12Compiler::Fxc
        }
    }
}

fn dx12_compiler_name(c: &w::Dx12Compiler) -> String {
    match c {
        _ if !cfg!(target_os = "windows") => "n/a".to_owned(),
        w::Dx12Compiler::DynamicDxc { dxc_path } => format!("dxc {dxc_path}"),
        w::Dx12Compiler::Fxc => "fxc".to_owned(),
        w::Dx12Compiler::StaticDxc => "static dxc".to_owned(),
        w::Dx12Compiler::Auto => "auto (dxcompiler.dll on PATH, else fxc)".to_owned(),
    }
}

/// What [`instance`] would choose, for the build stamp (`agf --build-info`) before any device.
pub fn dx12_shader_compiler_planned() -> String {
    if !cfg!(target_os = "windows") || planned_backend_tag() != "dx12" {
        return "n/a".to_owned();
    }
    dx12_compiler_name(&dx12_compiler_validated())
}

/// [`dx12_compiler_choice`], with a DXC that wgpu rejects (older than 1.8.2502: the whole DX12
/// backend then has no adapter) replaced by FXC, logged once. Probed on a throwaway instance.
fn dx12_compiler_validated() -> w::Dx12Compiler {
    let choice = dx12_compiler_choice();
    let w::Dx12Compiler::DynamicDxc { dxc_path } = &choice else { return choice };
    if !cfg!(target_os = "windows") {
        return choice;
    }
    let fallback = |why: &str| {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| eprintln!("agf: DX12 shader compiler: {} {why}; using FXC for this session (start-up ~100 s slower)", dx12_compiler_name(&choice)));
        w::Dx12Compiler::Fxc
    };
    let mut probe = w::InstanceDescriptor::new_without_display_handle();
    probe.backends = w::Backends::DX12;
    probe.backend_options.dx12.shader_compiler = choice.clone();
    let instance = w::Instance::new(probe);
    let adapters = pollster::block_on(instance.enumerate_adapters(w::Backends::DX12));
    if adapters.is_empty() {
        return fallback("was rejected by wgpu (needs DXC 1.8.2502 or newer)");
    }
    // Without dxil.dll next to it (the playable build ships only dxcompiler.dll) DXC 1.9.2609
    // rendered identically on leehowpc (docs/09 §10.3), but a driver that rejects its DXIL would
    // fail every pipeline: compile one tiny pipeline first and fall back to FXC if it fails.
    let has_dxil = std::path::Path::new(dxc_path).with_file_name("dxil.dll").is_file();
    if !has_dxil && !dxc_pipeline_ok(&adapters[0]) {
        return fallback("could not create a test pipeline (no dxil.dll next to it)");
    }
    choice
}

/// Create one trivial render pipeline on `adapter`; false on any device or pipeline error.
fn dxc_pipeline_ok(adapter: &w::Adapter) -> bool {
    let Ok((device, _queue)) = pollster::block_on(adapter.request_device(&w::DeviceDescriptor::default())) else {
        return false;
    };
    let validation = device.push_error_scope(w::ErrorFilter::Validation);
    let internal = device.push_error_scope(w::ErrorFilter::Internal);
    let module = device.create_shader_module(w::ShaderModuleDescriptor {
        label: Some("dxc probe"),
        source: w::ShaderSource::Wgsl(
            "@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> { return vec4<f32>(f32(i % 2u), f32(i / 2u), 0.0, 1.0); }\n@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0, 0.5, 0.25, 1.0); }".into(),
        ),
    });
    let _pipeline = device.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
        label: Some("dxc probe"),
        layout: None,
        vertex: w::VertexState { module: &module, entry_point: Some("vs"), buffers: &[], compilation_options: Default::default() },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(w::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(w::ColorTargetState { format: Format::Rgba8Unorm, blend: None, write_mask: w::ColorWrites::ALL })],
        }),
        multiview_mask: None,
        cache: None,
    });
    let internal = pollster::block_on(internal.pop());
    let validation = pollster::block_on(validation.pop());
    internal.is_none() && validation.is_none()
}

/// `dxcompiler.dll` for DX12, first found of: `AGF_DXC_DIR`; the executable's directory (the
/// playable build ships DXC 1.9.2609's dxcompiler.dll there, without dxil.dll: THIRD_PARTY.md);
/// the newest Windows SDK `bin\<version>\x64` from 10.0.26100 on (DXC 1.8.2502, the minimum wgpu
/// 30 accepts; the SDK's `Redist\D3D\x64` copy is DXC 10.0.19041, too old). The directory is put
/// first on this process's PATH so DXC finds a `dxil.dll` next to it when there is one. A copy
/// wgpu rejects, or one that cannot build a test pipeline, falls back to FXC
/// ([`dx12_compiler_validated`]).
fn find_dxc() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    // `AGF_DXC_DIR`: an explicit DXC.
    if let Some(d) = std::env::var_os("AGF_DXC_DIR").map(PathBuf::from)
        && d.join("dxcompiler.dll").is_file()
    {
        return Some(put_first_on_path(d).join("dxcompiler.dll"));
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from)) {
        dirs.push(d);
    }
    let kits = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10");
    // `AGF_DXC_SDK=off`: ignore installed Windows SDKs (checks a build that ships its own DXC).
    let sdk_dir = if std::env::var("AGF_DXC_SDK").is_ok_and(|v| v == "off") { kits.join("<off>") } else { kits.join("bin") };
    let mut sdks: Vec<(Vec<u32>, PathBuf)> = std::fs::read_dir(sdk_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let v: Vec<u32> = name.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
            // DXC older than 1.8.2502 (SDKs before 10.0.26100) is rejected by wgpu 30.
            (v.len() == 4 && v[2] >= 26100).then(|| (v, e.path().join("x64")))
        })
        .collect();
    sdks.sort();
    dirs.extend(sdks.into_iter().rev().map(|(_, p)| p));
    // dxil.dll is optional (the playable build ships only dxcompiler.dll;
    // dx12_compiler_validated test-compiles a pipeline when it is absent).
    let dir = dirs.into_iter().find(|d| d.join("dxcompiler.dll").is_file())?;
    Some(put_first_on_path(dir).join("dxcompiler.dll"))
}

/// Put `dir` first on this process's PATH (DXC loads `dxil.dll` through the DLL search path).
fn put_first_on_path(dir: std::path::PathBuf) -> std::path::PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    if !std::env::split_paths(&path).any(|p| p == dir) {
        let mut parts = vec![dir.clone()];
        parts.extend(std::env::split_paths(&path));
        if let Ok(joined) = std::env::join_paths(parts) {
            // SAFETY: called while choosing the compiler, before worker threads read PATH.
            unsafe { std::env::set_var("PATH", joined) };
        }
    }
    dir
}
#[derive(Default)]
struct ValidationErrors {
    count: usize,
    messages: Vec<String>,
}
pub struct Graphics {
    pub adapter: w::Adapter,
    pub device: w::Device,
    pub queue: w::Queue,
    pipeline_cache: Option<pipeline_cache::VulkanPipelineCache>,
    errors: Arc<Mutex<ValidationErrors>>,
    lost: Arc<OnceLock<String>>,
}
impl Graphics {
    pub fn connect(instance: &w::Instance, surface: Option<&w::Surface<'_>>) -> Result<Self> {
        Self::request(instance, surface, false)
    }
    pub fn connect_for_timing(
        instance: &w::Instance,
        surface: Option<&w::Surface<'_>>,
    ) -> Result<Self> {
        Self::request(instance, surface, true)
    }
    fn request(
        instance: &w::Instance,
        surface: Option<&w::Surface<'_>>,
        timing: bool,
    ) -> Result<Self> {
        // Shared-machine GPU ticket (no-op unless AGF_GPU_TICKET_CMD is set): taken here, right before the first
        // device of the process, so CPU work done earlier (world build, asset decode) never holds it.
        let planned_backend = planned_backend_tag();
        gpu_ticket::acquire_for_backend(&planned_backend).context("GPU ticket")?;
        let adapter = pollster::block_on(instance.request_adapter(&w::RequestAdapterOptions {
            compatible_surface: surface,
            ..Default::default()
        }))
        .context("no compatible GPU adapter")?;
        // Sampled textures per stage: the chunked-terrain pipeline needs 18 (lighting group with
        // the aerial-view LUT, P-14 forest mask + canopy arrays, ATMOS sky view, terrain layers),
        // above WebGPU's default 16. Ask for what the pipelines use when the adapter has it
        // (DX12, Vulkan desktop and Metal report far more); otherwise keep the default and let
        // pipeline creation report the shortfall. Budget owner: LIGHT-2 (docs/handoff/INTEGRATION.md).
        let mut required_limits = w::Limits::default();
        required_limits.max_sampled_textures_per_shader_stage =
            sampled_textures_to_request(adapter.limits().max_sampled_textures_per_shader_stage)?;
        let adapter_info = adapter.get_info();
        let mut required_features = if timing {
            adapter.features() & w::Features::TIMESTAMP_QUERY
        } else {
            w::Features::empty()
        };
        if adapter_info.backend == w::Backend::Vulkan
            && pipeline_cache::is_enabled()
            && adapter.features().contains(w::Features::PIPELINE_CACHE)
        {
            required_features |= w::Features::PIPELINE_CACHE;
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&w::DeviceDescriptor {
            required_features,
            required_limits,
            ..Default::default()
        }))
        .context("device request")?;
        let lost = Arc::new(OnceLock::new());
        let first_loss = Arc::clone(&lost);
        device.set_device_lost_callback(move |reason, message| {
            let _ = first_loss.set(format!("{reason:?}: {message}"));
        });
        let errors = Arc::new(Mutex::new(ValidationErrors::default()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |err| {
            let mut errors = sink.lock().unwrap();
            errors.count = errors.count.saturating_add(1);
            if errors.messages.len() < 16 {
                errors.messages.push(err.to_string());
            }
        }));
        Ok(Self {
            adapter,
            device,
            queue,
            pipeline_cache: None,
            errors,
            lost,
        })
    }
    /// Canonical lowercase backend tag of the active adapter (`dx12`, `vulkan`, `metal`, ...).
    pub fn backend_tag(&self) -> &'static str {
        backend_tag(self.adapter.get_info().backend)
    }
    /// Active opt-in Vulkan `wgpu::PipelineCache` handle, if enabled and supported.
    pub fn pipeline_cache(&self) -> Option<&w::PipelineCache> {
        self.pipeline_cache.as_ref().map(|c| c.handle())
    }
    /// Status snapshot of the Vulkan pipeline cache.
    pub fn pipeline_cache_status(&self) -> pipeline_cache::PipelineCacheStatus {
        self.pipeline_cache
            .as_ref()
            .map(|c| c.status())
            .or_else(pipeline_cache::last_status)
            .unwrap_or_else(|| pipeline_cache::PipelineCacheStatus::disabled(self.backend_tag()))
    }
    /// Flush any newly compiled Vulkan pipeline cache bytes atomically to disk.
    pub fn save_pipeline_cache(&self) {
        if let Some(cache) = &self.pipeline_cache
            && let Err(e) = cache.save()
        {
            eprintln!("agf: warning: failed to persist vulkan pipeline cache: {e}");
        }
    }
    pub fn error_count(&self) -> usize {
        self.errors.lock().unwrap().count
    }
    pub fn check(&self) -> Result<()> {
        if let Some(reason) = self.lost.get() {
            anyhow::bail!("GPU_DEVICE_LOST: {reason}");
        }
        let errors = self.errors.lock().unwrap();
        ensure!(
            errors.count == 0,
            "GPU validation ({}): {}",
            errors.count,
            errors.messages.join("\n")
        );
        Ok(())
    }
    pub fn wait(&self, submission: w::SubmissionIndex) -> Result<()> {
        let polled = self.device.poll(w::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(Duration::from_secs(10)),
        });
        self.check()?;
        polled?;
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn pipeline(
    d: &w::Device,
    shader: &w::ShaderModule,
    fragment: &str,
    format: Format,
    buffers: &[Option<w::VertexBufferLayout<'_>>],
    depth: bool,
    samples: u32,
    cache: Option<&w::PipelineCache>,
) -> w::RenderPipeline {
    d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
        label: Some(fragment),
        layout: None,
        vertex: w::VertexState {
            module: shader,
            entry_point: Some("vertex"),
            buffers,
            compilation_options: Default::default(),
        },
        primitive: w::PrimitiveState {
            cull_mode: depth.then_some(w::Face::Back),
            ..Default::default()
        },
        depth_stencil: depth.then_some(w::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(true),
            depth_compare: Some(w::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: w::MultisampleState {
            count: samples,
            ..Default::default()
        },
        fragment: Some(w::FragmentState {
            module: shader,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &[Some(w::ColorTargetState {
                format,
                blend: (format == LINEAR && !depth)
                    .then_some(w::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: w::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache,
    })
}
fn texture(d: &w::Device, size: [u32; 2], format: Format, usage: Usage, label: &str) -> w::Texture {
    multi_texture(d, size, format, usage, label, 1)
}
fn multi_texture(
    d: &w::Device,
    size: [u32; 2],
    format: Format,
    usage: Usage,
    label: &str,
    samples: u32,
) -> w::Texture {
    d.create_texture(&w::TextureDescriptor {
        label: Some(label),
        size: w::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: samples,
        dimension: w::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}
fn bind(d: &w::Device, p: &w::RenderPipeline, resource: w::BindingResource<'_>) -> w::BindGroup {
    d.create_bind_group(&w::BindGroupDescriptor {
        label: Some("frame data"),
        layout: &p.get_bind_group_layout(0),
        entries: &[w::BindGroupEntry {
            binding: 0,
            resource,
        }],
    })
}
fn color(view: &w::TextureView, load: w::LoadOp<w::Color>) -> w::RenderPassColorAttachment<'_> {
    w::RenderPassColorAttachment {
        view,
        resolve_target: None,
        depth_slice: None,
        ops: w::Operations {
            load,
            store: w::StoreOp::Store,
        },
    }
}

struct Targets {
    msaa: Option<w::TextureView>,
    linear: w::TextureView,
    depth: w::TextureView,
    final_tex: w::Texture,
    final_view: w::TextureView,
    source: [w::BindGroup; 2],
    output: Option<w::BindGroup>,
}
impl Targets {
    /// `size` = output (final SDR) size; `render` = world (HDR, MSAA, depth) size, smaller
    /// than `size` only while a temporal upscaler is active.
    fn new(
        d: &w::Device,
        size: [u32; 2],
        render: [u32; 2],
        display: &[w::RenderPipeline; 2],
        present: Option<&w::RenderPipeline>,
        samples: u32,
    ) -> Result<Self> {
        ensure!(
            size.iter()
                .chain(&render)
                .all(|n| *n > 0 && *n <= d.limits().max_texture_dimension_2d),
            "invalid viewport"
        );
        let linear = texture(
            d,
            render,
            LINEAR,
            Usage::RENDER_ATTACHMENT | Usage::TEXTURE_BINDING | Usage::COPY_SRC,
            "scene color",
        )
        .create_view(&Default::default());
        let msaa = (samples > 1).then(|| {
            multi_texture(
                d,
                render,
                LINEAR,
                Usage::RENDER_ATTACHMENT,
                "multisampled world",
                samples,
            )
            .create_view(&Default::default())
        });
        let depth = multi_texture(
            d,
            render,
            DEPTH,
            Usage::RENDER_ATTACHMENT | Usage::TEXTURE_BINDING,
            "world depth",
            samples,
        )
        .create_view(&Default::default());
        let final_tex = texture(
            d,
            size,
            FINAL,
            Usage::RENDER_ATTACHMENT | Usage::TEXTURE_BINDING | Usage::COPY_SRC,
            "final SDR",
        );
        let final_view = final_tex.create_view(&Default::default());
        let source = display
            .each_ref()
            .map(|p| bind(d, p, w::BindingResource::TextureView(&linear)));
        let output = present.map(|p| bind(d, p, w::BindingResource::TextureView(&final_view)));
        Ok(Self {
            msaa,
            linear,
            depth,
            final_tex,
            final_view,
            source,
            output,
        })
    }

    #[cfg(feature = "shader-hot")]
    fn rebuild_output_bindings(
        &mut self,
        d: &w::Device,
        display: &[w::RenderPipeline; 2],
        present: Option<&w::RenderPipeline>,
    ) {
        self.source = display
            .each_ref()
            .map(|p| bind(d, p, w::BindingResource::TextureView(&self.linear)));
        self.output = present.map(|p| bind(d, p, w::BindingResource::TextureView(&self.final_view)));
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameStamp {
    pub device_epoch: u64,
    pub target_generation: u64,
    pub pipeline_generation: u64,
    pub frame_id: u64,
}
/// Check a proposed scene against this device before publishing a content generation.
pub fn validate_scene_upload(scene: &Scene, limits: &w::Limits) -> Result<()> {
    let mut seen = std::collections::HashSet::new();
    for mesh in scene
        .shapes
        .iter()
        .filter_map(|shape| shape.placement.mesh.as_ref())
    {
        if seen.insert(Arc::as_ptr(mesh)) {
            models::validate_upload(mesh, limits)?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct SceneSdrKey {
    shapes_ptr: usize,
    visibility_ptr: usize,
    is_diorama: bool,
    size: [u32; 2],
    cam_bits: [u32; 16],
    env_bits: [u32; 5],
    lighting_ext_hash: u64,
    season_bits: [u32; 8],
    post_fx_bits: [u32; 20],
    vfx_hash: u64,
    outdoor_hash: u64,
    surface_hash: u64,
    time_bits: u32,
}

/// The inferred scene layouts are pipeline-exclusive. The optional Diorama pipeline
/// owns its camera and light groups, rather than borrowing the OFF bindings.
struct SceneMultibounce {
    pipe: lazy::LazyPipeline,
    bindings: Option<(w::BindGroup, w::BindGroup)>,
}

impl SceneMultibounce {
    fn new(
        d: &w::Device,
        shader: shader_hot::LazyShader,
        samples: u32,
        cache: Option<&w::PipelineCache>,
    ) -> Self {
        let d = d.clone();
        let cache = cache.cloned();
        let pipe = lazy::LazyPipeline::new("VBAO scene pipeline", move || {
            pipeline(
                &d,
                shader.get(),
                "fragment",
                LINEAR,
                &abi::vertex_layouts(),
                true,
                samples,
                cache.as_ref(),
            )
        });
        Self {
            pipe,
            bindings: None,
        }
    }

    fn select(
        &mut self,
        d: &w::Device,
        matrix: &w::Buffer,
        lights: &lighting::Lights,
    ) -> (&w::RenderPipeline, &w::BindGroup, &w::BindGroup) {
        let pipe = self.pipe.get();
        let (camera, lights) = self.bindings.get_or_insert_with(|| {
            (
                bind(d, pipe, matrix.as_entire_binding()),
                lights.group(d, &pipe.get_bind_group_layout(1)),
            )
        });
        (pipe, camera, lights)
    }
}

pub struct Renderer {
    /// Host time creating the initial geometry and display modules and pipelines.
    pub initial_pipeline_time: Duration,
    /// Host time preparing model resources and instance buffers for the first nonempty scene.
    pub first_scene_upload_time: Option<Duration>,
    submitted_frame: Option<FrameStamp>,
    timer: Option<timing::WorldTimer>,
    profiler: Option<timing::PassProfiler>,
    stats_enabled: bool,
    last_frame_stats: FrameStats,
    /// Offline ablation mask: 1 shadow, 2 sky+terrain, 4 models, 8 grass, 16 water+vfx, 32 post,
    /// 64 realism prepass + GTAO + contact shadows, 128 sky IBL lookups (hemisphere fallback),
    /// 256 irradiance probe lookups and bake (sky SH9 fallback), 512 volumetric clouds (march,
    /// accumulation, composite and shadow map), 1024 depth of field.
    pub profile_skip: u16,
    /// Offline terrain ablation mask (`TERRAIN_SKIP_*` for the chunked terrain; the shading
    /// bits `TERRAIN_FLAT_SHADING`, `TERRAIN_NO_*`, `TERRAIN_SIMPLE_LIGHTING` for all terrain).
    pub terrain_profile_skip: u16,
    /// Offline surface ablation mask (§8.3e): 1 = projected decals, 2 = weathering.
    pub surface_profile_skip: u8,
    surface: Surface,
    surface_pass: surface::SurfacePass,
    last_camera: Option<abi::CameraGpu>,
    visibility_camera: Option<[f32; 16]>,
    visible: Vec<bool>,
    pub environment: Option<Environment>,
    lighting_ext: lighting::SceneLightingExt,
    post_fx: post::PostFx,
    post: post::PostProcessor,
    vfx_effects: Vec<vfx::VfxEffect>,
    vfx: vfx::VfxRenderer,
    world_particles: Option<Arc<std::sync::Mutex<agf_core::particles::sim::ParticleSystem>>>,
    particle_instances: Vec<agf_core::particles::sim::RenderParticle>,
    particles: Option<particles::ParticlePass>,
    outdoor: outdoor::OutdoorPass,
    outdoor_scene: Option<Arc<OutdoorScene>>,
    /// Impostor tier of the world-scale forest (P-14).
    forest: forest::ForestGpu,
    /// Impostor meshes made resident with the scene's (pointer key of the last upload).
    forest_meshes: Vec<usize>,
    lights: lighting::Lights,
    /// Physically based sky + aerial perspective LUTs (docs/08 §8.3o).
    atmosphere: atmosphere::AtmospherePass,
    realism: realism::RealismPass,
    gi: gi::GiPass,
    clouds: clouds::CloudPass,
    cloud_layer: CloudLayer,
    /// Lighting group (explicit layout) for the cloud march.
    cloud_lighting: w::BindGroup,
    sun_shafts: Option<sun_shafts::SunShaftsPass>,
    /// Sphere occluders (centre, radius) shadowing the cloud layer (e.g. actors above it).
    cloud_occluders: [[f32; 4]; 4],
    dof: DepthOfField,
    dof_pass: dof::DofPass,
    smaa_preset: SmaaPreset,
    smaa: smaa::SmaaPass,
    upscale_cfg: UpscaleConfig,
    upscaler: upscale::UpscalerPass,
    upscale_status: Option<UpscaleStatus>,
    /// Unjittered view-projection, eye and forward of the world frame last encoded.
    frame_view: Option<(glam::Mat4, glam::Vec3, glam::Vec3)>,
    box_prepass: w::RenderPipeline,
    box_prepass_camera: w::BindGroup,
    light_groups: [w::BindGroup; 2],
    caster: w::RenderPipeline,
    cast_camera: [w::BindGroup; lighting::CASCADES],

    pub samples: u32,
    pub culled: usize,
    pub camera: Option<Camera>,
    pub clear_rgba: [f64; 4],
    pub frame_id: u64,
    pub pipeline_generation: u64,
    pub target_generation: u64,
    pub device_epoch: u64,

    pub time_seconds: f32,
    wind: wind::Resources,
    models: models::Models,
    pub gpu: Graphics,
    scene_pipes: [w::RenderPipeline; 2],
    scene_multibounce: SceneMultibounce,
    display: [w::RenderPipeline; 2],
    present: Option<w::RenderPipeline>,
    matrix: w::Buffer,
    cameras: [w::BindGroup; 2],
    pub size: [u32; 2],
    /// Size of the world HDR targets (equals `size` unless a temporal upscaler is active).
    render_size: [u32; 2],
    targets: Targets,
    temporal_cfg: Temporal,
    temporal: temporal::TemporalPass,
    temporal_status: Option<TemporalStatus>,
    /// Unjittered/jittered camera of the world frame being encoded (temporal input).
    temporal_camera: Option<temporal::FrameCamera>,
    temporal_jitter: [f32; 2],
    auto_exposure: AutoExposure,
    soft_shadows: SoftShadows,
    season: SeasonState,
    /// Lighting calibration probe (docs/08 §8.3c): when > 0 the post chain writes the
    /// scene-referred linear colour (after every exposure factor) times this scale, without
    /// tonemapping, grading, bloom or vignette. 0 = normal output.
    pub lighting_probe_scale: f32,
    /// Offline scene-gate only: override shaded foliage RGB, leaving coverage unchanged.
    pub foliage_coverage_probe: Option<bool>,
    foliage: FoliageOptions,
    grade: Grade,
    exposure_time: Option<f32>,
    ui: egui_wgpu::Renderer,
    rge_ui: Option<ui::UiRenderer>,
    scene_sdr: Option<([u32; 2], w::TextureView)>,
    scene_sdr_key: Option<SceneSdrKey>,
    mesh: Option<Instances>,
    /// Write skinned motion vectors even without the temporal stage (debug views, tests).
    pub motion_vectors: bool,
    motion: Option<motion::MotionTarget>,
    /// Previous frame's unjittered view-projection and whether the motion target was written.
    motion_prev_vp: Option<glam::Mat4>,
    motion_written: bool,
    /// Tactical indicators and outlines drawn after post (interaction contract §10.7).
    tactical_overlay: Option<TacticalOverlay>,
    tactical_pass: Option<tactical::TacticalPass>,
    #[cfg(feature = "shader-hot")]
    surface_format: Option<Format>,
    #[cfg(feature = "shader-hot")]
    shader_watch: shader_hot::ShaderWatch,
}
/// Override the legacy cloud settings only while an HDRI is active.
fn apply_hdri_sky_cloud_settings(
    hdri_sky_coverage: Option<f32>,
    clouds_on: bool,
    hide_sky_clouds: &mut bool,
    ibl_cloud_coverage: &mut f32,
) {
    if let Some(coverage) = hdri_sky_coverage {
        *hide_sky_clouds = true;
        if !clouds_on {
            *ibl_cloud_coverage = coverage.clamp(0.0, 1.0);
        }
    }
}

/// Independent foliage controls. Both default to the legacy render path.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FoliageOptions {
    pub stable_foliage: bool,
    pub coverage_mips: bool,
}

impl Renderer {
    pub fn new(gpu: Graphics, size: [u32; 2], surface_format: Option<Format>) -> Result<Self> {
        Self::with_samples(gpu, size, surface_format, 1)
    }
    pub fn with_samples(
        gpu: Graphics,
        size: [u32; 2],
        surface_format: Option<Format>,
        samples: u32,
    ) -> Result<Self> {
        Self::with_foliage_coverage(gpu, size, surface_format, samples, FoliageOptions::default())
    }

    /// Opt in for this renderer lifetime without changing the shared window/capture path.
    pub fn with_foliage_coverage(
        mut gpu: Graphics,
        size: [u32; 2],
        surface_format: Option<Format>,
        samples: u32,
        foliage: FoliageOptions,
    ) -> Result<Self> {
        ensure!(matches!(samples, 1 | 4), "unsupported sample count");
        if samples == 4 {
            let flags = w::TextureFormatFeatureFlags::MULTISAMPLE_X4;
            ensure!(
                gpu.adapter
                    .get_texture_format_features(LINEAR)
                    .flags
                    .contains(flags | w::TextureFormatFeatureFlags::MULTISAMPLE_RESOLVE)
                    && gpu
                        .adapter
                        .get_texture_format_features(DEPTH)
                        .flags
                        .contains(flags),
                "GPU_UNAVAILABLE: 4x color resolve or depth unsupported"
            );
        }
        // The option belongs to the renderer, so choose the cache before creating its pipelines.
        gpu.pipeline_cache = pipeline_cache::VulkanPipelineCache::open_for_device(
            &gpu.adapter.get_info(), &gpu.device, foliage.stable_foliage,
        );
        let d = &gpu.device;
        let cache = gpu.pipeline_cache();
        let pipeline_start = std::time::Instant::now();
        let (geometry, geometry_multibounce) =
            shader_hot::cold_lighting_pair(d, shader_hot::ShaderUnit::Scene);
        let transfer = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("output"),
            source: w::ShaderSource::Wgsl(
                crate::shader_hot::cold_source(crate::shader_hot::ShaderUnit::Output)
                    .into_single_source()
                    .into(),
            ),
        });
        let layout = abi::vertex_layouts();
        let scene_pipes = [false, true]
            .map(|z| pipeline(d, &geometry, "fragment", LINEAR, &layout, z, samples, cache));
        let display = ["map", "diorama"]
            .map(|fragment| pipeline(d, &transfer, fragment, FINAL, &[], false, 1, cache));
        let present = surface_format.map(|f| {
            pipeline(
                d,
                &transfer,
                if f.is_srgb() {
                    "present_srgb"
                } else {
                    "present"
                },
                f,
                &[],
                false,
                1,
                cache,
            )
        });
        let initial_pipeline_time = pipeline_start.elapsed();
        let matrix = d.create_buffer(&w::BufferDescriptor {
            label: Some("view projection"),
            size: size_of::<abi::CameraGpu>() as u64,
            usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut lights = lighting::Lights::new(d, &gpu.queue);
        let atmosphere = atmosphere::AtmospherePass::new(d, cache);
        lights.aerial_view = atmosphere.aerial_view.clone();
        let surface_pass = surface::SurfacePass::new(d, cache);
        let realism = realism::RealismPass::new(d, &lights, cache);
        let gi = gi::GiPass::new(d, &lights, &geometry, realism.gtao_gi_layout(), cache);
        let clouds = clouds::CloudPass::new(d, &lights, cache);
        let cloud_lighting = lights.group(d, &lights.layout);
        let dof_pass = dof::DofPass::new(d, cache);
        let smaa = smaa::SmaaPass::new(d, cache);
        let upscaler = upscale::UpscalerPass::new(d, cache);
        let box_prepass = realism::prepass_pipeline(
            d,
            None,
            &geometry,
            "vertex",
            "prepass_fragment",
            &layout,
            Some(w::Face::Back),
            cache,
        );
        let box_prepass_camera = bind(d, &box_prepass, matrix.as_entire_binding());
        let light_groups = scene_pipes
            .each_ref()
            .map(|p| lights.group(d, &p.get_bind_group_layout(1)));
        let scene_multibounce = SceneMultibounce::new(d, geometry_multibounce, samples, cache);
        let caster = lighting::shadow_pipeline(d, &geometry, &layout, None, false, cache);
        let cast_camera =
            std::array::from_fn(|c| bind(d, &caster, lights.matrices[c].as_entire_binding()));
        static DEVICES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let device_epoch = DEVICES
            .try_update(
                std::sync::atomic::Ordering::Relaxed,
                std::sync::atomic::Ordering::Relaxed,
                |v| v.checked_add(1),
            )
            .ok()
            .context("device epochs exhausted")?;
        let wind = wind::Resources::new(d);
        let models = models::Models::new(
            d,
            &gpu.queue,
            &matrix,
            samples,
            &lights,
            device_epoch,
            &wind,
            foliage,
            cache,
        );
        let post = post::PostProcessor::new(d, &gpu.queue, cache);
        let temporal = temporal::TemporalPass::new(d, cache);
        let vfx = vfx::VfxRenderer::new(d, &matrix, &lights, samples, cache);
        let outdoor = outdoor::OutdoorPass::new(
            d,
            &gpu.queue,
            &matrix,
            &lights,
            &atmosphere,
            samples,
            &wind,
            cache,
        );
        let cameras = scene_pipes
            .each_ref()
            .map(|p| bind(d, p, matrix.as_entire_binding()));
        let targets = Targets::new(d, size, size, &display, present.as_ref(), samples)?;
        let ui = egui_wgpu::Renderer::new(d, FINAL, Default::default());
        gpu.save_pipeline_cache();
        gpu.check()?;
        let renderer = Self {
            initial_pipeline_time,
            first_scene_upload_time: None,
            lights,
            atmosphere,
            realism,
            gi,
            clouds,
            cloud_layer: CloudLayer::default(),
            cloud_lighting,
            sun_shafts: None,
            cloud_occluders: [[0.0; 4]; 4],
            dof: DepthOfField::default(),
            dof_pass,
            smaa_preset: SmaaPreset::Off,
            smaa,
            upscale_cfg: UpscaleConfig::default(),
            upscaler,
            upscale_status: None,
            frame_view: None,
            tactical_overlay: None,
            tactical_pass: None,
            box_prepass,
            box_prepass_camera,
            environment: None,
            lighting_ext: Default::default(),
            post_fx: Default::default(),
            post,
            vfx_effects: Vec::new(),
            vfx,
            world_particles: None,
            particle_instances: Vec::new(),
            particles: None,
            outdoor,
            forest: forest::ForestGpu::new(),
            forest_meshes: Vec::new(),
            outdoor_scene: None,
            last_camera: None,
            visibility_camera: None,
            visible: vec![],
            light_groups,
            caster,
            cast_camera,
            samples,
            culled: 0,
            camera: None,
            clear_rgba: [0.012, 0.021, 0.032, 1.],
            frame_id: 0,
            submitted_frame: None,
            timer: None,
            profiler: None,
            stats_enabled: false,
            last_frame_stats: FrameStats::default(),
            profile_skip: 0,
            terrain_profile_skip: 0,
            surface_profile_skip: 0,
            surface: Surface::default(),
            surface_pass,
            pipeline_generation: 1,
            target_generation: 1,
            device_epoch,
            time_seconds: 0.,
            wind,
            models,
            gpu,
            scene_pipes,
            scene_multibounce,
            display,
            present,
            matrix,
            cameras,
            size,
            render_size: size,
            targets,
            temporal_cfg: Temporal::default(),
            temporal,
            temporal_status: None,
            temporal_camera: None,
            temporal_jitter: [0.0; 2],
            auto_exposure: AutoExposure::default(),
            soft_shadows: SoftShadows::default(),
            season: SeasonState::default(),
            lighting_probe_scale: 0.0,
            foliage_coverage_probe: None,
            foliage,
            grade: Grade::default(),
            exposure_time: None,
            ui,
            rge_ui: None,
            scene_sdr: None,
            scene_sdr_key: None,
            motion_vectors: false,
            motion: None,
            motion_prev_vp: None,
            motion_written: false,
            mesh: None,
            #[cfg(feature = "shader-hot")]
            surface_format,
            #[cfg(feature = "shader-hot")]
            shader_watch: shader_hot::ShaderWatch::start(
                shader_hot::default_shader_dir(),
                Duration::from_millis(100),
            ),
        };
        #[cfg(feature = "shader-hot")]
        let mut renderer = renderer;
        #[cfg(feature = "shader-hot")]
        {
            // Load any WGSL files on disk that differ from embedded compile-time sources right at
            // startup (identical files incur zero extra pipeline compilation).
            renderer.apply_startup_disk_shaders();
        }
        Ok(renderer)
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        self.gpu.save_pipeline_cache();
    }
}

impl Renderer {
    pub fn replace_scene_shader(&mut self, source: &str) -> Result<()> {
        let device = &self.gpu.device;
        let cache = self.gpu.pipeline_cache();
        let source = lighting::shader(source, 1);
        let on = shader_hot::multibounce_source(&source, include_str!("lighting_vbao.wgsl"))
            .map_err(|err| anyhow::anyhow!("SHADER_VALIDATION_FAILED: {err}"))?;
        shader_hot::validate_wgsl("scene multi-bounce replacement", &on)
            .map_err(|err| anyhow::anyhow!("SHADER_VALIDATION_FAILED: {err}"))?;
        let scope = device.push_error_scope(w::ErrorFilter::Validation);
        let shader = device.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("scene replacement"),
            source: w::ShaderSource::Wgsl(source.into()),
        });
        if let Some(error) = pollster::block_on(scope.pop()) {
            anyhow::bail!("SHADER_VALIDATION_FAILED: {error}")
        }
        let layout = abi::vertex_layouts();
        let scope = device.push_error_scope(w::ErrorFilter::Validation);
        let pipes = [false, true].map(|depth| {
            pipeline(
                device,
                &shader,
                "fragment",
                LINEAR,
                &layout,
                depth,
                self.samples,
                cache,
            )
        });
        if let Some(error) = pollster::block_on(scope.pop()) {
            anyhow::bail!("SHADER_VALIDATION_FAILED: {error}")
        }
        let scope = device.push_error_scope(w::ErrorFilter::Validation);
        let cameras = pipes
            .each_ref()
            .map(|p| bind(device, p, self.matrix.as_entire_binding()));
        if let Some(error) = pollster::block_on(scope.pop()) {
            anyhow::bail!("SHADER_VALIDATION_FAILED: {error}")
        }
        let scope = device.push_error_scope(w::ErrorFilter::Validation);
        let light_groups = pipes
            .each_ref()
            .map(|p| self.lights.group(device, &p.get_bind_group_layout(1)));
        let multibounce = SceneMultibounce::new(
            device,
            shader_hot::lazy_shader(device, "scene multi-bounce replacement", on),
            self.samples,
            cache,
        );
        let caster = lighting::shadow_pipeline(device, &shader, &layout, None, false, cache);
        let cast_camera = std::array::from_fn(|c| {
            bind(device, &caster, self.lights.matrices[c].as_entire_binding())
        });
        if let Some(error) = pollster::block_on(scope.pop()) {
            anyhow::bail!("SHADER_VALIDATION_FAILED: {error}")
        }
        self.light_groups = light_groups;
        self.caster = caster;
        self.cast_camera = cast_camera;
        self.scene_pipes = pipes;
        self.scene_multibounce = multibounce;
        self.cameras = cameras;
        self.pipeline_generation += 1;
        Ok(())
    }
    /// Inspect a mesh uploaded for the currently prepared scene.
    pub fn mesh_handle(&self, mesh: &Arc<agf_core::mesh::Mesh>) -> Result<MeshHandle> {
        self.models.mesh_handle(mesh)
    }
    pub fn mesh_part_count(&self, handle: MeshHandle) -> Result<usize> {
        self.models.part_count(handle)
    }
    pub fn resource_counts(&self) -> [usize; 3] {
        self.models.resource_counts()
    }
    /// Inspect the resident base-color texture for this material without uploading anything.
    #[doc(hidden)]
    pub fn resident_albedo_texture(&self, material: &agf_core::mesh::Material) -> Option<&w::Texture> {
        self.models.resident_albedo_texture(material)
    }
    /// Ensure all meshes in `scene` are uploaded and resident on the GPU (used before hot-updating
    /// material uniform buffers on newly loaded worlds).
    pub fn prepare_meshes(&mut self, scene: &Scene) -> Result<()> {
        self.models.prepare(
            &self.gpu.device,
            &self.gpu.queue,
            &self.matrix,
            &self.lights.matrices,
            &scene.shapes,
        )
    }
    /// Hot-update the GPU uniform buffer for a resident mesh part's material parameters without
    /// re-uploading geometry or textures. Returns `true` if the mesh part was resident and updated.
    pub fn update_material_uniform(
        &mut self,
        mesh: &Arc<agf_core::mesh::Mesh>,
        part_index: usize,
        material: &agf_core::mesh::Material,
    ) -> bool {
        let updated = self
            .models
            .update_material_uniform(&self.gpu.queue, mesh, part_index, material);
        if updated {
            self.scene_sdr_key = None;
        }
        updated
    }
    /// Whether this binary was compiled with the `shader-hot` feature enabled.
    pub const fn shader_hot_enabled() -> bool {
        cfg!(feature = "shader-hot")
    }
    /// Point the WGSL hot-reloader at a custom directory on disk (`shader-hot` feature only; no-op
    /// when disabled).
    pub fn set_shader_dir(&mut self, dir: impl Into<std::path::PathBuf>) {
        #[cfg(feature = "shader-hot")]
        {
            self.shader_watch =
                shader_hot::ShaderWatch::start(dir, Duration::from_millis(100));
            self.apply_startup_disk_shaders();
        }
        #[cfg(not(feature = "shader-hot"))]
        {
            let _ = dir;
        }
    }
    /// Poll watched WGSL files and rebuild only affected pipelines after CPU naga validation.
    /// Failed units preserve their previous valid pipelines and report the error.
    pub fn poll_shader_hot_reload(&mut self) -> shader_hot::ShaderReloadReport {
        #[cfg(feature = "shader-hot")]
        {
            self.reload_shaders(false)
        }
        #[cfg(not(feature = "shader-hot"))]
        {
            shader_hot::ShaderReloadReport {
                pipeline_generation: self.pipeline_generation,
                ..Default::default()
            }
        }
    }
    /// Reload changed WGSL shaders (or every unit when `force_all == true`).
    pub fn reload_shaders(&mut self, force_all: bool) -> shader_hot::ShaderReloadReport {
        #[cfg(feature = "shader-hot")]
        {
            let start = std::time::Instant::now();
            let changed_files = self.shader_watch.poll_changed();
            let affected = if force_all {
                shader_hot::ShaderUnit::ALL.to_vec()
            } else {
                shader_hot::affected_units(&changed_files)
            };
            let mut report = shader_hot::ShaderReloadReport {
                shader_dir: self.shader_watch.store().dir().display().to_string(),
                changed_files,
                affected_units: affected.clone(),
                rebuilt_units: Vec::new(),
                failed_units: Vec::new(),
                pipeline_generation: self.pipeline_generation,
                elapsed_ms: 0.0,
            };
            if affected.is_empty() {
                report.elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
                return report;
            }
            let store = self.shader_watch.store().clone();
            for unit in affected {
                match self.rebuild_shader_unit(&store, unit) {
                    Ok(()) => {
                        report.rebuilt_units.push(unit);
                    }
                    Err(message) => {
                        eprintln!(
                            "agf shader-hot: keeping old pipeline for `{}`:\n{message}",
                            unit.name()
                        );
                        report.failed_units.push(shader_hot::ShaderReloadError {
                            unit,
                            message,
                        });
                    }
                }
            }
            if !report.rebuilt_units.is_empty() {
                self.pipeline_generation += 1;
                self.scene_sdr_key = None;
            }
            report.pipeline_generation = self.pipeline_generation;
            report.elapsed_ms = (start.elapsed().as_secs_f64() * 10000.0).round() / 10.0;
            report
        }
        #[cfg(not(feature = "shader-hot"))]
        {
            let _ = force_all;
            shader_hot::ShaderReloadReport {
                pipeline_generation: self.pipeline_generation,
                ..Default::default()
            }
        }
    }
    #[cfg(feature = "shader-hot")]
    fn apply_startup_disk_shaders(&mut self) {
        let store = self.shader_watch.store().clone();
        let mut differing = Vec::new();
        for &file in shader_hot::ALL_SHADER_FILES {
            let path = store.dir().join(file);
            if path.is_file()
                && let Ok(disk) = std::fs::read_to_string(&path)
                && shader_hot::embedded_source(file).is_some_and(|emb| emb != disk)
            {
                differing.push(file.to_owned());
            }
        }
        if differing.is_empty() {
            return;
        }
        for unit in shader_hot::affected_units(&differing) {
            if let Err(msg) = self.rebuild_shader_unit(&store, unit) {
                eprintln!(
                    "agf shader-hot: startup disk shader `{}` failed; keeping embedded pipeline:\n{msg}",
                    unit.name()
                );
            } else {
                self.pipeline_generation += 1;
                self.scene_sdr_key = None;
            }
        }
    }
    #[cfg(feature = "shader-hot")]
    fn create_validated_module(
        device: &w::Device,
        label: &str,
        source: &str,
    ) -> std::result::Result<w::ShaderModule, String> {
        let val_scope = device.push_error_scope(w::ErrorFilter::Validation);
        let int_scope = device.push_error_scope(w::ErrorFilter::Internal);
        let module = device.create_shader_module(w::ShaderModuleDescriptor {
            label: Some(label),
            source: w::ShaderSource::Wgsl(source.into()),
        });
        let int_err = pollster::block_on(int_scope.pop());
        let val_err = pollster::block_on(val_scope.pop());
        if let Some(e) = val_err {
            return Err(format!("{label}: GPU validation error: {e}"));
        }
        if let Some(e) = int_err {
            return Err(format!("{label}: GPU internal error: {e}"));
        }
        Ok(module)
    }
    #[cfg(feature = "shader-hot")]
    fn hot_multibounce_shader(
        device: &w::Device,
        store: &shader_hot::ShaderSourceStore,
        source: &str,
    ) -> std::result::Result<shader_hot::LazyShader, String> {
        let on = store.compose_multibounce(source)?;
        shader_hot::validate_wgsl("multi-bounce lighting hot", &on)?;
        Ok(shader_hot::lazy_shader(
            device,
            "multi-bounce lighting hot",
            on,
        ))
    }

    #[cfg(feature = "shader-hot")]
    fn rebuild_shader_unit(
        &mut self,
        store: &shader_hot::ShaderSourceStore,
        unit: shader_hot::ShaderUnit,
    ) -> std::result::Result<(), String> {
        use shader_hot::{ComposedUnit, ShaderUnit};
        let composed = store.compose_and_validate(unit)?;
        let d = &self.gpu.device;
        let cache = self.gpu.pipeline_cache();
        match (unit, composed) {
            (ShaderUnit::Scene, ComposedUnit::Single { source, .. }) => {
                let shader = Self::create_validated_module(d, "scene hot", &source)?;
                let multibounce = Self::hot_multibounce_shader(d, store, &source)?;
                let val_scope = d.push_error_scope(w::ErrorFilter::Validation);
                let int_scope = d.push_error_scope(w::ErrorFilter::Internal);
                let layout = abi::vertex_layouts();
                let pipes = [false, true]
                    .map(|depth| pipeline(d, &shader, "fragment", LINEAR, &layout, depth, self.samples, cache));
                let cameras = pipes
                    .each_ref()
                    .map(|p| bind(d, p, self.matrix.as_entire_binding()));
                let light_groups = pipes
                    .each_ref()
                    .map(|p| self.lights.group(d, &p.get_bind_group_layout(1)));
                let multibounce = SceneMultibounce::new(d, multibounce, self.samples, cache);
                let box_prepass = realism::prepass_pipeline(
                    d,
                    None,
                    &shader,
                    "vertex",
                    "prepass_fragment",
                    &layout,
                    Some(w::Face::Back),
                    cache,
                );
                let box_prepass_camera = bind(d, &box_prepass, self.matrix.as_entire_binding());
                let caster = lighting::shadow_pipeline(d, &shader, &layout, None, false, cache);
                let cast_camera = std::array::from_fn(|c| {
                    bind(d, &caster, self.lights.matrices[c].as_entire_binding())
                });
                let int_err = pollster::block_on(int_scope.pop());
                let val_err = pollster::block_on(val_scope.pop());
                if let Some(e) = val_err {
                    return Err(format!("scene pipeline validation error: {e}"));
                }
                if let Some(e) = int_err {
                    return Err(format!("scene pipeline internal error: {e}"));
                }
                self.gi.rebuild_box_pipeline(d, &shader, &self.lights, cache);
                self.scene_pipes = pipes;
                self.scene_multibounce = multibounce;
                self.cameras = cameras;
                self.light_groups = light_groups;
                self.box_prepass = box_prepass;
                self.box_prepass_camera = box_prepass_camera;
                self.caster = caster;
                self.cast_camera = cast_camera;
            }
            (ShaderUnit::Output, ComposedUnit::Single { source, .. }) => {
                let transfer = Self::create_validated_module(d, "output hot", &source)?;
                let val_scope = d.push_error_scope(w::ErrorFilter::Validation);
                let int_scope = d.push_error_scope(w::ErrorFilter::Internal);
                let display = ["map", "diorama"]
                    .map(|fragment| pipeline(d, &transfer, fragment, FINAL, &[], false, 1, cache));
                let present = self.surface_format.map(|f| {
                    pipeline(
                        d,
                        &transfer,
                        if f.is_srgb() { "present_srgb" } else { "present" },
                        f,
                        &[],
                        false,
                        1,
                        cache,
                    )
                });
                let int_err = pollster::block_on(int_scope.pop());
                let val_err = pollster::block_on(val_scope.pop());
                if let Some(e) = val_err {
                    return Err(format!("output pipeline validation error: {e}"));
                }
                if let Some(e) = int_err {
                    return Err(format!("output pipeline internal error: {e}"));
                }
                self.display = display;
                self.present = present;
                self.targets
                    .rebuild_output_bindings(d, &self.display, self.present.as_ref());
                self.upscaler.invalidate_targets();
            }
            (ShaderUnit::Outdoor, ComposedUnit::Single { source, .. }) => {
                let shader = Self::create_validated_module(d, "outdoor hot", &source)?;
                let multibounce = Self::hot_multibounce_shader(d, store, &source)?;
                let foliage = foliage_light::hot(d, store, unit, &source)?;
                let val_scope = d.push_error_scope(w::ErrorFilter::Validation);
                let int_scope = d.push_error_scope(w::ErrorFilter::Internal);
                self.outdoor.rebuild_pipelines(
                    d,
                    &shader,
                    &multibounce,
                    &foliage,
                    &self.lights,
                    cache,
                );
                let int_err = pollster::block_on(int_scope.pop());
                let val_err = pollster::block_on(val_scope.pop());
                if let Some(e) = val_err {
                    return Err(format!("outdoor pipeline validation error: {e}"));
                }
                if let Some(e) = int_err {
                    return Err(format!("outdoor pipeline internal error: {e}"));
                }
            }
            (ShaderUnit::Models, ComposedUnit::Single { source, .. }) => {
                let weather_off = weather::hot_source(store, &source)?;
                let multibounce_source = store.compose_multibounce(&source)?;
                shader_hot::validate_wgsl("multi-bounce lighting hot", &multibounce_source)?;
                let weather_on = weather::hot_source(store, &multibounce_source)?;
                let shader = Self::create_validated_module(d, "models hot", &source)?;
                let multibounce = shader_hot::lazy_shader(
                    d,
                    "multi-bounce lighting hot",
                    multibounce_source,
                );
                let foliage = foliage_light::hot(d, store, unit, &source)?;
                let val_scope = d.push_error_scope(w::ErrorFilter::Validation);
                let int_scope = d.push_error_scope(w::ErrorFilter::Internal);
                self.models.rebuild_model_pipelines(
                    d,
                    &shader,
                    &multibounce,
                    &foliage,
                    &self.lights,
                    cache,
                );
                let int_err = pollster::block_on(int_scope.pop());
                let val_err = pollster::block_on(val_scope.pop());
                if let Some(e) = val_err {
                    return Err(format!("models pipeline validation error: {e}"));
                }
                if let Some(e) = int_err {
                    return Err(format!("models pipeline internal error: {e}"));
                }
                self.models.set_weather_sources(weather_off, weather_on, cache);
            }
            (ShaderUnit::Impostor, ComposedUnit::Single { source, .. }) => {
                let shader = Self::create_validated_module(d, "impostor hot", &source)?;
                let multibounce = Self::hot_multibounce_shader(d, store, &source)?;
                let foliage = foliage_light::hot(d, store, unit, &source)?;
                let val_scope = d.push_error_scope(w::ErrorFilter::Validation);
                let int_scope = d.push_error_scope(w::ErrorFilter::Internal);
                self.models
                    .rebuild_impostor_pipelines(
                        d,
                        &shader,
                        &multibounce,
                        &foliage,
                        &self.lights,
                        cache,
                    );
                let int_err = pollster::block_on(int_scope.pop());
                let val_err = pollster::block_on(val_scope.pop());
                if let Some(e) = val_err {
                    return Err(format!("impostor pipeline validation error: {e}"));
                }
                if let Some(e) = int_err {
                    return Err(format!("impostor pipeline internal error: {e}"));
                }
            }
            (ShaderUnit::Motion, ComposedUnit::Single { source, .. }) => {
                let shader = Self::create_validated_module(d, "motion hot", &source)?;
                let val_scope = d.push_error_scope(w::ErrorFilter::Validation);
                let int_scope = d.push_error_scope(w::ErrorFilter::Internal);
                self.models.rebuild_motion_pipeline(d, &shader, cache);
                let int_err = pollster::block_on(int_scope.pop());
                let val_err = pollster::block_on(val_scope.pop());
                if let Some(e) = val_err {
                    return Err(format!("motion pipeline validation error: {e}"));
                }
                if let Some(e) = int_err {
                    return Err(format!("motion pipeline internal error: {e}"));
                }
            }
            (ShaderUnit::Post, ComposedUnit::Single { source, .. }) => {
                let shader = Self::create_validated_module(d, "post hot", &source)?;
                let val_scope = d.push_error_scope(w::ErrorFilter::Validation);
                let int_scope = d.push_error_scope(w::ErrorFilter::Internal);
                self.post.rebuild_pipelines(d, &shader, cache);
                let int_err = pollster::block_on(int_scope.pop());
                let val_err = pollster::block_on(val_scope.pop());
                if let Some(e) = val_err {
                    return Err(format!("post pipeline validation error: {e}"));
                }
                if let Some(e) = int_err {
                    return Err(format!("post pipeline internal error: {e}"));
                }
            }
            (ShaderUnit::Exposure, ComposedUnit::Single { source, .. }) => {
                let shader = Self::create_validated_module(d, "exposure hot", &source)?;
                let val_scope = d.push_error_scope(w::ErrorFilter::Validation);
                let int_scope = d.push_error_scope(w::ErrorFilter::Internal);
                self.post.exposure.rebuild_pipelines(d, &shader, cache);
                let int_err = pollster::block_on(int_scope.pop());
                let val_err = pollster::block_on(val_scope.pop());
                if let Some(e) = val_err {
                    return Err(format!("exposure pipeline validation error: {e}"));
                }
                if let Some(e) = int_err {
                    return Err(format!("exposure pipeline internal error: {e}"));
                }
            }
            (ShaderUnit::Atmosphere, ComposedUnit::Single { source, .. }) => {
                let shader = Self::create_validated_module(d, "atmosphere hot", &source)?;
                let val_scope = d.push_error_scope(w::ErrorFilter::Validation);
                let int_scope = d.push_error_scope(w::ErrorFilter::Internal);
                self.atmosphere.rebuild_pipelines(d, &shader, cache);
                let int_err = pollster::block_on(int_scope.pop());
                let val_err = pollster::block_on(val_scope.pop());
                if let Some(e) = val_err {
                    return Err(format!("atmosphere pipeline validation error: {e}"));
                }
                if let Some(e) = int_err {
                    return Err(format!("atmosphere pipeline internal error: {e}"));
                }
            }
            (ShaderUnit::Clouds, ComposedUnit::Single { source, .. }) => {
                let shader = Self::create_validated_module(d, "clouds hot", &source)?;
                let val_scope = d.push_error_scope(w::ErrorFilter::Validation);
                let int_scope = d.push_error_scope(w::ErrorFilter::Internal);
                self.clouds.rebuild_pipelines(d, &shader, &self.lights, cache);
                let int_err = pollster::block_on(int_scope.pop());
                let val_err = pollster::block_on(val_scope.pop());
                if let Some(e) = val_err {
                    return Err(format!("clouds pipeline validation error: {e}"));
                }
                if let Some(e) = int_err {
                    return Err(format!("clouds pipeline internal error: {e}"));
                }
            }
            (ShaderUnit::Smaa, ComposedUnit::Single { source, .. }) => {
                let shader = Self::create_validated_module(d, "smaa hot", &source)?;
                let val_scope = d.push_error_scope(w::ErrorFilter::Validation);
                let int_scope = d.push_error_scope(w::ErrorFilter::Internal);
                self.smaa.rebuild_pipelines(d, &shader, cache);
                let int_err = pollster::block_on(int_scope.pop());
                let val_err = pollster::block_on(val_scope.pop());
                if let Some(e) = val_err {
                    return Err(format!("smaa pipeline validation error: {e}"));
                }
                if let Some(e) = int_err {
                    return Err(format!("smaa pipeline internal error: {e}"));
                }
            }
            (ShaderUnit::Fsr1, ComposedUnit::Single { source, .. }) => {
                let shader = Self::create_validated_module(d, "fsr1 hot", &source)?;
                let val_scope = d.push_error_scope(w::ErrorFilter::Validation);
                let int_scope = d.push_error_scope(w::ErrorFilter::Internal);
                self.upscaler.rebuild_pipelines(d, &shader, cache);
                let int_err = pollster::block_on(int_scope.pop());
                let val_err = pollster::block_on(val_scope.pop());
                if let Some(e) = val_err {
                    return Err(format!("fsr1 pipeline validation error: {e}"));
                }
                if let Some(e) = int_err {
                    return Err(format!("fsr1 pipeline internal error: {e}"));
                }
            }
            (ShaderUnit::Dof, ComposedUnit::Single { source, .. }) => {
                let shader = Self::create_validated_module(d, "dof hot", &source)?;
                let val_scope = d.push_error_scope(w::ErrorFilter::Validation);
                let int_scope = d.push_error_scope(w::ErrorFilter::Internal);
                self.dof_pass.rebuild_pipelines(d, &shader, cache);
                let int_err = pollster::block_on(int_scope.pop());
                let val_err = pollster::block_on(val_scope.pop());
                if let Some(e) = val_err {
                    return Err(format!("dof pipeline validation error: {e}"));
                }
                if let Some(e) = int_err {
                    return Err(format!("dof pipeline internal error: {e}"));
                }
            }
            (ShaderUnit::Temporal, ComposedUnit::Single { source, .. }) => {
                let shader = Self::create_validated_module(d, "temporal hot", &source)?;
                let val_scope = d.push_error_scope(w::ErrorFilter::Validation);
                let int_scope = d.push_error_scope(w::ErrorFilter::Internal);
                self.temporal.rebuild_pipelines(d, &shader, cache);
                let int_err = pollster::block_on(int_scope.pop());
                let val_err = pollster::block_on(val_scope.pop());
                if let Some(e) = val_err {
                    return Err(format!("temporal pipeline validation error: {e}"));
                }
                if let Some(e) = int_err {
                    return Err(format!("temporal pipeline internal error: {e}"));
                }
            }
            (ShaderUnit::Vfx, ComposedUnit::Single { source, .. }) => {
                let shader = Self::create_validated_module(d, "vfx hot", &source)?;
                let val_scope = d.push_error_scope(w::ErrorFilter::Validation);
                let int_scope = d.push_error_scope(w::ErrorFilter::Internal);
                self.vfx.rebuild_pipelines(d, &shader, &self.lights, cache);
                let int_err = pollster::block_on(int_scope.pop());
                let val_err = pollster::block_on(val_scope.pop());
                if let Some(e) = val_err {
                    return Err(format!("vfx pipeline validation error: {e}"));
                }
                if let Some(e) = int_err {
                    return Err(format!("vfx pipeline internal error: {e}"));
                }
            }
            (ShaderUnit::Surface, ComposedUnit::Single { source, .. }) => {
                let shader = Self::create_validated_module(d, "surface hot", &source)?;
                let val_scope = d.push_error_scope(w::ErrorFilter::Validation);
                let int_scope = d.push_error_scope(w::ErrorFilter::Internal);
                self.surface_pass.rebuild_pipelines(d, &shader, cache);
                let int_err = pollster::block_on(int_scope.pop());
                let val_err = pollster::block_on(val_scope.pop());
                if let Some(e) = val_err {
                    return Err(format!("surface pipeline validation error: {e}"));
                }
                if let Some(e) = int_err {
                    return Err(format!("surface pipeline internal error: {e}"));
                }
            }
            (ShaderUnit::Realism, ComposedUnit::Single { source, .. }) => {
                let shader = Self::create_validated_module(d, "realism hot", &source)?;
                let vbao = store.compose_vbao(&source)?;
                shader_hot::validate_wgsl_entries("VBAO hot", &vbao, &["vbao_fs", "vbao_blur_fs"])?;
                let val_scope = d.push_error_scope(w::ErrorFilter::Validation);
                let int_scope = d.push_error_scope(w::ErrorFilter::Internal);
                self.realism
                    .rebuild_pipelines(d, &shader, vbao, &self.lights, cache);
                self.gi.update_ao_layout(d, self.realism.gtao_gi_layout());
                let int_err = pollster::block_on(int_scope.pop());
                let val_err = pollster::block_on(val_scope.pop());
                if let Some(e) = val_err {
                    return Err(format!("realism pipeline validation error: {e}"));
                }
                if let Some(e) = int_err {
                    return Err(format!("realism pipeline internal error: {e}"));
                }
            }
            (
                ShaderUnit::Gi,
                ComposedUnit::Gi {
                    bake,
                    resolve,
                    combine,
                },
            ) => {
                let bake_mod = Self::create_validated_module(d, "gi_bake hot", &bake)?;
                let resolve_mod = Self::create_validated_module(d, "gi_resolve hot", &resolve)?;
                let combine_mod = Self::create_validated_module(d, "gi_combine hot", &combine)?;
                let val_scope = d.push_error_scope(w::ErrorFilter::Validation);
                let int_scope = d.push_error_scope(w::ErrorFilter::Internal);
                self.gi
                    .rebuild_pipelines(d, &bake_mod, &resolve_mod, &combine_mod, &self.lights, cache);
                let int_err = pollster::block_on(int_scope.pop());
                let val_err = pollster::block_on(val_scope.pop());
                if let Some(e) = val_err {
                    return Err(format!("gi pipeline validation error: {e}"));
                }
                if let Some(e) = int_err {
                    return Err(format!("gi pipeline internal error: {e}"));
                }
            }
            (ShaderUnit::GpuScatter, ComposedUnit::Single { source, .. }) => {
                let shader = Self::create_validated_module(d, "gpu_scatter hot", &source)?;
                let val_scope = d.push_error_scope(w::ErrorFilter::Validation);
                let int_scope = d.push_error_scope(w::ErrorFilter::Internal);
                self.outdoor
                    .rebuild_gpu_scatter_pipeline(d, shader, cache);
                let int_err = pollster::block_on(int_scope.pop());
                let val_err = pollster::block_on(val_scope.pop());
                if let Some(e) = val_err {
                    return Err(format!("gpu_scatter pipeline validation error: {e}"));
                }
                if let Some(e) = int_err {
                    return Err(format!("gpu_scatter pipeline internal error: {e}"));
                }
            }
            (ShaderUnit::SunShafts, ComposedUnit::Single { source, .. }) => {
                let shader = Self::create_validated_module(d, "sun shafts hot", &source)?;
                let val_scope = d.push_error_scope(w::ErrorFilter::Validation);
                let int_scope = d.push_error_scope(w::ErrorFilter::Internal);
                let pass = sun_shafts::SunShaftsPass::from_module(
                    d,
                    &self.lights.layout,
                    self.samples > 1,
                    &shader,
                    cache,
                );
                let int_err = pollster::block_on(int_scope.pop());
                let val_err = pollster::block_on(val_scope.pop());
                if let Some(e) = val_err.or(int_err) {
                    return Err(format!("sun shafts pipeline error: {e}"));
                }
                self.sun_shafts = Some(pass);
            }
            (ShaderUnit::Particles, ComposedUnit::Single { source, .. }) => {
                let shader = Self::create_validated_module(d, "particles hot", &source)?;
                let val_scope = d.push_error_scope(w::ErrorFilter::Validation);
                let int_scope = d.push_error_scope(w::ErrorFilter::Internal);
                if let Some(pass) = &mut self.particles {
                    let candidate = pass.candidate(d, &shader, &self.lights, cache);
                    let internal = pollster::block_on(int_scope.pop());
                    let validation = pollster::block_on(val_scope.pop());
                    if let Some(e) = validation.or(internal) {
                        return Err(format!("particles pipeline error: {e}"));
                    }
                    pass.install(candidate);
                } else {
                    let candidate =
                        particles::ParticlePass::new(d, &self.gpu.queue, &shader, &self.lights, cache);
                    let internal = pollster::block_on(int_scope.pop());
                    let validation = pollster::block_on(val_scope.pop());
                    if let Some(e) = validation.or(internal) {
                        return Err(format!("particles pipeline error: {e}"));
                    }
                    self.particles = Some(candidate);
                }
            }
            _ => unreachable!("composed unit mismatch"),
        }
        Ok(())
    }
    pub fn light_bounds(&self) -> [[f32; 3]; 2] {
        self.lights.bounds
    }
    pub fn light_matrix(&self) -> [f32; 16] {
        self.lights.clip
    }
    pub fn set_lighting_ext(&mut self, ext: SceneLightingExt) {
        self.lighting_ext = ext;
    }
    pub fn lighting_ext(&self) -> &SceneLightingExt {
        &self.lighting_ext
    }
    pub fn set_post_fx(&mut self, post: PostFx) {
        self.post_fx = post;
    }
    pub fn post_fx(&self) -> PostFx {
        self.post_fx
    }
    pub fn set_vfx(&mut self, effects: Vec<VfxEffect>) {
        self.vfx_effects = effects;
    }
    pub fn vfx(&self) -> &[VfxEffect] {
        &self.vfx_effects
    }
    /// Bind the world's CPU simulation to both window and capture draws.
    pub fn set_world_particles(
        &mut self,
        particles: Option<Arc<std::sync::Mutex<agf_core::particles::sim::ParticleSystem>>>,
    ) {
        let same = match (&self.world_particles, &particles) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.scene_sdr_key = None;
            self.world_particles = particles;
        }
    }

    pub fn collect_vfx_lights(&self, seconds: f32) -> Vec<PointLight> {
        vfx::collect_lights(&self.vfx_effects, seconds)
    }
    pub fn set_outdoor(&mut self, outdoor: Option<Arc<OutdoorScene>>) {
        if outdoor.is_none() {
            self.outdoor.clear();
        }
        self.outdoor_scene = outdoor;
    }
    /// Surface weathering and projected decals (docs/08 §8.3e); default = off.
    pub fn set_surface(&mut self, surface: Surface) {
        self.surface = surface;
    }
    pub fn surface(&self) -> &Surface {
        &self.surface
    }
    pub fn outdoor(&self) -> Option<&Arc<OutdoorScene>> {
        self.outdoor_scene.as_ref()
    }
    /// Volumetric cloud layer (ADR-025); off by default. Needs an outdoor scene and Diorama mode.
    pub fn set_clouds(&mut self, layer: CloudLayer) {
        if layer != self.cloud_layer {
            self.clouds.reset();
        }
        self.cloud_layer = layer;
    }
    pub fn clouds(&self) -> CloudLayer {
        self.cloud_layer
    }
    /// Up to four spheres `[x, y, z, radius]` that shadow the cloud layer from the sun (a
    /// creature flying above the deck); the strength is `CloudLayer::occluder_shadow`.
    pub fn set_cloud_occluders(&mut self, spheres: &[[f32; 4]]) {
        self.cloud_occluders = [[0.0; 4]; 4];
        for (d, s) in self.cloud_occluders.iter_mut().zip(spheres) {
            *d = *s;
        }
    }
    /// Physically based depth of field of the shot camera (off by default). Needs the post
    /// chain (Diorama mode with `PostFx.enabled`).
    pub fn set_depth_of_field(&mut self, dof: DepthOfField) {
        self.dof = dof;
    }
    pub fn depth_of_field(&self) -> DepthOfField {
        self.dof
    }
    fn dof_active(&self, mode: Mode) -> bool {
        mode == Mode::Diorama
            && self.dof.enabled
            && self.post_fx.enabled
            && self.profile_skip & (32 | 1024) == 0
    }
    fn clouds_active(&self, mode: Mode) -> bool {
        mode == Mode::Diorama
            && self.cloud_layer.active()
            && self.outdoor_scene.is_some()
            && self.profile_skip & 512 == 0
    }
    /// Forest impostor-tier counters for the most recent frame (None without a forest layer).
    pub fn forest_stats(&self) -> Option<ForestStats> {
        self.forest.layer().map(|_| self.forest.stats)
    }
    /// Chunked-terrain counters for the most recent outdoor frame (None without a heightfield).
    pub fn terrain_chunk_stats(&self) -> Option<TerrainChunkStats> {
        self.outdoor_scene.as_ref().and(self.outdoor.chunk_stats())
    }
    /// Whether the opt-in GPU compute grass scatter pass was active on the most recent frame.
    pub fn gpu_scatter_active(&self) -> bool {
        self.outdoor_scene.is_some() && self.outdoor.gpu_scatter_active()
    }
    /// Number of visible 8 m tiles dispatched by GPU compute grass scatter on the latest frame.
    pub fn gpu_scatter_active_tiles(&self) -> u32 {
        self.outdoor.gpu_scatter_active_tiles()
    }
    /// Blocking readback of the GPU scatter indirect draw arguments (diagnostics & tests only).
    pub fn read_gpu_scatter_indirect(&self) -> Result<Option<DrawIndexedIndirectGpu>> {
        self.outdoor
            .read_gpu_scatter_indirect(&self.gpu.device, &self.gpu.queue)
    }
    /// Blocking readback of GPU scatter emitted grass instances (diagnostics & tests only).
    pub fn read_gpu_scatter_instances(&self) -> Result<Vec<GrassInstance>> {
        self.outdoor
            .read_gpu_scatter_instances(&self.gpu.device, &self.gpu.queue)
    }
    pub fn resize(&mut self, size: [u32; 2]) -> Result<()> {
        if size == self.size {
            return Ok(());
        }
        self.targets = Targets::new(
            &self.gpu.device,
            size,
            size,
            &self.display,
            self.present.as_ref(),
            self.samples,
        )?;
        self.size = size;
        self.render_size = size;
        self.temporal.reset();
        self.submitted_frame = None;
        self.target_generation += 1;
        self.gpu.check()
    }

    pub fn draw(
        &mut self,
        scene: &Scene,
        mode: Mode,
        viewport: [u32; 4],
        reference: bool,
        ui: Option<(&egui::Context, egui::FullOutput)>,
        surface: Option<&w::TextureView>,
    ) -> Result<w::SubmissionIndex> {
        let [x, y, width, height] = viewport;
        ensure!(
            width > 0
                && height > 0
                && x.checked_add(width).is_some_and(|end| end <= self.size[0])
                && y.checked_add(height).is_some_and(|end| end <= self.size[1]),
            "invalid scene viewport"
        );
        #[cfg(feature = "shader-hot")]
        {
            let _ = self.poll_shader_hot_reload();
        }
        gpu_profile::begin_frame(self.stats_enabled || agf_core::perf::is_enabled());
        if let Some(p) = self.profiler.as_mut() {
            p.reset();
        }
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        let timing_slot = self
            .timer
            .as_ref()
            .filter(|_| self.frame_id.is_multiple_of(30))
            .and_then(|timer| timer.available());
        self.prepare_world_targets(mode)?;
        let final_view = self.targets.final_view.clone();
        self.encode_scene_to(
            &mut enc,
            scene,
            mode,
            viewport,
            reference,
            timing_slot,
            &final_view,
            true,
        )?;
        if self.tactical_overlay.as_ref().is_some_and(|o| !o.meshes.is_empty() || o.outlines.iter().any(|g| !g.shapes.is_empty())) {
            self.encode_tactical(&mut enc)?;
        }
        let d = &self.gpu.device;
        let q = &self.gpu.queue;
        let mut extra = Vec::new();
        let mut free = Vec::new();
        if let Some((ctx, mut out)) = ui {
            let _perf_ui_gpu = agf_core::perf::span("ui.gpu");
            let screen = egui_wgpu::ScreenDescriptor {
                size_in_pixels: self.size,
                pixels_per_point: out.pixels_per_point,
            };
            let meshes = ctx.tessellate(out.shapes, out.pixels_per_point);
            for (id, deltas) in out.textures_delta.set.drain() {
                for delta in deltas {
                    self.ui.update_texture(d, q, id, &delta);
                }
            }
            extra = self.ui.update_buffers(d, q, &mut enc, &meshes, &screen);
            let scope = self.profiler.as_mut().and_then(|p| p.scope("ui_egui"));
            let pass = enc.begin_render_pass(&w::RenderPassDescriptor {
                label: Some("player UI"),
                timestamp_writes: self.profiler.as_ref().and_then(|p| p.writes(scope)),
                color_attachments: &[Some(color(&self.targets.final_view, w::LoadOp::Load))],
                ..Default::default()
            });
            self.ui
                .render(&mut pass.forget_lifetime(), &meshes, &screen);
            if gpu_profile::is_active() {
                for clipped in &meshes {
                    if let egui::epaint::Primitive::Mesh(m) = &clipped.primitive {
                        gpu_profile::record_draw(
                            gpu_profile::DrawKind::Ui,
                            (m.indices.len() / 3) as u64,
                            1,
                        );
                    }
                }
            }
            free.extend(out.textures_delta.free.drain());
        }
        if let Some(target) = surface {
            let scope = self.profiler.as_mut().and_then(|p| p.scope("present_blit"));
            Self::blit_profiled(
                &mut enc,
                target,
                self.present
                    .as_ref()
                    .context("surface pipeline unavailable")?,
                self.targets
                    .output
                    .as_ref()
                    .context("surface binding unavailable")?,
                self.profiler.as_ref().and_then(|p| p.writes(scope)),
            );
        }
        if let (Some(slot), Some(timer)) = (timing_slot, &self.timer) {
            timer.encode(slot, &mut enc);
        }
        if let Some(p) = &self.profiler {
            p.encode(&mut enc);
        }
        {
            let _perf_fin = agf_core::perf::span("encode.finish");
            extra.push(enc.finish());
        }
        self.submitted_frame = None;
        let submission = {
            let _perf_submit = agf_core::perf::span("submit");
            q.submit(extra)
        };
        for id in free {
            self.ui.free_texture(&id);
        }
        self.gpu.check()?;
        self.frame_id += 1;
        if let (Some(slot), Some(timer)) = (timing_slot, &mut self.timer) {
            timer.submitted(slot, self.frame_id);
        }

        self.submitted_frame = Some(FrameStamp {
            device_epoch: self.device_epoch,
            target_generation: self.target_generation,
            pipeline_generation: self.pipeline_generation,
            frame_id: self.frame_id,
        });
        self.last_frame_stats = gpu_profile::finish_frame();
        Ok(submission)
    }

    /// Tactical indicators and selection outlines for the following frames (None: off).
    pub fn set_tactical_overlay(&mut self, overlay: Option<TacticalOverlay>) {
        self.tactical_overlay = overlay;
    }

    /// Outline masks through the models' prepass pipeline, outline composites and indicator
    /// meshes, into the final target.
    fn encode_tactical(&mut self, enc: &mut w::CommandEncoder) -> Result<()> {
        let Some((view_proj, _, _)) = self.frame_view else { return Ok(()) };
        let Some(o) = self.tactical_overlay.take() else { return Ok(()) };
        let d = self.gpu.device.clone();
        if self.tactical_pass.is_none() {
            self.tactical_pass = Some(tactical::TacticalPass::new(&d, FINAL, self.gpu.pipeline_cache()));
        }
        let scene_depth = self.realism.targets.as_ref().map(|t| t.depth.clone());
        let render_size = self.render_size;
        let frame = tactical::Frame { view_proj, out_size: self.size, render_size, scene_depth: scene_depth.as_ref(), seconds: self.time_seconds };
        let target = self.targets.final_view.clone();
        let mut result = Ok(());
        for g in o.outlines.iter().filter(|g| !g.shapes.is_empty()) {
            let (normal, depth) = {
                let (n, dd) = self.tactical_pass.as_mut().unwrap().mask_targets(&d, render_size);
                (n.clone(), dd.clone())
            };
            {
                let scope = self.profiler.as_mut().and_then(|p| p.scope("tactical_mask"));
                let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
                    label: Some("tactical outline mask"),
                    timestamp_writes: self.profiler.as_ref().and_then(|p| p.writes(scope)),
                    color_attachments: &[Some(color(&normal, w::LoadOp::Clear(w::Color::TRANSPARENT)))],
                    depth_stencil_attachment: Some(w::RenderPassDepthStencilAttachment {
                        view: &depth,
                        depth_ops: Some(w::Operations { load: w::LoadOp::Clear(1.), store: w::StoreOp::Store }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
                pass.set_viewport(0., 0., render_size[0] as f32, render_size[1] as f32, 0., 1.);
                if let Some(instances) = &self.mesh {
                    pass.set_vertex_buffer(0, instances.objects.slice(..));
                    pass.set_vertex_buffer(1, instances.tints.slice(..));
                    for &i in &g.shapes {
                        let Some(shape) = instances.shapes.get(i) else { continue };
                        if let Some(model) = &shape.placement.mesh
                            && let Err(e) = self.models.draw_prepass(&mut pass, model, shape.placement.playback, i as u32..i as u32 + 1)
                        {
                            result = Err(e);
                        }
                    }
                }
            }
            self.tactical_pass
                .as_ref()
                .unwrap()
                .encode_outline(&d, enc, &target, &frame, g, self.profiler.as_mut());
        }
        if !o.meshes.is_empty() {
            self.tactical_pass
                .as_ref()
                .unwrap()
                .encode_meshes(&d, enc, &target, &frame, &o, self.profiler.as_mut());
        }
        self.tactical_overlay = Some(o);
        result
    }

    pub fn ui_renderer_mut(&mut self) -> &mut ui::UiRenderer {
        let d = &self.gpu.device;
        let q = &self.gpu.queue;
        let cache = self.gpu.pipeline_cache();
        self.rge_ui
            .get_or_insert_with(|| ui::UiRenderer::new(d, q, cache))
    }

    /// Render an optional 2D/3D world scene into the `"main"` `<Viewport>` slot,
    /// composite an `rge-ui` `DisplayList` onto `final_sdr`, and optionally present to a window surface.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_rge_ui(
        &mut self,
        scene: Option<(&Scene, Mode)>,
        display: &rge_ui::DisplayList,
        theme: &rge_ui::Theme,
        base_dir: &Path,
        text_engine: &rge_ui::TextEngine,
        clear: rge_ui::Color,
        extra_viewports: &std::collections::HashMap<String, (&w::TextureView, [u32; 2])>,
        surface: Option<&w::TextureView>,
        force_reload_assets: bool,
    ) -> Result<w::SubmissionIndex> {
        // Ensure UI renderer & theme assets are resident
        if self.rge_ui.is_none() {
            self.rge_ui = Some(ui::UiRenderer::new(
                &self.gpu.device,
                &self.gpu.queue,
                self.gpu.pipeline_cache(),
            ));
        }
        self.rge_ui.as_mut().unwrap().sync_theme_assets(
            &self.gpu,
            theme,
            base_dir,
            force_reload_assets,
        )?;

        gpu_profile::begin_frame(self.stats_enabled || agf_core::perf::is_enabled());
        if let Some(p) = self.profiler.as_mut() {
            p.reset();
        }
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        let mut has_main_scene = false;

        if let Some((world_scene, mode)) = scene {
            // Reuse existing 2D/3D scene path, blitting into an auxiliary SDR texture for <Viewport>.
            // Cache the rendered SDR texture when the scene, camera, viewport size, and animation are unchanged.
            let [w, h] = self.size;
            let mut usage = Usage::RENDER_ATTACHMENT | Usage::TEXTURE_BINDING;
            if self.smaa_preset != SmaaPreset::Off {
                usage |= Usage::COPY_SRC;
            }
            // Usage is immutable. Recreate this auxiliary texture on an Off/On transition.
            // The final frame target already has COPY_SRC for capture, regardless of SMAA.
            if self
                .scene_sdr
                .as_ref()
                .is_none_or(|(sz, view)| *sz != [w, h] || view.texture().usage() != usage)
            {
                let tex = texture(
                    &self.gpu.device,
                    [w, h],
                    FINAL,
                    usage,
                    "rge-ui viewport scene",
                );
                self.scene_sdr = Some(([w, h], tex.create_view(&Default::default())));
                self.scene_sdr_key = None;
            }
            let cam_bits = self
                .camera
                .unwrap_or_else(|| Camera::fit(world_scene.bounds, [w, h], mode))
                .matrix()
                .map(f32::to_bits);
            let animated = world_scene
                .shapes
                .iter()
                .any(|s| s.placement.playback.is_some());
            let dynamic_time = animated
                || (mode == Mode::Diorama
                    && (!self.vfx_effects.is_empty()
                        || self.lighting_ext.has_flicker()
                        || self.outdoor_scene.is_some()
                        || self.world_particles.is_some()));
            let time_bits = if dynamic_time {
                self.time_seconds.to_bits()
            } else {
                0
            };
            let env_bits = match self.environment {
                Some(e) => [
                    e.azimuth.to_bits(),
                    e.elevation.to_bits(),
                    e.illuminance.to_bits(),
                    e.ambient.to_bits(),
                    u32::from(e.shadows),
                ],
                None => [0; 5],
            };
            let visibility_ptr = world_scene
                .visibility
                .as_ref()
                .map_or(0, |v| Arc::as_ptr(v) as usize);
            let outdoor_hash = self
                .outdoor_scene
                .as_ref()
                .map_or(0, |o| o.state_hash(Arc::as_ptr(o) as usize));
            let key = SceneSdrKey {
                shapes_ptr: world_scene.shapes.as_ptr() as usize,
                visibility_ptr,
                is_diorama: mode == Mode::Diorama,
                size: [w, h],
                cam_bits,
                env_bits,
                lighting_ext_hash: self.lighting_ext.state_hash(),
                season_bits: self.season.key_bits(),
                post_fx_bits: self.post_fx.key_bits(),
                vfx_hash: vfx::state_hash(&self.vfx_effects),
                outdoor_hash,
                surface_hash: {
                    use std::hash::Hasher;
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    surface::surface_key(&self.surface, &mut h);
                    h.write_u8(self.surface_profile_skip);
                    h.finish()
                },
                time_bits,
            };
            let fsr2_active = self
                .resolve_active_upscaler(mode)
                .ok()
                .flatten()
                .is_some_and(|r| r.active == UpscaleMode::Fsr2);
            let temporal = self.temporal_active(mode) || fsr2_active || self.auto_exposure.enabled;
            if self.scene_sdr_key != Some(key) || force_reload_assets || temporal {
                self.prepare_world_targets(mode)?;
                let scene_view = self.scene_sdr.as_ref().unwrap().1.clone();
                self.encode_scene_to(
                    &mut enc,
                    world_scene,
                    mode,
                    [0, 0, w, h],
                    false,
                    None,
                    &scene_view,
                    true,
                )?;
                self.scene_sdr_key = Some(key);
            }
            has_main_scene = true;
        }

        let mut viewports: std::collections::HashMap<String, (&w::TextureView, [u32; 2])> =
            extra_viewports.clone();
        if has_main_scene
            && let Some((sz, view)) = &self.scene_sdr
            && !viewports.contains_key("main")
        {
            viewports.insert("main".into(), (view, *sz));
        }

        {
            let _perf_ui_gpu = agf_core::perf::span("ui.gpu");
            self.rge_ui.as_mut().unwrap().render_profiled(
                &self.gpu.device,
                &self.gpu.queue,
                &mut enc,
                &self.targets.final_view,
                self.size,
                Some(clear),
                display,
                text_engine,
                &viewports,
                self.profiler.as_mut(),
            );
        }

        if let Some(target) = surface {
            let scope = self.profiler.as_mut().and_then(|p| p.scope("present_blit"));
            Self::blit_profiled(
                &mut enc,
                target,
                self.present
                    .as_ref()
                    .context("surface pipeline unavailable")?,
                self.targets
                    .output
                    .as_ref()
                    .context("surface binding unavailable")?,
                self.profiler.as_ref().and_then(|p| p.writes(scope)),
            );
        }

        if let Some(p) = &self.profiler {
            p.encode(&mut enc);
        }

        self.submitted_frame = None;
        let finished = {
            let _perf_fin = agf_core::perf::span("encode.finish");
            enc.finish()
        };
        let submission = {
            let _perf_submit = agf_core::perf::span("submit");
            self.gpu.queue.submit([finished])
        };
        self.gpu.check()?;
        self.frame_id += 1;
        self.submitted_frame = Some(FrameStamp {
            device_epoch: self.device_epoch,
            target_generation: self.target_generation,
            pipeline_generation: self.pipeline_generation,
            frame_id: self.frame_id,
        });
        self.last_frame_stats = gpu_profile::finish_frame();
        Ok(submission)
    }

    /// Temporal stage settings (ADR-019). Changing them drops the history.
    pub fn set_temporal(&mut self, temporal: Temporal) {
        if temporal != self.temporal_cfg {
            self.temporal.reset();
        }
        self.temporal_cfg = temporal;
    }
    pub fn temporal(&self) -> Temporal {
        self.temporal_cfg
    }
    /// Drop the temporal history (explicit camera cut); the next frame starts fresh.
    pub fn reset_temporal_history(&mut self) {
        self.temporal.reset();
        self.clouds.reset();
    }
    /// Reset every pass's and renderer-owned cross-frame state so a reused resident [`Renderer`]
    /// starts a new request in the exact same deterministic state as a freshly created [`Renderer`].
    ///
    /// Uses an exhaustive destructure of `Self` (no `..`) so adding any new pass or field to
    /// [`Renderer`] fails to compile until it is either reset via `reset_for_new_request()` or
    /// explicitly classified as request-independent. Never called by fresh single-process
    /// `scene-gate`, so default behavior is unchanged.
    pub fn reset_resident_request_state(&mut self) {
        let Self {
            // --- Stateful passes: each owns its own `reset_for_new_request(...)` ---
            temporal,
            upscaler,
            clouds,
            post,
            gi,
            realism,
            atmosphere,
            surface_pass,
            vfx,
            models,
            outdoor,
            wind,
            forest,
            lights,
            // --- Renderer-owned cross-frame history / caches: explicitly reset ---
            frame_id,
            submitted_frame,
            exposure_time,
            last_camera,
            visibility_camera,
            visible,
            culled,
            temporal_status,
            upscale_status,
            temporal_camera,
            temporal_jitter,
            frame_view,
            motion_prev_vp,
            motion_written,
            scene_sdr_key,
            forest_meshes,
            mesh,
            tactical_overlay,
            particle_instances,
            // --- Request-independent / stateless passes & GPU infrastructure ---
            gpu,
            // DofPass: clears half/blur/out (`LoadOp::Clear`) and overwrites uniform every encode.
            dof_pass: _,
            // SmaaPass copies the input, clears its outputs and overwrites its uniform.
            smaa: _,
            // TacticalPass: stateless pipelines + per-frame cleared scratch outline mask targets.
            tactical_pass: _,
            // ParticlePass: lazy pipeline + immutable sprite; prepare() clears scratch/upload each draw.
            particles: _,
            // SunShaftsPass: coordinate-only jitter, per-frame uniform writes and cleared scratch maps.
            sun_shafts: _,
            // Render targets & motion target: cleared (`LoadOp::Clear`) before use each frame.
            targets: _,
            motion: _,
            scene_sdr: _,
            // Caller-configured per-world / per-shot descriptors (set by caller each request).
            environment: _,
            lighting_ext: _,
            post_fx: _,
            vfx_effects: _,
            world_particles: _,
            outdoor_scene: _,
            surface: _,
            cloud_layer: _,
            cloud_occluders: _,
            dof: _,
            smaa_preset: _,
            upscale_cfg: _,
            camera: _,
            clear_rgba: _,
            time_seconds: _,
            temporal_cfg: _,
            auto_exposure: _,
            soft_shadows: _,
            season,
            lighting_probe_scale: _,
            foliage_coverage_probe,
            foliage: _,
            grade: _,
            motion_vectors: _,
            profile_skip: _,
            terrain_profile_skip: _,
            surface_profile_skip: _,
            // Immutable / device-lifetime pipelines, bind groups, dimensions, UI & diagnostics.
            initial_pipeline_time: _,
            first_scene_upload_time: _,
            timer: _,
            profiler: _,
            stats_enabled: _,
            last_frame_stats,
            cloud_lighting: _,
            box_prepass: _,
            box_prepass_camera: _,
            light_groups: _,
            caster: _,
            cast_camera: _,
            samples: _,
            pipeline_generation: _,
            target_generation: _,
            device_epoch: _,
            scene_pipes: _,
            scene_multibounce: _,
            display: _,
            present: _,
            matrix: _,
            cameras: _,
            size: _,
            render_size: _,
            ui: _,
            rge_ui: _,
            #[cfg(feature = "shader-hot")]
                surface_format: _,
            #[cfg(feature = "shader-hot")]
                shader_watch: _,
        } = self;

        let q = &gpu.queue;
        temporal.reset_for_new_request();
        upscaler.reset_for_new_request();
        clouds.reset_for_new_request();
        post.reset_for_new_request(q);
        gi.reset_for_new_request();
        realism.reset_for_new_request();
        atmosphere.reset_for_new_request();
        surface_pass.reset_for_new_request(q);
        vfx.reset_for_new_request();
        models.reset_for_new_request();
        outdoor.reset_for_new_request();
        wind.reset_for_new_request();
        forest.reset_for_new_request();
        lights.reset_for_new_request(q);

        *frame_id = 0;
        *submitted_frame = None;
        *exposure_time = None;
        *last_camera = None;
        *visibility_camera = None;
        visible.clear();
        *culled = 0;
        *temporal_status = None;
        *upscale_status = None;
        *temporal_camera = None;
        *temporal_jitter = [0.0; 2];
        *frame_view = None;
        *motion_prev_vp = None;
        *motion_written = false;
        *scene_sdr_key = None;
        *season = SeasonState::default();
        forest_meshes.clear();
        *mesh = None;
        *tactical_overlay = None;
        *foliage_coverage_probe = None;
        particle_instances.clear();
        *last_frame_stats = FrameStats::default();
    }
    /// Immutable foliage settings for the pipelines and resident textures.
    pub fn foliage_options(&self) -> FoliageOptions {
        self.foliage
    }

    /// Sample count of the current render pipelines.
    pub fn sample_count(&self) -> u32 {
        self.samples
    }

    /// Backend, render scale and sizes of the most recent temporal frame (None when inactive).
    pub fn temporal_status(&self) -> Option<&TemporalStatus> {
        self.temporal_status.as_ref()
    }
    /// Current world (render) target size.
    pub fn render_size(&self) -> [u32; 2] {
        self.render_size
    }
    pub fn set_auto_exposure(&mut self, auto: AutoExposure) {
        self.auto_exposure = auto;
    }
    /// SMAA 1x quality. Off (the default) skips the pass.
    pub fn set_smaa(&mut self, preset: SmaaPreset) {
        if self.smaa_preset != preset {
            self.smaa_preset = preset;
            self.scene_sdr_key = None;
        }
    }
    pub fn smaa(&self) -> SmaaPreset {
        self.smaa_preset
    }
    /// Unified upscaler settings (`docs/08 §8.3s`). Default [`UpscaleMode::Off`] creates zero
    /// pipelines and keeps native rendering bit-for-bit identical.
    pub fn set_upscale(&mut self, cfg: UpscaleConfig) {
        if self.upscale_cfg != cfg {
            self.upscale_cfg = cfg;
            self.temporal.reset();
            self.scene_sdr_key = None;
        }
    }
    pub fn upscale(&self) -> UpscaleConfig {
        self.upscale_cfg
    }
    /// Execution-path record of the most recent upscaled frame (`None` when disabled).
    pub fn upscale_status(&self) -> Option<&UpscaleStatus> {
        self.upscale_status.as_ref()
    }
    /// Number of compute pipelines created by the upscaler pass (strictly 0 while disabled).
    pub fn upscaler_pipelines_created(&self) -> u64 {
        self.upscaler.pipelines_created()
    }
    /// Honest runtime capability probe for a single [`UpscaleMode`] on this adapter.
    pub fn probe_upscaler(&self, mode: UpscaleMode) -> UpscalerAvailability {
        let info = UpscalerAdapterInfo::from_wgpu(&self.gpu.adapter.get_info());
        upscale::probe_upscaler(mode, &info)
    }
    /// Honest runtime capability probe for all upscaler backends on this adapter.
    pub fn upscaler_capabilities(&self) -> UpscalerCapabilities {
        let info = UpscalerAdapterInfo::from_wgpu(&self.gpu.adapter.get_info());
        upscale::probe_all_upscalers(&info)
    }
    /// Detailed vendor backend hook & SDK availability probes on this adapter.
    pub fn vendor_upscaler_probes(&self) -> VendorUpscalerProbes {
        let info = UpscalerAdapterInfo::from_wgpu(&self.gpu.adapter.get_info());
        upscale::probe_vendor_hooks(&info)
    }
    pub fn auto_exposure(&self) -> AutoExposure {
        self.auto_exposure
    }
    /// Physically based contact-hardening soft shadows (PCSS) and far terrain heightfield shadows.
    pub fn set_soft_shadows(&mut self, shadows: SoftShadows) {
        self.soft_shadows = shadows;
    }
    pub fn soft_shadows(&self) -> SoftShadows {
        self.soft_shadows
    }
    /// Global four-season shading state (opt-in; default inactive produces 0 px diff).
    pub fn set_season(&mut self, season: SeasonState) {
        self.season = season;
    }
    pub fn season(&self) -> SeasonState {
        self.season
    }
    /// Per-shot exposure bias and LUT (post chain; needs `PostFx.enabled`).
    pub fn set_grade(&mut self, grade: Grade) {
        self.grade = grade;
    }
    pub fn grade(&self) -> &Grade {
        &self.grade
    }
    /// Auto-exposure `[factor, measured average luminance]` after the last frame (blocking).
    /// The physically based atmosphere's transmittance LUT (`TRANSMITTANCE_SIZE`, row-major,
    /// rgb = transmittance) as last computed; tests compare it with the CPU mirror.
    pub fn read_atmosphere_transmittance(&self) -> Result<Vec<[f32; 4]>> {
        self.atmosphere.read_transmittance(&self.gpu)
    }
    /// The sun the atmosphere derived for the last encoded frame (None while it is off).
    pub fn atmosphere_sun(&self) -> Option<AtmosphereSun> {
        self.lights.atmos.map(|f| f.sun)
    }
    pub fn read_exposure(&self) -> Result<[f32; 2]> {
        self.post.exposure.read(&self.gpu)
    }

    /// Diagnostic readback of per-tile and per-pixel overlapping decal counts for the last frame.
    pub fn read_decal_overlap(&self) -> Result<Option<surface::DecalOverlapStats>> {
        let (Some(set), Some(targets), Some(cam)) =
            (&self.surface.decals, &self.realism.targets, &self.camera)
        else {
            return Ok(None);
        };
        if (self.surface_profile_skip & 1) != 0 || set.decals.is_empty() {
            return Ok(None);
        }
        let inv_vp = glam::Mat4::from_cols_array(&cam.matrix()).inverse();
        Ok(Some(self.surface_pass.read_overlap_stats(
            &self.gpu,
            &self.lights.surface,
            set,
            targets.depth.texture(),
            self.render_size,
            inv_vp,
        )?))
    }

    fn temporal_active(&self, mode: Mode) -> bool {
        self.temporal_cfg.enabled && mode == Mode::Diorama
    }

    fn resolve_active_upscaler(&self, mode: Mode) -> Result<Option<ResolvedUpscaler>> {
        if mode != Mode::Diorama || !self.upscale_cfg.mode.is_enabled() {
            return Ok(None);
        }
        let info = UpscalerAdapterInfo::from_wgpu(&self.gpu.adapter.get_info());
        Ok(Some(upscale::resolve_upscaler(&self.upscale_cfg, &info)?))
    }

    /// Size the world targets for this frame (render scale while a temporal or spatial upscaler is on).
    fn prepare_world_targets(&mut self, mode: Mode) -> Result<()> {
        let resolved_upscaler = self.resolve_active_upscaler(mode)?;
        let render = if self.temporal_active(mode) {
            temporal::render_size(self.size, self.temporal_cfg.scale())
        } else if resolved_upscaler
            .is_some_and(|r| matches!(r.active, UpscaleMode::Fsr1 | UpscaleMode::Fsr2))
        {
            temporal::render_size(self.size, self.upscale_cfg.effective_scale())
        } else {
            self.size
        };
        if render != self.render_size {
            self.targets = Targets::new(
                &self.gpu.device,
                self.size,
                render,
                &self.display,
                self.present.as_ref(),
                self.samples,
            )?;
            self.render_size = render;
            self.submitted_frame = None;
            self.target_generation += 1;
            self.temporal.reset();
        }
        Ok(())
    }

    /// World pass, optional temporal resolve/upscale, optional spatial upscaler, then post (or
    /// the display transfer) into `target` at output resolution.
    #[allow(clippy::too_many_arguments)]
    fn encode_scene_to(
        &mut self,
        enc: &mut w::CommandEncoder,
        scene: &Scene,
        mode: Mode,
        viewport: [u32; 4],
        reference: bool,
        timing_slot: Option<usize>,
        target: &w::TextureView,
        profile: bool,
    ) -> Result<()> {
        let temporal_on = self.temporal_active(mode);
        let resolved_upscaler = self.resolve_active_upscaler(mode)?;
        let fsr1_active = resolved_upscaler.is_some_and(|r| r.active == UpscaleMode::Fsr1);
        let fsr2_active =
            !temporal_on && resolved_upscaler.is_some_and(|r| r.active == UpscaleMode::Fsr2);
        let temporal_stage_cfg = if temporal_on {
            Some(self.temporal_cfg)
        } else if fsr2_active {
            Some(self.upscale_cfg.temporal_params())
        } else {
            None
        };
        let temporal_stage_on = temporal_stage_cfg.is_some();
        let world_viewport = if temporal_stage_on || fsr1_active {
            scale_viewport(viewport, self.size, self.render_size)
        } else {
            viewport
        };
        self.encode_world_into_linear(
            enc,
            scene,
            mode,
            world_viewport,
            reference,
            timing_slot,
            temporal_stage_cfg,
        )?;
        let index = usize::from(mode == Mode::Diorama);
        let d = &self.gpu.device;
        let q = &self.gpu.queue;
        let mut source = 0;
        if let Some(t_cfg) = temporal_stage_cfg {
            let _perf_temporal = agf_core::perf::span("encode.temporal");
            self.temporal
                .ensure(d, self.render_size, self.size, &self.display);
            let depth = self
                .realism
                .targets
                .as_ref()
                .context("temporal: prepass depth missing")?
                .depth
                .clone();
            let cam = self
                .temporal_camera
                .context("temporal: frame camera missing")?;
            let scale = t_cfg.scale();
            self.temporal.encode(
                d,
                q,
                enc,
                &t_cfg,
                &self.targets.linear,
                &depth,
                self.motion.as_ref().filter(|_| self.motion_written).map(|m| &m.view),
                cam,
                self.temporal_jitter,
                self.profiler.as_mut().filter(|_| profile),
            );
            source = self.temporal.generation * 2 + 1;
            if temporal_on {
                let (backend, fallback_reason) = temporal::TemporalPass::select(&self.temporal_cfg);
                self.temporal_status = Some(TemporalStatus {
                    requested: self.temporal_cfg.backend,
                    backend,
                    fallback_reason,
                    render_scale: scale,
                    render_size: self.render_size,
                    output_size: self.size,
                    msaa_samples: self.samples,
                    hashed_alpha: self.temporal_cfg.hashed_alpha && self.samples == 1,
                    mip_bias: temporal::mip_bias(self.render_size[0] as f32 / self.size[0] as f32),
                    jitter_phases: temporal::jitter_phases(scale),
                    history_frames: self.temporal.history_frames(),
                });
            } else {
                self.temporal_status = None;
            }
        } else {
            self.temporal_status = None;
        }
        let mut linear = if temporal_stage_on {
            self.temporal.resolved().context("temporal: resolved target missing")?
        } else {
            &self.targets.linear
        };
        if let Some(resolved) = resolved_upscaler {
            if resolved.active == UpscaleMode::Fsr1 {
                let _perf_fsr1 = agf_core::perf::span("encode.temporal");
                let input_size = if temporal_stage_on {
                    self.size
                } else {
                    self.render_size
                };
                let input_view = linear.clone();
                self.upscaler.encode_fsr1(
                    d,
                    q,
                    enc,
                    &self.upscale_cfg,
                    &input_view,
                    input_size,
                    self.size,
                    &self.display,
                    self.profiler.as_mut().filter(|_| profile),
                );
                source = (2u64 << 40) + self.upscaler.generation;
                linear = self
                    .upscaler
                    .resolved()
                    .context("fsr1: resolved target missing")?;
                self.upscale_status = Some(UpscaleStatus {
                    requested: resolved.requested,
                    active: resolved.active,
                    quality: self.upscale_cfg.quality,
                    fallback_reason: resolved.fallback_reason,
                    render_scale: self.upscale_cfg.effective_scale(),
                    render_size: input_size,
                    output_size: self.size,
                    sharpness: self.upscale_cfg.clamped_sharpness(),
                    mip_bias: temporal::mip_bias(input_size[0] as f32 / self.size[0] as f32),
                    pipelines_created: self.upscaler.pipelines_created(),
                    history_frames: 0,
                    jitter_phases: 0,
                });
            } else if resolved.active == UpscaleMode::Fsr2 {
                let scale = self.upscale_cfg.effective_scale();
                self.upscale_status = Some(UpscaleStatus {
                    requested: resolved.requested,
                    active: UpscaleMode::Fsr2,
                    quality: self.upscale_cfg.quality,
                    fallback_reason: resolved.fallback_reason,
                    render_scale: scale,
                    render_size: self.render_size,
                    output_size: self.size,
                    sharpness: self.upscale_cfg.clamped_sharpness(),
                    mip_bias: temporal::mip_bias(self.render_size[0] as f32 / self.size[0] as f32),
                    pipelines_created: self.upscaler.pipelines_created(),
                    history_frames: self.temporal.history_frames(),
                    jitter_phases: temporal::jitter_phases(scale),
                });
            } else {
                self.upscale_status = Some(UpscaleStatus {
                    requested: resolved.requested,
                    active: resolved.active,
                    quality: self.upscale_cfg.quality,
                    fallback_reason: resolved.fallback_reason,
                    render_scale: 1.0,
                    render_size: self.size,
                    output_size: self.size,
                    sharpness: self.upscale_cfg.clamped_sharpness(),
                    mip_bias: 0.0,
                    pipelines_created: self.upscaler.pipelines_created(),
                    history_frames: 0,
                    jitter_phases: 0,
                });
            }
        } else {
            self.upscale_status = None;
        }
        let _perf_post = agf_core::perf::span("encode.post");
        if self.dof_active(mode)
            && let (Some(t), Some((view_proj, eye, forward))) = (&self.realism.targets, self.frame_view)
        {
            let size = self.size;
            // The output view (and its generation) is stable until sizes or inputs change; the
            // generation after `encode` is predicted by `ensure` below via `next_generation`.
            source = (1 << 40) + self.dof_pass.next_generation(size, linear, &t.depth);
            linear = self.dof_pass.encode(
                d,
                q,
                enc,
                &self.dof,
                linear,
                &t.depth,
                size,
                world_viewport,
                view_proj,
                eye,
                forward,
                self.profiler.as_mut().filter(|_| profile),
            );
        }
        if mode == Mode::Diorama && self.post_fx.enabled && self.profile_skip & 32 == 0 {
            let dt = match self.exposure_time {
                Some(t0) if self.time_seconds > t0 && self.time_seconds - t0 < 1.0 => {
                    self.time_seconds - t0
                }
                _ => 1.0 / 60.0,
            };
            self.exposure_time = Some(self.time_seconds);
            self.post.set_lut(d, q, self.grade.lut.as_ref());
            let grade = post::PostGrade {
                auto: self
                    .auto_exposure
                    .enabled
                    .then_some((&self.auto_exposure, dt)),
                bias_ev: self.grade.exposure_bias_ev,
                lut_strength: if self.grade.lut.is_some() {
                    self.grade.lut_strength
                } else {
                    0.0
                },
                probe_scale: self.lighting_probe_scale,
            };
            self.post.render(
                d,
                q,
                enc,
                linear,
                target,
                self.size,
                self.target_generation,
                source,
                self.post_fx,
                grade,
                self.profiler.as_mut().filter(|_| profile),
            );
        } else {
            let src = if fsr1_active {
                self.upscaler
                    .display_source(index)
                    .context("fsr1: display binding missing")?
            } else if temporal_stage_on {
                self.temporal
                    .display_source(index)
                    .context("temporal: display binding missing")?
            } else {
                &self.targets.source[index]
            };
            let scope = self
                .profiler
                .as_mut()
                .filter(|_| profile)
                .and_then(|p| p.scope("display_blit"));
            Self::blit_profiled(
                enc,
                target,
                &self.display[index],
                src,
                self.profiler.as_ref().and_then(|p| p.writes(scope)),
            );
        }
        // After the SDR transfer and before UI. Both the final frame and the UI viewport
        // supply their own copyable SDR target.
        if self.smaa_preset != SmaaPreset::Off {
            self.smaa.encode(
                d,
                q,
                enc,
                target,
                self.size,
                self.smaa_preset,
                self.profiler.as_mut().filter(|_| profile),
            )?;
        }
        Ok(())
    }

    /// The single world encoder shared by `draw` (player window, captures) and `draw_rge_ui`.
    /// Writes the resolved HDR scene into `targets.linear`.
    #[allow(clippy::too_many_arguments)]
    fn encode_world_into_linear(
        &mut self,
        enc: &mut w::CommandEncoder,
        scene: &Scene,
        mode: Mode,
        viewport: [u32; 4],
        reference: bool,
        timing_slot: Option<usize>,
        temporal_cfg: Option<Temporal>,
    ) -> Result<()> {
        let temporal_on = temporal_cfg.is_some();
        let device = self.gpu.device.clone();
        let d = &device;
        let queue = self.gpu.queue.clone();
        let q = &queue;
        let forest_layer = self
            .outdoor_scene
            .as_ref()
            .filter(|_| mode == Mode::Diorama)
            .and_then(|o| o.forest.as_ref());
        self.forest.sync(forest_layer);
        let forest_meshes: Vec<usize> = forest_layer
            .map(|f| f.meshes.iter().map(|m| Arc::as_ptr(m) as usize).collect())
            .unwrap_or_default();
        let shapes_changed = self
            .mesh
            .as_ref()
            .is_none_or(|old| !Arc::ptr_eq(&old.shapes, &scene.shapes));
        let first_upload = (shapes_changed && self.first_scene_upload_time.is_none() && !scene.shapes.is_empty())
            .then(std::time::Instant::now);
        if shapes_changed || forest_meshes != self.forest_meshes {
            let _perf_upload = agf_core::perf::span("encode.scene_upload");
            // Forest impostor meshes stay resident alongside the scene's own meshes.
            match forest_layer {
                Some(f) if !f.meshes.is_empty() => {
                    let mut all = scene.shapes.to_vec();
                    all.extend(f.meshes.iter().map(|m| Shape {
                        placement: agf_core::Placement {
                            mesh: Some(Arc::clone(m)),
                            ..Default::default()
                        },
                        min: m.bounds[0],
                        max: m.bounds[1],
                        color: [1.0; 4],
                        object: None,
                        cell: None,
                    }));
                    self.models
                        .prepare(d, q, &self.matrix, &self.lights.matrices, &all)?;
                }
                _ => self
                    .models
                    .prepare(d, q, &self.matrix, &self.lights.matrices, &scene.shapes)?,
            }
            self.forest_meshes = forest_meshes;
        }
        if shapes_changed {
            let _perf_upload = agf_core::perf::span("encode.scene_upload");
            self.visibility_camera = None;
            self.mesh = (!scene.shapes.is_empty()).then(|| {
                let objects: Vec<_> = scene
                    .shapes
                    .iter()
                    .map(abi::ObjectGpu::from_shape)
                    .collect();
                let tints: Vec<_> = scene.shapes.iter().map(|s| s.color).collect();
                let upload = |label, data: &[u8]| {
                    gpu_profile::record_buffer_create(data.len() as u64);
                    d.create_buffer_init(&w::util::BufferInitDescriptor {
                        label: Some(label),
                        contents: data,
                        usage: w::BufferUsages::VERTEX | w::BufferUsages::STORAGE,
                    })
                };
                let objects_buffer = upload("scene objects", bytemuck::cast_slice(&objects));
                // Motion vectors read last frame's transforms by instance index; valid only
                // while the shape list keeps its length (actors moving every frame).
                let prev = self
                    .mesh
                    .as_ref()
                    .filter(|old| old.shapes.len() == scene.shapes.len())
                    .map_or(&objects_buffer, |old| &old.objects);
                let motion_objects = self.models.motion_objects(d, prev);
                Instances {
                    shapes: scene.shapes.clone(),
                    objects: objects_buffer.clone(),
                    tints: upload("object tints", bytemuck::cast_slice(&tints)),
                    motion_objects,
                }
            });
            if let Some(start) = first_upload {
                self.first_scene_upload_time = Some(start.elapsed());
            }
        }
        self.lights.set_visibility(q, scene.visibility.as_ref())?;
        let forest_fade = self
            .forest
            .layer()
            .map_or([0.0; 2], |f| f.fade_m);
        let ambient_wind = self.outdoor_scene.as_ref().and_then(|o| o.wind);
        self.wind.update(q, ambient_wind, self.time_seconds);
        self.models.set_impostor_wind(
            d,
            self.forest.layer().is_some() && ambient_wind.is_some_and(|field| !field.is_calm()),
        );
        {
            let _perf_anim = agf_core::perf::span("encode.models_animate");
            self.models
                .animate(q, self.time_seconds, forest_fade, self.foliage_coverage_probe);
        }
        let [x, y, width, height] = viewport;
        let camera = self
            .camera
            .unwrap_or_else(|| Camera::fit(scene.bounds, [width, height], mode));
        let matrix = camera.matrix();
        let unjittered = glam::Mat4::from_cols_array(&matrix);
        // Temporal stage: Halton sub-pixel jitter on the projection only (culling, sorting and
        // cascades use the unjittered matrix).
        let gpu_matrix = if let Some(t_cfg) = temporal_cfg {
            let jit = self.temporal.current_jitter(t_cfg.scale());
            let jittered = temporal::jittered(unjittered, jit, [width, height]);
            let inv = unjittered.inverse();
            let near = inv.project_point3(glam::Vec3::ZERO);
            let far = inv.project_point3(glam::Vec3::Z);
            let perspective = camera.eye[3] > 0.5;
            self.temporal_jitter = jit;
            self.temporal_camera = Some(temporal::FrameCamera {
                unjittered,
                jittered,
                eye: if perspective {
                    glam::Vec3::new(camera.eye[0], camera.eye[1], camera.eye[2])
                } else {
                    near
                },
                forward: (far - near).normalize_or(glam::Vec3::NEG_Z),
                perspective,
            });
            jittered
        } else {
            self.temporal_camera = None;
            unjittered
        };
        {
            let inv = unjittered.inverse();
            let near = inv.project_point3(glam::Vec3::ZERO);
            let far = inv.project_point3(glam::Vec3::Z);
            self.frame_view = Some((
                unjittered,
                glam::Vec3::new(camera.eye[0], camera.eye[1], camera.eye[2]),
                (far - near).normalize_or(glam::Vec3::NEG_Z),
            ));
        }
        let clouds_on = self.clouds_active(mode);
        let cloud_frame = clouds_on.then(|| {
            let inv = unjittered.inverse();
            let near = inv.project_point3(glam::Vec3::ZERO);
            let far = inv.project_point3(glam::Vec3::Z);
            let env = self.environment.unwrap_or_default();
            clouds::CloudFrame {
                view_proj: unjittered,
                eye: glam::Vec3::new(camera.eye[0], camera.eye[1], camera.eye[2]),
                forward: (far - near).normalize_or(glam::Vec3::NEG_Z),
                seconds: self.time_seconds,
                sun: env.sun_dir().to_array(),
                ground: self.lighting_ext.atmosphere.ground_color,
                render: [width, height],
                origin: [x, y],
                occluders: self.cloud_occluders,
            }
        });
        let camera_uniform = abi::CameraGpu::new(gpu_matrix, camera.eye, width, height);
        if self.last_camera != Some(camera_uniform) {
            let bytes = bytemuck::bytes_of(&camera_uniform);
            q.write_buffer(&self.matrix, 0, bytes);
            gpu_profile::record_buffer_upload(bytes.len() as u64);
            self.last_camera = Some(camera_uniform);
        }
        {
            let _perf_cull = agf_core::perf::span("cull");
            if !reference && self.visibility_camera != Some(matrix) {
                let clip = glam::Mat4::from_cols_array(&matrix);
                self.visible.clear();
                self.visible
                    .extend(scene.shapes.iter().map(|s| in_frustum(s, clip)));
                self.visibility_camera = Some(matrix);
            }
            self.culled = if reference {
                0
            } else {
                self.visible.iter().filter(|&&v| !v).count()
            };
            gpu_profile::record_culled(self.culled as u32);
        }
        let index = usize::from(mode == Mode::Diorama);
        let env = self.environment.filter(|_| mode == Mode::Diorama);
        let shafts = self.lighting_ext.atmosphere.scattering.sun_shafts;
        let shafts_on = shafts.active()
            && camera.eye[3] > 0.5
            && env.is_some_and(|e| e.shadows && e.illuminance > 0.0)
            && self.profile_skip & 1 == 0;
        let valley = self.lighting_ext.atmosphere.valley_fog;
        let valley_on = valley.active() && camera.eye[3] > 0.5 && env.is_some();
        // Water SSR/refraction (docs/08 §8.3b item 5) need the prepass depth and a scene colour
        // copy; ablating water (16) or the prepass (64) turns them off with it.
        let water_screen = mode == Mode::Diorama
            && self.profile_skip & (16 | 64) == 0
            && self
                .outdoor_scene
                .as_ref()
                .is_some_and(|o| o.wants_water_screen());
        // Physically based atmosphere (docs/08 §8.3o): LUTs before anything samples them (sky
        // IBL bake, world pass, clouds); the derived sun feeds the lights and the sky.
        let scattering = self.lighting_ext.atmosphere.scattering;
        let atmos_frame = env
            .filter(|_| scattering.enabled && camera.eye[3] > 0.5)
            .map(|e| atmosphere::AtmosphereFrame::new(scattering, &e, &camera));
        if let Some(f) = &atmos_frame {
            let _perf_atmos = agf_core::perf::span("encode.atmosphere");
            self.atmosphere.encode(q, enc, f, self.profiler.as_mut());
        }
        self.lights.atmos = atmos_frame;
        self.outdoor.atmos = atmos_frame;
        if mode == Mode::Diorama {
            self.outdoor.set_terrain_skip(self.terrain_profile_skip);
            self.outdoor.hide_sky_clouds = clouds_on && self.cloud_layer.replace_sky_clouds;
            self.outdoor.ibl_cloud_coverage = if clouds_on { self.cloud_layer.coverage.clamp(0.0, 1.0) } else { 0.0 };
            if let Some(outdoor_scene) = &self.outdoor_scene {
                apply_hdri_sky_cloud_settings(
                    outdoor_scene.sky_hdri.as_ref().map(|_| outdoor_scene.sky.cloud_coverage),
                    clouds_on,
                    &mut self.outdoor.hide_sky_clouds,
                    &mut self.outdoor.ibl_cloud_coverage,
                );
                let _perf_out = agf_core::perf::span("encode.outdoor_prepare");
                self.outdoor.prepare(
                    d,
                    q,
                    outdoor_scene,
                    &camera,
                    self.time_seconds,
                    water_screen,
                );
            }
            self.forest.skip = self.terrain_profile_skip & TERRAIN_SKIP_FOREST_IMPOSTORS != 0;
            if self.forest.layer().is_some() {
                let clip = glam::Mat4::from_cols_array(&matrix);
                let eye = if camera.eye[3] > 0.5 {
                    glam::Vec3::new(camera.eye[0], camera.eye[1], camera.eye[2])
                } else {
                    clip.inverse().project_point3(glam::Vec3::ZERO)
                };
                self.forest.prepare_main(d, q, clip, eye);
            }
            let outdoor_bounds = self
                .outdoor_scene
                .as_ref()
                .and_then(|_| self.outdoor.terrain_bounds());
            let vfx_lights = vfx::collect_lights(&self.vfx_effects, self.time_seconds);
            // Cloud shadow map (before the world pass samples it through the lighting group).
            let mut cloud_shadow = [[0.0; 4]; 2];
            if let Some(f) = &cloud_frame {
                let _perf_cshadow = agf_core::perf::span("encode.atmosphere");
                let layer = self.cloud_layer;
                let (words, new_view) = self
                    .clouds
                    .prepare_shadow(d, q, enc, &layer, f, self.profiler.as_mut());
                cloud_shadow = words;
                if let Some(v) = new_view {
                    self.lights.cloud_shadow_view = v;
                    self.rebind_lighting();
                }
            }
            self.lights.cloud_shadow = cloud_shadow;
            let shadow_frame = if temporal_on {
                (self.temporal.frame % 64) as f32
            } else {
                0.0
            };
            {
                let _perf_lights = agf_core::perf::span("encode.lights");
                self.lights.update(
                    q,
                    scene,
                    env,
                    Some((&self.lighting_ext, &vfx_lights)),
                    outdoor_bounds,
                    camera,
                    self.time_seconds,
                    self.soft_shadows,
                    shadow_frame,
                    self.season,
                );
                if self.outdoor_scene.is_some() {
                    self.outdoor.prepare_shadows(
                        d,
                        q,
                        &self.lights.cascade_clips,
                        self.lights.active_cascades,
                    );
                    self.forest.prepare_shadows(
                        d,
                        q,
                        &self.lights.cascade_clips,
                        self.lights.active_cascades,
                    );
                }
            }
            self.vfx
                .prepare(d, q, &self.vfx_effects, self.time_seconds, &camera);
        } else {
            self.lights.cloud_shadow = [[0.0; 4]; 2];
            self.lights.update(
                q,
                scene,
                None,
                None,
                None,
                camera,
                self.time_seconds,
                SoftShadows::default(),
                0.0,
                SeasonState::default(),
            );
        }
        if env.is_some_and(|e| e.shadows) && self.profile_skip & 1 == 0 {
            let _perf_shadow = agf_core::perf::span("encode.shadow");
            self.encode_shadow_cascades(enc, reference)?;
        }
        self.particle_instances.clear();
        if mode == Mode::Diorama && let Some(system) = &self.world_particles {
            system.lock().unwrap().sample(f64::from(self.time_seconds), &mut self.particle_instances);
        }
        let particles_on = !self.particle_instances.is_empty();
        let needs_depth = clouds_on || self.dof_active(mode) || particles_on;
        let multibounce = {
            let _perf_realism = agf_core::perf::span("encode.realism");
            self.encode_realism(
                enc, scene, mode, viewport, reference, &camera, water_screen, temporal_cfg, needs_depth,
            )?
        };
        let (shape_pipe, shape_camera, shape_lights) = if multibounce {
            self.scene_multibounce
                .select(&self.gpu.device, &self.matrix, &self.lights)
        } else {
            (&self.scene_pipes[index], &self.cameras[index], &self.light_groups[index])
        };
        if mode == Mode::Diorama
            && self.outdoor_scene.is_some()
            && self.outdoor.gpu_scatter_active()
            && self.profile_skip & 8 == 0
        {
            let scope = self.profiler.as_mut().and_then(|p| p.scope("gpu_scatter"));
            let ts = self.profiler.as_ref().and_then(|p| p.compute_writes(scope));
            self.outdoor.encode_gpu_scatter(enc, ts);
        }
        // Ablation bits (offline profiling only): a set bit skips that component so its marginal
        // GPU cost can be measured as `full - ablated` (pass timestamps overlap on TBDR GPUs).
        const SKY_TERRAIN: u16 = 2;
        const OPAQUE: u16 = 4;
        const TRANSLUCENT: u16 = 4;
        const GRASS: u16 = 8;
        const WATER_VFX: u16 = 16;
        let seg_mask = !self.profile_skip;
        // With water screen effects the world pass splits after opaque + terrain + grass + sky:
        // that colour is resolved (MSAA) or copied into the scene copy, then the second segment
        // loads colour/depth and draws translucent parts, water and VFX. Otherwise one segment.
        #[derive(Clone, Copy, PartialEq)]
        enum Phase {
            All,
            Opaque,
            Water,
        }
        let segments: &[(u16, &str, Phase)] = if water_screen {
            &[(seg_mask, "world", Phase::Opaque), (seg_mask, "water", Phase::Water)]
        } else {
            &[(seg_mask, "world", Phase::All)]
        };
        for (seg_index, &(seg, label, phase)) in segments.iter().enumerate() {
            let _perf_world = agf_core::perf::span("encode.world");
            let first_seg = seg_index == 0;
            let last_seg = seg_index + 1 == segments.len();
            let opaque_phase = phase != Phase::Water;
            let water_phase = phase != Phase::Opaque;
            if phase == Phase::Water {
                let copy = self.realism.scene_copy.as_ref().context("scene copy missing")?;
                if self.targets.msaa.is_none() {
                    enc.copy_texture_to_texture(
                        self.targets.linear.texture().as_image_copy(),
                        copy.texture.as_image_copy(),
                        w::Extent3d {
                            width: self.render_size[0],
                            height: self.render_size[1],
                            depth_or_array_layers: 1,
                        },
                    );
                }
                copy.encode_mips(enc);
            }
            let resolve_target = match (&self.targets.msaa, phase) {
                (None, _) => None,
                (Some(_), Phase::Opaque) => self.realism.scene_copy.as_ref().map(|c| c.mip0()),
                (Some(_), _) => Some(&self.targets.linear),
            };
            let scope = self.profiler.as_mut().and_then(|p| p.scope(label));
            let world_timer = timing_slot.and(self.timer.as_ref()).map(|timer| {
                w::RenderPassTimestampWrites {
                    query_set: &timer.queries,
                    beginning_of_pass_write_index: first_seg.then_some(0),
                    end_of_pass_write_index: last_seg.then_some(1),
                }
            });
            let timestamp_writes = self
                .profiler
                .as_ref()
                .and_then(|p| p.writes(scope))
                .or(world_timer.filter(|t| {
                    t.beginning_of_pass_write_index.is_some() || t.end_of_pass_write_index.is_some()
                }));
            let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
                label: Some(label),
                timestamp_writes,
                color_attachments: &[Some(w::RenderPassColorAttachment {
                    view: self.targets.msaa.as_ref().unwrap_or(&self.targets.linear),
                    resolve_target,
                    depth_slice: None,
                    ops: w::Operations {
                        load: if first_seg {
                            w::LoadOp::Clear(w::Color {
                                r: self.clear_rgba[0],
                                g: self.clear_rgba[1],
                                b: self.clear_rgba[2],
                                a: self.clear_rgba[3],
                            })
                        } else {
                            w::LoadOp::Load
                        },
                        store: if self.samples == 1 || !last_seg {
                            w::StoreOp::Store
                        } else {
                            w::StoreOp::Discard
                        },
                    },
                })],
                depth_stencil_attachment: (index == 1).then_some(
                    w::RenderPassDepthStencilAttachment {
                        view: &self.targets.depth,
                        depth_ops: Some(w::Operations {
                            load: if first_seg {
                                w::LoadOp::Clear(1.)
                            } else {
                                w::LoadOp::Load
                            },
                            store: if last_seg && !(shafts_on || valley_on) {
                                w::StoreOp::Discard
                            } else {
                                w::StoreOp::Store
                            },
                        }),
                        stencil_ops: None,
                    },
                ),
                ..Default::default()
            });
            let foliage_lighting =
                mode == Mode::Diorama && self.lighting_ext.atmosphere.foliage_lighting.enabled;
            pass.set_viewport(x as f32, y as f32, width as f32, height as f32, 0., 1.);
            if opaque_phase
                && seg & SKY_TERRAIN != 0
                && mode == Mode::Diorama
                && self.outdoor_scene.is_some()
            {
                // Sky is drawn after opaque geometry (depth-tested at the far plane) so its
                // procedural mountains/clouds shade only pixels that stay visible.
                self.outdoor.draw_terrain(&mut pass, multibounce, foliage_lighting);
            }
            if let Some(instances) = self
                .mesh
                .as_ref()
                .filter(|_| opaque_phase && seg & OPAQUE != 0)
            {
                let visible = &self.visible;
                pass.set_pipeline(shape_pipe);
                pass.set_bind_group(0, shape_camera, &[]);
                pass.set_bind_group(1, shape_lights, &[]);
                let shapes = &instances.shapes;
                pass.set_vertex_buffer(0, instances.objects.slice(..));
                pass.set_vertex_buffer(1, instances.tints.slice(..));
                let vertices = if index == 0 { 6 } else { 36 };
                let mut first = 0;
                while first < shapes.len() {
                    if !reference && !visible[first] {
                        first += 1;
                        continue;
                    }
                    let mesh = shapes[first].placement.mesh.as_ref();
                    let mut end = first + 1;
                    if !reference {
                        while end < shapes.len()
                            && visible[end]
                            && match (mesh, shapes[end].placement.mesh.as_ref()) {
                                (None, None) => true,
                                (Some(a), Some(b)) => {
                                    Arc::ptr_eq(a, b)
                                        && shapes[first].placement.playback
                                            == shapes[end].placement.playback
                                }
                                _ => false,
                            }
                        {
                            end += 1;
                        }
                    }
                    if let Some(model) = mesh {
                        self.models.draw(
                            &mut pass,
                            model,
                            shapes[first].placement.playback,
                            first as u32..end as u32,
                            mode,
                            false,
                            multibounce,
                            foliage_lighting,
                        )?;
                    } else {
                        pass.set_pipeline(shape_pipe);
                        pass.set_bind_group(0, shape_camera, &[]);
                        pass.set_bind_group(1, shape_lights, &[]);
                        let n = (end - first) as u32;
                        pass.draw(0..vertices, first as u32..end as u32);
                        gpu_profile::record_world_instances(0, n);
                        gpu_profile::record_draw(
                            gpu_profile::DrawKind::World,
                            u64::from(vertices / 3),
                            n,
                        );
                    }
                    first = end;
                }
            }
            if opaque_phase && seg & OPAQUE != 0 && mode == Mode::Diorama {
                self.forest.draw(&mut pass, &self.models, multibounce, foliage_lighting)?;
            }
            if opaque_phase && mode == Mode::Diorama && self.outdoor_scene.is_some() {
                if seg & GRASS != 0 {
                    self.outdoor.draw_grass(&mut pass, multibounce);
                }
                if seg & SKY_TERRAIN != 0 {
                    self.outdoor.draw_sky(&mut pass);
                }
            }
            if let Some(instances) = self
                .mesh
                .as_ref()
                .filter(|_| water_phase && seg & TRANSLUCENT != 0 && mode == Mode::Diorama)
            {
                let visible = &self.visible;
                let shapes = &instances.shapes;
                pass.set_vertex_buffer(0, instances.objects.slice(..));
                pass.set_vertex_buffer(1, instances.tints.slice(..));
                let mut translucent: Vec<_> = {
                    let _perf_sort = agf_core::perf::span("sort");
                    let mut v: Vec<_> = shapes
                        .iter()
                        .enumerate()
                        .filter_map(|(i, s)| {
                            if !reference && !visible[i] {
                                return None;
                            }
                            let mesh = s.placement.mesh.as_ref()?;
                            mesh.parts
                                .iter()
                                .any(|p| p.material.blend)
                                .then_some((i, s, mesh))
                        })
                        .collect();
                    let depth = |s: &Shape| {
                        let c = s.placement.model.transform_point3(
                            (glam::Vec3::from(s.min) + glam::Vec3::from(s.max)) * 0.5,
                        );
                        glam::Mat4::from_cols_array(&matrix).project_point3(c).z
                    };
                    v.sort_by(|a, b| depth(b.1).total_cmp(&depth(a.1)));
                    v
                };
                for (i, _, m) in translucent.drain(..) {
                    self.models.draw(
                        &mut pass,
                        m,
                        shapes[i].placement.playback,
                        i as u32..i as u32 + 1,
                        mode,
                        true,
                        multibounce,
                        foliage_lighting,
                    )?;
                }
            }
            if water_phase && mode == Mode::Diorama && seg & WATER_VFX != 0 {
                if self.outdoor_scene.is_some() {
                    self.outdoor.draw_water(&mut pass, multibounce);
                }
                self.vfx.draw(&mut pass);
            }
        }
        if let Some(f) = &cloud_frame {
            let _perf_clouds = agf_core::perf::span("encode.clouds");
            let depth = self
                .realism
                .targets
                .as_ref()
                .context("clouds: prepass depth missing")?
                .depth
                .clone();
            let layer = self.cloud_layer;
            self.clouds.encode(
                d,
                q,
                enc,
                &layer,
                f,
                &depth,
                &self.targets.linear,
                &self.cloud_lighting,
                self.profiler.as_mut(),
            );
        }
        if shafts_on || valley_on {
            let _perf_volfog = agf_core::perf::span("encode.volfog");
            let eye = glam::Vec3::new(camera.eye[0], camera.eye[1], camera.eye[2]);
            self.sun_shafts.get_or_insert_with(|| {
                sun_shafts::SunShaftsPass::new(
                    d,
                    &self.lights.layout,
                    self.samples > 1,
                    self.gpu.pipeline_cache(),
                )
            }).encode(
                d, q, enc, shafts_on.then_some(shafts), valley, viewport, gpu_matrix, eye, &self.targets.depth, &self.targets.linear,
                &self.cloud_lighting, self.profiler.as_mut(),
            );
        }
        if particles_on {
            let _perf_particles = agf_core::perf::span("encode.particles");
            let eye = if camera.eye[3] > 0.5 {
                glam::Vec3::from_slice(&camera.eye[..3])
            } else {
                unjittered.inverse().project_point3(glam::Vec3::ZERO)
            };
            self.encode_particles(enc, viewport, unjittered, gpu_matrix, eye)?;
        }
        Ok(())
    }

    fn encode_particles(
        &mut self, enc: &mut w::CommandEncoder, viewport: [u32; 4],
        unjittered: glam::Mat4, raster: glam::Mat4, eye: glam::Vec3,
    ) -> Result<()> {
        let d = &self.gpu.device;
        let q = &self.gpu.queue;
        let depth = &self.realism.targets.as_ref().context("particles: prepass depth missing")?.depth;
        if self.particles.is_none() {
            let source = shader_hot::cold_source(shader_hot::ShaderUnit::Particles).into_single_source();
            let shader = d.create_shader_module(w::ShaderModuleDescriptor {
                label: Some("particles"),
                source: w::ShaderSource::Wgsl(source.into()),
            });
            self.particles = Some(particles::ParticlePass::new(
                d,
                q,
                &shader,
                &self.lights,
                self.gpu.pipeline_cache(),
            ));
        }
        let pass = self.particles.as_mut().unwrap();
        pass.prepare(q, &self.particle_instances, &particles::ParticleCamera { raster, unjittered, eye, viewport });
        let scope = self.profiler.as_mut().and_then(|p| p.scope("particles"));
        let timestamps = self.profiler.as_ref().and_then(|p| p.writes(scope));
        pass.encode(d, enc, &self.targets.linear, depth, &self.lights, &self.cloud_lighting, viewport, timestamps);
        Ok(())
    }

    /// Realism core (ADR-018): sky IBL bake when the sky changed, then the thin prepass and
    /// half-res GTAO/contact shadows; finally the per-frame realism uniform.
    #[allow(clippy::too_many_arguments)]
    fn encode_realism(
        &mut self,
        enc: &mut w::CommandEncoder,
        scene: &Scene,
        mode: Mode,
        viewport: [u32; 4],
        reference: bool,
        camera: &Camera,
        water_screen: bool,
        temporal_cfg: Option<Temporal>,
        clouds_on: bool,
    ) -> Result<bool> {
        let temporal_on = temporal_cfg.is_some();
        let settings = self.lighting_ext.atmosphere.realism;
        let diorama = mode == Mode::Diorama;
        let mut active = realism::ActiveFeatures::default();
        if diorama && settings.sky_ibl && self.outdoor_scene.is_some() && self.outdoor.has_scene() {
            let key = self.sky_ibl_key();
            if !self.realism.ibl_valid(key) {
                let outdoor = &self.outdoor;
                self.realism.bake_ibl(
                    enc,
                    key,
                    self.profiler.as_mut(),
                    |pass, face| outdoor.draw_sky_cube_face(pass, face),
                );
            }
            active.ibl = self.profile_skip & 128 == 0;
        }
        // Probe cascades (ADR-021): bake work now (after the sky IBL), resolved in the GTAO pass.
        let gi_active = {
            let _perf_gi = agf_core::perf::span("encode.gi");
            self.encode_gi(enc, scene, mode, camera)? && self.profile_skip & 64 == 0
        };
        let screen_ao = diorama && (settings.needs_prepass() || gi_active) && self.profile_skip & 64 == 0;
        // Surface (§8.3e): decals need the prepass depth for their tile lists, cavity grime needs
        // the prepass curvature (computed in the GTAO pass).
        let surface_active = surface::SurfaceActive {
            decals: diorama
                && self.surface_profile_skip & 1 == 0
                && self.surface.decals.as_ref().is_some_and(|s| !s.decals.is_empty() && !s.atlas.layers.is_empty()),
            weathering: diorama
                && self.surface_profile_skip & 2 == 0
                && self.surface.weathering.is_active(),
        };
        let cavity = surface_active.cavity(&self.surface);
        let surface_prepass = surface_active.needs_prepass(&self.surface);
        // The temporal stage reprojects with the prepass depth, so it always needs the prepass.
        if screen_ao || water_screen || temporal_on || surface_prepass || self.motion_vectors || clouds_on {
            let d = &self.gpu.device.clone();
            let new_targets = self
                .realism
                .ensure_targets(d, self.render_size, &self.matrix, &self.lights);
            if new_targets {
                if let Some(t) = &self.realism.targets {
                    self.lights.ao_view = t.ao_blur.clone();
                    self.lights.gi_half = t.gi_half.clone();
                }
                self.rebind_lighting();
            }
            let new_copy = water_screen && self.realism.ensure_scene_copy(d, self.render_size);
            if (new_targets || new_copy)
                && let (Some(t), Some(c)) = (&self.realism.targets, &self.realism.scene_copy)
            {
                self.outdoor.set_water_screen(d, &c.view, &t.depth);
            }
            {
                let _perf_pre = agf_core::perf::span("encode.prepass");
                self.encode_prepass(enc, viewport, reference, water_screen || temporal_on || clouds_on)?;
            }
            if temporal_on || self.motion_vectors {
                let _perf_mot = agf_core::perf::span("encode.motion");
                let cur = glam::Mat4::from_cols_array(&camera.matrix());
                self.encode_motion(enc, viewport, reference, cur)?;
            } else {
                self.motion_written = false;
            }
        }
        if screen_ao || cavity {
            let _perf_gtao = agf_core::perf::span("encode.gtao");
            active.ao = screen_ao && (settings.gtao || settings.vbao);
            active.vbao = active.ao && settings.vbao;
            let d = &self.gpu.device;
            let vbao_layout = active
                .vbao
                .then(|| self.realism.prepare_vbao(d, &self.matrix, &self.lights));
            let gi_group = self.gi.ao_group(d, vbao_layout);
            self.realism
                .encode_gtao(enc, gi_group, active.vbao, self.profiler.as_mut());
            active.contact = screen_ao && settings.contact_shadows;
            active.gi = gi_active.then(|| self.gi.specular_occlusion());
            active.cavity = cavity;
        }
        active.surface = surface_active.decals || surface_active.weathering;
        if surface_active.decals
            && let Some(set) = self.surface.decals.clone()
        {
            let d = &self.gpu.device.clone();
            let q = &self.gpu.queue.clone();
            if self
                .surface_pass
                .prepare(d, q, &mut self.lights.surface, &set, self.render_size)
            {
                self.rebind_lighting();
            }
            let clip = glam::Mat4::from_cols_array(&camera.matrix());
            let eye = glam::Vec3::new(camera.eye[0], camera.eye[1], camera.eye[2]);
            self.surface_pass
                .cull(d, q, &set, clip, eye, self.render_size[1] as f32);
            if let Some(t) = &self.realism.targets {
                self.surface_pass.encode_tiles(
                    d,
                    enc,
                    &self.lights.surface,
                    &self.matrix,
                    &self.lights.realism_uniform,
                    &t.depth,
                    self.profiler.as_mut(),
                );
            }
        }
        self.surface_pass.write_uniform(
            &self.gpu.queue,
            &self.lights.surface,
            &self.surface,
            surface_active,
        );
        // Temporal/upscaler inputs shared with material shaders: texture LOD bias for the render
        // scale and the hashed-alpha frame seed (only at 1x MSAA with temporal active; 0 = off).
        let mip_bias = if temporal_on || self.render_size != self.size {
            temporal::mip_bias(self.render_size[0] as f32 / self.size[0] as f32)
        } else {
            0.0
        };
        let hashed_seed = if temporal_cfg.is_some_and(|c| c.hashed_alpha) && self.samples == 1 {
            (self.temporal.frame % 4096 + 1) as f32
        } else {
            0.0
        };
        let temporal_inputs = [mip_bias, hashed_seed];
        self.realism.write_uniform(
            &self.gpu.queue,
            &self.lights,
            &settings,
            active,
            camera,
            viewport,
            self.render_size,
            temporal_inputs,
        );
        Ok(active.vbao && settings.ao_multibounce)
    }

    /// Irradiance probe volume (ADR-021): voxel bake and amortised probe trace after the scene,
    /// sun or sky changed; otherwise only the per-frame uniform.
    fn encode_gi(&mut self, enc: &mut w::CommandEncoder, scene: &Scene, mode: Mode, camera: &Camera) -> Result<bool> {
        use std::hash::{Hash, Hasher};
        // Everything the bounce terms depend on except the sun direction (compared by angle) and
        // the sky colours (the stored sky visibility is relit by the current sky).
        let mut h = std::collections::hash_map::DefaultHasher::new();
        if let Some(e) = self.environment {
            for v in [e.illuminance, e.ambient] {
                v.to_bits().hash(&mut h);
            }
            e.shadows.hash(&mut h);
        }
        for l in &self.lighting_ext.lights {
            for v in l.pos.iter().chain(&l.color).chain(&[l.range, l.intensity]) {
                v.to_bits().hash(&mut h);
            }
        }
        for v in self.lighting_ext.atmosphere.sun_color {
            v.to_bits().hash(&mut h);
        }
        let inv = glam::Mat4::from_cols_array(&camera.matrix()).inverse();
        let eye = if camera.eye[3] > 0.5 {
            glam::Vec3::new(camera.eye[0], camera.eye[1], camera.eye[2])
        } else {
            inv.project_point3(glam::Vec3::new(0.0, 0.0, 0.5))
        };
        let frame = gi::GiFrame {
            scene,
            instances: self.mesh.as_ref(),
            models: &self.models,
            outdoor: &self.outdoor,
            outdoor_scene: self.outdoor_scene.as_ref(),
            eye,
            sun_dir: glam::Vec3::from(self.lights.sun_dir),
            light_key: h.finish(),
            sample: mode == Mode::Diorama && self.environment.is_some() && self.profile_skip & 256 == 0,
        };
        let d = &self.gpu.device;
        let q = &self.gpu.queue;
        self.gi
            .encode(d, q, enc, &self.lights, frame, self.profiler.as_mut())
    }

    /// Irradiance probe volume settings (default off; see [`GiSettings`]).
    pub fn set_gi(&mut self, settings: GiSettings) {
        self.gi.set_settings(settings);
    }
    pub fn gi_settings(&self) -> &GiSettings {
        self.gi.settings()
    }
    /// Probe count, voxel box, memory and bake progress (None while GI is off).
    pub fn gi_stats(&self) -> Option<&GiStats> {
        self.gi.stats()
    }
    /// Probe states (`[relocation offset xyz, state]`, state 1 valid / 2 inside geometry / 0
    /// unbaked) read back from the GPU (diagnostics).
    pub fn gi_probe_states(&self) -> Result<Option<Vec<[f32; 4]>>> {
        self.gi.readback_states(&self.gpu)
    }
    /// Profiling only: keep re-tracing the probes every frame (amortised bake cost).
    pub fn set_gi_continuous(&mut self, on: bool) {
        self.gi.set_continuous(on);
    }
    /// Draw frames (each submitted and waited for) until the probe volume has converged for the
    /// current scene, sun and sky, tracing a large budget per frame, then time a few frames
    /// without bake work. Deterministic: captures after this see the same fully baked volume.
    /// `None` when GI is off (or ablated with `profile_skip` 256).
    pub fn gi_converge(
        &mut self,
        scene: &Scene,
        mode: Mode,
        viewport: [u32; 4],
        max_frames: usize,
    ) -> Result<Option<GiBakeReport>> {
        if !self.gi.settings().active() || self.profile_skip & 256 != 0 {
            return Ok(None);
        }
        let before = self.gi.stats().map_or((0, 0), |s| (s.probes_traced, s.voxelizations));
        let frame = |r: &mut Self| -> Result<f64> {
            let t0 = std::time::Instant::now();
            let t = r.draw(scene, mode, viewport, false, None, None)?;
            r.gpu.wait(t)?;
            Ok(t0.elapsed().as_secs_f64() * 1000.0)
        };
        self.gi.begin_converge();
        let mut frames = 0;
        let mut wall_ms = 0.0;
        let mut result = Ok(());
        while frames < max_frames {
            match frame(self) {
                Ok(ms) => wall_ms += ms,
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
            frames += 1;
            if self.gi.converged() {
                break;
            }
        }
        self.gi.converge = false;
        result?;
        let mut after = Vec::new();
        for _ in 0..3 {
            after.push(frame(self)?);
        }
        after.sort_by(f64::total_cmp);
        let s = self.gi.stats().context("GI stats missing after bake")?;
        Ok(Some(GiBakeReport {
            frames,
            wall_ms,
            frame_ms_after: after[1],
            converged: s.converged,
            probes_traced: s.probes_traced.saturating_sub(before.0),
            voxelizations: s.voxelizations.saturating_sub(before.1),
        }))
    }

    /// Everything the baked sky depends on except time (cloud drift is not re-baked).
    fn sky_ibl_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        if let Some(o) = &self.outdoor_scene {
            let s = &o.sky;
            for v in s
                .zenith_color
                .into_iter()
                .chain(s.horizon_color)
                .chain(s.sun_color)
                .chain(s.mountain_tint)
                .chain(s.snow_tint)
                .chain([s.sun_intensity, s.cloud_coverage, s.mountain_height])
                .chain(o.wind_dir)
            {
                v.to_bits().hash(&mut h);
            }
            if s.night_factor > 0.0 {
                for v in [s.night_factor, s.star_intensity, s.moon_intensity, s.moon_phase]
                    .into_iter()
                    .chain(s.moon_dir)
                {
                    v.to_bits().hash(&mut h);
                }
            }
            if let Some(hd) = &o.sky_hdri {
                hd.ambient_tint_enabled.hash(&mut h);
                for v in hd.ambient_tint {
                    v.to_bits().hash(&mut h);
                }
            }
        }
        self.outdoor.has_far_ring().hash(&mut h);
        self.outdoor.hide_sky_clouds.hash(&mut h);
        self.outdoor.ibl_cloud_coverage.to_bits().hash(&mut h);
        if let Some(f) = &self.lights.atmos {
            f.ibl_hash(&mut h);
        }
        for v in self
            .lights
            .sun_dir
            .into_iter()
            .chain(self.lighting_ext.atmosphere.ground_color)
        {
            v.to_bits().hash(&mut h);
        }
        h.finish()
    }

    /// Rebuild every lighting bind group (the realism AO view they reference changed).
    fn rebind_lighting(&mut self) {
        let d = &self.gpu.device;
        self.light_groups = self
            .scene_pipes
            .each_ref()
            .map(|p| self.lights.group(d, &p.get_bind_group_layout(1)));
        self.scene_multibounce.bindings = None;
        let group = self.lights.group(d, &self.lights.layout);
        self.cloud_lighting = group.clone();
        self.models.set_lighting(group.clone());
        self.outdoor.set_lighting(group.clone());
        self.vfx.set_lighting(group);
    }

    /// Single-sample depth + normal prepass of opaque geometry (models incl. alpha-tested
    /// foliage, primitive boxes, terrain). Grass, water and translucent parts are not drawn.
    fn encode_prepass(
        &mut self,
        enc: &mut w::CommandEncoder,
        viewport: [u32; 4],
        reference: bool,
        far_terrain: bool,
    ) -> Result<()> {
        let scope = self.profiler.as_mut().and_then(|p| p.scope("prepass"));
        let Some(t) = &self.realism.targets else {
            return Ok(());
        };
        let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
            label: Some("realism prepass"),
            timestamp_writes: self.profiler.as_ref().and_then(|p| p.writes(scope)),
            color_attachments: &[Some(color(&t.normal, w::LoadOp::Clear(w::Color::TRANSPARENT)))],
            depth_stencil_attachment: Some(w::RenderPassDepthStencilAttachment {
                view: &t.depth,
                depth_ops: Some(w::Operations {
                    load: w::LoadOp::Clear(1.),
                    store: w::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        let [x, y, width, height] = viewport;
        pass.set_viewport(x as f32, y as f32, width as f32, height as f32, 0., 1.);
        if self.outdoor_scene.is_some() {
            self.outdoor.draw_terrain_prepass(&mut pass, far_terrain);
        }
        if let Some(instances) = &self.mesh {
            let shapes = &instances.shapes;
            pass.set_vertex_buffer(0, instances.objects.slice(..));
            pass.set_vertex_buffer(1, instances.tints.slice(..));
            let visible = |i: usize| reference || self.visible.get(i).copied().unwrap_or(true);
            for run in instance_runs(shapes, visible, !reference) {
                let shape = &shapes[run.start];
                let range = run.start as u32..run.end as u32;
                if let Some(model) = &shape.placement.mesh {
                    self.models
                        .draw_prepass(&mut pass, model, shape.placement.playback, range)?;
                } else {
                    pass.set_pipeline(&self.box_prepass);
                    pass.set_bind_group(0, &self.box_prepass_camera, &[]);
                    let n = range.end.saturating_sub(range.start);
                    pass.draw(0..36, range);
                    gpu_profile::record_draw(gpu_profile::DrawKind::Prepass, 12, n);
                }
            }
        }
        if self.outdoor_scene.is_some() {
            self.forest.draw_prepass(&mut pass, &self.models)?;
        }
        Ok(())
    }

    /// Skinned motion vectors (ADR-026) after the prepass: meshes with a joint palette, depth
    /// tested against the prepass depth. Skipped (target unwritten) when none is visible.
    fn encode_motion(&mut self, enc: &mut w::CommandEncoder, viewport: [u32; 4], reference: bool, cur_vp: glam::Mat4) -> Result<()> {
        let prev_vp = self.motion_prev_vp.replace(cur_vp).unwrap_or(cur_vp);
        self.motion_written = false;
        let (Some(t), Some(instances)) = (&self.realism.targets, &self.mesh) else {
            return Ok(());
        };
        let shapes = &instances.shapes;
        if !shapes.iter().any(|s| s.placement.mesh.as_ref().is_some_and(|m| m.rig.is_some())) {
            return Ok(());
        }
        let d = &self.gpu.device;
        if self.motion.as_ref().is_none_or(|m| m.size != self.render_size) {
            self.motion = Some(motion::MotionTarget::new(d, self.render_size));
        }
        self.models.set_motion_cameras(&self.gpu.queue, cur_vp, prev_vp);
        let scope = self.profiler.as_mut().and_then(|p| p.scope("motion"));
        let target = self.motion.as_ref().unwrap();
        let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
            label: Some("skinned motion vectors"),
            timestamp_writes: self.profiler.as_ref().and_then(|p| p.writes(scope)),
            color_attachments: &[Some(color(&target.view, w::LoadOp::Clear(w::Color::TRANSPARENT)))],
            depth_stencil_attachment: Some(w::RenderPassDepthStencilAttachment {
                view: &t.depth,
                depth_ops: Some(w::Operations { load: w::LoadOp::Load, store: w::StoreOp::Store }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        let [x, y, width, height] = viewport;
        pass.set_viewport(x as f32, y as f32, width as f32, height as f32, 0., 1.);
        pass.set_vertex_buffer(0, instances.objects.slice(..));
        pass.set_vertex_buffer(1, instances.tints.slice(..));
        pass.set_bind_group(1, &instances.motion_objects, &[]);
        let visible = |i: usize| reference || self.visible.get(i).copied().unwrap_or(true);
        for run in instance_runs(shapes, visible, !reference) {
            let shape = &shapes[run.start];
            if let Some(model) = &shape.placement.mesh {
                let range = run.start as u32..run.end as u32;
                self.motion_written |= self.models.draw_motion(&mut pass, model, shape.placement.playback, range)?;
            }
        }
        Ok(())
    }

    /// The motion-vector target of the last frame (rg = uv motion, b = written), if written.
    pub fn motion_view(&self) -> Option<&w::TextureView> {
        self.motion.as_ref().filter(|_| self.motion_written).map(|m| &m.view)
    }

    /// Read back the motion-vector target (`[u, v, flag, 0]` per pixel at render size).
    pub fn capture_motion(&self) -> Result<Option<([u32; 2], Vec<[f32; 4]>)>> {
        let Some(m) = self.motion.as_ref().filter(|_| self.motion_written) else {
            return Ok(None);
        };
        let d = &self.gpu.device;
        let [width, height] = m.size;
        let stride = (width * 8).next_multiple_of(w::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = d.create_buffer(&w::BufferDescriptor {
            label: Some("motion readback"),
            size: u64::from(stride) * u64::from(height),
            usage: w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = d.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            m.texture.as_image_copy(),
            w::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: w::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride), rows_per_image: Some(height) },
            },
            w::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        let ticket = self.gpu.queue.submit([enc.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.slice(..).map_async(w::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.gpu.wait(ticket)?;
        rx.recv_timeout(Duration::from_secs(10))??;
        let mapped = buffer.slice(..).get_mapped_range()?;
        let mut out = Vec::with_capacity((width * height) as usize);
        for row in mapped.chunks_exact(stride as usize) {
            for px in row[..width as usize * 8].chunks_exact(8) {
                let h = |i: usize| half_to_f32(u16::from_le_bytes([px[i], px[i + 1]]));
                out.push([h(0), h(2), h(4), h(6)]);
            }
        }
        drop(mapped);
        buffer.unmap();
        Ok(Some((m.size, out)))
    }

    /// Directional shadow map pass per active cascade (one for bounded scenes, four outdoors).
    fn encode_shadow_cascades(&mut self, enc: &mut w::CommandEncoder, reference: bool) -> Result<()> {
        for cascade in 0..self.lights.active_cascades {
            let scope = self.profiler.as_mut().and_then(|p| p.scope("shadow"));
            let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
                label: Some("directional shadow cascade"),
                timestamp_writes: self.profiler.as_ref().and_then(|p| p.writes(scope)),
                color_attachments: &[],
                depth_stencil_attachment: Some(w::RenderPassDepthStencilAttachment {
                    view: &self.lights.depth_layers[cascade],
                    depth_ops: Some(w::Operations {
                        load: w::LoadOp::Clear(1.),
                        store: w::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            if let Some(instances) = &self.mesh {
                let shapes = &instances.shapes;
                pass.set_vertex_buffer(0, instances.objects.slice(..));
                pass.set_vertex_buffer(1, instances.tints.slice(..));
                // Outdoor cascades cull casters outside their light frustum (near cascades are
                // small, so most of the forest is skipped there).
                let clip = self.lights.cascade_clips[cascade];
                let cull = !reference && self.lights.active_cascades > 1;
                let casts: Vec<bool> = shapes
                    .iter()
                    .map(|s| !cull || in_frustum(s, clip))
                    .collect();
                let mut first = 0;
                while first < shapes.len() {
                    if !casts[first] {
                        first += 1;
                        continue;
                    }
                    let shape = &shapes[first];
                    let mut end = first + 1;
                    if !reference {
                        while end < shapes.len()
                            && casts[end]
                            && match (&shape.placement.mesh, &shapes[end].placement.mesh) {
                                (None, None) => true,
                                (Some(a), Some(b)) => {
                                    Arc::ptr_eq(a, b)
                                        && shape.placement.playback
                                            == shapes[end].placement.playback
                                }
                                _ => false,
                            }
                        {
                            end += 1
                        }
                    }
                    let range = first as u32..end as u32;
                    if let Some(mesh) = &shape.placement.mesh {
                        self.models
                            .cast(&mut pass, mesh, shape.placement.playback, range, cascade)?;
                    } else {
                        pass.set_pipeline(&self.caster);
                        pass.set_bind_group(0, &self.cast_camera[cascade], &[]);
                        let n = range.end.saturating_sub(range.start);
                        pass.draw(0..36, range);
                        gpu_profile::record_draw(gpu_profile::DrawKind::Shadow, 12, n);
                    }
                    first = end;
                }
            }
            if self.outdoor_scene.is_some() {
                self.outdoor
                    .cast_terrain_shadow(&mut pass, cascade, self.soft_shadows.enabled);
                self.forest.cast(&mut pass, &self.models, cascade)?;
            }
        }
        Ok(())
    }

    #[allow(dead_code)]
    fn blit(
        enc: &mut w::CommandEncoder,
        target: &w::TextureView,
        pipeline: &w::RenderPipeline,
        source: &w::BindGroup,
    ) {
        Self::blit_profiled(enc, target, pipeline, source, None);
    }

    fn blit_profiled(
        enc: &mut w::CommandEncoder,
        target: &w::TextureView,
        pipeline: &w::RenderPipeline,
        source: &w::BindGroup,
        timestamp_writes: Option<w::RenderPassTimestampWrites<'_>>,
    ) {
        let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
            label: Some("display transfer"),
            timestamp_writes,
            color_attachments: &[Some(color(target, w::LoadOp::Clear(w::Color::BLACK)))],
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, source, &[]);
        pass.draw(0..3, 0..1);
        gpu_profile::record_draw(gpu_profile::DrawKind::Post, 1, 1);
    }
    /// Enable the blocking per-pass GPU profiler used by offline scene gates and benchmarks.
    pub fn enable_pass_profiler(&mut self) -> bool {
        self.profiler = timing::PassProfiler::new(&self.gpu.device);
        self.profiler.is_some()
    }
    /// Disable and drop the per-pass GPU profiler.
    pub fn disable_pass_profiler(&mut self) {
        self.profiler = None;
    }
    /// Toggle whether an already-allocated pass profiler records timestamps on the next frame
    /// (avoids reallocating query sets/buffers when sampling every Nth frame).
    pub fn set_pass_profiler_active(&mut self, active: bool) {
        if let Some(p) = self.profiler.as_mut() {
            p.active = active;
        }
    }
    /// Read the per-pass timings of the most recent `draw` / `draw_rge_ui` (blocks until GPU finishes).
    pub fn take_pass_profile(&mut self) -> Result<Vec<(String, f64)>> {
        match &mut self.profiler {
            Some(p) => p.read(&self.gpu),
            None => Ok(Vec::new()),
        }
    }
    /// Read structured per-pass GPU timing samples (duration + start offset) for timeline injection.
    pub fn take_pass_profile_samples(&mut self) -> Result<Vec<GpuPassSample>> {
        match &mut self.profiler {
            Some(p) => p.read_samples(&self.gpu),
            None => Ok(Vec::new()),
        }
    }
    /// Enable or disable per-frame [`FrameStats`] accumulation even when global spans are off
    /// (used by live F3 HUDs).
    pub fn set_stats_enabled(&mut self, on: bool) {
        self.stats_enabled = on;
    }
    /// Snapshot of per-frame rendering counters from the most recent `draw` / `draw_rge_ui`.
    pub fn last_frame_stats(&self) -> &FrameStats {
        &self.last_frame_stats
    }
    pub fn enable_world_timing(&mut self) -> bool {
        self.timer = timing::WorldTimer::new(&self.gpu.device);
        self.timer.is_some()
    }
    pub fn take_world_timings(&mut self) -> Result<Vec<(u64, f64)>> {
        match &mut self.timer {
            Some(timer) => timer.drain(&self.gpu),
            None => Ok(Vec::new()),
        }
    }
    pub fn submitted_frame(&self) -> Option<FrameStamp> {
        self.submitted_frame
    }
    /// Prepass depth of the last drawn frame as linear view depth in metres (row-major, render
    /// size), for the composition lint (docs/08 §8.3j). `None` when the frame had no prepass.
    /// `near`/`far` are the clip planes the frame was drawn with.
    pub fn read_prepass_depth(&self, near: f32, far: f32) -> Result<Option<(Vec<f32>, [u32; 2])>> {
        self.gpu.check()?;
        let Some(t) = &self.realism.targets else {
            return Ok(None);
        };
        let tex = t.depth.texture();
        let (width, height) = (tex.width(), tex.height());
        let stride = (width * 4).next_multiple_of(w::COPY_BYTES_PER_ROW_ALIGNMENT);
        let d = &self.gpu.device;
        let buffer = d.create_buffer(&w::BufferDescriptor {
            label: Some("prepass depth readback"),
            size: u64::from(stride) * u64::from(height),
            usage: w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = d.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            w::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: w::Origin3d::ZERO, aspect: w::TextureAspect::DepthOnly },
            w::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: w::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride), rows_per_image: Some(height) },
            },
            tex.size(),
        );
        let ticket = self.gpu.queue.submit([enc.finish()]);
        let (tx, rx) = mpsc::channel();
        buffer.slice(..).map_async(w::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.gpu.wait(ticket)?;
        rx.recv_timeout(Duration::from_secs(10))??;
        let mapped = buffer.slice(..).get_mapped_range()?;
        let mut out = Vec::with_capacity((width * height) as usize);
        for row in mapped.chunks_exact(stride as usize) {
            for px in row[..width as usize * 4].chunks_exact(4) {
                let z = f32::from_le_bytes([px[0], px[1], px[2], px[3]]);
                // Standard 0..1 perspective depth (cleared to 1): z = far (v - near) / (v (far - near)).
                out.push(if z >= 1.0 { f32::INFINITY } else { near * far / (far - z * (far - near)) });
            }
        }
        drop(mapped);
        buffer.unmap();
        Ok(Some((out, [width, height])))
    }
    pub fn capture(&self) -> Result<Capture> {
        self.capture_frame(
            self.submitted_frame
                .context("no frame submitted for this target")?,
        )
    }
    pub fn capture_frame(&self, expected: FrameStamp) -> Result<Capture> {
        self.gpu.check()?;
        ensure!(
            self.submitted_frame == Some(expected),
            "capture frame no longer available"
        );
        let [width, height] = self.size;
        let stride = (width * 4).next_multiple_of(w::COPY_BYTES_PER_ROW_ALIGNMENT);
        let d = &self.gpu.device;
        let buffer = d.create_buffer(&w::BufferDescriptor {
            label: Some("capture readback"),
            size: u64::from(stride) * u64::from(height),
            usage: w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = d.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            self.targets.final_tex.as_image_copy(),
            w::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: w::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: Some(height),
                },
            },
            self.targets.final_tex.size(),
        );
        let ticket = self.gpu.queue.submit([enc.finish()]);
        let (tx, rx) = mpsc::channel();
        buffer.slice(..).map_async(w::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.gpu.wait(ticket)?;
        rx.recv_timeout(Duration::from_secs(10))??;
        let mapped = buffer.slice(..).get_mapped_range()?;
        let pixels = mapped
            .chunks_exact(stride as usize)
            .flat_map(|row| row[..width as usize * 4].iter().copied())
            .collect();
        drop(mapped);
        buffer.unmap();
        Ok(Capture {
            frame: expected,
            size: self.size,
            stride,
            pixels,
        })
    }
}
/// Map an output-space viewport onto the render-scale world targets.
fn scale_viewport(v: [u32; 4], output: [u32; 2], render: [u32; 2]) -> [u32; 4] {
    if output == render {
        return v;
    }
    let map = |p: u32, axis: usize| {
        ((f64::from(p) * f64::from(render[axis]) / f64::from(output[axis])).round() as u32)
            .min(render[axis])
    };
    let (x0, y0) = (map(v[0], 0), map(v[1], 1));
    let (x1, y1) = (map(v[0] + v[2], 0), map(v[1] + v[3], 1));
    let x0 = x0.min(render[0] - 1);
    let y0 = y0.min(render[1] - 1);
    [x0, y0, x1.saturating_sub(x0).max(1), y1.saturating_sub(y0).max(1)]
}

/// Consecutive drawable shapes sharing a mesh (and pose) as instance ranges.
fn instance_runs(
    shapes: &[Shape],
    drawable: impl Fn(usize) -> bool,
    merge: bool,
) -> Vec<std::ops::Range<usize>> {
    let mut runs = Vec::new();
    let mut first = 0;
    while first < shapes.len() {
        if !drawable(first) {
            first += 1;
            continue;
        }
        let mut end = first + 1;
        if merge {
            while end < shapes.len()
                && drawable(end)
                && match (&shapes[first].placement.mesh, &shapes[end].placement.mesh) {
                    (None, None) => true,
                    (Some(a), Some(b)) => {
                        Arc::ptr_eq(a, b)
                            && shapes[first].placement.playback == shapes[end].placement.playback
                    }
                    _ => false,
                }
            {
                end += 1;
            }
        }
        runs.push(first..end);
        first = end;
    }
    runs
}
// Reject only if every corner is outside the same homogeneous clip plane. Animated
// bounds may leave the bind pose, so those meshes stay in the draw list.
fn in_frustum(s: &Shape, clip: glam::Mat4) -> bool {
    if s.placement.mesh.as_ref().is_some_and(|m| m.rig.is_some()) {
        return true;
    }
    let m = clip * s.placement.model;
    let mut planes = 0x3fu8;
    for x in [s.min[0], s.max[0]] {
        for y in [s.min[1], s.max[1]] {
            for z in [s.min[2], s.max[2]] {
                let p = m * glam::Vec4::new(x, y, z, 1.);
                let mut mask = 0u8;
                for (i, outside) in [
                    p.x < -p.w,
                    p.x > p.w,
                    p.y < -p.w,
                    p.y > p.w,
                    p.z < 0.,
                    p.z > p.w,
                ]
                .into_iter()
                .enumerate()
                {
                    mask |= u8::from(outside) << i;
                }
                planes &= mask;
                if planes == 0 {
                    return true;
                }
            }
        }
    }
    false
}
pub struct Capture {
    pub frame: FrameStamp,
    pub size: [u32; 2],
    pub stride: u32,
    pub pixels: Vec<u8>,
}
impl Capture {
    pub fn save(&self, path: &Path) -> Result<()> {
        let mut encoder = png::Encoder::new(
            BufWriter::new(std::fs::File::create(path)?),
            self.size[0],
            self.size[1],
        );
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&self.pixels)?;
        writer.finish()?;
        Ok(())
    }
}

/// IEEE half -> f32 (motion readback).
fn half_to_f32(h: u16) -> f32 {
    let s = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let e = (h >> 10) & 0x1f;
    let m = (h & 0x3ff) as f32;
    s * match e {
        0 => m * 2f32.powi(-24),
        31 => if m == 0.0 { f32::INFINITY } else { f32::NAN },
        _ => (1.0 + m / 1024.0) * 2f32.powi(e as i32 - 15),
    }
}

#[cfg(test)]
#[test]
fn sky_hdri_cloud_coverage_precedence() {
    let settings = |hdri, clouds_on, (mut hide, mut coverage)| {
        apply_hdri_sky_cloud_settings(hdri, clouds_on, &mut hide, &mut coverage);
        (hide, coverage)
    };
    assert_eq!(settings(None, false, (false, 0.0)), (false, 0.0));
    assert_eq!(settings(None, true, (false, 0.75)), (false, 0.75));
    assert_eq!(settings(None, true, (true, 0.75)), (true, 0.75));
    assert_eq!(settings(None, true, (true, -0.0)).1.to_bits(), (-0.0_f32).to_bits());
    assert_eq!(settings(Some(0.25), false, (false, 0.0)), (true, 0.25));
    assert_eq!(settings(Some(0.25), true, (false, 0.75)), (true, 0.75));
    assert_eq!(settings(Some(0.0), false, (false, 0.0)), (true, 0.0));
    assert_eq!(settings(Some(1.25), false, (false, 0.0)), (true, 1.0));
    assert_eq!(settings(Some(-0.25), false, (false, 0.0)), (true, 0.0));
}

/// CPU-side WGSL validation (naga front end + validator, no GPU): every composed shader module
/// parses and validates, so shader edits fail in `cargo test` before any GPU run.
#[cfg(test)]
mod shader_validation {
    use super::shader_hot::{ShaderUnit, cold_source, validate_wgsl};

    #[test]
    fn foliage_coverage_hot_sources_match_cold_and_validate() {
        use super::shader_hot::{ShaderSourceStore, validate_wgsl_entries};
        let store = ShaderSourceStore::default_dir();
        for unit in [ShaderUnit::Models, ShaderUnit::Impostor] {
            let hot = store.compose_and_validate(unit).unwrap().into_single_source();
            let cold = cold_source(unit).into_single_source();
            assert_eq!(hot, cold, "hot and cold WGSL differ for {unit:?}");
            validate_wgsl_entries("stable foliage", &hot, &["fragment_stable"]).unwrap();
        }
    }

    #[test]
    fn atmosphere_shader_validates() {
        cold_source(ShaderUnit::Atmosphere).validate().unwrap();
    }

    #[test]
    fn weather_default_models_source_matches_baseline_bytes() {
        use super::shader_hot::ShaderSourceStore;
        let fnv = |s: &str| {
            s.bytes().fold(0xcbf29ce484222325u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
            })
        };
        let store = ShaderSourceStore::new(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        );

        let models = cold_source(ShaderUnit::Models).into_single_source();
        // FNV-1a over the assembled WGSL, pinned byte-for-byte after global four-season hooks.
        assert_eq!(
            (models.len(), fnv(&models)),
            (103947, 0x9a39769f113fb8a7),
            "default Models WGSL diverged from pinned baseline: {} bytes, {:#018x}",
            models.len(),
            fnv(&models),
        );
        for forbidden in [
            "weather_gpu",
            "weather_shade",
            "weather_mask_stream",
            "MATERIAL_FLAGS_WEATHER_",
        ] {
            assert!(
                !models.contains(forbidden),
                "default Models WGSL must not contain weather symbol `{forbidden}`"
            );
        }
        assert_eq!(
            store.compose(ShaderUnit::Models).unwrap().into_single_source().as_bytes(),
            models.as_bytes(),
            "disk Models WGSL differs from cold 5fabb096 baseline"
        );

        let motion = cold_source(ShaderUnit::Motion).into_single_source();
        assert_eq!(
            (motion.len(), fnv(&motion)),
            (3641, 0x50afdcd22b941930),
            "default Motion WGSL diverged from 5fabb096: {} bytes, {:#018x}",
            motion.len(),
            fnv(&motion),
        );
        assert!(
            !motion.contains("weather"),
            "default Motion WGSL must remain untouched by S11"
        );
        assert_eq!(
            store.compose(ShaderUnit::Motion).unwrap().into_single_source().as_bytes(),
            motion.as_bytes(),
            "disk Motion WGSL differs from cold 5fabb096 baseline"
        );
    }

    #[test]
    fn sun_shafts_shader_matches_registry_composition_with_valley_fog() {
        use super::shader_hot::{ComposedUnit, ShaderSourceStore, ShaderUnit};
        let empty = std::env::temp_dir().join(format!(
            "agf-shafts-embedded-only-{}",
            std::process::id()
        ));
        let ComposedUnit::Single { source, .. } = ShaderSourceStore::new(empty)
            .compose_and_validate(ShaderUnit::SunShafts)
            .expect("registered sun shafts")
        else {
            panic!("expected one sun-shafts shader module");
        };
        assert_eq!(
            source,
            cold_source(ShaderUnit::SunShafts).into_single_source()
        );
    }

    #[test]
    fn wind_flag_model_shader_hot_source_matches_cold_and_validates() {
        use super::shader_hot::{ComposedUnit, ShaderSourceStore};
        let cold = cold_source(ShaderUnit::Models).into_single_source();
        let store = ShaderSourceStore::new(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        );
        let ComposedUnit::Single { source, .. } =
            store.compose_and_validate(ShaderUnit::Models).unwrap()
        else {
            panic!("expected a single model module");
        };
        assert_eq!(source, cold);
        validate_wgsl("wind flag model", &cold).unwrap();
    }

    #[test]
    fn river_outdoor_hot_source_matches_cold_and_validates() {
        use super::shader_hot::{ComposedUnit, ShaderSourceStore};
        let cold = cold_source(ShaderUnit::Outdoor).into_single_source();
        let store = ShaderSourceStore::new(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        );
        let ComposedUnit::Single { source, .. } =
            store.compose_and_validate(ShaderUnit::Outdoor).unwrap()
        else {
            panic!("expected a single outdoor module");
        };
        assert_eq!(source, cold);
        validate_wgsl("outdoor river", &cold).unwrap();
    }

    #[test]
    fn ambient_particle_shader_validates() {
        use super::lighting;
        use crate::shader_hot::{self, ComposedUnit, ShaderSourceStore, ShaderUnit};

        let body = shader_hot::embedded_source("particles.wgsl").unwrap();
        let cold = lighting::shader(body, 1);
        validate_wgsl("particles", &cold).unwrap();
        let store = ShaderSourceStore::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
        let hot = store.compose_and_validate(ShaderUnit::Particles).unwrap();
        let ComposedUnit::Single { source, .. } = hot else {
            panic!("particles must compose into a single shader module");
        };
        assert!(source.as_bytes() == cold.as_bytes(), "particle hot/cold WGSL differs");
    }

    #[test]
    fn outdoor_hot_source_matches_cold_bytes_and_validates() {
        use super::shader_hot::{ComposedUnit, ShaderSourceStore, ShaderUnit};
        let hot = ShaderSourceStore::default_dir()
            .compose_and_validate(ShaderUnit::Outdoor)
            .expect("compose and validate outdoor/terrain hot WGSL");
        let ComposedUnit::Single { source, .. } = hot else {
            panic!("outdoor pipelines use one WGSL module");
        };
        let cold = super::outdoor::cold_shader_source();
        assert!(source == cold, "outdoor hot and cold WGSL differ");
    }

    #[test]
    fn composed_shaders_validate() {
        for unit in [
            ShaderUnit::Scene,
            ShaderUnit::Models,
            ShaderUnit::Impostor,
            ShaderUnit::Vfx,
            ShaderUnit::Clouds,
            ShaderUnit::Dof,
            ShaderUnit::Outdoor,
            ShaderUnit::Realism,
            ShaderUnit::Gi,
            ShaderUnit::Post,
            ShaderUnit::Temporal,
            ShaderUnit::Smaa,
            ShaderUnit::Fsr1,
            ShaderUnit::SunShafts,
            ShaderUnit::Particles,
        ] {
            cold_source(unit)
                .validate()
                .unwrap_or_else(|e| panic!("{e}"));
        }
        validate_wgsl("tactical", include_str!("tactical.wgsl")).unwrap();
    }

    #[test]
    fn all_shader_hot_units_match_cold_build_bytes_and_validate() {
        use super::lighting;
        use crate::shader_hot::{ALL_SHADER_FILES, ComposedUnit, ShaderSourceStore, ShaderUnit, embedded_source};
        use std::path::Path;

        let cold_unit = |unit: ShaderUnit| -> ComposedUnit {
            match unit {
                ShaderUnit::Scene => ComposedUnit::Single {
                    label: "scene",
                    source: lighting::shader(include_str!("scene.wgsl"), 1),
                    required_entries: &["vertex", "fragment", "prepass_fragment", "gi_voxel_fs"],
                },
                ShaderUnit::Output => ComposedUnit::Single {
                    label: "output",
                    source: include_str!("output.wgsl").to_owned(),
                    required_entries: &["vertex", "map", "diorama", "present", "present_srgb"],
                },
                ShaderUnit::Outdoor => ComposedUnit::Single {
                    label: "outdoor",
                    source: lighting::shader(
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
                    source: lighting::shader(include_str!("model.wgsl"), 2),
                    required_entries: &[
                        "vertex",
                        "fragment",
                        "fragment_stable",
                        "prepass_fragment",
                        "gi_voxel_fs",
                    ],
                },
                ShaderUnit::Impostor => ComposedUnit::Single {
                    label: "impostor",
                    source: lighting::shader(include_str!("impostor.wgsl"), 2),
                    required_entries: &["vertex", "fragment", "fragment_stable", "prepass_fragment"],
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
                    source: lighting::shader(include_str!("clouds.wgsl"), 1),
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
                ShaderUnit::Smaa => ComposedUnit::Single {
                    label: "smaa",
                    source: include_str!("smaa.wgsl").to_owned(),
                    required_entries: &[
                        "edge_detection_vertex_main",
                        "luma_edge_detection_fragment_main",
                        "blending_weight_calculation_vertex_main",
                        "blending_weight_calculation_fragment_main",
                        "neighborhood_blending_vertex_main",
                        "neighborhood_blending_fragment_main",
                    ],
                },
                ShaderUnit::Fsr1 => ComposedUnit::Single {
                    label: "fsr1",
                    source: include_str!("fsr1.wgsl").to_owned(),
                    required_entries: &["easu_main", "rcas_main"],
                },
                ShaderUnit::Particles => ComposedUnit::Single {
                    label: "particles",
                    source: lighting::shader(include_str!("particles.wgsl"), 1),
                    required_entries: &["vertex", "fragment"],
                },
                ShaderUnit::GpuScatter => ComposedUnit::Single {
                    label: "gpu_scatter",
                    source: include_str!("gpu_scatter.wgsl").to_owned(),
                    required_entries: &["count_tiles", "prefix_sum_tiles", "emit_tiles"],
                },
                ShaderUnit::SunShafts => ComposedUnit::Single {
                    label: "sun_shafts",
                    source: lighting::shader(include_str!("sun_shafts.wgsl"), 1),
                    required_entries: &[
                        "shaft_vs",
                        "shaft_fs",
                        "shaft_msaa_fs",
                        "shaft_half_fs",
                        "shaft_half_msaa_fs",
                        "shaft_bilateral_fs",
                        "shaft_upsample_fs",
                        "shaft_upsample_msaa_fs",
                    ],
                },
                ShaderUnit::Vfx => ComposedUnit::Single {
                    label: "vfx",
                    source: lighting::shader(include_str!("vfx.wgsl"), 1),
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
                        lighting::shader(include_str!("gi_bake.wgsl"), 0),
                        include_str!("gi_sample.wgsl").replace("GI_GROUP", "2")
                    ),
                    resolve: include_str!("gi_resolve.wgsl").to_owned(),
                    combine: include_str!("gi_combine.wgsl").to_owned(),
                },
            }
        };

        let disk_store = ShaderSourceStore::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
        let embedded_store = ShaderSourceStore::new(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("src/__shader_hot_embedded_fallback_nonexistent__"),
        );

        for unit in ShaderUnit::ALL {
            for &file in unit.source_files() {
                assert!(
                    ALL_SHADER_FILES.contains(&file),
                    "unit {:?} source file `{file}` missing from ALL_SHADER_FILES",
                    unit
                );
                assert!(
                    embedded_source(file).is_some(),
                    "unit {:?} source file `{file}` missing from embedded_source",
                    unit
                );
            }
            let expected = cold_unit(unit);
            expected
                .validate()
                .unwrap_or_else(|e| panic!("cold-build unit {:?} failed naga validation:\n{e}", unit));

            for (mode, store) in [("disk", &disk_store), ("embedded", &embedded_store)] {
                let actual = store
                    .compose_and_validate(unit)
                    .unwrap_or_else(|e| panic!("{mode} unit {:?} failed naga validation:\n{e}", unit));
                match (&actual, &expected) {
                    (
                        ComposedUnit::Single {
                            label: a_label,
                            source: a_src,
                            required_entries: a_entries,
                        },
                        ComposedUnit::Single {
                            label: e_label,
                            source: e_src,
                            required_entries: e_entries,
                        },
                    ) => {
                        assert_eq!(a_label, e_label, "{unit:?} ({mode}) label mismatch");
                        assert_eq!(a_entries, e_entries, "{unit:?} ({mode}) entry mismatch");
                        assert_eq!(
                            a_src.as_bytes(),
                            e_src.as_bytes(),
                            "{unit:?} ({mode}): hot-reload WGSL bytes differ from cold-build include_str! concatenation"
                        );
                    }
                    (
                        ComposedUnit::Gi {
                            bake: a_bake,
                            resolve: a_res,
                            combine: a_comb,
                        },
                        ComposedUnit::Gi {
                            bake: e_bake,
                            resolve: e_res,
                            combine: e_comb,
                        },
                    ) => {
                        assert_eq!(a_bake.as_bytes(), e_bake.as_bytes(), "{unit:?} ({mode}) gi bake bytes differ");
                        assert_eq!(a_res.as_bytes(), e_res.as_bytes(), "{unit:?} ({mode}) gi resolve bytes differ");
                        assert_eq!(a_comb.as_bytes(), e_comb.as_bytes(), "{unit:?} ({mode}) gi combine bytes differ");
                    }
                    _ => panic!("{unit:?} ({mode}): composed variant mismatch"),
                }
            }
        }
    }
}
