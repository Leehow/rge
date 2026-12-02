//! Unified upscaler configuration, honest vendor/platform capability probing, native WGSL
//! AMD FidelityFX Super Resolution 1.0 (EASU + RCAS) spatial upscaler, and WGSL FSR 2 / TAAU
//! temporal upscaling integration (docs/08 §8.3s).
//!
//! Default [`UpscaleMode::Off`] creates zero GPU pipelines, allocates zero intermediate textures,
//! and keeps native rendering bit-for-bit identical (`0 px` diff).
//!
//! Vendor-specific native backends (`Dlss`, `Xess`, `MetalFx`) expose clean compile-gated hooks
//! and runtime probes without ever faking availability when hardware, OS backend, or external
//! native SDKs are absent.
use super::*;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

const VENDOR_NVIDIA: u32 = 0x10de;
const VENDOR_AMD: u32 = 0x1002;
const VENDOR_INTEL: u32 = 0x8086;
const VENDOR_APPLE: u32 = 0x106b;

/// Requested upscaling backend (`render.upscale.mode`). Default: [`UpscaleMode::Off`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum UpscaleMode {
    #[default]
    Off,
    /// Portable pure-WGSL AMD FSR 1.0 (EASU spatial upscale + RCAS sharpening).
    Fsr1,
    /// Portable pure-WGSL temporal AA upscaling (FSR 2 / TAAU: Halton jitter, depth+skinned
    /// motion reprojection, YCoCg neighborhood variance clamp, disocclusion, RCAS).
    Fsr2,
    /// NVIDIA DLSS via native NGX DX12/Vulkan interop (external NVIDIA SDK required).
    Dlss,
    /// Intel XeSS via native DX12/Vulkan interop (external Intel XeSS SDK required).
    Xess,
    /// Apple MetalFX via native macOS `wgpu-hal::api::Metal` interop.
    MetalFx,
}

impl UpscaleMode {
    pub const ALL: [UpscaleMode; 6] = [
        Self::Off,
        Self::Fsr1,
        Self::Fsr2,
        Self::Dlss,
        Self::Xess,
        Self::MetalFx,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Fsr1 => "fsr1",
            Self::Fsr2 => "fsr2",
            Self::Dlss => "dlss",
            Self::Xess => "xess",
            Self::MetalFx => "metalfx",
        }
    }

    /// Parse `off | fsr1 | fsr2 | dlss | xess | metalfx`. Anything else is an error.
    pub fn parse(name: &str) -> Result<Self> {
        Ok(match name {
            "off" => Self::Off,
            "fsr1" => Self::Fsr1,
            "fsr2" => Self::Fsr2,
            "dlss" => Self::Dlss,
            "xess" => Self::Xess,
            "metalfx" => Self::MetalFx,
            other => anyhow::bail!(
                "render.upscale.mode: unknown `{other}` (off, fsr1, fsr2, dlss, xess, metalfx)"
            ),
        })
    }

    pub const fn is_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }

    pub const fn is_temporal(self) -> bool {
        matches!(self, Self::Fsr2 | Self::Dlss | Self::Xess | Self::MetalFx)
    }
}

/// Standard resolution scaling preset (`render.upscale.quality`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum UpscaleQuality {
    /// 100 % internal resolution per axis (1.0× scale; native AA / sharpening).
    Native,
    /// 77 % internal resolution per axis (1.3× scale; FSR 1.0 Ultra Quality).
    UltraQuality,
    /// 67 % internal resolution per axis (1.5× scale; FSR/DLSS/XeSS Quality).
    #[default]
    Quality,
    /// 59 % internal resolution per axis (1.7× scale; Balanced).
    Balanced,
    /// 50 % internal resolution per axis (2.0× scale; Performance).
    Performance,
}

impl UpscaleQuality {
    pub const ALL: [UpscaleQuality; 5] = [
        Self::Native,
        Self::UltraQuality,
        Self::Quality,
        Self::Balanced,
        Self::Performance,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::UltraQuality => "ultra_quality",
            Self::Quality => "quality",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
        }
    }

    pub fn parse(name: &str) -> Result<Self> {
        Ok(match name {
            "native" => Self::Native,
            "ultra_quality" => Self::UltraQuality,
            "quality" => Self::Quality,
            "balanced" => Self::Balanced,
            "performance" => Self::Performance,
            other => anyhow::bail!(
                "render.upscale.quality: unknown `{other}` (native, ultra_quality, quality, balanced, performance)"
            ),
        })
    }

    /// Fraction of output resolution rendered per axis.
    pub const fn render_scale(self) -> f32 {
        match self {
            Self::Native => 1.0,
            Self::UltraQuality => 0.77,
            Self::Quality => 0.67,
            Self::Balanced => 0.59,
            Self::Performance => 0.50,
        }
    }
}

/// Policy when the requested upscaler is unavailable on the current host/adapter/build.
///
/// [`UpscaleFallback::Strict`] is the default so automated gates and benchmarks never silently
/// substitute another backend and report `passed`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum UpscaleFallback {
    /// Fail explicitly with the unavailability reason (mandatory default for gates).
    #[default]
    Strict,
    /// Fall back explicitly to portable WGSL FSR 2 / TAAU and record `fallback_reason`.
    Fsr2,
    /// Fall back explicitly to portable WGSL FSR 1.0 and record `fallback_reason`.
    Fsr1,
    /// Disable upscaling (native resolution) and record `fallback_reason`.
    Off,
}

