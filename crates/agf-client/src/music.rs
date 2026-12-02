//! Adaptive multi-stem music & instant procedural SFX player.
//!
//! Compiles cleanly both with and without the `audio` Cargo feature. Hardware audio devices
//! are opened lazily on first playback and degrade gracefully to a silent no-op in headless
//! CI environments without panicking.

use agf_assets::synth::{
    DEFAULT_SAMPLE_RATE, RenderedScore, StereoPcm, preset_dungeon_score, render_score,
};
use anyhow::{Context, Result, ensure};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// Maximum simultaneous one-shot SFX voices to prevent unbounded player growth under spam.
#[cfg(feature = "audio")]
const MAX_SFX_VOICES: usize = 24;

/// Default mood crossfade time (seconds) between `explore` and `combat` stems.
pub const DEFAULT_CROSSFADE_SECS: f32 = 1.8;

#[inline]
fn f32_to_bits(v: f32) -> u32 {
    v.to_bits()
}

#[inline]
fn bits_to_f32(b: u32) -> f32 {
    f32::from_bits(b)
}

/// Transparent below `0.85`, smooth `tanh` soft-limiter above so overlapping adaptive stems
/// never clip the hardware output even during dramatic crossfade crescendos.
#[inline]
fn soft_limit_sample(x: f32) -> f32 {
    const KNEE: f32 = 0.85;
    let ax = x.abs();
    if ax <= KNEE {
        x
    } else {
        let excess = (ax - KNEE) / (1.0 - KNEE);
        x.signum() * (KNEE + (1.0 - KNEE) * excess.tanh()).min(0.995)
    }
}

/// Seamless looping stereo source mixing `base + (1 - m) * explore + m * combat` with
/// lock-free, allocation-free per-sample linear gain ramping driven by `Arc<AtomicU32>` targets.
pub struct AdaptiveStemSource {
    rate: u32,
    len: usize,
    cursor: usize,
    base: Arc<[i16]>,
    explore: Arc<[i16]>,
    combat: Arc<[i16]>,
    target_combat: Arc<AtomicU32>,
    target_master: Arc<AtomicU32>,
    current_combat: f32,
    current_master: f32,
    combat_ramp_per_sample: f32,
    master_ramp_per_sample: f32,
}

impl AdaptiveStemSource {
    /// Construct a lock-free seamless looping adaptive stem source from equal-length PCM16 stems.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        rate: u32,
        base: Arc<[i16]>,
        explore: Arc<[i16]>,
        combat: Arc<[i16]>,
        target_combat: Arc<AtomicU32>,
        target_master: Arc<AtomicU32>,
        crossfade_secs: f32,
    ) -> Result<Self> {
        ensure!(
            (8_000..=96_000).contains(&rate),
            "invalid sample rate {rate}"
        );
        let len = base.len();
        ensure!(
            len >= 2 && len.is_multiple_of(2),
            "stem buffer must contain non-empty stereo pairs"
        );
        ensure!(
            explore.len() == len && combat.len() == len,
            "all adaptive stems must have identical sample lengths"
        );

        let initial_combat = bits_to_f32(target_combat.load(Ordering::Relaxed)).clamp(0.0, 1.0);
        let initial_master = bits_to_f32(target_master.load(Ordering::Relaxed)).clamp(0.0, 2.0);
        // 2 interleaved samples per stereo frame.
        let samples_per_sec = (rate as f32) * 2.0;
        let fade_s = crossfade_secs.max(0.005);
        let combat_ramp_per_sample = 1.0 / (fade_s * samples_per_sec);
        // Smooth 50ms ramp for mute / volume changes to eliminate clicks.
        let master_ramp_per_sample = 1.0 / (0.05 * samples_per_sec);

        Ok(Self {
            rate,
            len,
            cursor: 0,
            base,
            explore,
            combat,
            target_combat,
            target_master,
            current_combat: initial_combat,
            current_master: initial_master,
            combat_ramp_per_sample,
            master_ramp_per_sample,
        })
    }

    /// Current smoothed combat blend in `[0.0, 1.0]` (`0.0` = explore, `1.0` = combat).
    pub fn current_combat_gain(&self) -> f32 {
        self.current_combat
    }

    /// Current smoothed master music gain.
    pub fn current_master_gain(&self) -> f32 {
        self.current_master
    }

    /// Sample rate in Hz.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Total interleaved sample count of one loop cycle.
    pub fn loop_len_samples(&self) -> usize {
        self.len
    }
}

