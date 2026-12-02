//! Pure-Rust mathematical & physical-modeling music + SFX synthesizer (`agf-audio/0.1`).
//!
//! Zero external soundfonts, WAV fixtures, or extra crates: all instruments, acoustic spaces,
//! procedural sound effects, objective acoustic telemetry (`probe_pcm`), and waveform+STFT
//! spectrogram visualizations (`render_spectrogram_png`) are generated deterministically on CPU.

use anyhow::{Context, Result, bail, ensure};
use image::{Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::f32::consts::{PI, TAU};
use std::path::Path;

/// Standard studio sample rate used by presets and adaptive playback.
pub const DEFAULT_SAMPLE_RATE: u32 = 44_100;

// ============================================================================
// Audio Core: Interleaved Stereo PCM16 & WAV Codec
// ============================================================================

/// Interleaved 16-bit signed stereo PCM audio (`[L0, R0, L1, R1, ...]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StereoPcm {
    pub rate: u32,
    pub samples: Vec<i16>,
}

impl StereoPcm {
    /// Create a silent stereo buffer of `frames` stereo sample pairs.
    pub fn silence(rate: u32, frames: usize) -> Self {
        Self {
            rate,
            samples: vec![0; frames * 2],
        }
    }

    /// Number of stereo frames (`samples.len() / 2`).
    pub fn frame_count(&self) -> usize {
        self.samples.len() / 2
    }

    /// Duration in milliseconds.
    pub fn duration_ms(&self) -> u64 {
        if self.rate == 0 {
            return 0;
        }
        (self.frame_count() as u64 * 1000) / u64::from(self.rate)
    }

    /// Duration in seconds.
    pub fn duration_secs(&self) -> f32 {
        if self.rate == 0 {
            return 0.0;
        }
        self.frame_count() as f32 / self.rate as f32
    }

    /// Convert interleaved PCM16 into normalized floating-point samples in `[-1.0, 1.0)`.
    pub fn to_f32_interleaved(&self) -> Vec<f32> {
        self.samples
            .iter()
            .map(|&s| f32::from(s) / 32768.0)
            .collect()
    }

    /// Encode as a portable little-endian stereo PCM16 RIFF/WAVE file.
    ///
    /// Decodes cleanly with `crate::audio::Clip::decode` whenever duration <= 30s
    /// and `rate` is within `8000..=48000`.
    pub fn encode_wav(&self) -> Vec<u8> {
        let channels: u16 = 2;
        let bits_per_sample: u16 = 16;
        let block_align: u16 = channels * (bits_per_sample / 8);
        let byte_rate: u32 = self.rate.saturating_mul(u32::from(block_align));
        let sample_count = self.frame_count() * 2;
        let data_bytes: u32 = (sample_count * 2) as u32;
        let riff_size: u32 = 36u32.saturating_add(data_bytes);

        let mut out = Vec::with_capacity(44 + data_bytes as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&riff_size.to_le_bytes());
        out.extend_from_slice(b"WAVE");

        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&self.rate.to_le_bytes());
        out.extend_from_slice(&byte_rate.to_le_bytes());
        out.extend_from_slice(&block_align.to_le_bytes());
        out.extend_from_slice(&bits_per_sample.to_le_bytes());

        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        for &s in &self.samples[..sample_count] {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }

    /// Decode a little-endian PCM16 mono or stereo WAV (supports music loops > 30s).
    pub fn decode_wav(bytes: &[u8]) -> Result<Self> {
        ensure!(
            bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE",
            "unsupported WAV container"
        );
        let riff_size = u32::from_le_bytes(bytes[4..8].try_into()?) as usize;
        ensure!(
            riff_size.checked_add(8) == Some(bytes.len()),
            "invalid RIFF size"
        );
        let mut fmt: Option<(u16, u32)> = None;
        let mut data: Option<&[u8]> = None;
        let mut pos = 12usize;
        while pos < bytes.len() {
            let hdr = bytes
                .get(pos..pos + 8)
                .context("truncated WAV chunk header")?;
            let n = u32::from_le_bytes(hdr[4..8].try_into()?) as usize;
            pos += 8;
            let chunk = bytes
                .get(pos..pos.checked_add(n).context("WAV chunk size overflow")?)
                .context("truncated WAV chunk")?;
            match &hdr[..4] {
                b"fmt " => {
                    ensure!(fmt.is_none() && n >= 16, "invalid WAV fmt chunk");
                    let format_tag = u16::from_le_bytes(chunk[0..2].try_into()?);
                    let channels = u16::from_le_bytes(chunk[2..4].try_into()?);
                    let rate = u32::from_le_bytes(chunk[4..8].try_into()?);
                    let byte_rate = u32::from_le_bytes(chunk[8..12].try_into()?);
                    let block_align = u16::from_le_bytes(chunk[12..14].try_into()?);
                    let bits = u16::from_le_bytes(chunk[14..16].try_into()?);
                    ensure!(
                        format_tag == 1
                            && bits == 16
                            && matches!(channels, 1 | 2)
                            && (8_000..=96_000).contains(&rate),
                        "unsupported WAV PCM format, channels, or rate"
                    );
                    ensure!(
                        block_align == channels * 2
                            && byte_rate == rate * u32::from(channels) * 2,
                        "invalid WAV block alignment"
                    );
                    fmt = Some((channels, rate));
                }
                b"data" => {
                    ensure!(data.replace(chunk).is_none(), "duplicate WAV data chunk");
                }
                _ => {}
            }
            pos += n + (n % 2);
            ensure!(pos <= bytes.len(), "missing WAV chunk padding");
        }
        let (channels, rate) = fmt.context("missing WAV fmt chunk")?;
        let data = data.context("missing WAV data chunk")?;
        let stride = usize::from(channels) * 2;
        ensure!(
            !data.is_empty() && data.len().is_multiple_of(stride),
            "invalid PCM frame alignment"
        );
        let max_bytes = rate as usize * stride * 600; // 10 min safety cap
        ensure!(data.len() <= max_bytes, "WAV exceeds 600s safety budget");

        let mut samples = Vec::with_capacity(if channels == 1 {
            data.len()
        } else {
            data.len() / 2
        });
        if channels == 1 {
            for pair in data.chunks_exact(2) {
                let s = i16::from_le_bytes([pair[0], pair[1]]);
                samples.push(s);
                samples.push(s);
            }
        } else {
            for pair in data.chunks_exact(2) {
                samples.push(i16::from_le_bytes([pair[0], pair[1]]));
            }
        }
        Ok(Self { rate, samples })
    }

    /// Write this PCM buffer as a WAV file on disk, creating parent directories if needed.
    pub fn write_wav(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, self.encode_wav())
            .with_context(|| format!("write WAV {}", path.display()))
    }
}

/// Convert float stereo `(left, right)` buffers into quantized PCM16 `StereoPcm`.
fn float_to_pcm16(rate: u32, left: &[f32], right: &[f32], ceiling_linear: f32) -> StereoPcm {
    let n = left.len().min(right.len());
    let mut samples = Vec::with_capacity(n * 2);
    let max_val = ceiling_linear.clamp(0.1, 0.999);
    for i in 0..n {
        let l = left[i].clamp(-max_val, max_val);
        let r = right[i].clamp(-max_val, max_val);
        samples.push((l * 32767.0).round() as i16);
        samples.push((r * 32767.0).round() as i16);
    }
    StereoPcm { rate, samples }
}

// ============================================================================
// Deterministic PRNG & Core DSP Primitives
// ============================================================================

#[derive(Clone, Debug)]
struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64) -> Self {
        let s = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut r = Self {
            state: if s == 0 { 0xA076_1D64_78BD_642F } else { s },
        };
        let _ = r.next_u64();
        r
    }

    #[inline]
    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `[0.0, 1.0)`.
    #[inline]
    fn next_f32(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) * (1.0 / 16_777_216.0)
    }

    /// Uniform in `[-1.0, 1.0]`.
    #[inline]
    fn next_bipolar(&mut self) -> f32 {
        self.next_f32() * 2.0 - 1.0
    }

    #[inline]
    fn next_range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next_f32()
    }
}

/// PolyBLEP anti-aliasing correction for sawtooth oscillators (`phase` in `[0, 1)`).
#[inline]
fn poly_blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        let x = t / dt;
        x + x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

/// Equal-power stereo pan gains `(left, right)` for `pan` in `[-1.0, 1.0]`.
#[inline]
fn pan_gains(pan: f32) -> (f32, f32) {
    let angle = (pan.clamp(-1.0, 1.0) + 1.0) * 0.25 * PI;
    (angle.cos(), angle.sin())
}

/// Direct Form II Transposed biquad filter (Audio EQ Cookbook).
#[derive(Clone, Copy, Debug)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    fn bypass() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn lowpass(rate: f32, freq: f32, q: f32) -> Self {
        let mut f = Self::bypass();
        f.set_lowpass(rate, freq, q);
        f
    }

    fn highpass(rate: f32, freq: f32, q: f32) -> Self {
        let mut f = Self::bypass();
        f.set_highpass(rate, freq, q);
        f
    }

    fn bandpass(rate: f32, freq: f32, q: f32) -> Self {
        let mut f = Self::bypass();
        f.set_bandpass(rate, freq, q);
        f
    }

    fn peaking(rate: f32, freq: f32, q: f32, gain_db: f32) -> Self {
        let mut f = Self::bypass();
        f.set_peaking(rate, freq, q, gain_db);
        f
    }

    fn high_shelf(rate: f32, freq: f32, q: f32, gain_db: f32) -> Self {
        let mut f = Self::bypass();
        f.set_high_shelf(rate, freq, q, gain_db);
        f
    }

    #[inline]
    fn clamp_freq(rate: f32, freq: f32) -> f32 {
        freq.clamp(12.0, (rate * 0.44).max(40.0))
    }

    fn set_lowpass(&mut self, rate: f32, freq: f32, q: f32) {
        let fc = Self::clamp_freq(rate, freq);
        let w0 = TAU * fc / rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.25));
        let inv_a0 = 1.0 / (1.0 + alpha);
        self.b0 = (1.0 - cos_w0) * 0.5 * inv_a0;
        self.b1 = (1.0 - cos_w0) * inv_a0;
        self.b2 = self.b0;
        self.a1 = -2.0 * cos_w0 * inv_a0;
        self.a2 = (1.0 - alpha) * inv_a0;
    }

    fn set_highpass(&mut self, rate: f32, freq: f32, q: f32) {
        let fc = Self::clamp_freq(rate, freq);
        let w0 = TAU * fc / rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.25));
        let inv_a0 = 1.0 / (1.0 + alpha);
        self.b0 = (1.0 + cos_w0) * 0.5 * inv_a0;
        self.b1 = -(1.0 + cos_w0) * inv_a0;
        self.b2 = self.b0;
        self.a1 = -2.0 * cos_w0 * inv_a0;
        self.a2 = (1.0 - alpha) * inv_a0;
    }

    fn set_bandpass(&mut self, rate: f32, freq: f32, q: f32) {
        let fc = Self::clamp_freq(rate, freq);
        let w0 = TAU * fc / rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.25));
        let inv_a0 = 1.0 / (1.0 + alpha);
        // Constant 0 dB peak gain bandpass.
        self.b0 = alpha * inv_a0;
        self.b1 = 0.0;
        self.b2 = -alpha * inv_a0;
        self.a1 = -2.0 * cos_w0 * inv_a0;
        self.a2 = (1.0 - alpha) * inv_a0;
    }

    fn set_peaking(&mut self, rate: f32, freq: f32, q: f32, gain_db: f32) {
        let fc = Self::clamp_freq(rate, freq);
        let a = 10.0f32.powf(gain_db / 40.0);
        let w0 = TAU * fc / rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.25));
        let inv_a0 = 1.0 / (1.0 + alpha / a);
        self.b0 = (1.0 + alpha * a) * inv_a0;
        self.b1 = (-2.0 * cos_w0) * inv_a0;
        self.b2 = (1.0 - alpha * a) * inv_a0;
        self.a1 = (-2.0 * cos_w0) * inv_a0;
        self.a2 = (1.0 - alpha / a) * inv_a0;
    }

    fn set_high_shelf(&mut self, rate: f32, freq: f32, q: f32, gain_db: f32) {
        let fc = Self::clamp_freq(rate, freq);
        let a = 10.0f32.powf(gain_db / 40.0);
        let w0 = TAU * fc / rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.25));
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        let a0 = (a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha;
        let inv_a0 = 1.0 / a0;
        self.b0 = a * ((a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha) * inv_a0;
        self.b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0) * inv_a0;
        self.b2 = a * ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha) * inv_a0;
        self.a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cos_w0) * inv_a0;
        self.a2 = ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha) * inv_a0;
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// First-order DC-blocking high-pass filter (~16 Hz).
#[derive(Clone, Copy, Debug)]
struct DcBlocker {
    r: f32,
    x1: f32,
    y1: f32,
}

impl DcBlocker {
    fn new(rate: f32) -> Self {
        let r = (-TAU * 16.0 / rate.max(8000.0)).exp().clamp(0.95, 0.999);
        Self {
            r,
            x1: 0.0,
            y1: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let y = x - self.x1 + self.r * self.y1;
        self.x1 = x;
        self.y1 = y;
        y
    }
}

// ============================================================================
// Studio Master Bus: 4-Tap FDN Reverb + Warm Soft-Clipper + Brickwall Limiter
// ============================================================================

/// Acoustic space presets for the 4-tap Hadamard FDN + early reflections reverb.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReverbPreset {
    Dry,
    #[default]
    StoneDungeon,
    Cathedral,
    Tavern,
    OpenField,
}

#[derive(Clone, Copy, Debug)]
struct ReverbParams {
    wet: f32,
    early_mix: f32,
    rt60_secs: f32,
    damping_hz: f32,
    predelay_ms: f32,
    size_scale: f32,
}

impl ReverbPreset {
    fn params(self) -> ReverbParams {
        match self {
            Self::Dry => ReverbParams {
                wet: 0.0,
                early_mix: 0.0,
                rt60_secs: 0.2,
                damping_hz: 6000.0,
                predelay_ms: 0.0,
                size_scale: 1.0,
            },
            Self::StoneDungeon => ReverbParams {
                wet: 0.30,
                early_mix: 0.26,
                rt60_secs: 1.65,
                damping_hz: 3200.0,
                predelay_ms: 14.0,
                size_scale: 1.02,
            },
            Self::Cathedral => ReverbParams {
                wet: 0.38,
                early_mix: 0.22,
                rt60_secs: 2.95,
                damping_hz: 2650.0,
                predelay_ms: 24.0,
                size_scale: 1.38,
            },
            Self::Tavern => ReverbParams {
                wet: 0.19,
                early_mix: 0.20,
                rt60_secs: 0.85,
                damping_hz: 2300.0,
                predelay_ms: 8.0,
                size_scale: 0.66,
            },
            Self::OpenField => ReverbParams {
                wet: 0.14,
                early_mix: 0.10,
                rt60_secs: 1.35,
                damping_hz: 1750.0,
                predelay_ms: 32.0,
                size_scale: 1.50,
            },
        }
    }
}

struct AllpassLine {
    buf: Vec<f32>,
    idx: usize,
    gain: f32,
}

impl AllpassLine {
    fn new(delay_samples: usize, gain: f32) -> Self {
        Self {
            buf: vec![0.0; delay_samples.max(4)],
            idx: 0,
            gain,
        }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let d = self.buf[self.idx];
        let v = x - self.gain * d;
        self.buf[self.idx] = v;
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        d + self.gain * v
    }
}

/// 4-tap Hadamard Feedback Delay Network (FDN) reverb with early reflections,
/// Schroeder input diffusion, per-tap lowpass air absorption, and stereo decorrelation.
struct FdnReverb {
    params: ReverbParams,
    predelay_l: Vec<f32>,
    predelay_r: Vec<f32>,
    predelay_idx: usize,
    early_buf: Vec<f32>,
    early_idx: usize,
    early_taps: [(usize, f32, f32); 6],
    ap_l: [AllpassLine; 2],
    ap_r: [AllpassLine; 2],
    lines: [Vec<f32>; 4],
    line_idx: [usize; 4],
    line_gain: [f32; 4],
    lp_state: [f32; 4],
    lp_coeff: f32,
}

impl FdnReverb {
    fn new(rate: u32, preset: ReverbPreset) -> Self {
        let p = preset.params();
        let sr = rate as f32;
        let predelay_len = ((p.predelay_ms * 0.001 * sr).round() as usize).max(1);

        // Mutually prime FDN delay times (ms) for smooth modal density without metallic ringing.
        let base_ms = [29.71f32, 37.13, 41.39, 46.79];
        let mut lines = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        let mut line_gain = [0.0f32; 4];
        for i in 0..4 {
            let len = ((base_ms[i] * p.size_scale * 0.001 * sr).round() as usize).max(32);
            lines[i] = vec![0.0; len];
            // RT60 decay: g = 10^(-3 * delay_sec / rt60).
            let delay_sec = len as f32 / sr;
            line_gain[i] = 10.0f32
                .powf(-3.0 * delay_sec / p.rt60_secs.max(0.15))
                .clamp(0.15, 0.985);
        }

        // One-pole lowpass coefficient for air absorption in feedback lines.
        let lp_coeff = (-TAU * p.damping_hz / sr).exp().clamp(0.05, 0.96);

        // 6 early reflection taps spanning 7..46ms with alternating stereo image.
        let er_ms = [7.3f32, 13.1, 19.7, 27.4, 34.9, 43.3];
        let er_amp = [0.58f32, 0.48, 0.40, 0.33, 0.26, 0.20];
        let er_pan = [-0.65f32, 0.60, -0.45, 0.52, -0.35, 0.40];
        let mut max_er = 16usize;
        let mut early_taps = [(1usize, 0.0f32, 0.0f32); 6];
        for i in 0..6 {
            let tap = ((er_ms[i] * p.size_scale.clamp(0.6, 1.4) * 0.001 * sr).round() as usize)
                .max(4);
            max_er = max_er.max(tap + 2);
            let (gl, gr) = pan_gains(er_pan[i]);
            early_taps[i] = (tap, er_amp[i] * gl * 0.45, er_amp[i] * gr * 0.45);
        }

        let ap_l = [
            AllpassLine::new(((4.77 * 0.001 * sr).round() as usize).max(8), 0.55),
            AllpassLine::new(((1.93 * 0.001 * sr).round() as usize).max(5), 0.50),
        ];
        let ap_r = [
            AllpassLine::new(((5.21 * 0.001 * sr).round() as usize).max(8), 0.55),
            AllpassLine::new(((2.17 * 0.001 * sr).round() as usize).max(5), 0.50),
        ];

        Self {
            params: p,
            predelay_l: vec![0.0; predelay_len],
            predelay_r: vec![0.0; predelay_len],
            predelay_idx: 0,
            early_buf: vec![0.0; max_er],
            early_idx: 0,
            early_taps,
            ap_l,
            ap_r,
            lines,
            line_idx: [0; 4],
            line_gain,
            lp_state: [0.0; 4],
            lp_coeff,
        }
    }