impl UpscaleFallback {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Strict => "strict",
            Self::Fsr2 => "fsr2",
            Self::Fsr1 => "fsr1",
            Self::Off => "off",
        }
    }

    pub fn parse(name: &str) -> Result<Self> {
        Ok(match name {
            "strict" => Self::Strict,
            "fsr2" => Self::Fsr2,
            "fsr1" => Self::Fsr1,
            "off" => Self::Off,
            other => anyhow::bail!(
                "render.upscale.fallback: unknown `{other}` (strict, fsr2, fsr1, off)"
            ),
        })
    }
}

/// Unified upscaler settings (`Renderer::set_upscale`). Default: [`UpscaleMode::Off`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UpscaleConfig {
    pub mode: UpscaleMode,
    pub quality: UpscaleQuality,
    /// Optional explicit render-scale override in `0.5..=1.0`; when `None`, uses `quality.render_scale()`.
    pub render_scale: Option<f32>,
    /// RCAS sharpening strength in `0.0..=1.0` (`0.0` = bypass RCAS; `1.0` = full RCAS lobe).
    pub sharpness: f32,
    pub fallback: UpscaleFallback,
}

impl Default for UpscaleConfig {
    fn default() -> Self {
        Self {
            mode: UpscaleMode::Off,
            quality: UpscaleQuality::Quality,
            render_scale: None,
            sharpness: 0.5,
            fallback: UpscaleFallback::Strict,
        }
    }
}

impl UpscaleConfig {
    /// Portable WGSL AMD FSR 1.0 spatial preset at `quality` with default RCAS sharpening (`0.5`).
    pub fn fsr1(quality: UpscaleQuality) -> Self {
        Self {
            mode: UpscaleMode::Fsr1,
            quality,
            ..Self::default()
        }
    }

    /// Portable WGSL AMD FSR 2 / TAAU temporal preset at `quality` with default RCAS sharpening.
    pub fn fsr2(quality: UpscaleQuality) -> Self {
        Self {
            mode: UpscaleMode::Fsr2,
            quality,
            ..Self::default()
        }
    }

    /// Effective per-axis render scale clamped to `[0.5, 1.0]`.
    pub fn effective_scale(&self) -> f32 {
        match self.render_scale {
            Some(s) if s.is_finite() => s.clamp(0.5, 1.0),
            _ => self.quality.render_scale(),
        }
    }

    /// Clamped RCAS sharpness in `[0.0, 1.0]`.
    pub fn clamped_sharpness(&self) -> f32 {
        if self.sharpness.is_finite() {
            self.sharpness.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Convert user sharpness (`0..=1`, higher = sharper) to AMD FSR 1.0 RCAS attenuation scale
    /// `exp2(-stops)` where `stops = (1 - sharpness) * 2.0` (`0.0` -> `0.0` bypass).
    pub fn rcas_sharp_scale(&self) -> f32 {
        let s = self.clamped_sharpness();
        if s <= 0.0 {
            0.0
        } else {
            let stops = (1.0 - s) * 2.0;
            (-stops).exp2()
        }
    }

    /// Translate this upscaler config into [`Temporal`] parameters when running WGSL FSR 2 / TAAU.
    pub fn temporal_params(&self) -> crate::Temporal {
        crate::Temporal {
            enabled: true,
            backend: crate::TemporalBackend::Wgsl,
            render_scale: self.effective_scale(),
            sharpness: self.clamped_sharpness(),
            ..crate::Temporal::default()
        }
    }
}

/// Shared render-graph frame inputs contract consumed by spatial and temporal upscaler backends.
#[derive(Clone, Copy)]
pub struct UpscaleFrameInputs<'a> {
    pub color: &'a w::TextureView,
    pub depth: Option<&'a w::TextureView>,
    pub depth_reversed: bool,
    pub motion: Option<&'a w::TextureView>,
    pub render_size: [u32; 2],
    pub output_size: [u32; 2],
    pub jitter_px: [f32; 2],
    pub sharpness: f32,
    pub reset: bool,
}

/// Apple MetalFX scaler mode for the macOS `wgpu-hal::api::Metal` interop seam.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetalFxScalerMode {
    /// `MTLFXSpatialScaler` (no depth/motion vectors required).
    Spatial,
    /// `MTLFXTemporalScaler` (requires single-sample color, depth, motion vectors, jitter).
    Temporal,
}

/// Compile-gated macOS MetalFX `wgpu-hal::api::Metal` seam declaration.
///
/// Actual `MetalFX.framework` dynamic bindings (`MTLFXSpatialScaler` / `MTLFXTemporalScaler`)
/// attach here once `objc2-metal-fx` is linked on macOS.
#[cfg(all(target_os = "macos", feature = "metalfx"))]
pub mod metalfx_seam {
    use super::*;

    /// Descriptor mirrored to `MTLFXSpatialScalerDescriptor` / `MTLFXTemporalScalerDescriptor`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct MetalFxDescriptor {
        pub mode: MetalFxScalerMode,
        pub input_size: [u32; 2],
        pub output_size: [u32; 2],
        pub depth_reversed: bool,
    }

    /// Returns whether `MetalFX.framework` scaler objects are linked in this build.
    pub const fn framework_linked() -> bool {
        false
    }
}

/// Host & adapter metadata used for pure-CPU and runtime upscaler capability probing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpscalerAdapterInfo {
    pub backend: w::Backend,
    pub vendor_id: u32,
    pub adapter_name: String,
    pub os: &'static str,
}

