//! Auto exposure and per-shot 3D LUT grading (docs/08 §8.3c). Both live in the post chain at
//! output resolution, after the temporal resolve; both default to off (post output unchanged).
use super::*;

/// Histogram-based auto exposure with smoothed adaptation. The exposure factor multiplies the
/// scene before bloom and tonemapping: `factor = clamp(key / average_luminance, 2^min_ev,
/// 2^max_ev)`, where the average is the mean log2 luminance of the histogram between
/// `low_fraction` and `high_fraction`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoExposure {
    pub enabled: bool,
    /// Target average scene luminance after exposure.
    pub key: f32,
    pub min_ev: f32,
    pub max_ev: f32,
    /// Adaptation speeds (EV/s) towards a brighter / darker exposure; within
    /// `transition_ev` of the target the step becomes exponential (Bevy's adaptation curve).
    pub speed_up: f32,
    pub speed_down: f32,
    pub transition_ev: f32,
    /// Histogram fractions (0..1) excluded at the dark and bright ends; pure black (no data,
    /// e.g. an empty clear colour) is not counted.
    pub low_fraction: f32,
    pub high_fraction: f32,
    /// Jump to the target every frame (deterministic single-frame captures).
    pub instant: bool,
}
impl Default for AutoExposure {
    fn default() -> Self {
        Self {
            enabled: false,
            key: 0.18,
            min_ev: -4.0,
            max_ev: 4.0,
            speed_up: 3.0,
            speed_down: 1.5,
            transition_ev: 1.5,
            low_fraction: 0.1,
            high_fraction: 0.9,
            instant: false,
        }
    }
}

impl AutoExposure {
    /// Meter for a *display* target: `key` becomes the scene-referred value that the post chain
    /// (`fx`, optional LUT) shows at display-linear luminance `target` (docs/08 §8.3c). With
    /// `low_fraction`/`high_fraction` around 0.5 this meters the frame median, so the captured
    /// frame's median lands on `target` (bloom, vignette and the LUT's colour shifts aside).
    pub fn with_display_target(mut self, target: f32, fx: &crate::PostFx, lut: Option<(&Lut3d, f32)>) -> Self {
        self.key = crate::tone::scene_for_display(target, fx, lut);
        self
    }
}

/// A 3D colour lookup table on display-encoded (sRGB) values, `size³` entries, red fastest.
#[derive(Clone, Debug, PartialEq)]
pub struct Lut3d {
    pub title: String,
    pub size: u32,
    pub data: Vec<[f32; 3]>,
}
impl Lut3d {
    /// Identity table of edge `size`.
    pub fn identity(size: u32) -> Self {
        let n = size.max(2);
        let s = (n - 1) as f32;
        let mut data = Vec::with_capacity((n * n * n) as usize);
        for b in 0..n {
            for g in 0..n {
                for r in 0..n {
                    data.push([r as f32 / s, g as f32 / s, b as f32 / s]);
                }
            }
        }
        Self {
            title: "identity".into(),
            size: n,
            data,
        }
    }