impl Iterator for AdaptiveStemSource {
    type Item = f32;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        const INV_I16: f32 = 1.0 / 32768.0;

        // Lock-free atomic loads; zero allocations, zero locks in audio callback thread.
        let target_c = bits_to_f32(self.target_combat.load(Ordering::Relaxed)).clamp(0.0, 1.0);
        let diff_c = target_c - self.current_combat;
        if diff_c.abs() <= self.combat_ramp_per_sample {
            self.current_combat = target_c;
        } else {
            self.current_combat += diff_c.signum() * self.combat_ramp_per_sample;
        }

        let target_m = bits_to_f32(self.target_master.load(Ordering::Relaxed)).clamp(0.0, 2.0);
        let diff_m = target_m - self.current_master;
        if diff_m.abs() <= self.master_ramp_per_sample {
            self.current_master = target_m;
        } else {
            self.current_master += diff_m.signum() * self.master_ramp_per_sample;
        }

        let idx = self.cursor;
        let b = f32::from(self.base[idx]) * INV_I16;
        let e = f32::from(self.explore[idx]) * INV_I16;
        let c = f32::from(self.combat[idx]) * INV_I16;

        let explore_gain = 1.0 - self.current_combat;
        let combat_gain = self.current_combat;
        let mixed = (b + explore_gain * e + combat_gain * c) * self.current_master;

        self.cursor += 1;
        if self.cursor >= self.len {
            self.cursor = 0;
        }

        Some(soft_limit_sample(mixed))
    }
}

#[cfg(feature = "audio")]
impl rodio::Source for AdaptiveStemSource {
    #[inline]
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    #[inline]
    fn channels(&self) -> rodio::ChannelCount {
        std::num::NonZero::new(2).unwrap()
    }

    #[inline]
    fn sample_rate(&self) -> rodio::SampleRate {
        std::num::NonZero::new(self.rate.max(8_000)).unwrap()
    }

    #[inline]
    fn total_duration(&self) -> Option<std::time::Duration> {
        None
    }
}

/// Preloaded adaptive stems ready for zero-latency looping playback.
#[derive(Clone)]
struct LoadedStems {
    rate: u32,
    base: Arc<[i16]>,
    explore: Arc<[i16]>,
    combat: Arc<[i16]>,
}

/// Adaptive multi-stem music & instant one-shot procedural SFX engine.
///
/// The physical audio device is opened lazily on the first call to `start_music`, `play_sfx`,
/// or `play_wav_file`. If no audio endpoint exists (headless CI / sandbox), playback becomes
/// a clean silent no-op without panicking.
pub struct AdaptiveAudioEngine {
    stems: Option<LoadedStems>,
    crossfade_secs: f32,
    target_combat: Arc<AtomicU32>,
    target_master: Arc<AtomicU32>,
    music_enabled: Arc<AtomicBool>,
    music_volume: Arc<AtomicU32>,
    music_started: bool,
    unavailable: bool,
    last_error: Option<String>,
    #[cfg(feature = "audio")]
    sink: Option<rodio::MixerDeviceSink>,
    #[cfg(feature = "audio")]
    music_player: Option<rodio::Player>,
    #[cfg(feature = "audio")]
    sfx_players: Vec<rodio::Player>,
}

impl Default for AdaptiveAudioEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl AdaptiveAudioEngine {
    /// Create a new engine without opening any hardware audio device.
    pub fn new() -> Self {
        let default_vol = 0.85f32;
        Self {
            stems: None,
            crossfade_secs: DEFAULT_CROSSFADE_SECS,
            target_combat: Arc::new(AtomicU32::new(f32_to_bits(0.0))),
            target_master: Arc::new(AtomicU32::new(f32_to_bits(default_vol))),
            music_enabled: Arc::new(AtomicBool::new(true)),
            music_volume: Arc::new(AtomicU32::new(f32_to_bits(default_vol))),
            music_started: false,
            unavailable: false,
            last_error: None,
            #[cfg(feature = "audio")]
            sink: None,
            #[cfg(feature = "audio")]
            music_player: None,
            #[cfg(feature = "audio")]
            sfx_players: Vec::new(),
        }
    }