impl UpscalerAdapterInfo {
    pub fn from_wgpu(info: &w::AdapterInfo) -> Self {
        Self {
            backend: info.backend,
            vendor_id: info.vendor,
            adapter_name: info.name.clone(),
            os: std::env::consts::OS,
        }
    }

    pub const fn vendor_name(&self) -> &'static str {
        match self.vendor_id {
            VENDOR_NVIDIA => "nvidia",
            VENDOR_AMD => "amd",
            VENDOR_INTEL => "intel",
            VENDOR_APPLE => "apple",
            _ => "other",
        }
    }
}

/// Honest availability verdict for a specific [`UpscaleMode`] on a given adapter/OS/build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpscalerAvailability {
    Available,
    Unavailable(&'static str),
}

impl UpscalerAvailability {
    pub const fn is_available(self) -> bool {
        matches!(self, Self::Available)
    }

    pub const fn reason(self) -> Option<&'static str> {
        match self {
            Self::Available => None,
            Self::Unavailable(r) => Some(r),
        }
    }
}

/// Detailed capability and SDK hook status for one upscaler backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VendorHookProbe {
    pub mode: UpscaleMode,
    pub backend_supported: bool,
    pub vendor_supported: bool,
    pub feature_compiled: bool,
    pub sdk_env_var: Option<&'static str>,
    pub sdk_library_present: bool,
    pub availability: UpscalerAvailability,
    pub seam_notes: &'static str,
}

/// Complete vendor hook probe table for all upscalers on an adapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VendorUpscalerProbes {
    pub adapter: UpscalerAdapterInfo,
    pub fsr1: VendorHookProbe,
    pub fsr2: VendorHookProbe,
    pub dlss: VendorHookProbe,
    pub xess: VendorHookProbe,
    pub metalfx: VendorHookProbe,
}

impl VendorUpscalerProbes {
    pub fn get(&self, mode: UpscaleMode) -> Option<VendorHookProbe> {
        Some(match mode {
            UpscaleMode::Off => return None,
            UpscaleMode::Fsr1 => self.fsr1,
            UpscaleMode::Fsr2 => self.fsr2,
            UpscaleMode::Dlss => self.dlss,
            UpscaleMode::Xess => self.xess,
            UpscaleMode::MetalFx => self.metalfx,
        })
    }
}

/// Snapshot of every upscaler mode's availability on an adapter (for diagnostics and tests).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpscalerCapabilities {
    pub adapter: UpscalerAdapterInfo,
    pub fsr1: UpscalerAvailability,
    pub fsr2: UpscalerAvailability,
    pub dlss: UpscalerAvailability,
    pub xess: UpscalerAvailability,
    pub metalfx: UpscalerAvailability,
}

impl UpscalerCapabilities {
    pub fn get(&self, mode: UpscaleMode) -> UpscalerAvailability {
        match mode {
            UpscaleMode::Off => UpscalerAvailability::Available,
            UpscaleMode::Fsr1 => self.fsr1,
            UpscaleMode::Fsr2 => self.fsr2,
            UpscaleMode::Dlss => self.dlss,
            UpscaleMode::Xess => self.xess,
            UpscaleMode::MetalFx => self.metalfx,
        }
    }
}

fn sdk_library_in_env(env_var: &str, candidates: &[&str]) -> bool {
    let Some(dir) = std::env::var_os(env_var).filter(|v| !v.is_empty()) else {
        return false;
    };
    let root = Path::new(&dir);
    candidates.iter().any(|name| root.join(name).is_file())
}

fn is_active_compute_backend(backend: w::Backend) -> bool {
    matches!(
        backend,
        w::Backend::Dx12
            | w::Backend::Vulkan
            | w::Backend::Metal
            | w::Backend::Gl
            | w::Backend::BrowserWebGpu
    )
}