    #[inline]
    fn process_frame(&mut self, in_l: f32, in_r: f32) -> (f32, f32) {
        if self.params.wet <= 1e-5 && self.params.early_mix <= 1e-5 {
            return (in_l, in_r);
        }

        // Early reflections from mono sum.
        let mono = 0.5 * (in_l + in_r);
        self.early_buf[self.early_idx] = mono;
        let er_len = self.early_buf.len();
        let mut er_l = 0.0f32;
        let mut er_r = 0.0f32;
        for &(tap, gl, gr) in &self.early_taps {
            let ridx = (self.early_idx + er_len - tap) % er_len;
            let s = self.early_buf[ridx];
            er_l += s * gl;
            er_r += s * gr;
        }
        self.early_idx += 1;
        if self.early_idx >= er_len {
            self.early_idx = 0;
        }

        // Pre-delay.
        let pd_l = self.predelay_l[self.predelay_idx];
        let pd_r = self.predelay_r[self.predelay_idx];
        self.predelay_l[self.predelay_idx] = in_l;
        self.predelay_r[self.predelay_idx] = in_r;
        self.predelay_idx += 1;
        if self.predelay_idx >= self.predelay_l.len() {
            self.predelay_idx = 0;
        }

        // Stereo input diffusion via 2 cascaded Schroeder allpasses per channel.
        let ap_l0 = self.ap_l[0].process(pd_l);
        let diff_l = self.ap_l[1].process(ap_l0);
        let ap_r0 = self.ap_r[0].process(pd_r);
        let diff_r = self.ap_r[1].process(ap_r0);

        // Read 4 FDN delay lines + per-tap lowpass damping.
        let mut y = [0.0f32; 4];
        let a = self.lp_coeff;
        let b = 1.0 - a;
        for i in 0..4 {
            let raw = self.lines[i][self.line_idx[i]] * self.line_gain[i];
            self.lp_state[i] = b * raw + a * self.lp_state[i];
            y[i] = self.lp_state[i];
        }

        // Orthogonal 4x4 Hadamard feedback matrix (energy-preserving: 0.5 * H4).
        let h0 = 0.5 * (y[0] + y[1] + y[2] + y[3]);
        let h1 = 0.5 * (y[0] - y[1] + y[2] - y[3]);
        let h2 = 0.5 * (y[0] + y[1] - y[2] - y[3]);
        let h3 = 0.5 * (y[0] - y[1] - y[2] + y[3]);

        // Inject diffused stereo input with opposing polarity into lines 2 & 3 for rich width.
        let inj = [
            h0 + 0.5 * diff_l,
            h1 + 0.5 * diff_r,
            h2 + 0.5 * (diff_l - diff_r) * 0.707,
            h3 + 0.5 * (diff_l + diff_r) * 0.707,
        ];
        for i in 0..4 {
            self.lines[i][self.line_idx[i]] = inj[i];
            self.line_idx[i] += 1;
            if self.line_idx[i] >= self.lines[i].len() {
                self.line_idx[i] = 0;
            }
        }

        // Decorrelated stereo tap extraction.
        let late_l = 0.5 * (y[0] + y[1] - y[2] + y[3]);
        let late_r = 0.5 * (y[0] - y[1] + y[2] + y[3]);

        let out_l = in_l + self.params.early_mix * er_l + self.params.wet * late_l;
        let out_r = in_r + self.params.early_mix * er_r + self.params.wet * late_r;
        (out_l, out_r)
    }
}

/// Warm analog soft saturation: transparent below `0.62`, smooth `tanh` knee above.
#[inline]
fn warm_soft_clip(x: f32) -> f32 {
    const KNEE: f32 = 0.62;
    let ax = x.abs();
    if ax <= KNEE {
        x
    } else {
        let excess = (ax - KNEE) / (1.0 - KNEE);
        x.signum() * (KNEE + (1.0 - KNEE) * excess.tanh())
    }
}

/// Studio master bus processing (reverb + DC blocker + warm soft-clip + lookahead brickwall limiter).
///
/// When `seamless_loop` is `true`, the reverb, DC blocker, and limiter are all primed with
/// circular wrap-around tail energy so the loop boundary is click-free.
fn master_process(
    rate: u32,
    left: &mut [f32],
    right: &mut [f32],
    reverb_preset: ReverbPreset,
    ceiling_db: f32,
    seamless_loop: bool,
) {
    let n = left.len().min(right.len());
    if n == 0 {
        return;
    }

    let mut reverb = FdnReverb::new(rate, reverb_preset);
    let mut dc_l = DcBlocker::new(rate as f32);
    let mut dc_r = DcBlocker::new(rate as f32);

    // Prime FDN reverb & DC blockers for circular seamless loops.
    if seamless_loop {
        let rt60 = reverb_preset.params().rt60_secs;
        let prime_secs = (rt60 * 1.9).clamp(1.5, 6.0);
        let prime_frames = (prime_secs * rate as f32).round() as usize;
        let start = n - (prime_frames % n);
        for k in 0..prime_frames {
            let idx = (start + k) % n;
            let (wl, wr) = reverb.process_frame(left[idx], right[idx]);
            let _ = dc_l.process(wl);
            let _ = dc_r.process(wr);
        }
    }

    for i in 0..n {
        let (wl, wr) = reverb.process_frame(left[i], right[i]);
        left[i] = warm_soft_clip(dc_l.process(wl));
        right[i] = warm_soft_clip(dc_r.process(wr));
    }

    // Lookahead brickwall peak limiter targeting `ceiling_db` (e.g. -1.2 dBFS -> true peak <= -1.0 dBFS).
    let ceiling = 10.0f32.powf(ceiling_db / 20.0).clamp(0.2, 0.95);
    let lookahead = ((0.0025 * rate as f32).round() as usize).clamp(8, 256);
    let release_coeff = (-1.0 / (0.085 * rate as f32)).exp();
    let attack_coeff = (-1.0 / (0.0012 * rate as f32)).exp();

    let mut gain = 1.0f32;
    let mut env_peak = 0.0f32;

    if seamless_loop {
        let prime = (rate as usize / 2).min(n);
        let start = n - prime;
        for k in 0..prime {
            let idx = (start + k + lookahead) % n;
            let pk = left[idx].abs().max(right[idx].abs());
            if pk > env_peak {
                env_peak = attack_coeff * env_peak + (1.0 - attack_coeff) * pk;
            } else {
                env_peak = release_coeff * env_peak + (1.0 - release_coeff) * pk;
            }
            let target_gain = if env_peak > ceiling {
                ceiling / env_peak
            } else {
                1.0
            };
            gain = if target_gain < gain {
                attack_coeff * gain + (1.0 - attack_coeff) * target_gain
            } else {
                release_coeff * gain + (1.0 - release_coeff) * target_gain
            };
        }
    }

    // Compute sliding lookahead peak using a simple ring buffer of future peak amplitudes.
    let mut out_l = vec![0.0f32; n];
    let mut out_r = vec![0.0f32; n];
    for i in 0..n {
        // Inspect a small lookahead window (`i .. i + lookahead`) sampled sparsely for speed & exactness.
        let mut ahead_pk = left[i].abs().max(right[i].abs());
        let step = (lookahead / 16).max(1);
        let mut j = step;
        while j <= lookahead {
            let idx = if seamless_loop {
                (i + j) % n
            } else {
                (i + j).min(n - 1)
            };
            let pk = left[idx].abs().max(right[idx].abs());
            if pk > ahead_pk {
                ahead_pk = pk;
            }
            j += step;
        }
        if ahead_pk > env_peak {
            env_peak = attack_coeff * env_peak + (1.0 - attack_coeff) * ahead_pk;
        } else {
            env_peak = release_coeff * env_peak + (1.0 - release_coeff) * ahead_pk;
        }
        let target_gain = if env_peak > ceiling {
            ceiling / env_peak
        } else {
            1.0
        };
        gain = if target_gain < gain {
            attack_coeff * gain + (1.0 - attack_coeff) * target_gain
        } else {
            release_coeff * gain + (1.0 - release_coeff) * target_gain
        };

        // Instantaneous brickwall safeguard guarantees strictly <= ceiling.
        let cur_pk = left[i].abs().max(right[i].abs());
        let final_gain = if cur_pk * gain > ceiling {
            ceiling / cur_pk
        } else {
            gain
        };
        out_l[i] = (left[i] * final_gain).clamp(-ceiling, ceiling);
        out_r[i] = (right[i] * final_gain).clamp(-ceiling, ceiling);
    }

    // 4x oversampled inter-sample true-peak safeguard: guarantees true peak <= -1.0 dBFS
    // even on blistering 1.5ms supersonic crack transients without squashing average loudness.
    let tp_ceiling = 10.0f32.powf((ceiling_db.min(-1.0) + 0.05) / 20.0).min(0.888);
    if n >= 4 {
        let mut isp_gain = vec![1.0f32; n];
        let mut needs_isp = false;
        for ch in [&out_l, &out_r] {
            for i in 0..(n - 1) {
                let y0 = ch[i.saturating_sub(1)];
                let y1 = ch[i];
                let y2 = ch[i + 1];
                let y3 = ch[(i + 2).min(n - 1)];
                let mut local_pk = y1.abs().max(y2.abs());
                for &t in &[0.25f32, 0.5, 0.75] {
                    local_pk = local_pk.max(catmull_rom(y0, y1, y2, y3, t).abs());
                }
                if local_pk > tp_ceiling {
                    needs_isp = true;
                    let req = (tp_ceiling / local_pk) * 0.992;
                    // Smooth Hann-shaped micro-dip over ±12 samples around the ISP.
                    let lo = i.saturating_sub(12);
                    let hi = (i + 13).min(n - 1);
                    for (k, gslot) in isp_gain[lo..=hi].iter_mut().enumerate() {
                        let dist = ((lo + k) as f32 - (i as f32 + 0.5)).abs() / 12.5;
                        let w = 0.5 * (1.0 + (dist.min(1.0) * PI).cos());
                        let g = 1.0 - w * (1.0 - req);
                        *gslot = (*gslot).min(g);
                    }
                }
            }
        }
        if needs_isp {
            for i in 0..n {
                out_l[i] *= isp_gain[i];
                out_r[i] *= isp_gain[i];
            }
        }
    }

    left[..n].copy_from_slice(&out_l);
    right[..n].copy_from_slice(&out_r);
}

// ============================================================================
// Physical-Modeling Instruments
// ============================================================================

/// Built-in physical-modeling musical instruments.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstrumentKind {
    Lute,
    Harp,
    Cello,
    Horn,
    Flute,
    WarDrum,
    CathedralBell,
    DarkPad,
}

#[inline]
fn midi_to_hz(midi: u8) -> f32 {
    440.0 * 2.0f32.powf((f32::from(midi) - 69.0) / 12.0)
}

/// Helper to add a voice sample pair into a stereo bus with optional circular loop wrapping.
#[inline]
fn mix_sample(
    left: &mut [f32],
    right: &mut [f32],
    idx: usize,
    sl: f32,
    sr: f32,
    wrap_len: Option<usize>,
) {
    let target = match wrap_len {
        Some(len) if len > 0 => idx % len,
        _ => {
            if idx >= left.len() {
                return;
            }
            idx
        }
    };
    left[target] += sl;
    right[target] += sr;
}