    /// Bake the flagship D-Dorian sanctuary score on CPU and preload its `base`, `explore`,
    /// and `combat` stems. Still does NOT open any hardware audio device until playback starts.
    pub fn with_default_dungeon_music() -> Result<Self> {
        let mut engine = Self::new();
        let score = render_score(&preset_dungeon_score(), DEFAULT_SAMPLE_RATE)?;
        engine.load_rendered_score(&score)?;
        Ok(engine)
    }

    /// Configure the crossfade duration (in seconds) for future music streams.
    pub fn set_crossfade_secs(&mut self, secs: f32) {
        self.crossfade_secs = secs.clamp(0.05, 10.0);
    }

    /// Preload adaptive stems from a `RenderedScore` (`"base"`, `"explore"`, `"combat"`).
    /// Any missing stem defaults to silence of matching frame length.
    pub fn load_rendered_score(&mut self, score: &RenderedScore) -> Result<()> {
        let len = score.mix.samples.len();
        ensure!(
            len >= 2 && len.is_multiple_of(2),
            "rendered score contains empty stereo buffer"
        );
        let silence = || vec![0i16; len];
        let base = score
            .stems
            .get("base")
            .map(|s| s.samples.clone())
            .unwrap_or_else(silence);
        let explore = score
            .stems
            .get("explore")
            .map(|s| s.samples.clone())
            .unwrap_or_else(silence);
        let combat = score
            .stems
            .get("combat")
            .map(|s| s.samples.clone())
            .unwrap_or_else(silence);

        ensure!(
            base.len() == len && explore.len() == len && combat.len() == len,
            "rendered score stems are not length-aligned"
        );

        self.stems = Some(LoadedStems {
            rate: score.rate,
            base: Arc::from(base),
            explore: Arc::from(explore),
            combat: Arc::from(combat),
        });
        Ok(())
    }

    /// Preload explicit `base`, `explore`, and `combat` stems (`StereoPcm`).
    pub fn load_stems(
        &mut self,
        base: &StereoPcm,
        explore: &StereoPcm,
        combat: &StereoPcm,
    ) -> Result<()> {
        ensure!(
            base.rate == explore.rate && base.rate == combat.rate,
            "stem sample rates must match"
        );
        ensure!(
            base.samples.len() == explore.samples.len()
                && base.samples.len() == combat.samples.len()
                && !base.samples.is_empty()
                && base.samples.len().is_multiple_of(2),
            "all adaptive stems must have identical non-empty stereo lengths"
        );
        self.stems = Some(LoadedStems {
            rate: base.rate,
            base: Arc::from(base.samples.as_slice()),
            explore: Arc::from(explore.samples.as_slice()),
            combat: Arc::from(combat.samples.as_slice()),
        });
        Ok(())
    }

    /// Instantiate a CPU-iterable `AdaptiveStemSource` wired to this engine's live atomics.
    pub fn create_stem_source(&self) -> Result<AdaptiveStemSource> {
        let stems = self
            .stems
            .as_ref()
            .context("no adaptive music stems loaded")?;
        AdaptiveStemSource::new(
            stems.rate,
            Arc::clone(&stems.base),
            Arc::clone(&stems.explore),
            Arc::clone(&stems.combat),
            Arc::clone(&self.target_combat),
            Arc::clone(&self.target_master),
            self.crossfade_secs,
        )
    }

    /// Switch adaptive music mood between exploration (`false`) and combat (`true`).
    /// Safe to call from any thread; smoothly crossfades per sample without locking.
    pub fn set_mood(&self, combat: bool) {
        self.set_tension(if combat { 1.0 } else { 0.0 });
    }

    /// Set continuous exploration-to-combat tension in `[0.0, 1.0]`.
    pub fn set_tension(&self, tension: f32) {
        self.target_combat
            .store(f32_to_bits(tension.clamp(0.0, 1.0)), Ordering::Relaxed);
    }

