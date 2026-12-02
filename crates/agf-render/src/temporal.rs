//! Temporal resolve / upscale stage (ADR-019, docs/08 §8.3c).
//!
//! One interface ([`Temporal`] data in, a resolved output-resolution HDR image out) with
//! pluggable backends. This build implements the WGSL backend (TAA at 100 % render scale,
//! TAAU below); MetalFX (R-5b) and DLSS (R-5c) are recognised names that fall back to WGSL
//! with the reason recorded in [`TemporalStatus`]. Everything defaults to off: a renderer that
//! never enables it renders exactly as before.
//!
//! Shared inputs: Halton(2,3) sub-pixel jitter on the projection, the jittered single-sample
//! prepass depth (current and previous frame) for camera-reprojection motion and disocclusion,
//! render scale separate from output size with mip LOD bias `log2(scale)`.
use super::*;
use glam::{Mat4, Vec3, Vec4};

/// Render scales the stage is tuned and tested for (fraction of output size per axis).
pub const RENDER_SCALES: [f32; 5] = [0.5, 0.59, 0.67, 0.77, 1.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemporalBackend {
    /// Portable WGSL TAA/TAAU (reference path; all pixel tests and baselines use it).
    Wgsl,
    /// MetalFX temporal upscaler (R-5b, not in this build).
    MetalFx,
    /// NVIDIA DLSS (R-5c, deferred; proprietary SDK, not in this build).
    Dlss,
}
impl TemporalBackend {
    pub fn name(self) -> &'static str {
        match self {
            Self::Wgsl => "wgsl",
            Self::MetalFx => "metalfx",
            Self::Dlss => "dlss",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "wgsl" => Some(Self::Wgsl),
            "metalfx" => Some(Self::MetalFx),
            "dlss" => Some(Self::Dlss),
            _ => None,
        }
    }
    /// Whether this build can run the backend on the current device; `Err` carries the reason.
    fn available(self) -> std::result::Result<(), &'static str> {
        match self {
            Self::Wgsl => Ok(()),
            Self::MetalFx => Err("metalfx backend not built (R-5b)"),
            Self::Dlss => Err("dlss backend not built (R-5c, needs NVIDIA SDK)"),
        }
    }
}

/// Temporal stage settings (data; see docs/08 §8.3c). Default: off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Temporal {
    pub enabled: bool,
    /// Requested backend; unavailable backends fall back to [`TemporalBackend::Wgsl`].
    pub backend: TemporalBackend,
    /// Render resolution / output resolution per axis, clamped to 0.5..=1.
    pub render_scale: f32,
    /// Lower bound of the per-frame current-sample weight (exponential history after warm-up).
    pub history_blend: f32,
    /// Variance-clip box half-size in standard deviations.
    pub clip_gamma: f32,
    /// RCAS sharpening strength 0..1 (0 = none).
    pub sharpness: f32,
    /// At 1x MSAA, dither alpha-tested foliage around its cutoff per frame (hashed alpha) so the
    /// history resolves soft edges; ignored when the renderer is multisampled (A2C is used).
    pub hashed_alpha: bool,
    /// An eye jump larger than this between frames is a camera cut (history reset).
    pub cut_distance_m: f32,
    /// A view-direction change larger than this between frames is a camera cut.
    pub cut_angle_deg: f32,
    /// Current-sample weight floor where the reprojected surface was not visible last frame.
    pub disocclusion_blend: f32,
}
impl Default for Temporal {
    fn default() -> Self {
        Self {
            enabled: false,
            backend: TemporalBackend::Wgsl,
            render_scale: 1.0,
            history_blend: 0.1,
            clip_gamma: 1.25,
            sharpness: 0.35,
            hashed_alpha: true,
            cut_distance_m: 3.0,
            cut_angle_deg: 20.0,
            disocclusion_blend: 0.5,
        }
    }
}
impl Temporal {
    /// WGSL TAA (scale 1) or TAAU (scale < 1) with default parameters.
    pub fn wgsl(render_scale: f32) -> Self {
        Self {
            enabled: true,
            render_scale,
            ..Self::default()
        }
    }
    pub fn scale(&self) -> f32 {
        if self.render_scale.is_finite() {
            self.render_scale.clamp(0.5, 1.0)
        } else {
            1.0
        }
    }
}