/// Render one note of the given physical-modeling instrument into `(left, right)`.
#[allow(clippy::too_many_arguments)]
fn render_instrument_note(
    kind: InstrumentKind,
    midi: u8,
    start_frame: usize,
    dur_frames: usize,
    velocity: f32,
    track_gain: f32,
    pan: f32,
    rate: u32,
    seed: u64,
    wrap_len: Option<usize>,
    left: &mut [f32],
    right: &mut [f32],
) {
    let vel = velocity.clamp(0.05, 1.0);
    let freq = midi_to_hz(midi);
    let sr = rate as f32;
    let mut rng = Rng::new(seed ^ (u64::from(midi) << 16) ^ (start_frame as u64));
    let (pan_l, pan_r) = pan_gains(pan);
    let gain_l = track_gain * pan_l;
    let gain_r = track_gain * pan_r;

    match kind {
        InstrumentKind::Lute | InstrumentKind::Harp => {
            let is_harp = kind == InstrumentKind::Harp;
            // Extended Karplus-Strong with 1st-order Thiran allpass fractional tuning,
            // pick-position comb filter, velocity-scaled pluck brightness, and wooden body resonance.
            let exact_delay = (sr / freq).clamp(8.0, sr * 0.12);
            // Account for 0.5 sample delay from the 2-point loop lowpass filter.
            let delay_minus_lp = (exact_delay - 0.5).max(4.0);
            let int_delay = delay_minus_lp.floor() as usize;
            let frac = (delay_minus_lp - int_delay as f32).clamp(0.01, 0.99);
            let ap_c = (1.0 - frac) / (1.0 + frac);

            let mut ring = vec![0.0f32; int_delay.max(4)];
            // Filtered noise + gentle triangular pluck displacement.
            let mut exc_lp = Biquad::lowpass(
                sr,
                if is_harp {
                    1400.0 + 3600.0 * vel
                } else {
                    2400.0 + 4800.0 * vel
                },
                0.75,
            );
            let mut raw_exc = vec![0.0f32; ring.len()];
            for (i, slot) in raw_exc.iter_mut().enumerate() {
                let tri = 1.0 - 2.0 * ((i as f32 / ring.len() as f32) - 0.5).abs();
                let n = rng.next_bipolar() * 0.82 + (tri - 0.5) * 0.45;
                *slot = exc_lp.process(n);
            }
            // Pick-position comb filter (lute picked near bridge 0.23, harp near center 0.42).
            let pick_ratio = if is_harp { 0.42 } else { 0.23 };
            let pick_offset = ((ring.len() as f32 * pick_ratio).round() as usize).max(1);
            let mut mean = 0.0f32;
            for i in 0..ring.len() {
                let shifted = if i >= pick_offset {
                    raw_exc[i - pick_offset]
                } else {
                    0.0
                };
                ring[i] = (raw_exc[i] - 0.85 * shifted) * (0.45 + 0.55 * vel);
                mean += ring[i];
            }
            // Remove initial DC from excitation.
            mean /= ring.len() as f32;
            for s in &mut ring {
                *s -= mean;
            }

            let release_secs = if is_harp { 1.85 } else { 0.72 };
            let total_frames = dur_frames + (release_secs * sr) as usize;
            // Pitch-dependent loop damping so low strings bloom longer than high strings.
            let base_decay = if is_harp { 0.9986 } else { 0.9968 };
            let sustain_g = (base_decay - (freq / 4200.0) * 0.0045).clamp(0.985, 0.9992);
            let release_g = if is_harp { 0.9955 } else { 0.986 };
            let brightness = if is_harp { 0.34 } else { 0.22 };

            let mut body1 = Biquad::peaking(
                sr,
                if is_harp { 260.0 } else { 195.0 },
                2.2,
                if is_harp { 4.0 } else { 4.8 },
            );
            let mut body2 = Biquad::peaking(
                sr,
                if is_harp { 780.0 } else { 490.0 },
                2.0,
                if is_harp { 2.6 } else { 3.2 },
            );
            let mut prev_out = 0.0f32;
            let mut ap_prev_in = 0.0f32;
            let mut ap_prev_out = 0.0f32;
            let mut idx = 0usize;
            let len = ring.len();
            let mut oct_phase = 0.0f32;
            let oct_inc = TAU * (freq * 2.0) / sr;

            for i in 0..total_frames {
                let delayed = ring[idx];
                // 1st-order Thiran fractional allpass.
                let tuned = ap_c * delayed + ap_prev_in - ap_c * ap_prev_out;
                ap_prev_in = delayed;
                ap_prev_out = tuned;

                let g = if i < dur_frames { sustain_g } else { release_g };
                let filtered = g * ((1.0 - brightness) * tuned + brightness * prev_out);
                prev_out = tuned;
                ring[idx] = filtered;
                idx += 1;
                if idx >= len {
                    idx = 0;
                }

                // Subtle sympathetic octave glow on harp.
                let body = body2.process(body1.process(tuned));
                let shimmer = if is_harp {
                    let env = (-(i as f32) / (0.55 * sr)).exp();
                    oct_phase += oct_inc;
                    0.06 * vel * env * oct_phase.sin()
                } else {
                    0.0
                };
                // Smooth 1.5ms onset & 30ms end fade.
                let atk = (i as f32 / (0.0015 * sr)).min(1.0);
                let tail_fade = if i + 512 > total_frames {
                    (total_frames - i) as f32 / 512.0
                } else {
                    1.0
                };
                let sig = (body + shimmer) * atk * tail_fade * 0.92;
                mix_sample(
                    left,
                    right,
                    start_frame + i,
                    sig * gain_l,
                    sig * gain_r,
                    wrap_len,
                );
            }
        }
        InstrumentKind::Cello => {
            // Bowed string ensemble: 3 detuned PolyBLEP sawtooths, delayed 5.2 Hz vibrato,
            // wooden cello body formant filters, subtle bow rosin texture.
            let is_staccato = (dur_frames as f32 / sr) < 0.36;
            let atk_s = if is_staccato { 0.022 } else { 0.075 };
            let rel_s = if is_staccato { 0.11 } else { 0.24 };
            let rel_frames = (rel_s * sr) as usize;
            let total_frames = dur_frames + rel_frames;

            let detunes = [0.9968f32, 1.0, 1.0036]; // ~ -5.5c, 0c, +6.2c
            let mut phases = [rng.next_f32(), rng.next_f32(), rng.next_f32()];
            let mut vib_phase = rng.next_f32() * TAU;
            let vib_inc = TAU * 5.2 / sr;

            let mut body_air = Biquad::peaking(sr, 132.0, 2.4, 4.5);
            let mut body_wood = Biquad::peaking(sr, 265.0, 2.1, 3.8);
            let mut body_bridge = Biquad::peaking(sr, 640.0, 1.8, 2.0);
            let mut tone_lp = Biquad::lowpass(sr, 1150.0 + 1750.0 * vel, 0.85);
            let mut rosin_bp = Biquad::bandpass(sr, 2600.0, 2.2);
            let mut sub_phase = rng.next_f32() * TAU;

            for i in 0..total_frames {
                let t = i as f32 / sr;
                // Vibrato ramps in gracefully on sustained bowed notes.
                let vib_depth = if is_staccato {
                    0.0025
                } else {
                    0.0085 * ((t - 0.12).max(0.0) / 0.28).min(1.0)
                };
                vib_phase += vib_inc;
                let vib_mul = 1.0 + vib_depth * vib_phase.sin();

                let mut v_l = 0.0f32;
                let mut v_r = 0.0f32;
                for k in 0..3 {
                    let dt = (freq * detunes[k] * vib_mul / sr).clamp(1e-5, 0.45);
                    phases[k] += dt;
                    if phases[k] >= 1.0 {
                        phases[k] -= 1.0;
                    }
                    let mut saw = 2.0 * phases[k] - 1.0;
                    saw -= poly_blep(phases[k], dt);
                    // Subtle stereo ensemble spread across the 3 string players.
                    match k {
                        0 => {
                            v_l += saw * 0.42;
                            v_r += saw * 0.24;
                        }
                        1 => {
                            v_l += saw * 0.34;
                            v_r += saw * 0.34;
                        }
                        _ => {
                            v_l += saw * 0.24;
                            v_r += saw * 0.42;
                        }
                    }
                }
                sub_phase += TAU * freq * vib_mul / sr;
                let warm_fund = 0.26 * sub_phase.sin();
                let rosin = rosin_bp.process(rng.next_bipolar())
                    * 0.055
                    * (0.35 + 0.65 * (-t / 0.055).exp());

                let mono_core = 0.5 * (v_l + v_r) + warm_fund + rosin;
                let shaped = tone_lp.process(
                    body_bridge.process(body_wood.process(body_air.process(mono_core))),
                );
                let side = 0.28 * (v_l - v_r);

                let env = if i < dur_frames {
                    let a = (t / atk_s).min(1.0);
                    let bow_swell = 0.88 + 0.12 * (1.0 - (-t / 0.18).exp());
                    a * a * bow_swell
                } else {
                    let r = (i - dur_frames) as f32 / rel_frames.max(1) as f32;
                    (1.0 - r).max(0.0).powf(1.6)
                };

                let amp = env * vel * 0.44;
                mix_sample(
                    left,
                    right,
                    start_frame + i,
                    (shaped + side) * amp * gain_l,
                    (shaped - side) * amp * gain_r,
                    wrap_len,
                );
            }
        }
        InstrumentKind::Horn => {
            // Warm medieval/cinematic French Horn: brass-lip FM + sweeping resonant lowpass
            // + slight pitch-scoop onset + warm breath chiff.
            let atk_s = 0.055f32;
            let rel_s = 0.22f32;
            let rel_frames = (rel_s * sr) as usize;
            let total_frames = dur_frames + rel_frames;

            let mut car_phase = rng.next_f32() * TAU;
            let mut mod_phase = car_phase;
            let mut vib_phase = rng.next_f32() * TAU;
            let mut lp = Biquad::lowpass(sr, 700.0, 1.35);
            let mut bell_eq = Biquad::peaking(sr, 680.0, 1.6, 3.2);
            let mut air_bp = Biquad::bandpass(sr, 1200.0, 1.8);

            for i in 0..total_frames {
                let t = i as f32 / sr;
                // Natural lip pitch scoop at attack (-22 cents -> 0 over 35ms).
                let scoop = 1.0 - 0.013 * (-t / 0.014).exp();
                vib_phase += TAU * 4.8 / sr;
                let vib = 1.0 + 0.004 * ((t - 0.18).max(0.0) / 0.3).min(1.0) * vib_phase.sin();
                let inst_f = freq * scoop * vib;

                let env = if i < dur_frames {
                    let a = (t / atk_s).min(1.0);
                    let brass_bloom = 0.85 + 0.22 * (-((t - 0.09).max(0.0)) / 0.24).exp();
                    a * brass_bloom.min(1.05)
                } else {
                    let r = (i - dur_frames) as f32 / rel_frames.max(1) as f32;
                    (1.0 - r).max(0.0).powf(1.5)
                };

                // Update sweeping brass filter every 16 samples.
                if i & 15 == 0 {
                    let cutoff = 420.0 + (1250.0 + 1350.0 * vel) * env.clamp(0.0, 1.0);
                    lp.set_lowpass(sr, cutoff, 1.3);
                }

                let inc = TAU * inst_f / sr;
                car_phase += inc;
                mod_phase += inc;
                let mod_index = (0.35 + (1.45 + 1.15 * vel) * env) * 0.95;
                let fm = (car_phase + mod_index * (mod_phase.sin() + 0.22 * (2.0 * mod_phase).sin()))
                    .sin();
                let air = air_bp.process(rng.next_bipolar()) * 0.08 * (-t / 0.032).exp();

                let body = bell_eq.process(lp.process(fm + air));
                let sig = body * env * vel * 0.48;
                mix_sample(
                    left,
                    right,
                    start_frame + i,
                    sig * gain_l,
                    sig * gain_r,
                    wrap_len,
                );
            }
        }
        InstrumentKind::Flute => {
            // Air-jet medieval flute: warm fundamental + 2nd/3rd harmonics + bandpassed
            // onset breath chiff + gentle vibrato.
            let atk_s = 0.048f32;
            let rel_s = 0.14f32;
            let rel_frames = (rel_s * sr) as usize;
            let total_frames = dur_frames + rel_frames;

            let mut phase = rng.next_f32() * TAU;
            let mut vib_phase = rng.next_f32() * TAU;
            let mut chiff_bp = Biquad::bandpass(sr, (freq * 2.15).clamp(600.0, 4800.0), 3.4);
            let mut body_lp = Biquad::lowpass(sr, 4200.0, 0.7);

            for i in 0..total_frames {
                let t = i as f32 / sr;
                vib_phase += TAU * 5.4 / sr;
                let vib_ramp = ((t - 0.14).max(0.0) / 0.26).min(1.0);
                let vib_s = vib_phase.sin();
                let pitch_vib = 1.0 + 0.0065 * vib_ramp * vib_s;
                let amp_vib = 1.0 + 0.07 * vib_ramp * vib_s;

                phase += TAU * freq * pitch_vib / sr;
                let tone = phase.sin()
                    + 0.24 * (2.0 * phase).sin()
                    + 0.055 * (3.0 * phase).sin();

                let chiff_env = 0.18 * (-t / 0.028).exp() + 0.042;
                let breath = chiff_bp.process(rng.next_bipolar()) * chiff_env;

                let env = if i < dur_frames {
                    let a = (t / atk_s).min(1.0);
                    let gentle_arc = 1.0 - 0.12 * (t / ((dur_frames as f32 / sr).max(0.2))).min(1.0);
                    a * gentle_arc
                } else {
                    let r = (i - dur_frames) as f32 / rel_frames.max(1) as f32;
                    (1.0 - r).max(0.0).powf(1.5)
                };

                let sig = body_lp.process(tone * 0.72 + breath) * env * amp_vib * vel * 0.44;
                mix_sample(
                    left,
                    right,
                    start_frame + i,
                    sig * gain_l,
                    sig * gain_r,
                    wrap_len,
                );
            }
        }
        InstrumentKind::WarDrum => {
            // Physical membrane war drum: pitch-drop fundamental + Bessel circular membrane
            // overtones + crisp leather mallet attack burst.
            let decay_s = (0.34 + 0.28 * vel).min(0.65);
            let total_frames = ((decay_s + 0.15) * sr) as usize;
            let base_f = freq.clamp(42.0, 210.0);

            let mut p0 = 0.0f32;
            let mut p1 = 0.0f32;
            let mut p2 = 0.0f32;
            let mut mallet_bp = Biquad::bandpass(sr, 780.0 + 950.0 * vel, 1.4);
            let mut drum_lp = Biquad::lowpass(sr, 1800.0, 0.8);

            for i in 0..total_frames {
                let t = i as f32 / sr;
                // Membrane tension pitch drop on strike: 1.95x -> 1.0x over ~18ms.
                let drop = 1.0 + 0.95 * (-t / 0.017).exp();
                let f0 = base_f * drop;
                p0 += TAU * f0 / sr;
                p1 += TAU * (f0 * 1.594) / sr;
                p2 += TAU * (f0 * 2.136) / sr;

                let e0 = (-t / (0.19 + 0.14 * vel)).exp();
                let e1 = (-t / 0.095).exp();
                let e2 = (-t / 0.048).exp();
                let membrane = p0.sin() * e0 + 0.34 * p1.sin() * e1 + 0.16 * p2.sin() * e2;

                // Crisp leather mallet slap.
                let mallet_env = (-t / 0.0085).exp();
                let mallet = mallet_bp.process(rng.next_bipolar()) * mallet_env * 0.72;

                let atk = (t / 0.0012).min(1.0);
                let driven = (drum_lp.process(membrane + mallet) * (1.25 + 0.75 * vel)).tanh();
                let sig = driven * atk * vel * 0.76;
                mix_sample(
                    left,
                    right,
                    start_frame + i,
                    sig * gain_l,
                    sig * gain_r,
                    wrap_len,
                );
            }
        }
        InstrumentKind::CathedralBell => {
            // Inharmonic cast-bronze bell partials (hum, prime, minor tierce, fifth, nominal,
            // superquint, octave nominal) with strike FM shimmer & natural beating.
            let total_frames = (dur_frames + (3.2 * sr) as usize).min((5.5 * sr) as usize);
            let partials: [(f32, f32, f32, f32); 7] = [
                (0.500, 0.24, 3.60, 0.15),  // Hum
                (1.000, 0.62, 2.75, 0.42),  // Prime
                (1.183, 0.34, 2.10, 0.35),  // Minor 3rd tierce
                (1.506, 0.22, 1.55, 0.28),  // Fifth
                (2.000, 0.48, 1.45, 0.55),  // Nominal
                (2.756, 0.28, 0.88, 0.65),  // Superquint
                (4.070, 0.18, 0.46, 0.80),  // Upper shimmer
            ];
            let mut ph_a = [0.0f32; 7];
            let mut ph_b = [0.0f32; 7];
            let mut strike_bp = Biquad::bandpass(sr, (freq * 4.5).clamp(1200.0, 6500.0), 2.5);

            for i in 0..total_frames {
                let t = i as f32 / sr;
                let atk = (t / 0.002).min(1.0);
                let tail_fade = if i + 1024 > total_frames {
                    (total_frames - i) as f32 / 1024.0
                } else {
                    1.0
                };
                let mut sum_l = 0.0f32;
                let mut sum_r = 0.0f32;
                for (k, &(ratio, amp, tau, beat_hz)) in partials.iter().enumerate() {
                    let f = freq * ratio;
                    if f >= sr * 0.44 {
                        continue;
                    }
                    ph_a[k] += TAU * f / sr;
                    ph_b[k] += TAU * (f + beat_hz) / sr;
                    let env = (-t / tau).exp();
                    let sa = ph_a[k].sin();
                    let sb = ph_b[k].sin();
                    sum_l += (0.62 * sa + 0.38 * sb) * amp * env;
                    sum_r += (0.38 * sa + 0.62 * sb) * amp * env;
                }
                let clapper = strike_bp.process(rng.next_bipolar()) * (-t / 0.012).exp() * 0.42;
                let scale = atk * tail_fade * vel * 0.34;
                mix_sample(
                    left,
                    right,
                    start_frame + i,
                    (sum_l + clapper) * scale * gain_l,
                    (sum_r + clapper) * scale * gain_r,
                    wrap_len,
                );
            }
        }
        InstrumentKind::DarkPad => {
            // Gothic/Lovecraftian choir drone pad: 5 detuned soft-saw/sine voices through
            // slowly morphing vowel-formant biquads ("oo" <-> "ah") with lush stereo chorus.
            let atk_s = 0.58f32;
            let rel_s = 0.95f32;
            let rel_frames = (rel_s * sr) as usize;
            let total_frames = dur_frames + rel_frames;

            let detunes = [0.5f32, 0.9948, 1.0, 1.0054, 1.498]; // Sub octave, -9c, 0c, +9c, subtle 5th
            let amps = [0.34f32, 0.30, 0.34, 0.30, 0.10];
            let mut phases = [
                rng.next_f32(),
                rng.next_f32(),
                rng.next_f32(),
                rng.next_f32(),
                rng.next_f32(),
            ];
            let mut lfo_phase = rng.next_f32() * TAU;

            let mut f1_l = Biquad::bandpass(sr, 380.0, 3.2);
            let mut f2_l = Biquad::bandpass(sr, 860.0, 4.0);
            let mut f1_r = Biquad::bandpass(sr, 395.0, 3.2);
            let mut f2_r = Biquad::bandpass(sr, 890.0, 4.0);
            let mut warm_lp_l = Biquad::lowpass(sr, 1250.0, 0.75);
            let mut warm_lp_r = Biquad::lowpass(sr, 1250.0, 0.75);

            for i in 0..total_frames {
                let t = i as f32 / sr;
                lfo_phase += TAU * 0.16 / sr;
                if i & 31 == 0 {
                    let m = 0.5 + 0.5 * lfo_phase.sin();
                    // Morph between dark cathedral "oo" (300/720 Hz) and haunting "ah" (560/1080 Hz).
                    f1_l.set_bandpass(sr, 300.0 + 240.0 * m, 3.0);
                    f2_l.set_bandpass(sr, 720.0 + 360.0 * m, 3.8);
                    f1_r.set_bandpass(sr, 315.0 + 235.0 * (1.0 - m), 3.0);
                    f2_r.set_bandpass(sr, 750.0 + 350.0 * (1.0 - m), 3.8);
                }

                let mut raw_l = 0.0f32;
                let mut raw_r = 0.0f32;
                for k in 0..5 {
                    let dt = (freq * detunes[k] / sr).clamp(1e-5, 0.45);
                    phases[k] += dt;
                    if phases[k] >= 1.0 {
                        phases[k] -= 1.0;
                    }
                    let mut saw = 2.0 * phases[k] - 1.0;
                    saw -= poly_blep(phases[k], dt);
                    let soft = 0.62 * saw + 0.38 * (phases[k] * TAU).sin();
                    let a = amps[k];
                    match k {
                        1 => {
                            raw_l += soft * a * 1.15;
                            raw_r += soft * a * 0.75;
                        }
                        3 => {
                            raw_l += soft * a * 0.75;
                            raw_r += soft * a * 1.15;
                        }
                        _ => {
                            raw_l += soft * a;
                            raw_r += soft * a;
                        }
                    }
                }

                let choir_l = f1_l.process(raw_l) * 0.95
                    + f2_l.process(raw_l) * 0.55
                    + warm_lp_l.process(raw_l) * 0.36;
                let choir_r = f1_r.process(raw_r) * 0.95
                    + f2_r.process(raw_r) * 0.55
                    + warm_lp_r.process(raw_r) * 0.36;

                let env = if i < dur_frames {
                    let a = (t / atk_s).min(1.0);
                    0.5 - 0.5 * (a * PI).cos()
                } else {
                    let r = (i - dur_frames) as f32 / rel_frames.max(1) as f32;
                    (0.5 + 0.5 * (r.min(1.0) * PI).cos()).powf(1.3)
                };

                let amp = env * vel * 0.38;
                mix_sample(
                    left,
                    right,
                    start_frame + i,
                    choir_l * amp * gain_l,
                    choir_r * amp * gain_r,
                    wrap_len,
                );
            }
        }
    }
}

// ============================================================================
// Symbolic Agent Score Format (`ScoreRecipe` / `*.score.json`)
// ============================================================================

fn default_bpm() -> f32 {
    96.0
}
fn default_beats_per_bar() -> u32 {
    4
}
fn default_loop_bars() -> u32 {
    8
}
fn default_stem() -> String {
    "base".to_owned()
}
fn default_gain() -> f32 {
    0.7
}
fn default_velocity() -> f32 {
    0.8
}
fn default_one() -> f32 {
    1.0
}

/// Symbolic multi-stem musical score JSON format (`*.score.json`) designed for LLM agents.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoreRecipe {
    pub title: String,
    #[serde(default = "default_bpm")]
    pub bpm: f32,
    #[serde(default = "default_beats_per_bar")]
    pub beats_per_bar: u32,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub reverb: ReverbPreset,
    #[serde(default = "default_loop_bars")]
    pub loop_bars: u32,
    pub tracks: Vec<ScoreTrack>,
}