    /// Enable or mute adaptive background music smoothly (zero-click per-sample ramp).
    pub fn set_music_enabled(&self, enabled: bool) {
        self.music_enabled.store(enabled, Ordering::Relaxed);
        let gain = if enabled {
            bits_to_f32(self.music_volume.load(Ordering::Relaxed))
        } else {
            0.0
        };
        self.target_master
            .store(f32_to_bits(gain), Ordering::Relaxed);
    }

    /// Set master adaptive music volume in `[0.0, 1.5]`.
    pub fn set_music_volume(&self, volume: f32) {
        let v = volume.clamp(0.0, 1.5);
        self.music_volume.store(f32_to_bits(v), Ordering::Relaxed);
        if self.music_enabled.load(Ordering::Relaxed) {
            self.target_master.store(f32_to_bits(v), Ordering::Relaxed);
        }
    }

    /// Returns `true` if combat mood target is currently active (`>= 0.5`).
    pub fn is_combat_mood(&self) -> bool {
        bits_to_f32(self.target_combat.load(Ordering::Relaxed)) >= 0.5
    }

    /// Returns `true` if background music is enabled.
    pub fn is_music_enabled(&self) -> bool {
        self.music_enabled.load(Ordering::Relaxed)
    }

    /// Returns `true` if stems have been preloaded.
    pub fn has_stems(&self) -> bool {
        self.stems.is_some()
    }

    /// Returns `true` if a hardware audio endpoint has not failed to initialize.
    pub fn is_device_available(&self) -> bool {
        #[cfg(feature = "audio")]
        {
            !self.unavailable
        }
        #[cfg(not(feature = "audio"))]
        {
            false
        }
    }

    /// Last audio initialization/playback diagnostic, if any.
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// Lazily open the default hardware audio device; gracefully marks unavailable on headless CI.
    #[cfg(feature = "audio")]
    fn ensure_device(&mut self) -> bool {
        if self.unavailable {
            return false;
        }
        if self.sink.is_some() {
            return true;
        }
        match rodio::DeviceSinkBuilder::open_default_sink() {
            Ok(sink) => {
                self.sink = Some(sink);
                true
            }
            Err(err) => {
                self.unavailable = true;
                self.last_error = Some(format!("AUDIO_UNAVAILABLE: {err}"));
                false
            }
        }
    }

    /// Begin seamless looping playback of the preloaded adaptive stems.
    /// Gracefully returns `Ok(())` as a silent no-op if no hardware device is available.
    pub fn start_music(&mut self) -> Result<()> {
        if self.music_started {
            return Ok(());
        }
        let source = self.create_stem_source()?;
        #[cfg(feature = "audio")]
        {
            if !self.ensure_device() {
                return Ok(());
            }
            if let Some(sink) = &self.sink {
                let player = rodio::Player::connect_new(sink.mixer());
                player.append(source);
                self.music_player = Some(player);
                self.music_started = true;
            }
        }
        #[cfg(not(feature = "audio"))]
        {
            let _ = source;
            self.unavailable = true;
            self.last_error = Some("AUDIO_DISABLED: built without `audio` feature".to_owned());
        }
        Ok(())
    }

    /// Trigger an instant one-shot stereo SFX buffer on a dedicated mixer voice.
    /// Gracefully no-ops on headless CI or builds without `feature = "audio"`.
    pub fn play_sfx(&mut self, pcm: &StereoPcm) -> Result<()> {
        ensure!(
            (8_000..=96_000).contains(&pcm.rate),
            "invalid SFX sample rate {}",
            pcm.rate
        );
        ensure!(
            !pcm.samples.is_empty() && pcm.samples.len().is_multiple_of(2),
            "SFX PCM buffer must contain non-empty stereo pairs"
        );

        #[cfg(feature = "audio")]
        {
            if !self.ensure_device() {
                return Ok(());
            }
            self.sfx_players.retain(|p| !p.empty());
            if self.sfx_players.len() >= MAX_SFX_VOICES {
                // Drop oldest completed/saturated voice cleanly.
                let oldest = self.sfx_players.remove(0);
                oldest.stop();
            }
            if let Some(sink) = &self.sink {
                let player = rodio::Player::connect_new(sink.mixer());
                let buf = rodio::buffer::SamplesBuffer::new(
                    std::num::NonZero::new(2).unwrap(),
                    std::num::NonZero::new(pcm.rate).unwrap(),
                    pcm.to_f32_interleaved(),
                );
                player.append(buf);
                self.sfx_players.push(player);
            }
        }
        #[cfg(not(feature = "audio"))]
        {
            self.unavailable = true;
            self.last_error = Some("AUDIO_DISABLED: built without `audio` feature".to_owned());
        }
        Ok(())
    }