/// Probe structured backend/vendor/SDK hook status for every upscaler on `info`.
///
/// Never fakes native SDK availability when vendor hardware, OS backend, compile feature, or
/// external native libraries are absent.
pub fn probe_vendor_hooks(info: &UpscalerAdapterInfo) -> VendorUpscalerProbes {
    let compute_ok = is_active_compute_backend(info.backend);
    let dx12_or_vk = matches!(info.backend, w::Backend::Dx12 | w::Backend::Vulkan);
    let is_nvidia = info.vendor_id == VENDOR_NVIDIA;
    let is_mac_metal = info.os == "macos" && info.backend == w::Backend::Metal;

    let fsr1_avail = if compute_ok {
        UpscalerAvailability::Available
    } else {
        UpscalerAvailability::Unavailable("fsr1 requires an active wgpu compute backend")
    };
    let fsr2_avail = if compute_ok {
        UpscalerAvailability::Available
    } else {
        UpscalerAvailability::Unavailable("fsr2/taau requires an active wgpu backend")
    };

    let dlss_compiled = cfg!(feature = "dlss");
    let dlss_lib = sdk_library_in_env("AGF_DLSS_SDK_DIR", &["nvngx_dlss.dll", "libnvidia-ngx-dlss.so"]);
    let dlss_avail = if !dx12_or_vk {
        UpscalerAvailability::Unavailable("dlss requires DX12 or Vulkan backend")
    } else if !is_nvidia {
        UpscalerAvailability::Unavailable("dlss requires an NVIDIA GPU (vendor 0x10de)")
    } else if !dlss_compiled {
        UpscalerAvailability::Unavailable(
            "dlss native NGX DX12/Vulkan SDK hook not compiled in this build (enable feature `dlss` + external NVIDIA SDK)",
        )
    } else {
        UpscalerAvailability::Unavailable(
            "dlss native NGX DX12/Vulkan library not linked (external NVIDIA DLSS SDK required outside git)",
        )
    };

    let xess_compiled = cfg!(feature = "xess");
    let xess_lib = sdk_library_in_env("AGF_XESS_SDK_DIR", &["libxess.dll", "libxess.so"]);
    let xess_avail = if !dx12_or_vk {
        UpscalerAvailability::Unavailable("xess requires DX12 or Vulkan backend")
    } else if !xess_compiled {
        UpscalerAvailability::Unavailable(
            "xess native DX12/Vulkan SDK hook not compiled in this build (enable feature `xess` + external Intel XeSS SDK)",
        )
    } else {
        UpscalerAvailability::Unavailable(
            "xess native DX12/Vulkan library not linked (external Intel XeSS SDK required outside git)",
        )
    };

    let metalfx_compiled = cfg!(all(target_os = "macos", feature = "metalfx"));
    let metalfx_avail = if !is_mac_metal {
        UpscalerAvailability::Unavailable("metalfx requires macOS with Metal backend")
    } else if !metalfx_compiled {
        UpscalerAvailability::Unavailable(
            "metalfx native wgpu-hal Metal hook not compiled in this build (enable feature `metalfx` on macOS)",
        )
    } else {
        UpscalerAvailability::Unavailable(
            "metalfx MetalFX.framework Objective-C bindings pending link on macOS",
        )
    };

    VendorUpscalerProbes {
        adapter: info.clone(),
        fsr1: VendorHookProbe {
            mode: UpscaleMode::Fsr1,
            backend_supported: compute_ok,
            vendor_supported: true,
            feature_compiled: true,
            sdk_env_var: None,
            sdk_library_present: true,
            availability: fsr1_avail,
            seam_notes: "Pure WGSL compute EASU (12-tap anisotropic Lanczos2) + RCAS on all wgpu backends",
        },
        fsr2: VendorHookProbe {
            mode: UpscaleMode::Fsr2,
            backend_supported: compute_ok,
            vendor_supported: true,
            feature_compiled: true,
            sdk_env_var: None,
            sdk_library_present: true,
            availability: fsr2_avail,
            seam_notes: "Pure WGSL temporal AA upscaling (Halton jitter, depth+skinned MV, YCoCg variance clip, RCAS)",
        },
        dlss: VendorHookProbe {
            mode: UpscaleMode::Dlss,
            backend_supported: dx12_or_vk,
            vendor_supported: is_nvidia,
            feature_compiled: dlss_compiled,
            sdk_env_var: Some("AGF_DLSS_SDK_DIR"),
            sdk_library_present: dlss_lib,
            availability: dlss_avail,
            seam_notes: "NVIDIA NGX DX12/Vulkan wgpu-hal interop seam (external SDK strictly outside git)",
        },
        xess: VendorHookProbe {
            mode: UpscaleMode::Xess,
            backend_supported: dx12_or_vk,
            // XMX on Intel Arc (0x8086); DP4a fallback supports NVIDIA/AMD SM 6.4+ adapters.
            vendor_supported: matches!(
                info.vendor_id,
                VENDOR_INTEL | VENDOR_NVIDIA | VENDOR_AMD
            ),
            feature_compiled: xess_compiled,
            sdk_env_var: Some("AGF_XESS_SDK_DIR"),
            sdk_library_present: xess_lib,
            availability: xess_avail,
            seam_notes: "Intel XeSS DX12/Vulkan wgpu-hal interop seam (XMX on Intel Arc, DP4a on SM 6.4+ GPUs)",
        },
        metalfx: VendorHookProbe {
            mode: UpscaleMode::MetalFx,
            backend_supported: is_mac_metal,
            vendor_supported: is_mac_metal,
            feature_compiled: metalfx_compiled,
            sdk_env_var: None,
            sdk_library_present: false,
            availability: metalfx_avail,
            seam_notes: "macOS MetalFX.framework spatial/temporal scaler seam via wgpu-hal::api::Metal",
        },
    }
}

/// Probe whether `mode` can genuinely execute on `info` in this build.
pub fn probe_upscaler(mode: UpscaleMode, info: &UpscalerAdapterInfo) -> UpscalerAvailability {
    if mode == UpscaleMode::Off {
        return UpscalerAvailability::Available;
    }
    probe_vendor_hooks(info)
        .get(mode)
        .map_or(UpscalerAvailability::Available, |p| p.availability)
}

/// Probe all upscaler backends on `info`.
pub fn probe_all_upscalers(info: &UpscalerAdapterInfo) -> UpscalerCapabilities {
    let probes = probe_vendor_hooks(info);
    UpscalerCapabilities {
        adapter: probes.adapter,
        fsr1: probes.fsr1.availability,
        fsr2: probes.fsr2.availability,
        dlss: probes.dlss.availability,
        xess: probes.xess.availability,
        metalfx: probes.metalfx.availability,
    }
}

/// Result of resolving an [`UpscaleConfig`] against an adapter under its [`UpscaleFallback`] policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedUpscaler {
    pub requested: UpscaleMode,
    pub active: UpscaleMode,
    pub availability: UpscalerAvailability,
    pub fallback_reason: Option<&'static str>,
}