/// What actually ran (render_profile vs execution_path are recorded separately by callers).
#[derive(Clone, Debug, PartialEq)]
pub struct TemporalStatus {
    pub requested: TemporalBackend,
    pub backend: TemporalBackend,
    pub fallback_reason: Option<&'static str>,
    pub render_scale: f32,
    pub render_size: [u32; 2],
    pub output_size: [u32; 2],
    pub msaa_samples: u32,
    pub hashed_alpha: bool,
    pub mip_bias: f32,
    pub jitter_phases: u32,
    /// Frames resolved since the last history reset.
    pub history_frames: u64,
}

/// Radical inverse of `index` in `base` (Halton sequence element, `index >= 1`).
pub fn halton(index: u32, base: u32) -> f32 {
    let mut f = 1.0f32;
    let mut r = 0.0f32;
    let mut i = index;
    while i > 0 {
        f /= base as f32;
        r += f * (i % base) as f32;
        i /= base;
    }
    r
}

/// Jitter sequence length: 8 phases at 100 %, more below so every output pixel is covered
/// (≈ 8 / scale², clamped to 8..=32).
pub fn jitter_phases(scale: f32) -> u32 {
    ((8.0 / (scale * scale)).ceil() as u32).clamp(8, 32)
}

/// Sub-pixel jitter of frame `frame` in render pixels (+x right, +y down), in [-0.5, 0.5).
pub fn jitter(frame: u64, phases: u32) -> [f32; 2] {
    let i = (frame % u64::from(phases.max(1))) as u32 + 1;
    [halton(i, 2) - 0.5, halton(i, 3) - 0.5]
}

/// Shift a view-projection by `jitter_px` render pixels (works for perspective and ortho).
pub fn jittered(m: Mat4, jitter_px: [f32; 2], size: [u32; 2]) -> Mat4 {
    let dx = 2.0 * jitter_px[0] / size[0] as f32;
    let dy = -2.0 * jitter_px[1] / size[1] as f32;
    Mat4::from_cols(Vec4::X, Vec4::Y, Vec4::Z, Vec4::new(dx, dy, 0.0, 1.0)) * m
}

/// Render-target size for an output size at `scale` (rounded, at least 1, at most output).
pub fn render_size(output: [u32; 2], scale: f32) -> [u32; 2] {
    output.map(|v| ((v as f32 * scale).round() as u32).clamp(1, v.max(1)))
}

/// Texture LOD bias matching the render scale (negative below 100 %).
pub fn mip_bias(scale: f32) -> f32 {
    scale.log2()
}

/// Screen uv (0..1, y down) of world point `p` under `m`, or None behind the eye.
pub fn project_uv(m: Mat4, p: Vec3) -> Option<[f32; 2]> {
    let c = m * p.extend(1.0);
    (c.w > 1e-6).then(|| {
        let n = c.truncate() / c.w;
        [n.x * 0.5 + 0.5, 0.5 - n.y * 0.5]
    })
}

/// CPU oracle of the shader's camera reprojection: the render texel `texel` (render size
/// `size`, current jitter `jit`) holds depth `depth`; returns (current unjittered uv, previous
/// uv) of the surface point. Motion vector = current - previous.
pub fn reproject(
    cur_inv_jit: Mat4,
    prev_vp: Mat4,
    texel: [u32; 2],
    depth: f32,
    size: [u32; 2],
    jit: [f32; 2],
) -> Option<([f32; 2], [f32; 2])> {
    let uv = [
        (texel[0] as f32 + 0.5) / size[0] as f32,
        (texel[1] as f32 + 0.5) / size[1] as f32,
    ];
    let h = cur_inv_jit * Vec4::new(uv[0] * 2.0 - 1.0, 1.0 - uv[1] * 2.0, depth, 1.0);
    let world = h.truncate() / h.w;
    let cur = [
        (texel[0] as f32 + 0.5 - jit[0]) / size[0] as f32,
        (texel[1] as f32 + 0.5 - jit[1]) / size[1] as f32,
    ];
    Some((cur, project_uv(prev_vp, world)?))
}