    /// Decode a PCM16 WAV byte slice and play it immediately as a one-shot clip.
    pub fn play_wav_bytes(&mut self, bytes: &[u8]) -> Result<()> {
        let pcm = StereoPcm::decode_wav(bytes)?;
        self.play_sfx(&pcm)
    }

    /// Load and play a PCM16 WAV file from disk (backing `rge_audio_play`).
    ///
    /// Always validates that the file exists and decodes as valid PCM16 WAV before attempting
    /// hardware playback; gracefully silent if no hardware audio device exists.
    pub fn play_wav_file(&mut self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        let bytes =
            std::fs::read(path).with_context(|| format!("read WAV file {}", path.display()))?;
        self.play_wav_bytes(&bytes)
    }

    /// Stop background music and all active SFX voices.
    pub fn stop_all(&mut self) {
        self.music_started = false;
        #[cfg(feature = "audio")]
        {
            if let Some(p) = self.music_player.take() {
                p.stop();
            }
            for p in self.sfx_players.drain(..) {
                p.stop();
            }
        }
    }
}

// ============================================================================
// Unit Tests (100% CPU, zero hardware audio device access)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use agf_assets::synth::{preset_coc_revolver_shot, render_sfx};

    /// Generate a deterministic pure stereo tone stem for analytical crossfade testing.
    fn tone_stem(rate: u32, frames: usize, hz: f32, amp: f32) -> StereoPcm {
        let mut samples = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = ((std::f32::consts::TAU * hz * i as f32 / rate as f32).sin() * amp * 32767.0)
                .round() as i16;
            samples.push(s);
            samples.push(s);
        }
        StereoPcm { rate, samples }
    }

    #[test]
    fn adaptive_stem_source_smoothly_crossfades_and_loops_seamlessly_on_cpu() {
        let rate = 24_000u32;
        let frames = 2_400usize; // 100ms loop
        // Base = constant 0.0, Explore = +0.25 DC, Combat = -0.25 DC -> exact gain verification!
        let base = StereoPcm::silence(rate, frames);
        let explore = StereoPcm {
            rate,
            samples: vec![(0.25 * 32768.0) as i16; frames * 2],
        };
        let combat = StereoPcm {
            rate,
            samples: vec![(-0.25 * 32768.0) as i16; frames * 2],
        };

        let mut engine = AdaptiveAudioEngine::new();
        engine.set_crossfade_secs(0.05); // 50ms crossfade = 1200 frames = 2400 samples
        engine.set_music_volume(1.0);
        engine.load_stems(&base, &explore, &combat).unwrap();

        let mut src = engine.create_stem_source().unwrap();
        // 1. Starts in explore mood -> output is +0.25.
        let explore_samples: Vec<f32> = (&mut src).take(64).collect();
        assert!(
            explore_samples.iter().all(|&s| (s - 0.25).abs() < 1e-3),
            "expected explore stem (+0.25), got {:?}",
            &explore_samples[..8]
        );

        // 2. Flip mood to combat via lock-free atomic (&self!) and verify monotonic smooth ramp.
        engine.set_mood(true);
        assert!(engine.is_combat_mood());
        let ramp_samples: Vec<f32> = (&mut src).take(2600).collect();
        // Check no abrupt step click between adjacent samples during ramp.
        let max_step = ramp_samples
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_step < 0.002,
            "crossfade ramp had abrupt jump: max_step={max_step}"
        );
        // First sample should still be near +0.25; final samples should settle cleanly at -0.25.
        assert!(ramp_samples[0] > 0.24);
        assert!(
            ramp_samples[2500..].iter().all(|&s| (s + 0.25).abs() < 1e-3),
            "expected combat stem (-0.25) after crossfade, got {}",
            ramp_samples[2599]
        );
        assert!((src.current_combat_gain() - 1.0).abs() < 1e-4);

        // 3. Mute music smoothly via set_music_enabled(&self, false) and verify decay to 0.0.
        engine.set_music_enabled(false);
        assert!(!engine.is_music_enabled());
        let mute_samples: Vec<f32> = (&mut src).take(3000).collect();
        let max_mute_step = mute_samples
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max);
        assert!(max_mute_step < 0.002, "mute ramp clicked: {max_mute_step}");
        assert!(
            mute_samples[2800..].iter().all(|&s| s.abs() < 1e-5),
            "expected silence after mute ramp"
        );
    }

    #[test]
    fn adaptive_stem_source_with_baked_dungeon_score_produces_rich_non_silent_audio() {
        let mut engine = AdaptiveAudioEngine::new();
        // Use 16 kHz for fast unit test baking of the full 8-bar sanctuary score.
        let score = render_score(&preset_dungeon_score(), 16_000).expect("render dungeon");
        engine.load_rendered_score(&score).expect("load stems");
        assert!(engine.has_stems());
        engine.set_crossfade_secs(0.1);

        let mut src = engine.create_stem_source().expect("create source");
        // Pull 0.25s in explore mode, flip to combat, pull 0.25s across transition, and wrap loop!
        let mut explore_energy = 0.0f64;
        let mut max_abs = 0.0f32;
        for _ in 0..(16_000 / 4 * 2) {
            let s = src.next().expect("infinite loop");
            explore_energy += f64::from(s) * f64::from(s);
            max_abs = max_abs.max(s.abs());
        }
        assert!(explore_energy > 1.0, "explore stem output was silent");

        engine.set_mood(true);
        let mut combat_energy = 0.0f64;
        for _ in 0..(16_000 / 2 * 2) {
            let s = src.next().expect("infinite loop");
            combat_energy += f64::from(s) * f64::from(s);
            max_abs = max_abs.max(s.abs());
        }
        assert!(combat_energy > 1.0, "combat stem output was silent");
        assert!(
            max_abs <= 1.0,
            "adaptive stem source exceeded [-1, 1]: {max_abs}"
        );
    }

    #[test]
    fn wav_validation_and_tone_wrap_without_hardware_device() {
        let rate = 16_000u32;
        let frames = 1600usize;
        let base = tone_stem(rate, frames, 100.0, 0.2);
        let explore = tone_stem(rate, frames, 200.0, 0.2);
        let combat = tone_stem(rate, frames, 300.0, 0.2);

        let mut engine = AdaptiveAudioEngine::new();
        engine.load_stems(&base, &explore, &combat).unwrap();
        let mut src = engine.create_stem_source().unwrap();
        // Pull > 2.5 full loops to verify wrap-around never ends or panics.
        let total = frames * 2 * 2 + 500;
        let pulled: Vec<f32> = (&mut src).take(total).collect();
        assert_eq!(pulled.len(), total);
        assert!(pulled.iter().all(|s| s.is_finite() && s.abs() <= 1.0));

        // Verify bad WAV files always fail validation deterministically without opening audio device.
        let dir = tempfile::tempdir().unwrap();
        let bad_wav = dir.path().join("corrupt.wav");
        std::fs::write(&bad_wav, b"NOT_A_WAV").unwrap();
        assert!(engine.play_wav_file(&bad_wav).is_err());

        // Verify valid revolver SFX WAV encodes and decodes cleanly.
        let shot = render_sfx(&preset_coc_revolver_shot(7), 24_000).unwrap();
        let wav_path = dir.path().join("revolver.wav");
        shot.write_wav(&wav_path).unwrap();
        let bytes = std::fs::read(&wav_path).unwrap();
        let roundtrip = StereoPcm::decode_wav(&bytes).unwrap();
        assert_eq!(roundtrip.frame_count(), shot.frame_count());
    }
}