    /// Parse an Adobe/Resolve `.cube` 3D LUT (`LUT_3D_SIZE`, optional `TITLE`, `DOMAIN_MIN`,
    /// `DOMAIN_MAX`; 1D tables are rejected). Values are remapped to the 0..1 domain.
    pub fn parse_cube(text: &str) -> Result<Self> {
        let mut title = String::new();
        let mut size = 0u32;
        let mut lo = [0.0f32; 3];
        let mut hi = [1.0f32; 3];
        let mut data = Vec::new();
        let triple = |rest: &str| -> Result<[f32; 3]> {
            let v: Vec<f32> = rest
                .split_whitespace()
                .map(str::parse)
                .collect::<std::result::Result<_, _>>()
                .context("cube: bad number")?;
            ensure!(v.len() == 3, "cube: expected 3 values, got {}", v.len());
            Ok([v[0], v[1], v[2]])
        };
        for (n, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let (key, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            match key {
                "TITLE" => title = rest.trim().trim_matches('"').to_owned(),
                "LUT_3D_SIZE" => {
                    size = rest.trim().parse().context("cube: LUT_3D_SIZE")?;
                    ensure!((2..=128).contains(&size), "cube: LUT_3D_SIZE {size} out of range");
                }
                "LUT_1D_SIZE" => anyhow::bail!("cube: 1D LUTs are not supported"),
                "DOMAIN_MIN" => lo = triple(rest)?,
                "DOMAIN_MAX" => hi = triple(rest)?,
                "LUT_3D_INPUT_RANGE" | "LUT_1D_INPUT_RANGE" => {
                    let v = triple(&format!("{rest} 0"))?;
                    lo = [v[0]; 3];
                    hi = [v[1]; 3];
                }
                _ => data.push(triple(line).with_context(|| format!("cube line {}", n + 1))?),
            }
        }
        ensure!(size > 0, "cube: missing LUT_3D_SIZE");
        ensure!(
            data.len() == (size * size * size) as usize,
            "cube: {} entries for size {size} (expected {})",
            data.len(),
            size * size * size
        );
        for (i, (l, h)) in lo.iter().zip(hi).enumerate() {
            ensure!(h > *l, "cube: empty domain on channel {i}");
        }
        if lo != [0.0; 3] || hi != [1.0; 3] {
            for v in &mut data {
                for c in 0..3 {
                    v[c] = (v[c] - lo[c]) / (hi[c] - lo[c]);
                }
            }
        }
        Ok(Self { title, size, data })
    }

    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading LUT {}", path.display()))?;
        Self::parse_cube(&text).with_context(|| format!("LUT {}", path.display()))
    }

    /// CPU reference of the shader lookup (trilinear, input clamped to 0..1).
    pub fn apply(&self, rgb: [f32; 3]) -> [f32; 3] {
        let n = self.size as usize;
        let s = (n - 1) as f32;
        let p = rgb.map(|v| v.clamp(0.0, 1.0) * s);
        let i0 = p.map(|v| (v.floor() as usize).min(n - 2));
        let f: [f32; 3] = std::array::from_fn(|c| p[c] - i0[c] as f32);
        let at = |r: usize, g: usize, b: usize| self.data[r + n * (g + n * b)];
        let mut out = [0.0; 3];
        for (dr, wr) in [(0, 1.0 - f[0]), (1, f[0])] {
            for (dg, wg) in [(0, 1.0 - f[1]), (1, f[1])] {
                for (db, wb) in [(0, 1.0 - f[2]), (1, f[2])] {
                    let v = at(i0[0] + dr, i0[1] + dg, i0[2] + db);
                    for c in 0..3 {
                        out[c] += v[c] * wr * wg * wb;
                    }
                }
            }
        }
        out
    }
}