/// Camera cut test between two frames (eye jump or view-direction change).
pub fn is_cut(prev: (Vec3, Vec3), cur: (Vec3, Vec3), cfg: &Temporal) -> bool {
    let moved = prev.0.distance(cur.0) > cfg.cut_distance_m;
    let cos = prev.1.normalize_or_zero().dot(cur.1.normalize_or_zero());
    moved || cos < cfg.cut_angle_deg.to_radians().cos()
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Pod, Zeroable)]
struct TemporalGpu {
    cur_inv_jit: [f32; 16],
    prev_vp: [f32; 16],
    prev_inv_jit: [f32; 16],
    eye: [f32; 4],
    sizes: [f32; 4],
    jitter: [f32; 4],
    params: [f32; 4],
    sharpen: [f32; 4],
}
const _: () = assert!(size_of::<TemporalGpu>() == 272);

/// Per-frame camera data the stage needs from the renderer.
#[derive(Clone, Copy)]
pub(crate) struct FrameCamera {
    pub unjittered: Mat4,
    pub jittered: Mat4,
    pub eye: Vec3,
    pub forward: Vec3,
    pub perspective: bool,
}

struct Resources {
    render: [u32; 2],
    output: [u32; 2],
    history: [w::TextureView; 2],
    resolved: w::TextureView,
    prev_depth: w::Texture,
    prev_depth_view: w::TextureView,
    display: [w::BindGroup; 2],
}

pub(crate) struct TemporalPass {
    resolve_pipe: w::RenderPipeline,
    rcas_pipe: w::RenderPipeline,
    sampler: w::Sampler,
    uniform: w::Buffer,
    res: Option<Resources>,
    /// 1x1 zero velocity bound when no motion target was written.
    no_motion: w::TextureView,
    /// Frames resolved since construction (drives the jitter phase).
    pub frame: u64,
    history_frames: u64,
    prev: Option<FrameCamera>,
    prev_jitter: [f32; 2],
    force_reset: bool,
    /// Bumped whenever the resolved view is re-created (post bind groups must follow).
    pub generation: u64,
}