/// A single instrument track contributing to a named adaptive stem (`"base"`, `"explore"`, `"combat"`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoreTrack {
    pub id: String,
    pub instrument: InstrumentKind,
    #[serde(default = "default_stem")]
    pub stem: String,
    #[serde(default = "default_gain")]
    pub gain: f32,
    #[serde(default)]
    pub pan: f32,
    #[serde(default)]
    pub pattern: String,
    #[serde(default)]
    pub notes: Vec<ScoreNote>,
}

/// Explicit MIDI note event inside a `ScoreTrack`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoreNote {
    pub pitch: u8,
    pub start_beat: f32,
    pub duration_beats: f32,
    #[serde(default = "default_velocity")]
    pub velocity: f32,
}

/// Rendered seamless looping score with full mastered stereo mix and aligned stems.
#[derive(Debug, Clone)]
pub struct RenderedScore {
    pub title: String,
    pub rate: u32,
    pub loop_bars: u32,
    pub bpm: f32,
    pub mix: StereoPcm,
    pub stems: BTreeMap<String, StereoPcm>,
}

fn parse_pitch_class(s: &str) -> Option<(i32, usize)> {
    let bytes = s.as_bytes();
    let base = match *bytes.first()? {
        b'C' | b'c' => 0,
        b'D' | b'd' => 2,
        b'E' | b'e' => 4,
        b'F' | b'f' => 5,
        b'G' | b'g' => 7,
        b'A' | b'a' => 9,
        b'B' | b'b' => 11,
        _ => return None,
    };
    let mut consumed = 1;
    let mut accidental = 0;
    if let Some(&b) = bytes.get(1) {
        if b == b'#' {
            accidental = 1;
            consumed = 2;
        } else if b == b'b' {
            accidental = -1;
            consumed = 2;
        }
    }
    Some((base + accidental, consumed))
}

fn parse_single_note_midi(sym: &str) -> Option<u8> {
    let (pc, consumed) = parse_pitch_class(sym)?;
    let oct_str = &sym[consumed..];
    if oct_str.is_empty() {
        return None;
    }
    let octave: i32 = oct_str.parse().ok()?;
    let midi = (octave + 1) * 12 + pc;
    if (0..=127).contains(&midi) {
        Some(midi as u8)
    } else {
        None
    }
}

fn parse_chord_midis(sym: &str) -> Option<Vec<u8>> {
    let (pc, consumed) = parse_pitch_class(sym)?;
    let rest = &sym[consumed..];

    // Check optional trailing octave digit after quality (e.g. "Dm4", "Am2").
    let (qual, octave) = match rest {
        "" => ("", 3),
        "7" => ("7", 3),
        "m" | "min" | "maj" | "dim" | "aug" | "sus2" | "sus4" | "m7" | "maj7" | "dim7"
        | "add9" | "m9" | "5" => (rest, 3),
        _ => {
            // Try peeling trailing octave digit if quality precedes it (e.g. "Dm4", "Gm2").
            let bytes = rest.as_bytes();
            if bytes.len() >= 2 && bytes[bytes.len() - 1].is_ascii_digit() {
                let q = &rest[..bytes.len() - 1];
                let o = i32::from(bytes[bytes.len() - 1] - b'0');
                if matches!(
                    q,
                    "m" | "min" | "maj" | "dim" | "aug" | "sus2" | "sus4" | "m7" | "maj7"
                ) {
                    (q, o)
                } else {
                    return None;
                }
            } else {
                return None;
            }
        }
    };

    let intervals: &[i32] = match qual {
        "" | "maj" => &[0, 4, 7],
        "m" | "min" => &[0, 3, 7],
        "dim" => &[0, 3, 6],
        "aug" => &[0, 4, 8],
        "sus2" => &[0, 2, 7],
        "sus4" => &[0, 5, 7],
        "5" => &[0, 7, 12],
        "7" => &[0, 4, 7, 10],
        "m7" => &[0, 3, 7, 10],
        "maj7" => &[0, 4, 7, 11],
        "dim7" => &[0, 3, 6, 9],
        "add9" => &[0, 4, 7, 14],
        "m9" => &[0, 3, 7, 10, 14],
        _ => return None,
    };

    let root = (octave + 1) * 12 + pc;
    let notes: Vec<u8> = intervals
        .iter()
        .filter_map(|&iv| {
            let m = root + iv;
            (0..=127).contains(&m).then_some(m as u8)
        })
        .collect();
    (!notes.is_empty()).then_some(notes)
}

fn parse_duration_beats(dur: &str) -> Result<f32> {
    if dur.is_empty() {
        return Ok(1.0);
    }
    let dots = dur.chars().rev().take_while(|&c| c == '.').count();
    let core = &dur[..dur.len() - dots];
    let base = match core {
        "w" | "W" => 4.0,
        "h" | "H" => 2.0,
        "q" | "Q" => 1.0,
        "e" | "E" => 0.5,
        "s" | "S" => 0.25,
        "t" | "T" => 1.0 / 3.0,
        other => other
            .parse::<f32>()
            .with_context(|| format!("invalid note duration '{dur}'"))?,
    };
    ensure!(base > 0.0 && base.is_finite(), "non-positive duration '{dur}'");
    let dot_mul = match dots {
        0 => 1.0,
        1 => 1.5,
        2 => 1.75,
        _ => bail!("too many duration dots in '{dur}'"),
    };
    Ok(base * dot_mul)
}

/// Parse the compact LLM-friendly symbolic pattern syntax into `ScoreNote` events.
///
/// Examples:
/// - Notes: `"D4:q"`, `"F#4:e"`, `"Bb3:h"`, dotted `"D4:q."`, velocity `"A4:e@0.65"`
/// - Rests: `"R:q"`, `"R:h."`, `"R:w"`
/// - Chords: `"Dm:w"`, `"A7:h"`, `"Gm:h"`, `"C:q"`, explicit brackets `"[D4,F4,A4]:h"`
/// - Visual bar separators: `"|"`
pub fn parse_pattern(pattern: &str) -> Result<Vec<ScoreNote>> {
    let mut notes = Vec::new();
    let mut beat = 0.0f32;

    for raw_tok in pattern.split_whitespace() {
        if raw_tok == "|" || raw_tok == "||" {
            continue;
        }
        let (body, vel) = match raw_tok.split_once('@') {
            Some((b, v)) => {
                let parsed: f32 = v
                    .parse()
                    .with_context(|| format!("invalid velocity in token '{raw_tok}'"))?;
                (b, parsed.clamp(0.05, 1.0))
            }
            None => (raw_tok, 0.8),
        };
        let (sym, dur_str) = match body.split_once(':') {
            Some((s, d)) => (s, d),
            None => (body, "q"),
        };
        let dur_beats = parse_duration_beats(dur_str)?;

        if matches!(sym, "R" | "r" | "-" | "_") {
            beat += dur_beats;
            continue;
        }

        // Explicit bracket chord: [D4,F4,A4]
        if sym.starts_with('[') && sym.ends_with(']') {
            let inner = &sym[1..sym.len() - 1];
            for part in inner.split(',') {
                let p = part.trim();
                let midi = parse_single_note_midi(p)
                    .with_context(|| format!("invalid pitch '{p}' in chord '{raw_tok}'"))?;
                notes.push(ScoreNote {
                    pitch: midi,
                    start_beat: beat,
                    duration_beats: dur_beats,
                    velocity: vel,
                });
            }
            beat += dur_beats;
            continue;
        }

        // Distinguish chords ("Dm", "A7", "Gm", "C", "Bb", "Dm4") from single pitches ("D4", "F#4", "Bb3").
        let is_dom7 = sym.ends_with('7') && {
            parse_pitch_class(sym).is_some_and(|(_, c)| c + 1 == sym.len())
        };
        let midis = if !is_dom7 {
            if let Some(m) = parse_single_note_midi(sym) {
                vec![m]
            } else {
                parse_chord_midis(sym)
                    .with_context(|| format!("invalid note/chord token '{raw_tok}'"))?
            }
        } else {
            parse_chord_midis(sym)
                .with_context(|| format!("invalid chord token '{raw_tok}'"))?
        };

        for m in midis {
            notes.push(ScoreNote {
                pitch: m,
                start_beat: beat,
                duration_beats: dur_beats,
                velocity: vel,
            });
        }
        beat += dur_beats;
    }

    Ok(notes)
}

fn hash_str(s: &str) -> u64 {
    let mut h = 0xCBF2_9CE4_8422_2325u64;
    for &b in s.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

/// Render a symbolic `ScoreRecipe` into a full mastered `StereoPcm` mix AND aligned per-stem
/// seamless loops with circular reverb tail wrap-around.
pub fn render_score(recipe: &ScoreRecipe, rate: u32) -> Result<RenderedScore> {
    ensure!(
        (8_000..=48_000).contains(&rate),
        "sample rate {rate} outside 8000..=48000 Hz"
    );
    ensure!(
        recipe.bpm >= 30.0 && recipe.bpm <= 260.0,
        "bpm {} out of range 30..=260",
        recipe.bpm
    );
    ensure!(
        recipe.beats_per_bar >= 1 && recipe.beats_per_bar <= 16,
        "beats_per_bar {} out of range",
        recipe.beats_per_bar
    );
    ensure!(
        recipe.loop_bars >= 1 && recipe.loop_bars <= 64,
        "loop_bars {} out of range",
        recipe.loop_bars
    );
    ensure!(!recipe.tracks.is_empty(), "score has no tracks");

    let total_beats = (recipe.loop_bars * recipe.beats_per_bar) as f32;
    let secs_per_beat = 60.0 / recipe.bpm;
    let loop_frames = ((total_beats * secs_per_beat) * rate as f32).round() as usize;
    ensure!(loop_frames >= 256, "loop length too short");

    // Group tracks by stem name.
    let mut by_stem: BTreeMap<String, Vec<&ScoreTrack>> = BTreeMap::new();
    for track in &recipe.tracks {
        let stem = if track.stem.trim().is_empty() {
            "base".to_owned()
        } else {
            track.stem.clone()
        };
        by_stem.entry(stem).or_default().push(track);
    }

    let mut mix_l = vec![0.0f32; loop_frames];
    let mut mix_r = vec![0.0f32; loop_frames];
    let mut stems = BTreeMap::new();

    let title_hash = hash_str(&recipe.title);

    for (stem_name, tracks) in &by_stem {
        let mut dry_l = vec![0.0f32; loop_frames];
        let mut dry_r = vec![0.0f32; loop_frames];

        for (ti, track) in tracks.iter().enumerate() {
            let mut events = Vec::new();
            if !track.pattern.trim().is_empty() {
                events.extend(parse_pattern(&track.pattern)?);
            }
            events.extend(track.notes.iter().cloned());

            let track_seed = title_hash
                ^ hash_str(&track.id)
                ^ ((ti as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));

            for (ni, note) in events.iter().enumerate() {
                if note.start_beat < 0.0 || note.start_beat >= total_beats {
                    continue;
                }
                let start_frame = ((note.start_beat * secs_per_beat) * rate as f32).round()
                    as usize
                    % loop_frames;
                let dur_frames = ((note.duration_beats.max(0.05) * secs_per_beat) * rate as f32)
                    .round() as usize;
                render_instrument_note(
                    track.instrument,
                    note.pitch,
                    start_frame,
                    dur_frames.max(32),
                    note.velocity,
                    track.gain,
                    track.pan,
                    rate,
                    track_seed ^ (ni as u64).wrapping_mul(0x517C_C1B7_2722_0A95),
                    Some(loop_frames),
                    &mut dry_l,
                    &mut dry_r,
                );
            }
        }

        // Accumulate dry tracks into the full mix before mastering so full mix shares one cohesive space.
        for i in 0..loop_frames {
            mix_l[i] += dry_l[i];
            mix_r[i] += dry_r[i];
        }

        // Master each individual stem with seamless circular reverb wrap-around and safe headroom
        // so simultaneous adaptive stems sum cleanly without clipping.
        let mut stem_l = dry_l;
        let mut stem_r = dry_r;
        master_process(
            rate,
            &mut stem_l,
            &mut stem_r,
            recipe.reverb,
            -2.0, // -2.0 dBFS headroom per stem
            true,
        );
        stems.insert(
            stem_name.clone(),
            float_to_pcm16(rate, &stem_l, &stem_r, 0.89),
        );
    }

    // Master the combined mix through the Studio Master Bus at -1.2 dBFS (guaranteed 0 clips & true peak <= -1.0 dBFS).
    master_process(rate, &mut mix_l, &mut mix_r, recipe.reverb, -1.2, true);
    let mix = float_to_pcm16(rate, &mix_l, &mix_r, 0.891);

    Ok(RenderedScore {
        title: recipe.title.clone(),
        rate,
        loop_bars: recipe.loop_bars,
        bpm: recipe.bpm,
        mix,
        stems,
    })
}

/// Built-in flagship 8-bar D-Dorian medieval/Lovecraftian sanctuary theme (~20.0s loop at 96 BPM).
///
/// Includes three aligned adaptive stems:
/// - `"base"`: Cathedral `DarkPad` choir drone + deep bowed `Cello` pedal
/// - `"explore"`: Karplus-Strong `Lute` arpeggio + haunting `Flute` melody + distant `CathedralBell`
/// - `"combat"`: Driving `WarDrum` percussion + aggressive `Cello` ostinato + dramatic `Horn` fanfare
pub fn preset_dungeon_score() -> ScoreRecipe {
    ScoreRecipe {
        title: "Sanctuary of the Drowned Choir (D Dorian)".to_owned(),
        bpm: 96.0,
        beats_per_bar: 4,
        key: "D dorian".to_owned(),
        reverb: ReverbPreset::Cathedral,
        loop_bars: 8,
        tracks: vec![
            // === BASE STEM: Lush gothic drone + resonant cello pedal ===
            ScoreTrack {
                id: "sanctuary_pad".to_owned(),
                instrument: InstrumentKind::DarkPad,
                stem: "base".to_owned(),
                gain: 0.56,
                pan: 0.0,
                pattern: "Dm3:w@0.72 | C3:w@0.68 | Gm3:h@0.70 Am3:h@0.72 | Dm3:w@0.74 | \
                          Bb2:w@0.74 | C3:h@0.70 Gm3:h@0.72 | Dm3:h@0.74 A7:h@0.76 | Dm3:w@0.72"
                    .to_owned(),
                notes: Vec::new(),
            },
            ScoreTrack {
                id: "cello_pedal".to_owned(),
                instrument: InstrumentKind::Cello,
                stem: "base".to_owned(),
                gain: 0.62,
                pan: -0.14,
                pattern: "D2:h.@0.78 A2:q@0.68 | C2:h.@0.74 G2:q@0.66 | G2:h@0.76 A2:h@0.78 | \
                          D2:h.@0.80 F2:q@0.70 | Bb1:h.@0.82 F2:q@0.72 | C2:h@0.76 G2:h@0.74 | \
                          D2:h@0.80 A2:h@0.84 | D2:h.@0.78 A2:q@0.66"
                    .to_owned(),
                notes: Vec::new(),
            },
            // === EXPLORE STEM: Karplus-Strong lute arpeggio + haunting flute + distant bell ===
            ScoreTrack {
                id: "lute_arpeggio".to_owned(),
                instrument: InstrumentKind::Lute,
                stem: "explore".to_owned(),
                gain: 0.68,
                pan: -0.32,
                pattern: "D3:e@0.78 A3:e@0.64 F4:e@0.72 D4:e@0.62 A3:e@0.66 F4:e@0.70 E4:e@0.64 D4:e@0.60 | \
                          C3:e@0.76 G3:e@0.62 E4:e@0.70 C4:e@0.60 G3:e@0.64 E4:e@0.68 D4:e@0.62 C4:e@0.58 | \
                          G3:e@0.76 Bb3:e@0.64 D4:e@0.70 G4:e@0.68 A3:e@0.74 C4:e@0.64 E4:e@0.72 A4:e@0.68 | \
                          D3:e@0.78 A3:e@0.66 F4:e@0.74 E4:e@0.66 D4:e@0.64 A3:e@0.60 B3:e@0.64 A3:e@0.58 | \
                          Bb2:e@0.78 F3:e@0.64 D4:e@0.72 Bb3:e@0.62 F3:e@0.64 D4:e@0.70 C4:e@0.64 Bb3:e@0.60 | \
                          C3:e@0.76 G3:e@0.62 E4:e@0.70 C4:e@0.62 G3:e@0.74 Bb3:e@0.64 D4:e@0.70 G4:e@0.66 | \
                          D3:e@0.78 A3:e@0.66 F4:e@0.72 D4:e@0.64 A2:e@0.78 E3:e@0.66 C#4:e@0.74 G4:e@0.70 | \
                          D3:e@0.78 A3:e@0.64 F4:e@0.72 D4:e@0.62 A3:e@0.64 E4:e@0.62 D4:q@0.58"
                    .to_owned(),
                notes: Vec::new(),
            },
            ScoreTrack {
                id: "flute_melody".to_owned(),
                instrument: InstrumentKind::Flute,
                stem: "explore".to_owned(),
                gain: 0.56,
                pan: 0.24,
                pattern: "R:q A4:q.@0.76 B4:e@0.70 A4:q@0.72 | G4:h@0.74 E4:q.@0.68 D4:e@0.64 | \
                          D4:q.@0.72 F4:e@0.70 E4:h@0.74 | D4:h.@0.70 R:q | \
                          F4:q.@0.78 G4:e@0.74 A4:q@0.80 F4:q@0.72 | E4:q.@0.74 C4:e@0.68 D4:h@0.74 | \
                          F4:q.@0.78 E4:e@0.74 C#4:q@0.72 E4:q@0.78 | D4:h.@0.74 R:q"
                    .to_owned(),
                notes: Vec::new(),
            },
            ScoreTrack {
                id: "distant_bell".to_owned(),
                instrument: InstrumentKind::CathedralBell,
                stem: "explore".to_owned(),
                gain: 0.42,
                pan: 0.42,
                pattern: "D4:h@0.62 R:h | R:w | R:w | R:w | \
                          F4:h@0.56 R:h | R:w | R:h A3:h@0.64 | R:w"
                    .to_owned(),
                notes: Vec::new(),
            },
            // === COMBAT STEM: War drums + cello staccato ostinato + French horn fanfare ===
            ScoreTrack {
                id: "war_drums".to_owned(),
                instrument: InstrumentKind::WarDrum,
                stem: "combat".to_owned(),
                gain: 0.54,
                pan: 0.0,
                pattern: "D2:q@0.96 A2:e@0.64 D2:e@0.78 D2:q@0.90 A2:e@0.68 A2:e@0.76 | \
                          D2:q@0.94 A2:e@0.62 D2:e@0.76 C2:q@0.88 A2:e@0.72 D2:e@0.82 | \
                          D2:q@0.96 A2:e@0.64 D2:e@0.80 G2:q@0.92 A2:e@0.70 A2:e@0.78 | \
                          D2:q@0.98 A2:e@0.70 D2:e@0.84 A2:e@0.76 D2:e@0.84 A2:s@0.72 A2:s@0.78 D2:e@0.92 | \
                          Bb1:q@0.98 F2:e@0.66 Bb1:e@0.80 Bb1:q@0.92 F2:e@0.70 F2:e@0.78 | \
                          C2:q@0.95 G2:e@0.66 C2:e@0.78 G2:q@0.92 D2:e@0.74 G2:e@0.84 | \
                          D2:q@0.98 A2:e@0.70 D2:e@0.82 A1:q@0.96 E2:e@0.78 A1:e@0.88 | \
                          D2:q@1.00 A2:e@0.74 D2:e@0.86 A2:e@0.80 D2:s@0.74 D2:s@0.82 A2:e@0.88"
                    .to_owned(),
                notes: Vec::new(),
            },
            ScoreTrack {
                id: "cello_ostinato".to_owned(),
                instrument: InstrumentKind::Cello,
                stem: "combat".to_owned(),
                gain: 0.44,
                pan: -0.26,
                pattern: "D3:e@0.86 D3:e@0.64 A3:e@0.76 D3:e@0.66 F3:e@0.82 D3:e@0.64 E3:e@0.74 D3:e@0.64 | \
                          C3:e@0.84 C3:e@0.62 G3:e@0.74 C3:e@0.64 E3:e@0.80 C3:e@0.62 D3:e@0.72 C3:e@0.62 | \
                          G2:e@0.86 G2:e@0.64 D3:e@0.76 Bb2:e@0.68 A2:e@0.86 A2:e@0.66 E3:e@0.78 C3:e@0.70 | \
                          D3:e@0.88 D3:e@0.66 A3:e@0.80 F3:e@0.70 D3:e@0.84 E3:e@0.72 F3:e@0.78 A3:e@0.74 | \
                          Bb2:e@0.88 Bb2:e@0.66 F3:e@0.78 Bb2:e@0.68 D3:e@0.84 Bb2:e@0.66 C3:e@0.76 Bb2:e@0.66 | \
                          C3:e@0.86 C3:e@0.64 G3:e@0.76 E3:e@0.68 G2:e@0.86 G2:e@0.66 D3:e@0.78 Bb2:e@0.70 | \
                          D3:e@0.88 D3:e@0.66 A3:e@0.80 F3:e@0.72 A2:e@0.90 A2:e@0.70 E3:e@0.84 G3:e@0.78 | \
                          D3:e@0.90 D3:e@0.68 A3:e@0.82 F3:e@0.72 D3:e@0.84 A2:e@0.72 D3:q@0.80"
                    .to_owned(),
                notes: Vec::new(),
            },
            ScoreTrack {
                id: "horn_fanfare".to_owned(),
                instrument: InstrumentKind::Horn,
                stem: "combat".to_owned(),
                gain: 0.52,
                pan: 0.24,
                pattern: "D4:q.@0.88 F4:e@0.82 A4:h@0.92 | G4:q.@0.84 E4:e@0.78 C4:h@0.82 | \
                          Bb3:q@0.84 D4:q@0.86 E4:h@0.90 | D4:h.@0.86 R:q | \
                          D4:q.@0.90 F4:e@0.86 Bb4:h@0.94 | A4:q.@0.88 G4:e@0.82 G4:h@0.86 | \
                          F4:q.@0.90 D4:e@0.84 E4:q@0.88 A4:q@0.96 | D4:h.@0.92 R:q"
                    .to_owned(),
                notes: Vec::new(),
            },
        ],
    }
}

// ============================================================================
// Procedural Physical-Modeling SFX Engine (`SfxRecipe` / `*.sfx.json`)
// ============================================================================

/// Filter mode for `SfxPrimitive::FilteredNoise`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoiseFilterKind {
    Lowpass,
    Bandpass,
    Highpass,
}