/// Resolve `cfg` on `info`. Under [`UpscaleFallback::Strict`], an unavailable backend returns
/// `Err` rather than silently substituting another path.
pub fn resolve_upscaler(
    cfg: &UpscaleConfig,
    info: &UpscalerAdapterInfo,
) -> Result<ResolvedUpscaler> {
    let availability = probe_upscaler(cfg.mode, info);
    match availability {
        UpscalerAvailability::Available => Ok(ResolvedUpscaler {
            requested: cfg.mode,
            active: cfg.mode,
            availability,
            fallback_reason: None,
        }),
        UpscalerAvailability::Unavailable(reason) => match cfg.fallback {
            UpscaleFallback::Strict => anyhow::bail!(
                "upscaler `{}` unavailable on {} ({:?}, vendor {}): {reason}",
                cfg.mode.name(),
                info.adapter_name,
                info.backend,
                info.vendor_name()
            ),
            UpscaleFallback::Fsr2 => {
                let fsr2_avail = probe_upscaler(UpscaleMode::Fsr2, info);
                ensure!(
                    fsr2_avail.is_available(),
                    "upscaler fallback `fsr2` unavailable: {}",
                    fsr2_avail.reason().unwrap_or("unknown")
                );
                Ok(ResolvedUpscaler {
                    requested: cfg.mode,
                    active: UpscaleMode::Fsr2,
                    availability,
                    fallback_reason: Some(reason),
                })
            }
            UpscaleFallback::Fsr1 => {
                let fsr_avail = probe_upscaler(UpscaleMode::Fsr1, info);
                ensure!(
                    fsr_avail.is_available(),
                    "upscaler fallback `fsr1` unavailable: {}",
                    fsr_avail.reason().unwrap_or("unknown")
                );
                Ok(ResolvedUpscaler {
                    requested: cfg.mode,
                    active: UpscaleMode::Fsr1,
                    availability,
                    fallback_reason: Some(reason),
                })
            }
            UpscaleFallback::Off => Ok(ResolvedUpscaler {
                requested: cfg.mode,
                active: UpscaleMode::Off,
                availability,
                fallback_reason: Some(reason),
            }),
        },
    }
}

/// Execution-path record for the upscaler stage (separate from requested `render_profile`).
#[derive(Clone, Debug, PartialEq)]
pub struct UpscaleStatus {
    pub requested: UpscaleMode,
    pub active: UpscaleMode,
    pub quality: UpscaleQuality,
    pub fallback_reason: Option<&'static str>,
    pub render_scale: f32,
    pub render_size: [u32; 2],
    pub output_size: [u32; 2],
    pub sharpness: f32,
    pub mip_bias: f32,
    pub pipelines_created: u64,
    /// Accumulated temporal history frames (`0` for spatial modes such as `Fsr1` or `Off`).
    pub history_frames: u64,
    /// Halton jitter phase count (`0` for spatial modes such as `Fsr1` or `Off`).
    pub jitter_phases: u32,
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Fsr1ParamsGpu {
    sizes: [u32; 4],
    scale_sharp: [f32; 4],
}
const _: () = assert!(size_of::<Fsr1ParamsGpu>() == 32);

/// Counted pipeline creation helper for upscaler passes (keeps lazy-zero assertions exact).
trait UpscalePipelineDeviceExt {
    fn create_counted_upscale_compute_pipeline(
        &self,
        desc: &w::ComputePipelineDescriptor<'_>,
        counter: &AtomicU64,
    ) -> w::ComputePipeline;
}

impl UpscalePipelineDeviceExt for w::Device {
    fn create_counted_upscale_compute_pipeline(
        &self,
        desc: &w::ComputePipelineDescriptor<'_>,
        counter: &AtomicU64,
    ) -> w::ComputePipeline {
        let pipe = self.create_compute_pipeline(desc);
        counter.fetch_add(1, Ordering::Relaxed);
        pipe
    }
}

struct Fsr1Pipelines {
    easu: w::ComputePipeline,
    rcas: w::ComputePipeline,
}

struct Fsr1Targets {
    output: [u32; 2],
    easu_out: w::TextureView,
    resolved: w::TextureView,
    display: [w::BindGroup; 2],
}

/// Lazy WGSL FSR 1.0 (EASU + RCAS) compute upscaler stage.
///
/// Allocates no compute pipelines and no output-resolution textures until [`UpscaleMode::Fsr1`]
/// actually encodes a frame.
pub(crate) struct UpscalerPass {
    cold_cache: Option<w::PipelineCache>,
    bind_group_layout: w::BindGroupLayout,
    uniform: w::Buffer,
    pipelines: Option<Fsr1Pipelines>,
    targets: Option<Fsr1Targets>,
    pipelines_created: AtomicU64,
    /// Bumped whenever `resolved` is re-allocated so downstream post bind groups refresh.
    pub generation: u64,
}

impl UpscalerPass {
    pub fn new(d: &w::Device, cache: Option<&w::PipelineCache>) -> Self {
        let bind_group_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("fsr1 layout"),
            entries: &[
                w::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: w::ShaderStages::COMPUTE,
                    ty: w::BindingType::Buffer {
                        ty: w::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                w::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: w::ShaderStages::COMPUTE,
                    ty: w::BindingType::Texture {
                        sample_type: w::TextureSampleType::Float { filterable: false },
                        view_dimension: w::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                w::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: w::ShaderStages::COMPUTE,
                    ty: w::BindingType::StorageTexture {
                        access: w::StorageTextureAccess::WriteOnly,
                        format: LINEAR,
                        view_dimension: w::TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });
        let uniform = d.create_buffer(&w::BufferDescriptor {
            label: Some("fsr1 params"),
            size: size_of::<Fsr1ParamsGpu>() as u64,
            usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            cold_cache: cache.cloned(),
            bind_group_layout,
            uniform,
            pipelines: None,
            targets: None,
            pipelines_created: AtomicU64::new(0),
            generation: 0,
        }
    }

    /// Total compute pipelines created by this pass (strictly 0 while disabled).
    pub fn pipelines_created(&self) -> u64 {
        self.pipelines_created.load(Ordering::Relaxed)
    }

    pub fn resolved(&self) -> Option<&w::TextureView> {
        self.targets.as_ref().map(|t| &t.resolved)
    }

    pub fn display_source(&self, index: usize) -> Option<&w::BindGroup> {
        self.targets.as_ref().map(|t| &t.display[index])
    }

    /// Stateless spatial upscaler: targets are fully overwritten on every encode.
    pub fn reset_for_new_request(&mut self) {}

    fn build_pipelines(
        &mut self,
        d: &w::Device,
        module: &w::ShaderModule,
        cache: Option<&w::PipelineCache>,
    ) {
        let layout = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("fsr1 pipeline layout"),
            bind_group_layouts: &[Some(&self.bind_group_layout)],
            immediate_size: 0,
        });
        let make = |label: &str, entry: &str| {
            d.create_counted_upscale_compute_pipeline(
                &w::ComputePipelineDescriptor {
                    label: Some(label),
                    layout: Some(&layout),
                    module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    cache,
                },
                &self.pipelines_created,
            )
        };
        self.pipelines = Some(Fsr1Pipelines {
            easu: make("fsr1 easu", "easu_main"),
            rcas: make("fsr1 rcas", "rcas_main"),
        });
    }

    fn ensure_pipelines(&mut self, d: &w::Device) {
        if self.pipelines.is_some() {
            return;
        }
        let module = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("fsr1"),
            source: w::ShaderSource::Wgsl(
                crate::shader_hot::cold_source(crate::shader_hot::ShaderUnit::Fsr1)
                    .into_single_source()
                    .into(),
            ),
        });
        let cache = self.cold_cache.clone();
        self.build_pipelines(d, &module, cache.as_ref());
    }