impl TemporalPass {
    pub fn new(d: &w::Device, cache: Option<&w::PipelineCache>) -> Self {
        let module = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("temporal resolve"),
            source: w::ShaderSource::Wgsl(
                crate::shader_hot::cold_source(crate::shader_hot::ShaderUnit::Temporal)
                    .into_single_source()
                    .into(),
            ),
        });
        let pipe = |entry: &str| {
            d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
                label: Some(entry),
                layout: None,
                vertex: w::VertexState {
                    module: &module,
                    entry_point: Some("vs_fullscreen"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(w::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(w::ColorTargetState {
                        format: LINEAR,
                        blend: None,
                        write_mask: w::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache,
            })
        };
        Self {
            resolve_pipe: pipe("resolve"),
            rcas_pipe: pipe("rcas"),
            sampler: d.create_sampler(&w::SamplerDescriptor {
                label: Some("temporal history"),
                address_mode_u: w::AddressMode::ClampToEdge,
                address_mode_v: w::AddressMode::ClampToEdge,
                mag_filter: w::FilterMode::Linear,
                min_filter: w::FilterMode::Linear,
                ..Default::default()
            }),
            uniform: d.create_buffer(&w::BufferDescriptor {
                label: Some("temporal uniform"),
                size: size_of::<TemporalGpu>() as u64,
                usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            no_motion: {
                let t = d.create_texture(&w::TextureDescriptor {
                    label: Some("temporal no motion"),
                    size: w::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: w::TextureDimension::D2,
                    format: w::TextureFormat::Rgba16Float,
                    usage: w::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                });
                t.create_view(&Default::default())
            },
            res: None,
            frame: 0,
            history_frames: 0,
            prev: None,
            prev_jitter: [0.0; 2],
            force_reset: true,
            generation: 0,
        }
    }

    /// Drop the history: the next resolved frame uses only the current samples.
    pub fn reset(&mut self) {
        self.force_reset = true;
    }

    /// Reset frame/jitter counters and history for a brand-new resident request so the resolved
    /// frame matches a freshly constructed [`Renderer`] bit-for-bit.
    pub fn reset_for_new_request(&mut self) {
        self.frame = 0;
        self.history_frames = 0;
        self.prev = None;
        self.prev_jitter = [0.0; 2];
        self.force_reset = true;
    }

    #[cfg(feature = "shader-hot")]
    pub fn rebuild_pipelines(
        &mut self,
        d: &w::Device,
        module: &w::ShaderModule,
        cache: Option<&w::PipelineCache>,
    ) {
        let pipe = |entry: &str| {
            d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
                label: Some(entry),
                layout: None,
                vertex: w::VertexState {
                    module,
                    entry_point: Some("vs_fullscreen"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(w::FragmentState {
                    module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(w::ColorTargetState {
                        format: LINEAR,
                        blend: None,
                        write_mask: w::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache,
            })
        };
        self.resolve_pipe = pipe("resolve");
        self.rcas_pipe = pipe("rcas");
        self.res = None;
        self.reset();
        self.generation = self.generation.wrapping_add(1);
    }

    /// Jitter for the frame about to be drawn.
    pub fn current_jitter(&self, scale: f32) -> [f32; 2] {
        jitter(self.frame, jitter_phases(scale))
    }

    pub fn history_frames(&self) -> u64 {
        self.history_frames
    }

    /// Allocate output-size history/resolved and render-size previous depth.
    pub fn ensure(
        &mut self,
        d: &w::Device,
        render: [u32; 2],
        output: [u32; 2],
        display: &[w::RenderPipeline; 2],
    ) {
        if self
            .res
            .as_ref()
            .is_some_and(|r| r.render == render && r.output == output)
        {
            return;
        }
        let rt = Usage::RENDER_ATTACHMENT | Usage::TEXTURE_BINDING;
        let view = |label| texture(d, output, LINEAR, rt, label).create_view(&Default::default());
        let history = [view("temporal history A"), view("temporal history B")];
        let resolved = view("temporal resolved");
        let prev_depth = texture(
            d,
            render,
            DEPTH,
            Usage::COPY_DST | Usage::TEXTURE_BINDING,
            "temporal previous depth",
        );
        let prev_depth_view = prev_depth.create_view(&Default::default());
        let display = display
            .each_ref()
            .map(|p| bind(d, p, w::BindingResource::TextureView(&resolved)));
        self.res = Some(Resources {
            render,
            output,
            history,
            resolved,
            prev_depth,
            prev_depth_view,
            display,
        });
        self.generation += 1;
        self.force_reset = true;
    }

    pub fn resolved(&self) -> Option<&w::TextureView> {
        self.res.as_ref().map(|r| &r.resolved)
    }

    pub fn display_source(&self, index: usize) -> Option<&w::BindGroup> {
        self.res.as_ref().map(|r| &r.display[index])
    }

    /// Resolve `color` (render size, jittered) with `depth` (render size prepass depth) into
    /// the resolved output, then keep the depth for the next frame.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        d: &w::Device,
        q: &w::Queue,
        enc: &mut w::CommandEncoder,
        cfg: &Temporal,
        color: &w::TextureView,
        depth: &w::TextureView,
        motion: Option<&w::TextureView>,
        cam: FrameCamera,
        jit: [f32; 2],
        profiler: Option<&mut timing::PassProfiler>,
    ) {
        let Some(res) = &self.res else {
            return;
        };
        let cut = self
            .prev
            .is_some_and(|p| is_cut((p.eye, p.forward), (cam.eye, cam.forward), cfg));
        let reset = self.force_reset || self.prev.is_none() || cut;
        let prev = self.prev.unwrap_or(cam);
        let gpu = TemporalGpu {
            cur_inv_jit: cam.jittered.inverse().to_cols_array(),
            prev_vp: prev.unjittered.to_cols_array(),
            prev_inv_jit: prev.jittered.inverse().to_cols_array(),
            eye: [cam.eye.x, cam.eye.y, cam.eye.z, f32::from(cam.perspective)],
            sizes: [
                res.render[0] as f32,
                res.render[1] as f32,
                res.output[0] as f32,
                res.output[1] as f32,
            ],
            jitter: [jit[0], jit[1], self.prev_jitter[0], self.prev_jitter[1]],
            params: [
                cfg.history_blend.clamp(0.01, 1.0),
                cfg.clip_gamma.max(0.1),
                f32::from(reset),
                cfg.disocclusion_blend.clamp(0.0, 1.0),
            ],
            sharpen: [cfg.sharpness.clamp(0.0, 1.0), f32::from(u8::from(motion.is_some())), 0.0, 0.0],
        };
        q.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&gpu));
        let cur = (self.frame % 2) as usize;
        let layout = self.resolve_pipe.get_bind_group_layout(0);
        let entry = |binding, resource| w::BindGroupEntry { binding, resource };
        let group = d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("temporal resolve"),
            layout: &layout,
            entries: &[
                entry(0, self.uniform.as_entire_binding()),
                entry(1, w::BindingResource::TextureView(color)),
                entry(2, w::BindingResource::TextureView(depth)),
                entry(3, w::BindingResource::TextureView(&res.prev_depth_view)),
                entry(4, w::BindingResource::TextureView(&res.history[1 - cur])),
                entry(5, w::BindingResource::Sampler(&self.sampler)),
                entry(6, w::BindingResource::TextureView(motion.unwrap_or(&self.no_motion))),
            ],
        });
        super::gpu_profile::record_bind_group_create();
        let sharpen = d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("temporal sharpen"),
            layout: &self.rcas_pipe.get_bind_group_layout(0),
            entries: &[
                entry(0, self.uniform.as_entire_binding()),
                entry(6, w::BindingResource::TextureView(&res.history[cur])),
            ],
        });
        super::gpu_profile::record_bind_group_create();
        let (scope, scope_sharp, profiler) = match profiler {
            Some(p) => {
                let s = p.scope("temporal");
                let ss = p.scope("temporal_sharpen");
                (s, ss, Some(&*p))
            }
            None => (None, None, None),
        };
        {
            let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
                label: Some("temporal resolve"),
                timestamp_writes: profiler.and_then(|p| p.writes(scope)),
                color_attachments: &[Some(color_attachment(&res.history[cur]))],
                ..Default::default()
            });
            pass.set_pipeline(&self.resolve_pipe);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
            super::gpu_profile::record_draw(super::gpu_profile::DrawKind::Post, 1, 1);
        }
        {
            let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
                label: Some("temporal sharpen"),
                timestamp_writes: profiler.and_then(|p| p.writes(scope_sharp)),
                color_attachments: &[Some(color_attachment(&res.resolved))],
                ..Default::default()
            });
            pass.set_pipeline(&self.rcas_pipe);
            pass.set_bind_group(0, &sharpen, &[]);
            pass.draw(0..3, 0..1);
            super::gpu_profile::record_draw(super::gpu_profile::DrawKind::Post, 1, 1);
        }
        enc.copy_texture_to_texture(
            depth.texture().as_image_copy(),
            res.prev_depth.as_image_copy(),
            w::Extent3d {
                width: res.render[0],
                height: res.render[1],
                depth_or_array_layers: 1,
            },
        );
        self.history_frames = if reset { 1 } else { self.history_frames + 1 };
        self.force_reset = false;
        self.prev = Some(cam);
        self.prev_jitter = jit;
        self.frame += 1;
    }

    /// Whether the backend can run; returns the backend used and a fallback reason.
    pub fn select(cfg: &Temporal) -> (TemporalBackend, Option<&'static str>) {
        match cfg.backend.available() {
            Ok(()) => (cfg.backend, None),
            Err(reason) => (TemporalBackend::Wgsl, Some(reason)),
        }
    }
}