/// Composable DSP synthesis primitives for procedural sound effects.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SfxPrimitive {
    /// Supersonic muzzle crack / whip snap / impact shockwave transient.
    CrackTransient {
        cutoff_hz: f32,
        decay_ms: f32,
        snap: f32,
    },
    /// Pitch-dropping low-end punch (chamber thump, explosion core, heavy impact).
    SubPunch {
        start_hz: f32,
        end_hz: f32,
        drop_ms: f32,
        decay_ms: f32,
        drive: f32,
    },
    /// Dynamic time-sweeping turbulent filtered noise (fire whoosh, blast roar, blade scrape).
    FilteredNoise {
        filter: NoiseFilterKind,
        freq_start_hz: f32,
        freq_end_hz: f32,
        q: f32,
        attack_ms: f32,
        decay_ms: f32,
        turbulence_hz: f32,
        turbulence_depth: f32,
    },
    /// Inharmonic decaying modal partials (metal clash, shell clink, hammer click).
    ModalRing {
        base_hz: f32,
        ratios: Vec<f32>,
        decays_ms: Vec<f32>,
        strike_noise: f32,
    },
    /// Rising or sparkling frequency-modulated crystalline shimmer (arcane charge, spell hum).
    FmShimmer {
        carrier_start_hz: f32,
        carrier_end_hz: f32,
        mod_ratio: f32,
        mod_index_start: f32,
        mod_index_end: f32,
        attack_ms: f32,
        decay_ms: f32,
    },
    /// Stochastic Poisson stream of resonant micro-impulses (fire crackle, glowing embers).
    CrackleStream {
        density_hz: f32,
        min_freq_hz: f32,
        max_freq_hz: f32,
        snap_ms: f32,
        warmth: f32,
    },
}

/// One timed DSP layer within an `SfxRecipe`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SfxLayer {
    pub id: String,
    #[serde(default)]
    pub start_secs: f32,
    pub duration_secs: f32,
    #[serde(default = "default_one")]
    pub gain: f32,
    #[serde(default)]
    pub pan: f32,
    pub primitive: SfxPrimitive,
}

/// Declarative procedural SFX recipe (`*.sfx.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SfxRecipe {
    pub name: String,
    pub duration_secs: f32,
    #[serde(default)]
    pub reverb: ReverbPreset,
    #[serde(default)]
    pub seed: u64,
    /// Optional random pitch variance in semitones (deterministically driven by `seed`).
    #[serde(default)]
    pub pitch_jitter: f32,
    /// Render with circular wrap-around so loops (like fire crackle) are click-free.
    #[serde(default)]
    pub seamless_loop: bool,
    #[serde(default = "default_one")]
    pub master_gain: f32,
    pub layers: Vec<SfxLayer>,
}

/// Render a declarative `SfxRecipe` into stereo PCM16 audio through the Studio Master Bus.
pub fn render_sfx(recipe: &SfxRecipe, rate: u32) -> Result<StereoPcm> {
    ensure!(
        (8_000..=48_000).contains(&rate),
        "sample rate {rate} outside 8000..=48000 Hz"
    );
    ensure!(
        recipe.duration_secs > 0.02 && recipe.duration_secs <= 30.0,
        "SFX duration {}s must be in (0.02, 30.0]",
        recipe.duration_secs
    );
    ensure!(!recipe.layers.is_empty(), "SFX recipe has no layers");

    let sr = rate as f32;
    let total_frames = (recipe.duration_secs * sr).round() as usize;
    let mut left = vec![0.0f32; total_frames];
    let mut right = vec![0.0f32; total_frames];
    let wrap = recipe.seamless_loop.then_some(total_frames);

    let mut global_rng = Rng::new(recipe.seed ^ hash_str(&recipe.name));
    let pitch_mul = if recipe.pitch_jitter > 0.0 {
        let semis = global_rng.next_bipolar() * recipe.pitch_jitter.min(12.0);
        2.0f32.powf(semis / 12.0)
    } else {
        1.0
    };

    for (li, layer) in recipe.layers.iter().enumerate() {
        let start_frame = (layer.start_secs.max(0.0) * sr).round() as usize;
        let dur_frames = ((layer.duration_secs.max(0.002) * sr).round() as usize).max(16);
        let (pl, pr) = pan_gains(layer.pan);
        let gl = layer.gain * recipe.master_gain * pl;
        let gr = layer.gain * recipe.master_gain * pr;
        let mut rng = Rng::new(
            recipe.seed
                ^ hash_str(&layer.id)
                ^ ((li as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)),
        );

        match &layer.primitive {
            SfxPrimitive::CrackTransient {
                cutoff_hz,
                decay_ms,
                snap,
            } => {
                let tau = (decay_ms.max(0.3) * 0.001) * sr;
                let mut hp = Biquad::highpass(sr, (cutoff_hz * 0.25 * pitch_mul).max(120.0), 0.7);
                let mut lp = Biquad::lowpass(sr, (cutoff_hz * 2.2 * pitch_mul).min(sr * 0.43), 0.8);
                let ramp = (0.00035 * sr).max(2.0);
                for i in 0..dur_frames {
                    let env = (-(i as f32) / tau).exp();
                    let atk = (i as f32 / ramp).min(1.0);
                    // Supersonic N-wave shock impulse + sharp broadband crack noise.
                    let t_ms = i as f32 / sr * 1000.0;
                    let n_wave = if t_ms < 0.85 {
                        (1.0 - t_ms / 0.425) * 0.95
                    } else {
                        0.0
                    };
                    let noise = lp.process(hp.process(rng.next_bipolar()));
                    let raw = (n_wave + noise * 1.15) * env * atk;
                    let shaped = (raw * snap.clamp(0.5, 4.0)).tanh();
                    mix_sample(&mut left, &mut right, start_frame + i, shaped * gl, shaped * gr, wrap);
                }
            }
            SfxPrimitive::SubPunch {
                start_hz,
                end_hz,
                drop_ms,
                decay_ms,
                drive,
            } => {
                let drop_tau = (drop_ms.max(2.0) * 0.001) * sr;
                let decay_tau = (decay_ms.max(10.0) * 0.001) * sr;
                let mut phase = 0.0f32;
                let f_hi = (start_hz * pitch_mul).clamp(20.0, 2000.0);
                let f_lo = (end_hz * pitch_mul).clamp(16.0, f_hi);
                let atk_samples = (0.0012 * sr).max(4.0);
                for i in 0..dur_frames {
                    let drop = (-(i as f32) / drop_tau).exp();
                    let freq = f_lo + (f_hi - f_lo) * drop;
                    phase += TAU * freq / sr;
                    let env = (-(i as f32) / decay_tau).exp() * (i as f32 / atk_samples).min(1.0);
                    let tail_fade = if i + 128 > dur_frames {
                        (dur_frames - i) as f32 / 128.0
                    } else {
                        1.0
                    };
                    let core = phase.sin() + 0.22 * (2.0 * phase).sin();
                    let sig = (core * drive.clamp(0.5, 5.0)).tanh() * env * tail_fade;
                    mix_sample(&mut left, &mut right, start_frame + i, sig * gl, sig * gr, wrap);
                }
            }
            SfxPrimitive::FilteredNoise {
                filter,
                freq_start_hz,
                freq_end_hz,
                q,
                attack_ms,
                decay_ms,
                turbulence_hz,
                turbulence_depth,
            } => {
                let mut f_l = Biquad::bypass();
                let mut f_r = Biquad::bypass();
                let atk_s = (attack_ms.max(0.5) * 0.001).max(0.0005);
                let dec_s = (decay_ms.max(5.0) * 0.001).max(0.005);
                let dur_s = (dur_frames as f32 / sr).max(0.01);
                let mut turb_ph_l = rng.next_f32() * TAU;
                let mut turb_ph_r = turb_ph_l + 1.37;
                // Quantize turbulence cycles to integer count on seamless loops so LFO wraps cleanly!
                let eff_turb_hz = if recipe.seamless_loop && *turbulence_hz > 0.0 {
                    (*turbulence_hz * dur_s).round().max(1.0) / dur_s
                } else {
                    *turbulence_hz
                };
                let turb_inc = TAU * eff_turb_hz / sr;

                for i in 0..dur_frames {
                    let frac = i as f32 / dur_frames as f32;
                    let t = i as f32 / sr;
                    turb_ph_l += turb_inc;
                    turb_ph_r += turb_inc;
                    if i & 15 == 0 {
                        let base_f =
                            (freq_start_hz + (freq_end_hz - freq_start_hz) * frac) * pitch_mul;
                        let mod_l = 1.0 + turbulence_depth * turb_ph_l.sin();
                        let mod_r = 1.0 + turbulence_depth * turb_ph_r.sin();
                        let fl = (base_f * mod_l).clamp(24.0, sr * 0.43);
                        let fr = (base_f * mod_r).clamp(24.0, sr * 0.43);
                        match filter {
                            NoiseFilterKind::Lowpass => {
                                f_l.set_lowpass(sr, fl, *q);
                                f_r.set_lowpass(sr, fr, *q);
                            }
                            NoiseFilterKind::Bandpass => {
                                f_l.set_bandpass(sr, fl, *q);
                                f_r.set_bandpass(sr, fr, *q);
                            }
                            NoiseFilterKind::Highpass => {
                                f_l.set_highpass(sr, fl, *q);
                                f_r.set_highpass(sr, fr, *q);
                            }
                        }
                    }

                    let env = if recipe.seamless_loop {
                        // Steady seamless envelope (no drop at loop edges).
                        1.0
                    } else if t < atk_s {
                        (t / atk_s).powf(0.8)
                    } else {
                        let dec = (-(t - atk_s) / dec_s).exp();
                        let end_fade = if i + 256 > dur_frames {
                            (dur_frames - i) as f32 / 256.0
                        } else {
                            1.0
                        };
                        dec * end_fade
                    };

                    // Slightly decorrelated stereo noise sources.
                    let nl = rng.next_bipolar();
                    let nr = rng.next_bipolar();
                    let sl = f_l.process(nl) * env;
                    let sr_val = f_r.process(nr) * env;
                    mix_sample(&mut left, &mut right, start_frame + i, sl * gl, sr_val * gr, wrap);
                }
            }
            SfxPrimitive::ModalRing {
                base_hz,
                ratios,
                decays_ms,
                strike_noise,
            } => {
                let count = ratios.len().min(16);
                let mut phases = vec![0.0f32; count];
                let mut freqs = vec![0.0f32; count];
                let mut taus = vec![1.0f32; count];
                for k in 0..count {
                    freqs[k] = (base_hz * ratios[k] * pitch_mul).clamp(40.0, sr * 0.44);
                    let d_ms = decays_ms.get(k).copied().unwrap_or(180.0).max(4.0);
                    taus[k] = d_ms * 0.001 * sr;
                    phases[k] = rng.next_f32() * TAU;
                }
                let mut strike_bp =
                    Biquad::bandpass(sr, (base_hz * 2.4 * pitch_mul).clamp(400.0, 9000.0), 1.6);
                let norm = 1.0 / (count.max(1) as f32).sqrt();
                let atk_samples = (0.0006 * sr).max(2.0);

                for i in 0..dur_frames {
                    let atk = (i as f32 / atk_samples).min(1.0);
                    let tail_fade = if i + 256 > dur_frames {
                        (dur_frames - i) as f32 / 256.0
                    } else {
                        1.0
                    };
                    let mut sum = 0.0f32;
                    for k in 0..count {
                        phases[k] += TAU * freqs[k] / sr;
                        let env = (-(i as f32) / taus[k]).exp();
                        let weight = 1.0 / (1.0 + 0.18 * k as f32);
                        sum += phases[k].sin() * env * weight;
                    }
                    let impact = if *strike_noise > 0.0 {
                        strike_bp.process(rng.next_bipolar())
                            * (-(i as f32) / (0.006 * sr)).exp()
                            * strike_noise
                    } else {
                        0.0
                    };
                    let sig = (sum * norm + impact) * atk * tail_fade;
                    mix_sample(&mut left, &mut right, start_frame + i, sig * gl, sig * gr, wrap);
                }
            }
            SfxPrimitive::FmShimmer {
                carrier_start_hz,
                carrier_end_hz,
                mod_ratio,
                mod_index_start,
                mod_index_end,
                attack_ms,
                decay_ms,
            } => {
                let mut car_ph = rng.next_f32() * TAU;
                let mut mod_ph = rng.next_f32() * TAU;
                let atk_s = (attack_ms.max(2.0) * 0.001).max(0.002);
                let dec_s = (decay_ms.max(10.0) * 0.001).max(0.01);
                let mut sparkle_hp = Biquad::highpass(sr, 180.0, 0.7);

                for i in 0..dur_frames {
                    let frac = i as f32 / dur_frames as f32;
                    let t = i as f32 / sr;
                    // Exponential frequency sweep sounds much more musical & magical than linear.
                    let f_start = (carrier_start_hz * pitch_mul).max(30.0);
                    let f_end = (carrier_end_hz * pitch_mul).max(30.0);
                    let cf = f_start * (f_end / f_start).powf(frac);
                    let mf = cf * mod_ratio;
                    let idx = mod_index_start + (mod_index_end - mod_index_start) * frac;

                    car_ph += TAU * cf / sr;
                    mod_ph += TAU * mf / sr;

                    let env = if t < atk_s {
                        (t / atk_s).powf(1.2)
                    } else {
                        let d = (-(t - atk_s) / dec_s).exp();
                        let end_fade = if i + 256 > dur_frames {
                            (dur_frames - i) as f32 / 256.0
                        } else {
                            1.0
                        };
                        d * end_fade
                    };

                    let fm = (car_ph + idx * mod_ph.sin()).sin();
                    let sub = 0.25 * (car_ph * 0.5).sin();
                    let sig = sparkle_hp.process(fm * 0.78 + sub) * env;
                    mix_sample(&mut left, &mut right, start_frame + i, sig * gl, sig * gr, wrap);
                }
            }
            SfxPrimitive::CrackleStream {
                density_hz,
                min_freq_hz,
                max_freq_hz,
                snap_ms,
                warmth,
            } => {
                // Generate deterministic Poisson-distributed crackle pops with resonant body.
                let dur_s = dur_frames as f32 / sr;
                let pop_count = ((density_hz.max(0.5) * dur_s).round() as usize).clamp(2, 600);
                let pop_len = ((snap_ms.max(1.5) * 0.004 * sr).round() as usize).clamp(32, 4096);
                let fade_edge = if recipe.seamless_loop {
                    0.0
                } else {
                    (dur_s * 0.15).min(0.25)
                };

                for _ in 0..pop_count {
                    let offset = (rng.next_f32() * dur_frames as f32) as usize;
                    let t_pop = offset as f32 / sr;
                    let macro_env = if fade_edge > 0.0 {
                        let a = (t_pop / fade_edge).min(1.0);
                        let b = ((dur_s - t_pop) / fade_edge).clamp(0.0, 1.0);
                        a * b
                    } else {
                        1.0
                    };
                    let pop_amp = (0.25 + 0.75 * rng.next_f32().powf(1.6)) * macro_env;
                    let pop_freq = rng.next_range(*min_freq_hz, *max_freq_hz) * pitch_mul;
                    let pop_pan = rng.next_range(-0.65, 0.65);
                    let (ppl, ppr) = pan_gains(pop_pan);
                    let pop_tau = (snap_ms.max(1.0) * rng.next_range(0.55, 1.45) * 0.001) * sr;
                    let mut bp = Biquad::bandpass(sr, pop_freq.clamp(200.0, sr * 0.42), 2.8);
                    let mut p_phase = 0.0f32;
                    let p_inc = TAU * (pop_freq * 0.45).clamp(120.0, 2600.0) / sr;

                    for k in 0..pop_len {
                        let env = (-(k as f32) / pop_tau).exp();
                        let imp = if k < 4 {
                            rng.next_bipolar() * 1.4
                        } else {
                            rng.next_bipolar() * 0.65
                        };
                        p_phase += p_inc;
                        let snap_sig = bp.process(imp) * 0.85
                            + p_phase.sin() * warmth.clamp(0.0, 1.0) * 0.35;
                        let s = snap_sig * env * pop_amp;
                        mix_sample(
                            &mut left,
                            &mut right,
                            start_frame + offset + k,
                            s * gl * ppl,
                            s * gr * ppr,
                            wrap,
                        );
                    }
                }
            }
        }
    }

    master_process(
        rate,
        &mut left,
        &mut right,
        recipe.reverb,
        -1.2,
        recipe.seamless_loop,
    );
    Ok(float_to_pcm16(rate, &left, &right, 0.891))
}