    #[cfg(feature = "shader-hot")]
    pub fn rebuild_pipelines(
        &mut self,
        d: &w::Device,
        module: &w::ShaderModule,
        cache: Option<&w::PipelineCache>,
    ) {
        self.build_pipelines(d, module, cache);
    }

    #[cfg(feature = "shader-hot")]
    pub fn invalidate_targets(&mut self) {
        self.targets = None;
        self.generation = self.generation.wrapping_add(1);
    }

    fn ensure_targets(
        &mut self,
        d: &w::Device,
        output: [u32; 2],
        display: &[w::RenderPipeline; 2],
    ) {
        if self.targets.as_ref().is_some_and(|t| t.output == output) {
            return;
        }
        let easu_out = texture(
            d,
            output,
            LINEAR,
            Usage::STORAGE_BINDING | Usage::TEXTURE_BINDING,
            "fsr1 easu out",
        )
        .create_view(&Default::default());
        let resolved = texture(
            d,
            output,
            LINEAR,
            Usage::STORAGE_BINDING | Usage::TEXTURE_BINDING | Usage::COPY_SRC,
            "fsr1 resolved",
        )
        .create_view(&Default::default());
        let display = display
            .each_ref()
            .map(|p| bind(d, p, w::BindingResource::TextureView(&resolved)));
        self.targets = Some(Fsr1Targets {
            output,
            easu_out,
            resolved,
            display,
        });
        self.generation = self.generation.wrapping_add(1);
    }