fn color_attachment(view: &w::TextureView) -> w::RenderPassColorAttachment<'_> {
    color(view, w::LoadOp::Clear(w::Color::TRANSPARENT))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halton_matches_radical_inverse() {
        let h2: Vec<f32> = (1..=4).map(|i| halton(i, 2)).collect();
        assert_eq!(h2, vec![0.5, 0.25, 0.75, 0.125]);
        let h3: Vec<f32> = (1..=4).map(|i| halton(i, 3)).collect();
        for (a, b) in h3.iter().zip([1.0 / 3.0, 2.0 / 3.0, 1.0 / 9.0, 4.0 / 9.0]) {
            assert!((a - b).abs() < 1e-6, "{a} vs {b}");
        }
    }

    #[test]
    fn jitter_is_subpixel_centred_and_well_spread() {
        for scale in RENDER_SCALES {
            let n = jitter_phases(scale);
            assert!((8..=32).contains(&n));
            let pts: Vec<[f32; 2]> = (0..u64::from(n)).map(|f| jitter(f, n)).collect();
            let mean = pts.iter().fold([0.0f32; 2], |a, p| [a[0] + p[0], a[1] + p[1]]);
            for v in mean {
                assert!((v / n as f32).abs() < 0.07, "scale {scale}: mean {v}");
            }
            for p in &pts {
                assert!(p.iter().all(|v| (-0.5..0.5).contains(v)));
            }
            // Every quadrant of the pixel gets samples.
            for qx in [false, true] {
                for qy in [false, true] {
                    assert!(pts.iter().any(|p| (p[0] >= 0.0) == qx && (p[1] >= 0.0) == qy));
                }
            }
            // Sequence repeats with its period.
            assert_eq!(jitter(3, n), jitter(3 + u64::from(n), n));
        }
        assert!(jitter_phases(0.67) > jitter_phases(1.0));
    }

    fn view_proj(eye: Vec3, target: Vec3) -> Mat4 {
        Mat4::perspective_rh(0.8, 16.0 / 9.0, 0.2, 500.0) * Mat4::look_at_rh(eye, target, Vec3::Y)
    }

    #[test]
    fn jittered_projection_shifts_points_by_exact_pixels() {
        let size = [320, 180];
        let m = view_proj(Vec3::new(0.0, 2.0, 10.0), Vec3::ZERO);
        let j = [0.25, -0.375];
        let mj = jittered(m, j, size);
        for p in [Vec3::ZERO, Vec3::new(3.0, 1.0, -20.0), Vec3::new(-2.0, 0.5, 4.0)] {
            let a = project_uv(m, p).unwrap();
            let b = project_uv(mj, p).unwrap();
            let px = [(b[0] - a[0]) * size[0] as f32, (b[1] - a[1]) * size[1] as f32];
            assert!((px[0] - j[0]).abs() < 1e-3 && (px[1] - j[1]).abs() < 1e-3, "{px:?}");
        }
        // Depth is unchanged.
        let c0 = m * Vec4::new(1.0, 2.0, -3.0, 1.0);
        let c1 = mj * Vec4::new(1.0, 2.0, -3.0, 1.0);
        assert!((c0.z / c0.w - c1.z / c1.w).abs() < 1e-7);
    }

    #[test]
    fn reprojection_recovers_previous_screen_position() {
        let size = [320u32, 180u32];
        let target = Vec3::new(0.0, 0.0, -5.0);
        let prev = view_proj(Vec3::new(0.0, 2.0, 10.0), target);
        let cur = view_proj(Vec3::new(0.6, 2.1, 9.5), target);
        let jit = jitter(5, 8);
        let cur_j = jittered(cur, jit, size);
        // A world point exactly at a texel centre of the jittered current frame.
        let texel = [201u32, 77u32];
        let uv = [(texel[0] as f32 + 0.5) / 320.0, (texel[1] as f32 + 0.5) / 180.0];
        let depth_world = {
            let inv = cur_j.inverse();
            let near = inv * Vec4::new(uv[0] * 2.0 - 1.0, 1.0 - uv[1] * 2.0, 0.0, 1.0);
            let far = inv * Vec4::new(uv[0] * 2.0 - 1.0, 1.0 - uv[1] * 2.0, 1.0, 1.0);
            let (n, f) = (near.truncate() / near.w, far.truncate() / far.w);
            n + (f - n).normalize() * 12.0
        };
        let c = cur_j * depth_world.extend(1.0);
        let depth = c.z / c.w;
        let (now, before) = reproject(cur_j.inverse(), prev, texel, depth, size, jit).unwrap();
        let expect_now = project_uv(cur, depth_world).unwrap();
        let expect_before = project_uv(prev, depth_world).unwrap();
        for i in 0..2 {
            let s = size[i] as f32;
            assert!((now[i] - expect_now[i]).abs() * s < 0.02, "{now:?} {expect_now:?}");
            assert!((before[i] - expect_before[i]).abs() * s < 0.02, "{before:?} {expect_before:?}");
        }
        // A static camera has zero motion (only the jitter changes between frames).
        let (a, b) = reproject(cur_j.inverse(), cur, texel, depth, size, jit).unwrap();
        assert!((a[0] - b[0]).abs() * 320.0 < 0.02 && (a[1] - b[1]).abs() * 180.0 < 0.02);
    }

    #[test]
    fn render_scale_size_and_mip_bias() {
        assert_eq!(render_size([2560, 1440], 0.67), [1715, 965]);
        assert_eq!(render_size([2560, 1440], 1.0), [2560, 1440]);
        assert_eq!(render_size([1, 1], 0.5), [1, 1]);
        assert_eq!(mip_bias(1.0), 0.0);
        assert!((mip_bias(0.5) + 1.0).abs() < 1e-6);
        assert!((mip_bias(0.67) + 0.5778).abs() < 1e-3);
        assert_eq!(Temporal { render_scale: 0.2, ..Temporal::default() }.scale(), 0.5);
        assert_eq!(Temporal { render_scale: f32::NAN, ..Temporal::default() }.scale(), 1.0);
    }

    #[test]
    fn camera_cuts_are_detected() {
        let cfg = Temporal::default();
        let a = (Vec3::ZERO, Vec3::NEG_Z);
        assert!(!is_cut(a, (Vec3::new(0.1, 0.0, 0.0), Vec3::NEG_Z), &cfg));
        assert!(is_cut(a, (Vec3::new(10.0, 0.0, 0.0), Vec3::NEG_Z), &cfg));
        assert!(is_cut(a, (Vec3::ZERO, Vec3::X), &cfg));
    }

    #[test]
    fn unavailable_backends_fall_back_to_wgsl() {
        for b in [TemporalBackend::MetalFx, TemporalBackend::Dlss] {
            let cfg = Temporal { backend: b, ..Temporal::wgsl(1.0) };
            let (used, why) = TemporalPass::select(&cfg);
            assert_eq!(used, TemporalBackend::Wgsl);
            assert!(why.is_some());
        }
        assert_eq!(TemporalBackend::parse("metalfx"), Some(TemporalBackend::MetalFx));
    }
}