/// Flagship SFX Preset 1: Heavy .45 Call of Cthulhu revolver shot inside a stone hall.
///
/// Layers: mechanical hammer click -> blistering 1.5ms supersonic crack -> heavy .45 chamber
/// thump (130Hz->36Hz) -> powder blast roar -> stone-corridor slapback -> bouncing spent brass
/// casing clinks + 1.65s `StoneDungeon` reverberant tail.
pub fn preset_coc_revolver_shot(seed: u64) -> SfxRecipe {
    SfxRecipe {
        name: "coc_revolver_shot".to_owned(),
        duration_secs: 2.1,
        reverb: ReverbPreset::StoneDungeon,
        seed,
        pitch_jitter: 0.45,
        seamless_loop: false,
        master_gain: 1.0,
        layers: vec![
            SfxLayer {
                id: "hammer_click".to_owned(),
                start_secs: 0.002,
                duration_secs: 0.035,
                gain: 0.38,
                pan: -0.05,
                primitive: SfxPrimitive::ModalRing {
                    base_hz: 2350.0,
                    ratios: vec![1.0, 1.63, 2.71],
                    decays_ms: vec![12.0, 8.0, 5.0],
                    strike_noise: 0.5,
                },
            },
            SfxLayer {
                id: "supersonic_crack".to_owned(),
                start_secs: 0.005,
                duration_secs: 0.045,
                gain: 1.65,
                pan: 0.0,
                primitive: SfxPrimitive::CrackTransient {
                    cutoff_hz: 4600.0,
                    decay_ms: 1.8,
                    snap: 2.1,
                },
            },
            SfxLayer {
                id: "chamber_thump".to_owned(),
                start_secs: 0.005,
                duration_secs: 0.28,
                gain: 0.68,
                pan: 0.0,
                primitive: SfxPrimitive::SubPunch {
                    start_hz: 138.0,
                    end_hz: 38.0,
                    drop_ms: 20.0,
                    decay_ms: 95.0,
                    drive: 2.0,
                },
            },
            SfxLayer {
                id: "blast_roar".to_owned(),
                start_secs: 0.006,
                duration_secs: 0.42,
                gain: 1.45,
                pan: 0.04,
                primitive: SfxPrimitive::FilteredNoise {
                    filter: NoiseFilterKind::Bandpass,
                    freq_start_hz: 3200.0,
                    freq_end_hz: 520.0,
                    q: 0.72,
                    attack_ms: 1.0,
                    decay_ms: 135.0,
                    turbulence_hz: 22.0,
                    turbulence_depth: 0.22,
                },
            },
            SfxLayer {
                id: "hall_slapback".to_owned(),
                start_secs: 0.038,
                duration_secs: 0.40,
                gain: 0.58,
                pan: -0.38,
                primitive: SfxPrimitive::FilteredNoise {
                    filter: NoiseFilterKind::Bandpass,
                    freq_start_hz: 2400.0,
                    freq_end_hz: 680.0,
                    q: 0.95,
                    attack_ms: 3.5,
                    decay_ms: 155.0,
                    turbulence_hz: 10.0,
                    turbulence_depth: 0.16,
                },
            },
            SfxLayer {
                id: "brass_shell_bounce_1".to_owned(),
                start_secs: 0.42,
                duration_secs: 0.18,
                gain: 0.34,
                pan: 0.42,
                primitive: SfxPrimitive::ModalRing {
                    base_hz: 3820.0,
                    ratios: vec![1.0, 1.41, 2.29, 3.12],
                    decays_ms: vec![75.0, 52.0, 34.0, 20.0],
                    strike_noise: 0.25,
                },
            },
            SfxLayer {
                id: "brass_shell_bounce_2".to_owned(),
                start_secs: 0.61,
                duration_secs: 0.14,
                gain: 0.20,
                pan: 0.46,
                primitive: SfxPrimitive::ModalRing {
                    base_hz: 3910.0,
                    ratios: vec![1.0, 1.42, 2.31],
                    decays_ms: vec![55.0, 38.0, 22.0],
                    strike_noise: 0.20,
                },
            },
        ],
    }
}

/// Flagship SFX Preset 2: Arcane Fireball cast & detonation.
///
/// Layers: crystalline rising FM arcane charge (0..0.38s) -> turbulent swirling flame whoosh ->
/// massive sub-bass detonation punch (0.42s) + ignition crack -> roaring fire blossom -> sizzling
/// glowing ember crackle tail.
pub fn preset_arcane_fireball(seed: u64) -> SfxRecipe {
    SfxRecipe {
        name: "arcane_fireball".to_owned(),
        duration_secs: 2.4,
        reverb: ReverbPreset::Cathedral,
        seed,
        pitch_jitter: 0.5,
        seamless_loop: false,
        master_gain: 1.0,
        layers: vec![
            SfxLayer {
                id: "arcane_charge_low".to_owned(),
                start_secs: 0.0,
                duration_secs: 0.46,
                gain: 0.48,
                pan: -0.18,
                primitive: SfxPrimitive::FmShimmer {
                    carrier_start_hz: 210.0,
                    carrier_end_hz: 860.0,
                    mod_ratio: 2.756,
                    mod_index_start: 1.0,
                    mod_index_end: 4.6,
                    attack_ms: 95.0,
                    decay_ms: 190.0,
                },
            },
            SfxLayer {
                id: "arcane_charge_crystal".to_owned(),
                start_secs: 0.04,
                duration_secs: 0.42,
                gain: 0.48,
                pan: 0.24,
                primitive: SfxPrimitive::FmShimmer {
                    carrier_start_hz: 520.0,
                    carrier_end_hz: 1620.0,
                    mod_ratio: 1.5,
                    mod_index_start: 0.8,
                    mod_index_end: 3.4,
                    attack_ms: 110.0,
                    decay_ms: 140.0,
                },
            },
            SfxLayer {
                id: "flame_whoosh".to_owned(),
                start_secs: 0.14,
                duration_secs: 0.72,
                gain: 0.82,
                pan: 0.0,
                primitive: SfxPrimitive::FilteredNoise {
                    filter: NoiseFilterKind::Bandpass,
                    freq_start_hz: 240.0,
                    freq_end_hz: 1550.0,
                    q: 1.6,
                    attack_ms: 185.0,
                    decay_ms: 340.0,
                    turbulence_hz: 11.5,
                    turbulence_depth: 0.42,
                },
            },
            SfxLayer {
                id: "detonation_crack".to_owned(),
                start_secs: 0.42,
                duration_secs: 0.06,
                gain: 0.96,
                pan: 0.0,
                primitive: SfxPrimitive::CrackTransient {
                    cutoff_hz: 2800.0,
                    decay_ms: 7.5,
                    snap: 1.4,
                },
            },
            SfxLayer {
                id: "detonation_sub".to_owned(),
                start_secs: 0.42,
                duration_secs: 0.85,
                gain: 1.05,
                pan: 0.0,
                primitive: SfxPrimitive::SubPunch {
                    start_hz: 122.0,
                    end_hz: 28.0,
                    drop_ms: 58.0,
                    decay_ms: 340.0,
                    drive: 2.2,
                },
            },
            SfxLayer {
                id: "fire_blossom".to_owned(),
                start_secs: 0.43,
                duration_secs: 1.45,
                gain: 0.86,
                pan: 0.0,
                primitive: SfxPrimitive::FilteredNoise {
                    filter: NoiseFilterKind::Lowpass,
                    freq_start_hz: 2400.0,
                    freq_end_hz: 220.0,
                    q: 0.85,
                    attack_ms: 14.0,
                    decay_ms: 680.0,
                    turbulence_hz: 7.2,
                    turbulence_depth: 0.34,
                },
            },
            SfxLayer {
                id: "ember_sizzle".to_owned(),
                start_secs: 0.56,
                duration_secs: 1.72,
                gain: 0.78,
                pan: 0.0,
                primitive: SfxPrimitive::CrackleStream {
                    density_hz: 28.0,
                    min_freq_hz: 1400.0,
                    max_freq_hz: 6200.0,
                    snap_ms: 6.5,
                    warmth: 0.42,
                },
            },
        ],
    }
}

/// Flagship SFX Preset 3: 4-second seamless loopable warm hearth / dungeon brazier crackle.
pub fn preset_brazier_crackle(seed: u64) -> SfxRecipe {
    SfxRecipe {
        name: "brazier_crackle".to_owned(),
        duration_secs: 4.0,
        reverb: ReverbPreset::Tavern,
        seed,
        pitch_jitter: 0.0,
        seamless_loop: true,
        master_gain: 1.9,
        layers: vec![
            SfxLayer {
                id: "hearth_rumble".to_owned(),
                start_secs: 0.0,
                duration_secs: 4.0,
                gain: 0.66,
                pan: 0.0,
                primitive: SfxPrimitive::FilteredNoise {
                    filter: NoiseFilterKind::Lowpass,
                    freq_start_hz: 155.0,
                    freq_end_hz: 155.0,
                    q: 0.9,
                    attack_ms: 10.0,
                    decay_ms: 4000.0,
                    turbulence_hz: 1.25,
                    turbulence_depth: 0.30,
                },
            },
            SfxLayer {
                id: "flame_flutter".to_owned(),
                start_secs: 0.0,
                duration_secs: 4.0,
                gain: 0.34,
                pan: -0.14,
                primitive: SfxPrimitive::FilteredNoise {
                    filter: NoiseFilterKind::Bandpass,
                    freq_start_hz: 390.0,
                    freq_end_hz: 390.0,
                    q: 1.25,
                    attack_ms: 10.0,
                    decay_ms: 4000.0,
                    turbulence_hz: 2.25,
                    turbulence_depth: 0.36,
                },
            },
            SfxLayer {
                id: "ember_hiss".to_owned(),
                start_secs: 0.0,
                duration_secs: 4.0,
                gain: 0.14,
                pan: 0.16,
                primitive: SfxPrimitive::FilteredNoise {
                    filter: NoiseFilterKind::Bandpass,
                    freq_start_hz: 1950.0,
                    freq_end_hz: 1950.0,
                    q: 1.1,
                    attack_ms: 10.0,
                    decay_ms: 4000.0,
                    turbulence_hz: 1.75,
                    turbulence_depth: 0.24,
                },
            },
            SfxLayer {
                id: "wood_resin_pops".to_owned(),
                start_secs: 0.0,
                duration_secs: 4.0,
                gain: 0.68,
                pan: 0.0,
                primitive: SfxPrimitive::CrackleStream {
                    density_hz: 15.0,
                    min_freq_hz: 1150.0,
                    max_freq_hz: 6400.0,
                    snap_ms: 5.5,
                    warmth: 0.52,
                },
            },
        ],
    }
}

/// Flagship SFX Preset 4: Crisp steel-on-steel sword clash with metallic ring & blade scrape.
pub fn preset_steel_sword_clash(seed: u64) -> SfxRecipe {
    SfxRecipe {
        name: "steel_sword_clash".to_owned(),
        duration_secs: 1.25,
        reverb: ReverbPreset::StoneDungeon,
        seed,
        pitch_jitter: 0.75,
        seamless_loop: false,
        master_gain: 1.0,
        layers: vec![
            SfxLayer {
                id: "steel_impact".to_owned(),
                start_secs: 0.002,
                duration_secs: 0.04,
                gain: 1.05,
                pan: 0.0,
                primitive: SfxPrimitive::CrackTransient {
                    cutoff_hz: 5200.0,
                    decay_ms: 2.8,
                    snap: 1.5,
                },
            },
            SfxLayer {
                id: "blade_ring_primary".to_owned(),
                start_secs: 0.002,
                duration_secs: 1.15,
                gain: 0.90,
                pan: -0.14,
                primitive: SfxPrimitive::ModalRing {
                    base_hz: 760.0,
                    ratios: vec![1.0, 1.47, 2.09, 2.84, 3.92, 5.18, 6.45],
                    decays_ms: vec![440.0, 350.0, 270.0, 210.0, 150.0, 95.0, 62.0],
                    strike_noise: 0.45,
                },
            },
            SfxLayer {
                id: "blade_ring_overtone".to_owned(),
                start_secs: 0.005,
                duration_secs: 1.05,
                gain: 0.72,
                pan: 0.20,
                primitive: SfxPrimitive::ModalRing {
                    base_hz: 1210.0,
                    ratios: vec![1.0, 1.62, 2.39, 3.31, 4.77],
                    decays_ms: vec![510.0, 360.0, 225.0, 140.0, 82.0],
                    strike_noise: 0.25,
                },
            },
            SfxLayer {
                id: "blade_scrape".to_owned(),
                start_secs: 0.016,
                duration_secs: 0.26,
                gain: 0.42,
                pan: 0.10,
                primitive: SfxPrimitive::FilteredNoise {
                    filter: NoiseFilterKind::Bandpass,
                    freq_start_hz: 4400.0,
                    freq_end_hz: 2450.0,
                    q: 5.5,
                    attack_ms: 10.0,
                    decay_ms: 155.0,
                    turbulence_hz: 30.0,
                    turbulence_depth: 0.22,
                },
            },
            SfxLayer {
                id: "hilt_thud".to_owned(),
                start_secs: 0.002,
                duration_secs: 0.14,
                gain: 0.34,
                pan: -0.08,
                primitive: SfxPrimitive::SubPunch {
                    start_hz: 195.0,
                    end_hz: 78.0,
                    drop_ms: 16.0,
                    decay_ms: 58.0,
                    drive: 1.2,
                },
            },
        ],
    }
}

// ============================================================================
// Agent "Audio-to-Code" Acoustic Probe (`probe_pcm` & `render_spectrogram_png`)
// ============================================================================

/// Energy distribution across bass (`<250 Hz`), mid (`250..2500 Hz`), and treble (`>2500 Hz`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpectralBalance {
    pub low_pct: f32,
    pub mid_pct: f32,
    pub high_pct: f32,
}

/// Structured acoustic diagnostic warning emitted by `probe_pcm`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioDiagnostic {
    pub code: String,
    pub source_id: String,
    pub pointer: String,
    pub observed: f64,
    pub limit: f64,
}