    fn bind_group(
        &self,
        d: &w::Device,
        label: &str,
        src: &w::TextureView,
        dst: &w::TextureView,
    ) -> w::BindGroup {
        d.create_bind_group(&w::BindGroupDescriptor {
            label: Some(label),
            layout: &self.bind_group_layout,
            entries: &[
                w::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 1,
                    resource: w::BindingResource::TextureView(src),
                },
                w::BindGroupEntry {
                    binding: 2,
                    resource: w::BindingResource::TextureView(dst),
                },
            ],
        })
    }

    /// Encode FSR 1.0 EASU (`render` -> `output`) followed by RCAS (`output` -> `resolved`).
    #[allow(clippy::too_many_arguments)]
    pub fn encode_fsr1(
        &mut self,
        d: &w::Device,
        q: &w::Queue,
        enc: &mut w::CommandEncoder,
        cfg: &UpscaleConfig,
        src: &w::TextureView,
        render: [u32; 2],
        output: [u32; 2],
        display: &[w::RenderPipeline; 2],
        profiler: Option<&mut timing::PassProfiler>,
    ) {
        if render[0] == 0 || render[1] == 0 || output[0] == 0 || output[1] == 0 {
            return;
        }
        self.ensure_pipelines(d);
        self.ensure_targets(d, output, display);

        let gpu = Fsr1ParamsGpu {
            sizes: [render[0], render[1], output[0], output[1]],
            scale_sharp: [
                render[0] as f32 / output[0] as f32,
                render[1] as f32 / output[1] as f32,
                cfg.rcas_sharp_scale(),
                0.0,
            ],
        };
        q.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&gpu));

        let targets = self.targets.as_ref().unwrap();
        let easu_bg = self.bind_group(d, "fsr1 easu bg", src, &targets.easu_out);
        let rcas_bg = self.bind_group(d, "fsr1 rcas bg", &targets.easu_out, &targets.resolved);
        let pipes = self.pipelines.as_ref().unwrap();
        let gx = output[0].div_ceil(8);
        let gy = output[1].div_ceil(8);

        let (scope, profiler) = match profiler {
            Some(p) => {
                let s = p.scope("fsr1");
                (s, Some(&*p))
            }
            None => (None, None),
        };
        let mut pass = enc.begin_compute_pass(&w::ComputePassDescriptor {
            label: Some("fsr1 easu+rcas"),
            timestamp_writes: profiler.and_then(|p| p.compute_writes(scope)),
        });
        pass.set_pipeline(&pipes.easu);
        pass.set_bind_group(0, &easu_bg, &[]);
        pass.dispatch_workgroups(gx, gy, 1);

        pass.set_pipeline(&pipes.rcas);
        pass.set_bind_group(0, &rcas_bg, &[]);
        pass.dispatch_workgroups(gx, gy, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(backend: w::Backend, vendor_id: u32, os: &'static str, name: &str) -> UpscalerAdapterInfo {
        UpscalerAdapterInfo {
            backend,
            vendor_id,
            adapter_name: name.to_owned(),
            os,
        }
    }

    #[test]
    fn upscale_config_defaults_off_and_presets_match_render_scales() {
        let def = UpscaleConfig::default();
        assert_eq!(def.mode, UpscaleMode::Off);
        assert!(!def.mode.is_enabled());
        assert_eq!(def.quality, UpscaleQuality::Quality);
        assert_eq!(def.fallback, UpscaleFallback::Strict);
        assert!((def.effective_scale() - 0.67).abs() < 1e-6);
        assert!((def.rcas_sharp_scale() - 0.5).abs() < 1e-5);

        assert_eq!(UpscaleQuality::Native.render_scale(), 1.0);
        assert_eq!(UpscaleQuality::UltraQuality.render_scale(), 0.77);
        assert_eq!(UpscaleQuality::Quality.render_scale(), 0.67);
        assert_eq!(UpscaleQuality::Balanced.render_scale(), 0.59);
        assert_eq!(UpscaleQuality::Performance.render_scale(), 0.50);

        for mode in UpscaleMode::ALL {
            assert_eq!(UpscaleMode::parse(mode.name()).unwrap(), mode);
        }
        for quality in UpscaleQuality::ALL {
            assert_eq!(UpscaleQuality::parse(quality.name()).unwrap(), quality);
        }
        for fb in [
            UpscaleFallback::Strict,
            UpscaleFallback::Fsr2,
            UpscaleFallback::Fsr1,
            UpscaleFallback::Off,
        ] {
            assert_eq!(UpscaleFallback::parse(fb.name()).unwrap(), fb);
        }
        assert!(UpscaleMode::parse("FSR1").is_err());
        assert!(UpscaleQuality::parse("extreme").is_err());
        assert!(UpscaleFallback::parse("silent").is_err());

        let fsr2 = UpscaleConfig::fsr2(UpscaleQuality::Balanced);
        assert!(fsr2.mode.is_temporal());
        let tp = fsr2.temporal_params();
        assert!(tp.enabled);
        assert_eq!(tp.backend, crate::TemporalBackend::Wgsl);
        assert!((tp.render_scale - 0.59).abs() < 1e-6);

        let zero_sharp = UpscaleConfig {
            sharpness: 0.0,
            ..UpscaleConfig::fsr1(UpscaleQuality::Balanced)
        };
        assert_eq!(zero_sharp.rcas_sharp_scale(), 0.0);
        let max_sharp = UpscaleConfig { sharpness: 1.0, ..zero_sharp };
        assert!((max_sharp.rcas_sharp_scale() - 1.0).abs() < 1e-6);
        let override_scale = UpscaleConfig { render_scale: Some(0.2), ..zero_sharp };
        assert_eq!(override_scale.effective_scale(), 0.5);
    }

    #[test]
    fn capability_probes_and_vendor_hooks_report_honestly_across_platforms() {
        // Linux Vulkan NVIDIA RTX 3090: FSR1 + FSR2/TAAU available; DLSS/XeSS/MetalFX never faked.
        let linux_rtx = info(w::Backend::Vulkan, VENDOR_NVIDIA, "linux", "NVIDIA GeForce RTX 3090");
        let probes = probe_vendor_hooks(&linux_rtx);
        assert_eq!(probes.fsr1.availability, UpscalerAvailability::Available);
        assert_eq!(probes.fsr2.availability, UpscalerAvailability::Available);
        assert!(probes.dlss.backend_supported && probes.dlss.vendor_supported);
        assert!(!probes.dlss.availability.is_available());
        assert!(probes.dlss.availability.reason().unwrap().contains("NGX"));
        assert!(probes.xess.backend_supported && probes.xess.vendor_supported);
        assert!(!probes.xess.availability.is_available());
        assert!(probes.xess.availability.reason().unwrap().contains("XeSS"));
        assert!(!probes.metalfx.backend_supported);
        assert!(!probes.metalfx.availability.is_available());
        assert!(probes.metalfx.availability.reason().unwrap().contains("macOS"));

        // Windows DX12 AMD GPU: FSR1 & FSR2 available; DLSS reports NVIDIA requirement.
        let win_amd = info(w::Backend::Dx12, VENDOR_AMD, "windows", "AMD Radeon RX 7900 XTX");
        let amd_probes = probe_vendor_hooks(&win_amd);
        assert_eq!(amd_probes.fsr1.availability, UpscalerAvailability::Available);
        assert_eq!(amd_probes.fsr2.availability, UpscalerAvailability::Available);
        assert!(!amd_probes.dlss.vendor_supported);
        assert!(amd_probes.dlss.availability.reason().unwrap().contains("NVIDIA"));

        // Windows DX12 Intel Arc GPU: XeSS reports backend & vendor supported, SDK not linked.
        let win_intel = info(w::Backend::Dx12, VENDOR_INTEL, "windows", "Intel Arc A770");
        let intel_probes = probe_vendor_hooks(&win_intel);
        assert!(intel_probes.xess.backend_supported && intel_probes.xess.vendor_supported);
        assert!(!intel_probes.xess.availability.is_available());

        // macOS Metal Apple Silicon: FSR1 & FSR2 available; DLSS/XeSS report DX12/Vulkan requirement;
        // MetalFX reports macOS+Metal supported but native link unavailable.
        let mac_apple = info(w::Backend::Metal, VENDOR_APPLE, "macos", "Apple M3 Max");
        let mac_probes = probe_vendor_hooks(&mac_apple);
        assert_eq!(mac_probes.fsr1.availability, UpscalerAvailability::Available);
        assert_eq!(mac_probes.fsr2.availability, UpscalerAvailability::Available);
        assert!(mac_probes.dlss.availability.reason().unwrap().contains("DX12 or Vulkan"));
        assert!(mac_probes.xess.availability.reason().unwrap().contains("DX12 or Vulkan"));
        assert!(mac_probes.metalfx.backend_supported && mac_probes.metalfx.vendor_supported);
        assert!(!mac_probes.metalfx.availability.is_available());
    }

    #[test]
    fn fallback_policy_strict_never_silently_substitutes() {
        let linux_rtx = info(w::Backend::Vulkan, VENDOR_NVIDIA, "linux", "NVIDIA GeForce RTX 3090");

        // Strict policy rejects unavailable native vendor backends explicitly.
        for mode in [UpscaleMode::Dlss, UpscaleMode::Xess, UpscaleMode::MetalFx] {
            let strict_cfg = UpscaleConfig {
                mode,
                fallback: UpscaleFallback::Strict,
                ..UpscaleConfig::default()
            };
            assert!(
                resolve_upscaler(&strict_cfg, &linux_rtx).is_err(),
                "Strict policy must fail for unavailable `{}`",
                mode.name()
            );

            // Explicit Fsr2 fallback activates temporal Fsr2 and preserves fallback_reason.
            let fb_fsr2 = UpscaleConfig {
                mode,
                fallback: UpscaleFallback::Fsr2,
                ..UpscaleConfig::default()
            };
            let resolved_fsr2 = resolve_upscaler(&fb_fsr2, &linux_rtx).unwrap();
            assert_eq!(resolved_fsr2.requested, mode);
            assert_eq!(resolved_fsr2.active, UpscaleMode::Fsr2);
            assert!(resolved_fsr2.fallback_reason.is_some());

            // Explicit Fsr1 fallback activates spatial Fsr1 and preserves fallback_reason.
            let fb_fsr1 = UpscaleConfig {
                mode,
                fallback: UpscaleFallback::Fsr1,
                ..UpscaleConfig::default()
            };
            let resolved_fsr1 = resolve_upscaler(&fb_fsr1, &linux_rtx).unwrap();
            assert_eq!(resolved_fsr1.requested, mode);
            assert_eq!(resolved_fsr1.active, UpscaleMode::Fsr1);
            assert!(resolved_fsr1.fallback_reason.is_some());

            // Explicit Off fallback disables upscaling and preserves fallback_reason.
            let fb_off = UpscaleConfig {
                mode,
                fallback: UpscaleFallback::Off,
                ..UpscaleConfig::default()
            };
            let resolved_off = resolve_upscaler(&fb_off, &linux_rtx).unwrap();
            assert_eq!(resolved_off.requested, mode);
            assert_eq!(resolved_off.active, UpscaleMode::Off);
            assert!(resolved_off.fallback_reason.is_some());
        }

        // Available WGSL backends resolve cleanly with no fallback reason.
        for cfg in [
            UpscaleConfig::fsr1(UpscaleQuality::Quality),
            UpscaleConfig::fsr2(UpscaleQuality::Quality),
        ] {
            let resolved = resolve_upscaler(&cfg, &linux_rtx).unwrap();
            assert_eq!(resolved.active, cfg.mode);
            assert_eq!(resolved.fallback_reason, None);
        }
    }

    #[test]
    fn fsr1_shader_validates_and_uses_only_its_compute_bindings() {
        let module = w::naga::front::wgsl::parse_str(include_str!("fsr1.wgsl")).unwrap();
        let mut validator = w::naga::valid::Validator::new(
            w::naga::valid::ValidationFlags::all(),
            w::naga::valid::Capabilities::all(),
        );
        validator.validate(&module).unwrap();
        let mut bindings: Vec<_> = module
            .global_variables
            .iter()
            .filter_map(|(_, var)| var.binding.map(|b| (b.group, b.binding)))
            .collect();
        bindings.sort_unstable();
        assert_eq!(bindings, [(0, 0), (0, 1), (0, 2)]);
        let entries: Vec<&str> = module.entry_points.iter().map(|e| e.name.as_str()).collect();
        assert!(entries.contains(&"easu_main"));
        assert!(entries.contains(&"rcas_main"));
    }
}