/// Per-shot grade: exposure bias (EV, applies with or without auto exposure) and an optional
/// LUT blended by `lut_strength`.
#[derive(Clone, Debug, PartialEq)]
pub struct Grade {
    pub exposure_bias_ev: f32,
    pub lut: Option<Arc<Lut3d>>,
    pub lut_strength: f32,
}
impl Default for Grade {
    fn default() -> Self {
        Self {
            exposure_bias_ev: 0.0,
            lut: None,
            lut_strength: 1.0,
        }
    }
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ExposureParamsGpu {
    /// x = histogram min log2 luminance, y = 1 / log2 range, z = low fraction, w = high fraction
    range: [f32; 4],
    /// x = key, y = min factor, z = max factor, w = dt seconds
    adapt: [f32; 4],
    /// x = speed up, y = speed down (EV/s), z = 1 instant, w = transition (EV)
    speed: [f32; 4],
    /// x, y = source size, z = sample stride
    size: [u32; 4],
}

const HIST_MIN_LOG2: f32 = -14.0;
const HIST_MAX_LOG2: f32 = 6.0;
/// Initial `[factor, average_luminance, initialised, 0]` uploaded on construction and reset.
const INITIAL_EXPOSURE_STATE: [f32; 4] = [1.0, 0.18, 0.0, 0.0];

/// GPU histogram + adaptation. The state buffer (`[factor, average, initialised, 0]`) is read
/// by the post composite and bright pass.
pub(crate) struct ExposurePass {
    hist_pipe: w::ComputePipeline,
    adapt_pipe: w::ComputePipeline,
    params: w::Buffer,
    histogram: w::Buffer,
    pub state: w::Buffer,
    adapt_group: w::BindGroup,
    readback: w::Buffer,
}

impl ExposurePass {
    pub fn new(d: &w::Device, cache: Option<&w::PipelineCache>) -> Self {
        let module = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("auto exposure"),
            source: w::ShaderSource::Wgsl(
                crate::shader_hot::cold_source(crate::shader_hot::ShaderUnit::Exposure)
                    .into_single_source()
                    .into(),
            ),
        });
        let compute = |entry: &str| {
            d.create_counted_compute_pipeline(&w::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache,
            })
        };
        let hist_pipe = compute("histogram");
        let adapt_pipe = compute("adapt");
        let params = d.create_buffer(&w::BufferDescriptor {
            label: Some("exposure params"),
            size: size_of::<ExposureParamsGpu>() as u64,
            usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let histogram = d.create_buffer(&w::BufferDescriptor {
            label: Some("exposure histogram"),
            size: 64 * 4,
            usage: w::BufferUsages::STORAGE | w::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let state = d.create_buffer_init(&w::util::BufferInitDescriptor {
            label: Some("exposure state"),
            contents: bytemuck::cast_slice(&INITIAL_EXPOSURE_STATE),
            usage: w::BufferUsages::STORAGE | w::BufferUsages::COPY_SRC | w::BufferUsages::COPY_DST,
        });
        let adapt_group = d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("exposure adapt"),
            layout: &adapt_pipe.get_bind_group_layout(0),
            entries: &[
                w::BindGroupEntry {
                    binding: 1,
                    resource: histogram.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 2,
                    resource: state.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 3,
                    resource: params.as_entire_binding(),
                },
            ],
        });
        let readback = d.create_buffer(&w::BufferDescriptor {
            label: Some("exposure readback"),
            size: 16,
            usage: w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Self {
            hist_pipe,
            adapt_pipe,
            params,
            histogram,
            state,
            adapt_group,
            readback,
        }
    }

    #[cfg(feature = "shader-hot")]
    pub fn rebuild_pipelines(
        &mut self,
        d: &w::Device,
        module: &w::ShaderModule,
        cache: Option<&w::PipelineCache>,
    ) {
        let compute = |entry: &str| {
            d.create_counted_compute_pipeline(&w::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache,
            })
        };
        self.hist_pipe = compute("histogram");
        self.adapt_pipe = compute("adapt");
        self.adapt_group = d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("exposure adapt"),
            layout: &self.adapt_pipe.get_bind_group_layout(0),
            entries: &[
                w::BindGroupEntry {
                    binding: 1,
                    resource: self.histogram.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 2,
                    resource: self.state.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 3,
                    resource: self.params.as_entire_binding(),
                },
            ],
        });
    }

    /// Measure `src` and adapt the exposure state.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &self,
        d: &w::Device,
        q: &w::Queue,
        enc: &mut w::CommandEncoder,
        src: &w::TextureView,
        size: [u32; 2],
        cfg: &AutoExposure,
        dt: f32,
        mut profiler: Option<&mut super::timing::PassProfiler>,
    ) {
        // Sample about 640x360 points regardless of resolution.
        let stride = (size[0].max(size[1]) / 640).max(1);
        let gpu = ExposureParamsGpu {
            range: [
                HIST_MIN_LOG2,
                1.0 / (HIST_MAX_LOG2 - HIST_MIN_LOG2),
                cfg.low_fraction.clamp(0.0, 0.99),
                cfg.high_fraction.clamp(0.01, 1.0),
            ],
            adapt: [
                cfg.key.max(1e-4),
                cfg.min_ev.exp2(),
                cfg.max_ev.max(cfg.min_ev).exp2(),
                dt.clamp(0.0, 1.0),
            ],
            speed: [
                cfg.speed_up.max(0.0),
                cfg.speed_down.max(0.0),
                f32::from(cfg.instant),
                cfg.transition_ev.max(1e-3),
            ],
            size: [size[0], size[1], stride, 0],
        };
        let bytes = bytemuck::bytes_of(&gpu);
        q.write_buffer(&self.params, 0, bytes);
        super::gpu_profile::record_buffer_upload(bytes.len() as u64);
        super::gpu_profile::record_bind_group_create();
        let hist_group = d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("exposure histogram"),
            layout: &self.hist_pipe.get_bind_group_layout(0),
            entries: &[
                w::BindGroupEntry {
                    binding: 0,
                    resource: w::BindingResource::TextureView(src),
                },
                w::BindGroupEntry {
                    binding: 1,
                    resource: self.histogram.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 3,
                    resource: self.params.as_entire_binding(),
                },
            ],
        });
        let scope = profiler.as_mut().and_then(|p| p.scope("auto_exposure"));
        let mut pass = enc.begin_compute_pass(&w::ComputePassDescriptor {
            label: Some("auto exposure"),
            timestamp_writes: profiler.as_ref().and_then(|p| p.compute_writes(scope)),
        });
        pass.set_pipeline(&self.hist_pipe);
        pass.set_bind_group(0, &hist_group, &[]);
        let samples = [size[0].div_ceil(stride), size[1].div_ceil(stride)];
        pass.dispatch_workgroups(samples[0].div_ceil(16), samples[1].div_ceil(16), 1);
        pass.set_pipeline(&self.adapt_pipe);
        pass.set_bind_group(0, &self.adapt_group, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }

    /// Reset the adapted luminance GPU buffer and histogram back to freshly constructed state so
    /// a new resident request never inherits adapted exposure from an earlier request.
    pub fn reset_for_new_request(&mut self, q: &w::Queue) {
        q.write_buffer(&self.state, 0, bytemuck::cast_slice(&INITIAL_EXPOSURE_STATE));
        q.write_buffer(&self.histogram, 0, bytemuck::cast_slice(&[0u32; 64]));
    }

    /// Read `[factor, average luminance]` (blocking; tests and reports only).
    pub fn read(&self, gpu: &Graphics) -> Result<[f32; 2]> {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        enc.copy_buffer_to_buffer(&self.state, 0, &self.readback, 0, 16);
        let ticket = gpu.queue.submit([enc.finish()]);
        let (tx, rx) = mpsc::channel();
        self.readback.slice(..).map_async(w::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        gpu.wait(ticket)?;
        rx.recv_timeout(Duration::from_secs(10))??;
        let v: [f32; 4] = {
            let m = self.readback.slice(..).get_mapped_range()?;
            *bytemuck::from_bytes(&m[..16])
        };
        self.readback.unmap();
        Ok([v[0], v[1]])
    }
}