/// Objective acoustic telemetry report returned by `probe_pcm`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioProbeReport {
    pub duration_ms: u64,
    pub rate: u32,
    pub integrated_lufs: f32,
    pub true_peak_db: f32,
    pub clipped_samples: usize,
    pub crest_factor_db: f32,
    pub spectral_balance: SpectralBalance,
    pub loop_seam_click_db: f32,
    pub bar_density: f32,
    pub rms_timeline_db: Vec<f32>,
    pub diagnostics: Vec<AudioDiagnostic>,
}

/// In-place radix-2 Cooley-Tukey FFT (`len` must be a power of 2).
fn fft_radix2(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    debug_assert!(n.is_power_of_two() && im.len() == n);

    // Bit-reversal permutation.
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while (j & bit) != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }

    let mut len = 2usize;
    while len <= n {
        let half = len >> 1;
        let angle = -TAU / len as f32;
        let w_re = angle.cos();
        let w_im = angle.sin();
        let mut i = 0usize;
        while i < n {
            let mut cur_re = 1.0f32;
            let mut cur_im = 0.0f32;
            for k in 0..half {
                let u_re = re[i + k];
                let u_im = im[i + k];
                let v_re = re[i + k + half] * cur_re - im[i + k + half] * cur_im;
                let v_im = re[i + k + half] * cur_im + im[i + k + half] * cur_re;
                re[i + k] = u_re + v_re;
                im[i + k] = u_im + v_im;
                re[i + k + half] = u_re - v_re;
                im[i + k + half] = u_im - v_im;
                let next_re = cur_re * w_re - cur_im * w_im;
                cur_im = cur_re * w_im + cur_im * w_re;
                cur_re = next_re;
            }
            i += len;
        }
        len <<= 1;
    }
}

#[inline]
fn catmull_rom(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * y1)
        + (-y0 + y2) * t
        + (2.0 * y0 - 5.0 * y1 + 4.0 * y2 - y3) * t2
        + (-y0 + 3.0 * y1 - 3.0 * y2 + y3) * t3)
}

#[inline]
fn lin_to_db(x: f32) -> f32 {
    20.0 * x.max(1e-6).log10()
}

/// Analyze stereo PCM audio and emit objective acoustic telemetry JSON for agent inspection.
pub fn probe_pcm(pcm: &StereoPcm, source_id: &str) -> AudioProbeReport {
    let frames = pcm.frame_count();
    let rate = pcm.rate.max(8_000);
    let sr = rate as f32;
    let duration_ms = pcm.duration_ms();

    if frames == 0 {
        return AudioProbeReport {
            duration_ms: 0,
            rate,
            integrated_lufs: -120.0,
            true_peak_db: -120.0,
            clipped_samples: 0,
            crest_factor_db: 0.0,
            spectral_balance: SpectralBalance {
                low_pct: 0.0,
                mid_pct: 0.0,
                high_pct: 0.0,
            },
            loop_seam_click_db: -120.0,
            bar_density: 0.0,
            rms_timeline_db: Vec::new(),
            diagnostics: vec![AudioDiagnostic {
                code: "AUDIO_SILENT".to_owned(),
                source_id: source_id.to_owned(),
                pointer: "/samples".to_owned(),
                observed: -120.0,
                limit: -60.0,
            }],
        };
    }

    let mut ch_l = Vec::with_capacity(frames);
    let mut ch_r = Vec::with_capacity(frames);
    let mut clipped_samples = 0usize;
    let mut sum_sq_total = 0.0f64;

    for i in 0..frames {
        let sl_i = pcm.samples[i * 2];
        let sr_i = pcm.samples[i * 2 + 1];
        if sl_i == i16::MAX || sl_i == i16::MIN {
            clipped_samples += 1;
        }
        if sr_i == i16::MAX || sr_i == i16::MIN {
            clipped_samples += 1;
        }
        let fl = f32::from(sl_i) / 32768.0;
        let fr = f32::from(sr_i) / 32768.0;
        ch_l.push(fl);
        ch_r.push(fr);
        sum_sq_total += f64::from(fl) * f64::from(fl) + f64::from(fr) * f64::from(fr);
    }

    // 4x oversampled Catmull-Rom inter-sample true peak.
    let mut true_peak = 0.0f32;
    for ch in [&ch_l, &ch_r] {
        for i in 0..frames {
            let y1 = ch[i];
            true_peak = true_peak.max(y1.abs());
            if frames >= 4 && i + 1 < frames {
                let y0 = ch[i.saturating_sub(1)];
                let y2 = ch[i + 1];
                let y3 = ch[(i + 2).min(frames - 1)];
                for &t in &[0.25f32, 0.5, 0.75] {
                    true_peak = true_peak.max(catmull_rom(y0, y1, y2, y3, t).abs());
                }
            }
        }
    }
    let true_peak_db = lin_to_db(true_peak);

    let rms_all = ((sum_sq_total / (frames as f64 * 2.0)).sqrt() as f32).max(1e-6);
    let rms_all_db = lin_to_db(rms_all);
    let crest_factor_db = (true_peak_db - rms_all_db).max(0.0);

    // ITU-R BS.1770 K-weighted integrated loudness (LUFS).
    let mut kw_shelf_l = Biquad::high_shelf(sr, 1681.97, 0.707175, 4.0);
    let mut kw_hp_l = Biquad::highpass(sr, 38.135, 0.500327);
    let mut kw_shelf_r = Biquad::high_shelf(sr, 1681.97, 0.707175, 4.0);
    let mut kw_hp_r = Biquad::highpass(sr, 38.135, 0.500327);

    let mut kw_sq = Vec::with_capacity(frames);
    for i in 0..frames {
        let kl = kw_hp_l.process(kw_shelf_l.process(ch_l[i]));
        let kr = kw_hp_r.process(kw_shelf_r.process(ch_r[i]));
        kw_sq.push(kl * kl + kr * kr);
    }

    let block_len = ((0.4 * sr).round() as usize).max(64).min(frames);
    let hop_len = ((0.1 * sr).round() as usize).max(32);
    let mut block_powers = Vec::new();
    let mut start = 0usize;
    loop {
        let end = (start + block_len).min(frames);
        let len = end - start;
        if len == 0 {
            break;
        }
        let sum: f64 = kw_sq[start..end].iter().map(|&v| f64::from(v)).sum();
        block_powers.push(sum / len as f64);
        if end >= frames {
            break;
        }
        start += hop_len;
    }

    let abs_gated: Vec<f64> = block_powers
        .iter()
        .copied()
        .filter(|&z| -0.691 + 10.0 * z.max(1e-12).log10() > -70.0)
        .collect();
    let integrated_lufs = if abs_gated.is_empty() {
        -120.0
    } else {
        let mean_abs = abs_gated.iter().sum::<f64>() / abs_gated.len() as f64;
        let rel_thresh = -0.691 + 10.0 * mean_abs.max(1e-12).log10() - 10.0;
        let rel_gated: Vec<f64> = abs_gated
            .into_iter()
            .filter(|&z| -0.691 + 10.0 * z.max(1e-12).log10() > rel_thresh)
            .collect();
        if rel_gated.is_empty() {
            (-0.691 + 10.0 * mean_abs.max(1e-12).log10()) as f32
        } else {
            let mean_rel = rel_gated.iter().sum::<f64>() / rel_gated.len() as f64;
            (-0.691 + 10.0 * mean_rel.max(1e-12).log10()) as f32
        }
    };

    // Loop seam discontinuity: compare jump across (N-1 -> 0) against local slope continuity.
    let loop_seam_click_db = if frames >= 4 {
        let err_l = {
            let jump = ch_l[0] - ch_l[frames - 1];
            let expected = 0.5 * ((ch_l[1] - ch_l[0]) + (ch_l[frames - 1] - ch_l[frames - 2]));
            (jump - expected).abs().max(jump.abs() * 0.5)
        };
        let err_r = {
            let jump = ch_r[0] - ch_r[frames - 1];
            let expected = 0.5 * ((ch_r[1] - ch_r[0]) + (ch_r[frames - 1] - ch_r[frames - 2]));
            (jump - expected).abs().max(jump.abs() * 0.5)
        };
        lin_to_db(err_l.max(err_r))
    } else {
        -120.0
    };

    // Spectral balance via Hann-windowed 1024-pt STFT frames.
    const FFT_N: usize = 1024;
    let hann: Vec<f32> = (0..FFT_N)
        .map(|k| 0.5 * (1.0 - (TAU * k as f32 / (FFT_N - 1) as f32).cos()))
        .collect();
    let mut re = vec![0.0f32; FFT_N];
    let mut im = vec![0.0f32; FFT_N];
    let mut e_low = 0.0f64;
    let mut e_mid = 0.0f64;
    let mut e_high = 0.0f64;
    let spec_hops = ((frames / 64).max(FFT_N / 2)).min(FFT_N * 4);
    let mut pos = 0usize;
    loop {
        for k in 0..FFT_N {
            let idx = pos + k;
            let mono = if idx < frames {
                0.5 * (ch_l[idx] + ch_r[idx])
            } else {
                0.0
            };
            re[k] = mono * hann[k];
            im[k] = 0.0;
        }
        fft_radix2(&mut re, &mut im);
        for bin in 1..(FFT_N / 2) {
            let freq = bin as f32 * sr / FFT_N as f32;
            let pwr = f64::from(re[bin]) * f64::from(re[bin])
                + f64::from(im[bin]) * f64::from(im[bin]);
            if freq < 250.0 {
                e_low += pwr;
            } else if freq < 2500.0 {
                e_mid += pwr;
            } else {
                e_high += pwr;
            }
        }
        if pos + FFT_N >= frames {
            break;
        }
        pos += spec_hops;
    }
    let e_tot = (e_low + e_mid + e_high).max(1e-12);
    let spectral_balance = SpectralBalance {
        low_pct: ((e_low / e_tot) * 100.0) as f32,
        mid_pct: ((e_mid / e_tot) * 100.0) as f32,
        high_pct: ((e_high / e_tot) * 100.0) as f32,
    };

    // RMS timeline (up to 64 bins) and bar density (fraction of windows > -45 dBFS).
    let timeline_bins = ((duration_ms / 100).clamp(4, 64)) as usize;
    let mut rms_timeline_db = Vec::with_capacity(timeline_bins);
    let mut active_bins = 0usize;
    for b in 0..timeline_bins {
        let s0 = b * frames / timeline_bins;
        let s1 = ((b + 1) * frames / timeline_bins).max(s0 + 1).min(frames);
        let mut acc = 0.0f64;
        for i in s0..s1 {
            acc += f64::from(ch_l[i]) * f64::from(ch_l[i])
                + f64::from(ch_r[i]) * f64::from(ch_r[i]);
        }
        let rms = ((acc / ((s1 - s0) as f64 * 2.0)).sqrt() as f32).max(1e-6);
        let db = lin_to_db(rms);
        if db > -45.0 {
            active_bins += 1;
        }
        rms_timeline_db.push((db * 10.0).round() / 10.0);
    }
    let bar_density = active_bins as f32 / timeline_bins as f32;

    let mut diagnostics = Vec::new();
    if clipped_samples > 0 {
        diagnostics.push(AudioDiagnostic {
            code: "AUDIO_CLIPPING".to_owned(),
            source_id: source_id.to_owned(),
            pointer: "/samples".to_owned(),
            observed: clipped_samples as f64,
            limit: 0.0,
        });
    }
    if true_peak_db > -0.5 {
        diagnostics.push(AudioDiagnostic {
            code: "AUDIO_TRUE_PEAK_HOT".to_owned(),
            source_id: source_id.to_owned(),
            pointer: "/true_peak_db".to_owned(),
            observed: f64::from(true_peak_db),
            limit: -0.5,
        });
    }
    if integrated_lufs < -60.0 {
        diagnostics.push(AudioDiagnostic {
            code: "AUDIO_SILENT".to_owned(),
            source_id: source_id.to_owned(),
            pointer: "/integrated_lufs".to_owned(),
            observed: f64::from(integrated_lufs),
            limit: -60.0,
        });
    }
    if integrated_lufs > -4.0 {
        diagnostics.push(AudioDiagnostic {
            code: "AUDIO_OVER_LOUD".to_owned(),
            source_id: source_id.to_owned(),
            pointer: "/integrated_lufs".to_owned(),
            observed: f64::from(integrated_lufs),
            limit: -4.0,
        });
    }
    if loop_seam_click_db > -18.0 {
        diagnostics.push(AudioDiagnostic {
            code: "AUDIO_LOOP_SEAM_CLICK".to_owned(),
            source_id: source_id.to_owned(),
            pointer: "/loop_seam_click_db".to_owned(),
            observed: f64::from(loop_seam_click_db),
            limit: -18.0,
        });
    }

    AudioProbeReport {
        duration_ms,
        rate,
        integrated_lufs: (integrated_lufs * 100.0).round() / 100.0,
        true_peak_db: (true_peak_db * 100.0).round() / 100.0,
        clipped_samples,
        crest_factor_db: (crest_factor_db * 100.0).round() / 100.0,
        spectral_balance,
        loop_seam_click_db: (loop_seam_click_db * 100.0).round() / 100.0,
        bar_density: (bar_density * 1000.0).round() / 1000.0,
        rms_timeline_db,
        diagnostics,
    }
}

/// Magma/gold perceptual colormap for STFT spectrogram (`v` in `0.0..=1.0`).
fn magma_gold_color(v: f32) -> Rgba<u8> {
    const STOPS: [(f32, [f32; 3]); 6] = [
        (0.00, [11.0, 12.0, 22.0]),
        (0.22, [46.0, 18.0, 88.0]),
        (0.45, [138.0, 36.0, 102.0]),
        (0.68, [218.0, 84.0, 52.0]),
        (0.86, [249.0, 174.0, 48.0]),
        (1.00, [255.0, 246.0, 198.0]),
    ];
    let t = v.clamp(0.0, 1.0);
    for w in STOPS.windows(2) {
        if t <= w[1].0 {
            let u = (t - w[0].0) / (w[1].0 - w[0].0).max(1e-5);
            let r = w[0].1[0] + (w[1].1[0] - w[0].1[0]) * u;
            let g = w[0].1[1] + (w[1].1[1] - w[0].1[1]) * u;
            let b = w[0].1[2] + (w[1].1[2] - w[0].1[2]) * u;
            return Rgba([r.round() as u8, g.round() as u8, b.round() as u8, 255]);
        }
    }
    Rgba([255, 246, 198, 255])
}

/// Minimal 5×7 ASCII pixel bitmap font for crisp titles & axis labels on spectrograms.
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        ':' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F],
        '|' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        '%' => [0x19, 0x19, 0x02, 0x04, 0x08, 0x13, 0x13],
        _ => [0x00; 7],
    }
}

fn draw_text(img: &mut RgbaImage, x0: u32, y0: u32, text: &str, color: Rgba<u8>) {
    let (w, h) = img.dimensions();
    let mut cx = x0;
    for ch in text.chars() {
        let rows = glyph_5x7(ch);
        for (ry, &bits) in rows.iter().enumerate() {
            let py = y0 + ry as u32;
            if py >= h {
                continue;
            }
            for rx in 0..5u32 {
                if (bits & (1 << (4 - rx))) != 0 {
                    let px = cx + rx;
                    if px < w {
                        img.put_pixel(px, py, color);
                    }
                }
            }
        }
        cx += 6;
        if cx + 5 >= w {
            break;
        }
    }
}

/// Render a crisp 800×360 dual-panel acoustic visualization PNG:
/// - Top panel: stereo waveform envelope (Left gold, Right cyan)
/// - Bottom panel: STFT log-frequency magma/gold spectrogram with acoustic telemetry header
pub fn render_spectrogram_png(pcm: &StereoPcm, out_path: &Path, title: &str) -> Result<()> {
    const W: u32 = 800;
    const H: u32 = 360;
    const LEFT_PAD: u32 = 46;
    const RIGHT_PAD: u32 = 12;
    const PLOT_W: u32 = W - LEFT_PAD - RIGHT_PAD;

    const WAVE_TOP: u32 = 28;
    const WAVE_H: u32 = 124;
    const SPEC_TOP: u32 = 166;
    const SPEC_H: u32 = 176;

    let mut img = RgbaImage::from_pixel(W, H, Rgba([13, 15, 22, 255]));
    let report = probe_pcm(pcm, title);

    // Header bar with title and telemetry summary.
    for y in 0..24 {
        for x in 0..W {
            img.put_pixel(x, y, Rgba([20, 23, 34, 255]));
        }
    }
    let header = format!(
        "{} | {:.2}S {}HZ | LUFS {:.1} PK {:.1}DB CF {:.1}DB",
        title,
        pcm.duration_secs(),
        pcm.rate,
        report.integrated_lufs,
        report.true_peak_db,
        report.crest_factor_db
    );
    draw_text(&mut img, 10, 9, &header, Rgba([242, 220, 168, 255]));

    // Panel frames.
    let border = Rgba([52, 58, 78, 255]);
    for &(top, ph) in &[(WAVE_TOP, WAVE_H), (SPEC_TOP, SPEC_H)] {
        for x in LEFT_PAD..(LEFT_PAD + PLOT_W) {
            img.put_pixel(x, top.saturating_sub(1), border);
            img.put_pixel(x, (top + ph).min(H - 1), border);
        }
        for y in top..(top + ph) {
            img.put_pixel(LEFT_PAD.saturating_sub(1), y, border);
            img.put_pixel((LEFT_PAD + PLOT_W).min(W - 1), y, border);
        }
    }

    let frames = pcm.frame_count();
    if frames > 0 {
        // === Top Panel: Stereo Waveform Envelope ===
        let wave_mid = WAVE_TOP as f32 + WAVE_H as f32 * 0.5;
        let wave_half = WAVE_H as f32 * 0.46;
        // Zero and ±0.5 guide lines.
        for x in LEFT_PAD..(LEFT_PAD + PLOT_W) {
            img.put_pixel(x, wave_mid as u32, Rgba([40, 46, 64, 255]));
            img.put_pixel(
                x,
                (wave_mid - wave_half * 0.5) as u32,
                Rgba([26, 30, 44, 255]),
            );
            img.put_pixel(
                x,
                (wave_mid + wave_half * 0.5) as u32,
                Rgba([26, 30, 44, 255]),
            );
        }

        for col in 0..PLOT_W {
            let f0 = (col as usize * frames) / PLOT_W as usize;
            let f1 = (((col as usize + 1) * frames) / PLOT_W as usize)
                .max(f0 + 1)
                .min(frames);
            let mut l_min = 0.0f32;
            let mut l_max = 0.0f32;
            let mut r_min = 0.0f32;
            let mut r_max = 0.0f32;
            let step = ((f1 - f0) / 128).max(1);
            let mut f = f0;
            while f < f1 {
                let l = f32::from(pcm.samples[f * 2]) / 32768.0;
                let r = f32::from(pcm.samples[f * 2 + 1]) / 32768.0;
                l_min = l_min.min(l);
                l_max = l_max.max(l);
                r_min = r_min.min(r);
                r_max = r_max.max(r);
                f += step;
            }

            let px = LEFT_PAD + col;
            let ly0 = (wave_mid - l_max * wave_half)
                .clamp(WAVE_TOP as f32, (WAVE_TOP + WAVE_H - 1) as f32) as u32;
            let ly1 = (wave_mid - l_min * wave_half)
                .clamp(WAVE_TOP as f32, (WAVE_TOP + WAVE_H - 1) as f32) as u32;
            for y in ly0.min(ly1)..=ly0.max(ly1) {
                img.put_pixel(px, y, Rgba([244, 184, 65, 255]));
            }
            let ry0 = (wave_mid - r_max * wave_half)
                .clamp(WAVE_TOP as f32, (WAVE_TOP + WAVE_H - 1) as f32) as u32;
            let ry1 = (wave_mid - r_min * wave_half)
                .clamp(WAVE_TOP as f32, (WAVE_TOP + WAVE_H - 1) as f32) as u32;
            for y in ry0.min(ry1)..=ry0.max(ry1) {
                let prev = *img.get_pixel(px, y);
                // Blend cyan Right channel gracefully over gold Left channel.
                let blended = Rgba([
                    ((u16::from(prev[0]) + 72) / 2) as u8,
                    ((u16::from(prev[1]) + 188) / 2) as u8,
                    ((u16::from(prev[2]) + 212) / 2) as u8,
                    255,
                ]);
                img.put_pixel(px, y, blended);
            }
        }

        draw_text(&mut img, 6, WAVE_TOP + 4, "+0DB", Rgba([160, 168, 192, 255]));
        draw_text(
            &mut img,
            6,
            WAVE_TOP + WAVE_H / 2 - 3,
            "WAVE",
            Rgba([244, 184, 65, 255]),
        );
        draw_text(
            &mut img,
            6,
            WAVE_TOP + WAVE_H - 12,
            "-0DB",
            Rgba([160, 168, 192, 255]),
        );

        // === Bottom Panel: Log-Frequency STFT Spectrogram ===
        const FFT_N: usize = 1024;
        let hann: Vec<f32> = (0..FFT_N)
            .map(|k| 0.5 * (1.0 - (TAU * k as f32 / (FFT_N - 1) as f32).cos()))
            .collect();
        let sr = pcm.rate.max(8_000) as f32;
        let f_min = 32.0f32;
        let f_max = (sr * 0.48).max(2000.0);
        let log_min = f_min.ln();
        let log_max = f_max.ln();

        // Precompute FFT bin mapping for each spectrogram row.
        let mut row_bins = Vec::with_capacity(SPEC_H as usize);
        for row in 0..SPEC_H {
            let norm = 1.0 - (row as f32 / (SPEC_H - 1) as f32);
            let freq = (log_min + norm * (log_max - log_min)).exp();
            let bin_f = (freq * FFT_N as f32 / sr).clamp(1.0, (FFT_N / 2 - 2) as f32);
            row_bins.push(bin_f);
        }

        let mut re = vec![0.0f32; FFT_N];
        let mut im = vec![0.0f32; FFT_N];
        let mut mags = vec![0.0f32; FFT_N / 2];

        for col in 0..PLOT_W {
            let center = (col as usize * frames) / PLOT_W as usize;
            let start = center.saturating_sub(FFT_N / 2);
            for k in 0..FFT_N {
                let idx = start + k;
                let mono = if idx < frames {
                    0.5 * (f32::from(pcm.samples[idx * 2]) + f32::from(pcm.samples[idx * 2 + 1]))
                        / 32768.0
                } else {
                    0.0
                };
                re[k] = mono * hann[k];
                im[k] = 0.0;
            }
            fft_radix2(&mut re, &mut im);
            let inv_n = 2.0 / FFT_N as f32;
            for b in 0..(FFT_N / 2) {
                mags[b] = (re[b] * re[b] + im[b] * im[b]).sqrt() * inv_n;
            }

            let px = LEFT_PAD + col;
            for (row, &bin_f) in row_bins.iter().enumerate() {
                let b0 = bin_f.floor() as usize;
                let frac = bin_f - b0 as f32;
                let mag = mags[b0] * (1.0 - frac) + mags[b0 + 1] * frac;
                let db = lin_to_db(mag);
                let norm = ((db + 84.0) / 76.0).clamp(0.0, 1.0);
                img.put_pixel(px, SPEC_TOP + row as u32, magma_gold_color(norm));
            }
        }

        // Frequency axis labels.
        for &(label, hz) in &[
            ("12K", 12_000.0f32),
            ("4K", 4_000.0),
            ("1K", 1_000.0),
            ("250", 250.0),
            ("60", 60.0),
        ] {
            if hz <= f_max && hz >= f_min {
                let norm = (hz.ln() - log_min) / (log_max - log_min);
                let y = SPEC_TOP + ((1.0 - norm) * (SPEC_H - 1) as f32).round() as u32;
                draw_text(
                    &mut img,
                    6,
                    y.saturating_sub(3),
                    label,
                    Rgba([170, 178, 202, 255]),
                );
                for x in (LEFT_PAD..LEFT_PAD + PLOT_W).step_by(8) {
                    let prev = *img.get_pixel(x, y);
                    img.put_pixel(
                        x,
                        y,
                        Rgba([
                            prev[0].saturating_add(24),
                            prev[1].saturating_add(24),
                            prev[2].saturating_add(30),
                            255,
                        ]),
                    );
                }
            }
        }

        // Time axis footer.
        let dur_s = pcm.duration_secs();
        for tick in 0..=4u32 {
            let tx = LEFT_PAD + (tick * (PLOT_W - 24)) / 4;
            let t_label = format!("{:.1}S", dur_s * tick as f32 / 4.0);
            draw_text(&mut img, tx, H - 12, &t_label, Rgba([160, 168, 192, 255]));
        }
    }

    if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    img.save(out_path)
        .with_context(|| format!("save spectrogram PNG {}", out_path.display()))
}

// ============================================================================
// Unit Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Clip;

    #[test]
    fn pattern_parser_handles_notes_rests_dotted_chords_and_velocities() {
        let notes = parse_pattern("D4:q F#4:e Bb3:h R:q D4:q.@0.65 | Dm:w A7:h Gm:h C:q")
            .expect("parse pattern");
        // D4(1) + F#4(1) + Bb3(1) + D4(1) + Dm(3) + A7(4) + Gm(3) + C(3) = 17 notes
        assert_eq!(notes.len(), 17);
        assert_eq!(notes[0].pitch, 62); // D4
        assert_eq!(notes[1].pitch, 66); // F#4
        assert_eq!(notes[2].pitch, 58); // Bb3
        assert!((notes[3].start_beat - 4.5).abs() < 1e-4);
        assert!((notes[3].duration_beats - 1.5).abs() < 1e-4);
        assert!((notes[3].velocity - 0.65).abs() < 1e-4);
        // Dm starts at beat 6.0 (4.5 + 1.5), pitches D3(50), F3(53), A3(57)
        assert!((notes[4].start_beat - 6.0).abs() < 1e-4);
        assert_eq!([notes[4].pitch, notes[5].pitch, notes[6].pitch], [50, 53, 57]);
        // A7 starts at beat 10.0, 4 notes
        assert!((notes[7].start_beat - 10.0).abs() < 1e-4);
        assert_eq!(
            [
                notes[7].pitch,
                notes[8].pitch,
                notes[9].pitch,
                notes[10].pitch
            ],
            [57, 61, 64, 67]
        );
    }

    #[test]
    fn flagship_sfx_presets_decode_cleanly_zero_clip_and_distinct_signatures() {
        let cases = [
            ("coc_revolver_shot", preset_coc_revolver_shot(42)),
            ("arcane_fireball", preset_arcane_fireball(42)),
            ("brazier_crackle", preset_brazier_crackle(42)),
            ("steel_sword_clash", preset_steel_sword_clash(42)),
        ];

        let mut reports = BTreeMap::new();
        for (name, recipe) in cases {
            let pcm = render_sfx(&recipe, DEFAULT_SAMPLE_RATE)
                .unwrap_or_else(|e| panic!("render_sfx({name}) failed: {e}"));
            let wav = pcm.encode_wav();
            let clip = Clip::decode(&wav)
                .unwrap_or_else(|e| panic!("Clip::decode({name}) failed: {e}"));
            assert_eq!(clip.channels, 2);
            assert_eq!(clip.rate, DEFAULT_SAMPLE_RATE);
            assert_eq!(clip.samples.len(), pcm.samples.len());

            // Also verify StereoPcm::decode_wav roundtrip.
            let decoded = StereoPcm::decode_wav(&wav).expect("StereoPcm::decode_wav");
            assert_eq!(decoded, pcm);

            let report = probe_pcm(&pcm, name);
            eprintln!(
                "[SFX {name}] dur={}ms lufs={:.1} peak={:.2}dB cf={:.1}dB seam={:.1}dB low={:.0}% mid={:.0}% high={:.0}% clips={}",
                report.duration_ms,
                report.integrated_lufs,
                report.true_peak_db,
                report.crest_factor_db,
                report.loop_seam_click_db,
                report.spectral_balance.low_pct,
                report.spectral_balance.mid_pct,
                report.spectral_balance.high_pct,
                report.clipped_samples
            );
            assert_eq!(report.clipped_samples, 0, "{name} had clipped samples");
            assert!(
                report.true_peak_db <= -1.0,
                "{name} true peak too hot: {}",
                report.true_peak_db
            );
            assert!(
                (-26.0..=-4.0).contains(&report.integrated_lufs),
                "{name} loudness {} outside [-26, -4] LUFS",
                report.integrated_lufs
            );
            reports.insert(name, report);
        }

        // Revolver gunshot must exhibit a punchy high crest factor!
        let gun = &reports["coc_revolver_shot"];
        let brazier = &reports["brazier_crackle"];
        let sword = &reports["steel_sword_clash"];
        let fireball = &reports["arcane_fireball"];

        assert!(
            gun.crest_factor_db >= 14.0,
            "revolver should have sharp transient crest factor >= 14 dB, got {}",
            gun.crest_factor_db
        );
        assert!(
            gun.crest_factor_db > brazier.crest_factor_db,
            "revolver crest ({}) should exceed steady brazier ({})",
            gun.crest_factor_db,
            brazier.crest_factor_db
        );
        // Brazier loop must be click-free at the seam.
        assert!(
            brazier.loop_seam_click_db < -18.0,
            "brazier seamless loop click too high: {} dB",
            brazier.loop_seam_click_db
        );
        // Steel sword clash should have distinctly higher mid+high spectral content than fireball sub boom.
        assert!(
            sword.spectral_balance.high_pct + sword.spectral_balance.mid_pct
                > fireball.spectral_balance.low_pct,
            "sword metallic brightness should differ from fireball low-end"
        );
        assert!(
            fireball.spectral_balance.low_pct > sword.spectral_balance.low_pct,
            "fireball sub-bass ({:.1}%) should exceed steel sword ({:.1}%)",
            fireball.spectral_balance.low_pct,
            sword.spectral_balance.low_pct
        );
    }

    #[test]
    fn dungeon_score_renders_seamless_stems_and_spectrogram_png() {
        let recipe = preset_dungeon_score();
        // Verify JSON serialization roundtrip for agent score recipes.
        let json = serde_json::to_string_pretty(&recipe).expect("serialize score");
        let parsed: ScoreRecipe = serde_json::from_str(&json).expect("deserialize score");
        let rendered = render_score(&parsed, DEFAULT_SAMPLE_RATE).expect("render dungeon score");

        assert_eq!(rendered.rate, DEFAULT_SAMPLE_RATE);
        assert_eq!(rendered.loop_bars, 8);
        assert!(rendered.stems.contains_key("base"));
        assert!(rendered.stems.contains_key("explore"));
        assert!(rendered.stems.contains_key("combat"));

        let expected_samples = rendered.mix.samples.len();
        assert_eq!(rendered.mix.duration_ms(), 20_000);
        // Mix decodes cleanly with Clip::decode (20s <= 30s).
        let mix_wav = rendered.mix.encode_wav();
        let mix_clip = Clip::decode(&mix_wav).expect("Clip::decode dungeon mix");
        assert_eq!(mix_clip.samples.len(), expected_samples);

        for stem_name in ["base", "explore", "combat"] {
            let stem = &rendered.stems[stem_name];
            assert_eq!(
                stem.samples.len(),
                expected_samples,
                "stem '{stem_name}' frame alignment mismatch"
            );
            let rep = probe_pcm(stem, stem_name);
            eprintln!(
                "[STEM {stem_name}] lufs={:.1} peak={:.2}dB cf={:.1}dB seam={:.1}dB density={:.2} clips={}",
                rep.integrated_lufs,
                rep.true_peak_db,
                rep.crest_factor_db,
                rep.loop_seam_click_db,
                rep.bar_density,
                rep.clipped_samples
            );
            assert_eq!(rep.clipped_samples, 0, "stem '{stem_name}' clipped");
            assert!(
                rep.loop_seam_click_db < -18.0,
                "stem '{stem_name}' seam discontinuity {} dB >= -18 dB",
                rep.loop_seam_click_db
            );
            assert!(
                rep.integrated_lufs > -36.0 && rep.integrated_lufs < -4.0,
                "stem '{stem_name}' loudness {} out of range",
                rep.integrated_lufs
            );
        }

        let mix_report = probe_pcm(&rendered.mix, "dungeon_mix");
        eprintln!(
            "[MIX] lufs={:.1} peak={:.2}dB cf={:.1}dB seam={:.1}dB low={:.0}% mid={:.0}% high={:.0}% clips={}",
            mix_report.integrated_lufs,
            mix_report.true_peak_db,
            mix_report.crest_factor_db,
            mix_report.loop_seam_click_db,
            mix_report.spectral_balance.low_pct,
            mix_report.spectral_balance.mid_pct,
            mix_report.spectral_balance.high_pct,
            mix_report.clipped_samples
        );
        assert_eq!(mix_report.clipped_samples, 0);
        assert!(mix_report.loop_seam_click_db < -18.0);
        assert!(mix_report.integrated_lufs > -24.0 && mix_report.integrated_lufs < -5.0);

        // Verify spectrogram PNG rendering to a temporary directory.
        let dir = tempfile::tempdir().expect("tempdir");
        let png_path = dir.path().join("dungeon_spectrogram.png");
        render_spectrogram_png(&rendered.mix, &png_path, "SANCTUARY D DORIAN")
            .expect("render spectrogram PNG");
        let img = image::open(&png_path)
            .expect("decode spectrogram PNG")
            .to_rgba8();
        assert_eq!(img.dimensions(), (800, 360));
        // Ensure image is non-uniform (contains waveform & spectrogram energy).
        let unique_pixels: std::collections::HashSet<[u8; 3]> = img
            .pixels()
            .step_by(17)
            .map(|p| [p[0], p[1], p[2]])
            .collect();
        assert!(
            unique_pixels.len() > 24,
            "spectrogram PNG looks blank ({} colors)",
            unique_pixels.len()
        );
    }

    #[test]
    fn all_eight_physical_instruments_produce_clean_audio() {
        let instruments = [
            InstrumentKind::Lute,
            InstrumentKind::Harp,
            InstrumentKind::Cello,
            InstrumentKind::Horn,
            InstrumentKind::Flute,
            InstrumentKind::WarDrum,
            InstrumentKind::CathedralBell,
            InstrumentKind::DarkPad,
        ];
        for inst in instruments {
            let recipe = ScoreRecipe {
                title: format!("solo_{inst:?}"),
                bpm: 120.0,
                beats_per_bar: 4,
                key: "D dorian".to_owned(),
                reverb: ReverbPreset::StoneDungeon,
                loop_bars: 1,
                tracks: vec![ScoreTrack {
                    id: "solo".to_owned(),
                    instrument: inst,
                    stem: "base".to_owned(),
                    gain: 0.75,
                    pan: 0.0,
                    pattern: if inst == InstrumentKind::WarDrum {
                        "D2:q A2:q D2:h".to_owned()
                    } else {
                        "D4:h A4:h".to_owned()
                    },
                    notes: Vec::new(),
                }],
            };
            let rendered = render_score(&recipe, 24_000).expect("render solo");
            let rep = probe_pcm(&rendered.mix, &recipe.title);
            assert_eq!(rep.clipped_samples, 0, "{inst:?} clipped");
            assert!(
                rep.integrated_lufs > -42.0,
                "{inst:?} too quiet ({} LUFS)",
                rep.integrated_lufs
            );
            assert!(
                rep.loop_seam_click_db < -18.0,
                "{inst:?} loop seam click {} dB",
                rep.loop_seam_click_db
            );
        }
    }
}