/// Upload a LUT as an `Rgba16Float` 3D texture (x = red, y = green, z = blue).
pub(crate) fn upload_lut(d: &w::Device, q: &w::Queue, lut: &Lut3d) -> w::TextureView {
    let n = lut.size;
    let texels: Vec<[u16; 4]> = lut
        .data
        .iter()
        .map(|v| {
            [
                f16_bits(v[0]),
                f16_bits(v[1]),
                f16_bits(v[2]),
                f16_bits(1.0),
            ]
        })
        .collect();
    let tex = d.create_texture_with_data(
        q,
        &w::TextureDescriptor {
            label: Some("grade LUT"),
            size: w::Extent3d {
                width: n,
                height: n,
                depth_or_array_layers: n,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: w::TextureDimension::D3,
            format: Format::Rgba16Float,
            usage: Usage::TEXTURE_BINDING | Usage::COPY_DST,
            view_formats: &[],
        },
        w::util::TextureDataOrder::LayerMajor,
        bytemuck::cast_slice(&texels),
    );
    tex.create_view(&Default::default())
}

/// IEEE half from f32 (round to nearest even; LUT values are finite and small).
fn f16_bits(v: f32) -> u16 {
    let x = v.to_bits();
    let sign = ((x >> 16) & 0x8000) as u16;
    let exp = ((x >> 23) & 0xff) as i32 - 127 + 15;
    let man = x & 0x7f_ffff;
    if exp <= 0 {
        // Below 2^-14: flush to zero (LUT entries this small are black).
        return sign;
    }
    if exp >= 31 {
        return sign | 0x7c00;
    }
    let mut h = ((exp as u32) << 10) | (man >> 13);
    let rest = man & 0x1fff;
    if rest > 0x1000 || (rest == 0x1000 && h & 1 == 1) {
        h += 1;
    }
    sign | h as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_conversion_round_trips_lut_values() {
        assert_eq!(f16_bits(0.0), 0);
        assert_eq!(f16_bits(1.0), 0x3c00);
        assert_eq!(f16_bits(0.5), 0x3800);
        assert_eq!(f16_bits(-2.0), 0xc000);
        assert_eq!(f16_bits(0.333_333_34), 0x3555);
    }

    #[test]
    fn cube_parser_reads_size_domain_and_order() -> Result<()> {
        let text = "# comment\nTITLE \"t\"\nLUT_3D_SIZE 2\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 2 2 2\n\
                    0 0 0\n2 0 0\n0 2 0\n2 2 0\n0 0 2\n2 0 2\n0 2 2\n2 2 2\n";
        let lut = Lut3d::parse_cube(text)?;
        assert_eq!(lut.title, "t");
        assert_eq!(lut, Lut3d { title: "t".into(), ..Lut3d::identity(2) });
        assert!(Lut3d::parse_cube("LUT_3D_SIZE 2\n0 0 0\n").is_err());
        assert!(Lut3d::parse_cube("LUT_1D_SIZE 4\n").is_err());
        Ok(())
    }

    #[test]
    fn identity_lut_is_a_no_op_on_the_cpu() {
        let lut = Lut3d::identity(17);
        for rgb in [[0.0, 0.0, 0.0], [0.2, 0.5, 0.9], [1.0, 1.0, 1.0], [0.013, 0.77, 0.4]] {
            let out = lut.apply(rgb);
            for c in 0..3 {
                assert!((out[c] - rgb[c]).abs() < 1e-5, "{rgb:?} -> {out:?}");
            }
        }
    }

    #[test]
    fn shipped_luts_parse_and_stay_in_range() -> Result<()> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/luts");
        for name in ["dusk_alley.cube", "neutral_day.cube"] {
            let lut = Lut3d::load(&dir.join(name))?;
            assert!(lut.data.iter().flatten().all(|v| (0.0..=1.0).contains(v)), "{name}");
            // Grades keep black near black and white near white (no clipping or inversion).
            let k = lut.apply([0.0; 3]);
            let w = lut.apply([1.0; 3]);
            assert!(k.iter().all(|v| *v < 0.08) && w.iter().all(|v| *v > 0.8), "{name}: {k:?} {w:?}");
            // Monotone along the grey axis.
            let mut last = -1.0;
            for i in 0..=20 {
                let g = lut.apply([i as f32 / 20.0; 3]);
                let l = 0.2126 * g[0] + 0.7152 * g[1] + 0.0722 * g[2];
                assert!(l >= last - 1e-4, "{name}: not monotone at {i}");
                last = l;
            }
        }
        // The dusk grade is low-key and warm in the midtones; the day grade is near neutral.
        let dusk = Lut3d::load(&dir.join("dusk_alley.cube"))?.apply([0.5; 3]);
        assert!(dusk[0] > dusk[2] + 0.03 && dusk[1] < 0.5, "dusk {dusk:?}");
        let day = Lut3d::load(&dir.join("neutral_day.cube"))?.apply([0.5; 3]);
        assert!(day.iter().all(|v| (v - 0.5).abs() < 0.04), "day {day:?}");
        Ok(())
    }
}
