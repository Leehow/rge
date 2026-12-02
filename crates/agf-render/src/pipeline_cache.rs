//! Opt-in Vulkan `wgpu::PipelineCache` persistence with self-validating disk envelopes.
//!
//! Default OFF so existing DX12/Metal/Vulkan default execution paths are untouched unless opted in
//! via `AGF_PIPELINE_CACHE=1` (or `AGF_PIPELINE_CACHE=<dir>`, `AGF_PIPELINE_CACHE_DIR=<dir>`, or
//! `agf --pipeline-cache ...`).
//!
//! Cache entries are keyed by:
//! - backend (`vulkan`)
//! - adapter vendor ID, device ID, and name
//! - driver name and driver version string (`AdapterInfo::driver`, `AdapterInfo::driver_info`)
//! - `GPU_LAYOUT_VERSION`, `stable_foliage` and `wgpu::util::pipeline_cache_key`
//! - SHA-256 hash of every cold-compiled embedded WGSL source in `agf-render`
//!
//! Every cache file wraps wgpu's raw pipeline cache blob in an `AGFPC01\0` envelope storing the
//! 32-byte key hash, 8-byte payload length, and 32-byte payload SHA-256. Any truncation, bitflip,
//! bad magic, payload checksum mismatch, or key mismatch is detected BEFORE calling
//! `unsafe { device.create_pipeline_cache(...) }`; the offending file is discarded and rebuilt.
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};
use wgpu as w;

/// Opt-in environment variable: unset / `0` / `off` / `false` = disabled (default);
/// `1` / `on` / `true` / `auto` = enabled in default cache dir; any other non-empty string = enabled
/// using that value as the cache directory path.
pub const ENV_ENABLE: &str = "AGF_PIPELINE_CACHE";
/// Optional explicit directory override when `AGF_PIPELINE_CACHE` is set to a boolean truthy value.
pub const ENV_DIR: &str = "AGF_PIPELINE_CACHE_DIR";

const ENVELOPE_MAGIC: [u8; 8] = *b"AGFPC01\0";
const ENVELOPE_HEADER_LEN: usize = 8 + 32 + 8 + 32;

/// Status snapshot of the Vulkan pipeline cache for diagnostics and startup reports.
#[derive(Clone, Debug, PartialEq)]
pub struct PipelineCacheStatus {
    pub enabled: bool,
    /// One of: `disabled`, `unsupported_backend`, `unsupported_feature`, `cold_miss`, `warm_hit`,
    /// `corrupt_discarded`, `mismatch_discarded`.
    pub state: &'static str,
    pub backend: String,
    pub key: Option<String>,
    pub filename: Option<String>,
    pub cold_source_hash: String,
    pub loaded_bytes: usize,
    pub saved_bytes: usize,
    pub load_ms: f64,
    pub save_ms: f64,
    pub saves: u64,
}

impl PipelineCacheStatus {
    pub fn disabled(backend: &str) -> Self {
        Self {
            enabled: false,
            state: "disabled",
            backend: backend.to_owned(),
            key: None,
            filename: None,
            cold_source_hash: cold_source_hash().to_owned(),
            loaded_bytes: 0,
            saved_bytes: 0,
            load_ms: 0.0,
            save_ms: 0.0,
            saves: 0,
        }
    }
}

static LAST_STATUS: Mutex<Option<PipelineCacheStatus>> = Mutex::new(None);
static COLD_HASH: OnceLock<String> = OnceLock::new();
static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn record_status(status: &PipelineCacheStatus) {
    if let Ok(mut guard) = LAST_STATUS.lock() {
        *guard = Some(status.clone());
    }
}

/// Most recent pipeline cache status recorded by [`Graphics`](crate::Graphics) in this process.
pub fn last_status() -> Option<PipelineCacheStatus> {
    LAST_STATUS.lock().ok().and_then(|g| g.clone())
}

/// Resolve the configured pipeline cache directory, or `None` when disabled (the default).
pub fn configured_dir() -> Option<PathBuf> {
    let raw = std::env::var(ENV_ENABLE).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(lower.as_str(), "0" | "false" | "off" | "no") {
        return None;
    }
    if matches!(lower.as_str(), "1" | "true" | "on" | "yes" | "auto") {
        if let Some(dir) = std::env::var_os(ENV_DIR).filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(dir));
        }
        if let Some(asset_cache) = std::env::var_os("AGF_ASSET_CACHE").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(asset_cache).join("pipeline-cache"));
        }
        return Some(std::env::temp_dir().join("agf-pipeline-cache"));
    }
    Some(PathBuf::from(trimmed))
}

/// Whether Vulkan pipeline caching is opted in for this process.
pub fn is_enabled() -> bool {
    configured_dir().is_some()
}

/// Non-`shader_hot` WGSL files compiled into `agf-render` that also contribute to cold pipelines.
const EXTRA_COLD_WGSL: &[(&str, &str)] = &[
    ("abi_probe.wgsl", include_str!("abi_probe.wgsl")),
    ("tactical.wgsl", include_str!("tactical.wgsl")),
    ("ui/blur.wgsl", include_str!("ui/blur.wgsl")),
    ("ui/custom_header.wgsl", include_str!("ui/custom_header.wgsl")),
    ("ui/glyph.wgsl", include_str!("ui/glyph.wgsl")),
    ("ui/image.wgsl", include_str!("ui/image.wgsl")),
    ("ui/quad.wgsl", include_str!("ui/quad.wgsl")),
    ("ui/shadow.wgsl", include_str!("ui/shadow.wgsl")),
    ("ui/vector.wgsl", include_str!("ui/vector.wgsl")),
];

/// Deterministic SHA-256 hex digest over every cold-compiled WGSL file embedded in `agf-render`.
pub fn cold_source_hash() -> &'static str {
    COLD_HASH.get_or_init(|| {
        let mut entries: Vec<(&str, &str)> = Vec::new();
        for &file in crate::shader_hot::ALL_SHADER_FILES {
            if let Some(src) = crate::shader_hot::embedded_source(file) {
                entries.push((file, src));
            }
        }
        entries.extend_from_slice(EXTRA_COLD_WGSL);
        entries.sort_unstable_by_key(|(name, _)| *name);
        let mut hasher = Sha256::new();
        for (name, src) in entries {
            hasher.update(name.as_bytes());
            hasher.update(b"\0");
            hasher.update(&(src.len() as u64).to_le_bytes());
            hasher.update(src.as_bytes());
            hasher.update(b"\0");
        }
        hex_lower(&hasher.finalize())
    })
}

/// Key identifying a compatible Vulkan pipeline cache entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheKey {
    pub vendor: u32,
    pub device: u32,
    pub key_hash: [u8; 32],
    pub key_hex: String,
    pub filename: String,
}

impl CacheKey {
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        backend: &str,
        vendor: u32,
        device: u32,
        adapter_name: &str,
        driver: &str,
        driver_info: &str,
        wgpu_key: Option<&str>,
        cold_hash: &str,
        layout_version: u32,
        stable_foliage: bool,
    ) -> Self {
        let mut hasher = Sha256::new();
        for (k, v) in [
            ("backend", backend),
            ("vendor", &format!("{vendor:08x}")),
            ("device", &format!("{device:08x}")),
            ("adapter", adapter_name),
            ("driver", driver),
            ("driver_info", driver_info),
            ("wgpu_key", wgpu_key.unwrap_or("")),
            ("cold_source_hash", cold_hash),
            ("gpu_layout_version", &layout_version.to_string()),
            ("stable_foliage", if stable_foliage { "1" } else { "0" }),
        ] {
            hasher.update(k.as_bytes());
            hasher.update(b"=");
            hasher.update(&(v.len() as u64).to_le_bytes());
            hasher.update(v.as_bytes());
            hasher.update(b"\n");
        }
        let key_hash = hasher.finalize();
        let key_hex = hex_lower(&key_hash);
        let filename = format!("{backend}-{vendor:04x}-{device:04x}-{}.agfpc", &key_hex[..16]);
        Self {
            vendor,
            device,
            key_hash,
            key_hex,
            filename,
        }
    }

    pub fn for_adapter(info: &w::AdapterInfo, stable_foliage: bool) -> Self {
        let wgpu_key = w::util::pipeline_cache_key(info);
        Self::build(
            crate::backend_tag(info.backend),
            info.vendor,
            info.device,
            &info.name,
            &info.driver,
            &info.driver_info,
            wgpu_key.as_deref(),
            cold_source_hash(),
            crate::GPU_LAYOUT_VERSION,
            stable_foliage,
        )
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DecodeResult<'a> {
    Ok(&'a [u8]),
    Mismatch,
    Corrupt(&'static str),
}

pub(crate) fn encode_envelope(key_hash: &[u8; 32], payload: &[u8]) -> Vec<u8> {
    let payload_sha = sha256_bytes(payload);
    let mut out = Vec::with_capacity(ENVELOPE_HEADER_LEN + payload.len());
    out.extend_from_slice(&ENVELOPE_MAGIC);
    out.extend_from_slice(key_hash);
    out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    out.extend_from_slice(&payload_sha);
    out.extend_from_slice(payload);
    out
}

pub(crate) fn decode_and_verify<'a>(
    bytes: &'a [u8],
    expected_key_hash: &[u8; 32],
) -> DecodeResult<'a> {
    if bytes.len() < ENVELOPE_HEADER_LEN {
        return DecodeResult::Corrupt("truncated header");
    }
    if bytes[..8] != ENVELOPE_MAGIC {
        return DecodeResult::Corrupt("invalid magic");
    }
    let stored_key = &bytes[8..40];
    let payload_len = u64::from_le_bytes(bytes[40..48].try_into().unwrap()) as usize;
    if payload_len == 0 {
        return DecodeResult::Corrupt("empty payload");
    }
    let Some(total_len) = ENVELOPE_HEADER_LEN.checked_add(payload_len) else {
        return DecodeResult::Corrupt("payload length overflow");
    };
    if bytes.len() != total_len {
        return DecodeResult::Corrupt("payload length mismatch");
    }
    let stored_sha = &bytes[48..80];
    let payload = &bytes[ENVELOPE_HEADER_LEN..];
    if sha256_bytes(payload).as_slice() != stored_sha {
        return DecodeResult::Corrupt("payload checksum mismatch");
    }
    if stored_key != expected_key_hash {
        return DecodeResult::Mismatch;
    }
    DecodeResult::Ok(payload)
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DiskLoadOutcome {
    ColdMiss,
    WarmHit(Vec<u8>),
    MismatchDiscarded,
    CorruptDiscarded(&'static str),
}

pub(crate) fn load_or_discard_file(path: &Path, expected_key_hash: &[u8; 32]) -> DiskLoadOutcome {
    let raw = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return DiskLoadOutcome::ColdMiss,
        Err(_) => {
            let _ = fs::remove_file(path);
            return DiskLoadOutcome::CorruptDiscarded("unreadable file");
        }
    };
    match decode_and_verify(&raw, expected_key_hash) {
        DecodeResult::Ok(payload) => DiskLoadOutcome::WarmHit(payload.to_vec()),
        DecodeResult::Mismatch => {
            let _ = fs::remove_file(path);
            DiskLoadOutcome::MismatchDiscarded
        }
        DecodeResult::Corrupt(reason) => {
            let _ = fs::remove_file(path);
            DiskLoadOutcome::CorruptDiscarded(reason)
        }
    }
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp.{}.{seq}", std::process::id()));
    fs::write(&tmp, bytes)?;
    match fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(first_err) => {
            // Windows `fs::rename` does not overwrite an existing target path.
            if path.exists() {
                let _ = fs::remove_file(path);
                if fs::rename(&tmp, path).is_ok() {
                    return Ok(());
                }
            }
            let _ = fs::remove_file(&tmp);
            Err(first_err)
        }
    }
}

/// Active Vulkan pipeline cache handle plus disk persistence metadata.
pub struct VulkanPipelineCache {
    handle: w::PipelineCache,
    key: CacheKey,
    path: PathBuf,
    state: Mutex<SaveState>,
}

struct SaveState {
    last_saved_sha: Option<[u8; 32]>,
    status: PipelineCacheStatus,
}

impl VulkanPipelineCache {
    /// Open or create a Vulkan `wgpu::PipelineCache` for `device` when opted in.
    /// Returns `None` (and records status) when disabled, on non-Vulkan backends, or when the
    /// adapter/device lacks `Features::PIPELINE_CACHE`.
    pub(crate) fn open_for_device(
        adapter_info: &w::AdapterInfo,
        device: &w::Device,
        stable_foliage: bool,
    ) -> Option<Self> {
        let backend_name = crate::backend_tag(adapter_info.backend);
        let Some(dir) = configured_dir() else {
            record_status(&PipelineCacheStatus::disabled(backend_name));
            return None;
        };
        if adapter_info.backend != w::Backend::Vulkan {
            let mut st = PipelineCacheStatus::disabled(backend_name);
            st.enabled = true;
            st.state = "unsupported_backend";
            record_status(&st);
            return None;
        }
        if !device.features().contains(w::Features::PIPELINE_CACHE) {
            let mut st = PipelineCacheStatus::disabled(backend_name);
            st.enabled = true;
            st.state = "unsupported_feature";
            record_status(&st);
            return None;
        }

        let t0 = Instant::now();
        let key = CacheKey::for_adapter(adapter_info, stable_foliage);
        let path = dir.join(&key.filename);
        let outcome = load_or_discard_file(&path, &key.key_hash);

        let (initial_data, mut state_label, mut loaded_bytes) = match outcome {
            DiskLoadOutcome::WarmHit(bytes) => {
                let len = bytes.len();
                (Some(bytes), "warm_hit", len)
            }
            DiskLoadOutcome::ColdMiss => (None, "cold_miss", 0),
            DiskLoadOutcome::MismatchDiscarded => {
                eprintln!(
                    "agf: vulkan pipeline cache mismatch discarded and rebuilding ({})",
                    key.filename
                );
                (None, "mismatch_discarded", 0)
            }
            DiskLoadOutcome::CorruptDiscarded(reason) => {
                eprintln!(
                    "agf: vulkan pipeline cache corrupt ({reason}), discarded and rebuilding ({})",
                    key.filename
                );
                (None, "corrupt_discarded", 0)
            }
        };

        let val_scope = device.push_error_scope(w::ErrorFilter::Validation);
        let int_scope = device.push_error_scope(w::ErrorFilter::Internal);
        // SAFETY: `initial_data`, when `Some`, was produced by a prior `PipelineCache::get_data()`
        // call and verified by our `AGFPC01` magic, exact adapter+driver+cold-source `key_hash`,
        // exact payload length, and SHA-256 payload digest. `fallback: true` also lets wgpu/Vulkan
        // ignore stale driver-internal data safely.
        let mut handle = unsafe {
            device.create_pipeline_cache(&w::PipelineCacheDescriptor {
                label: Some("agf vulkan pipeline cache"),
                data: initial_data.as_deref(),
                fallback: true,
            })
        };
        let int_err = pollster::block_on(int_scope.pop());
        let val_err = pollster::block_on(val_scope.pop());
        if (val_err.is_some() || int_err.is_some()) && initial_data.is_some() {
            eprintln!(
                "agf: vulkan pipeline cache rejected by driver ({:?} / {:?}); discarding and rebuilding ({})",
                val_err, int_err, key.filename
            );
            let _ = fs::remove_file(&path);
            state_label = "corrupt_discarded";
            loaded_bytes = 0;
            // SAFETY: `data: None` creates an empty pipeline cache.
            handle = unsafe {
                device.create_pipeline_cache(&w::PipelineCacheDescriptor {
                    label: Some("agf vulkan pipeline cache"),
                    data: None,
                    fallback: true,
                })
            };
        }

        let load_ms = (t0.elapsed().as_secs_f64() * 10000.0).round() / 10.0;
        let last_saved_sha = initial_data.as_deref().map(sha256_bytes);
        let status = PipelineCacheStatus {
            enabled: true,
            state: state_label,
            backend: backend_name.to_owned(),
            key: Some(key.key_hex.clone()),
            filename: Some(key.filename.clone()),
            cold_source_hash: cold_source_hash().to_owned(),
            loaded_bytes,
            saved_bytes: 0,
            load_ms,
            save_ms: 0.0,
            saves: 0,
        };
        record_status(&status);

        Some(Self {
            handle,
            key,
            path,
            state: Mutex::new(SaveState {
                last_saved_sha,
                status,
            }),
        })
    }

    /// Underlying `wgpu::PipelineCache` handle for pipeline descriptors.
    pub fn handle(&self) -> &w::PipelineCache {
        &self.handle
    }

    /// Current status snapshot.
    pub fn status(&self) -> PipelineCacheStatus {
        self.state.lock().unwrap().status.clone()
    }

    /// Persist the current pipeline cache blob atomically to disk when new data is available.
    pub fn save(&self) -> std::io::Result<usize> {
        let t0 = Instant::now();
        let Some(raw) = self.handle.get_data() else {
            return Ok(0);
        };
        if raw.is_empty() {
            return Ok(0);
        }
        let payload_sha = sha256_bytes(&raw);
        let mut st = self.state.lock().unwrap();
        if st.last_saved_sha == Some(payload_sha) && self.path.is_file() {
            return Ok(0);
        }
        let envelope = encode_envelope(&self.key.key_hash, &raw);
        write_atomic(&self.path, &envelope)?;
        let save_ms = (t0.elapsed().as_secs_f64() * 10000.0).round() / 10.0;
        st.last_saved_sha = Some(payload_sha);
        st.status.saved_bytes = raw.len();
        st.status.save_ms = save_ms;
        st.status.saves = st.status.saves.saturating_add(1);
        record_status(&st.status);
        Ok(raw.len())
    }
}

// --- Self-contained FIPS 180-4 SHA-256 (zero external crate dependencies) ---

struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_bits: u64,
}

impl Sha256 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c,
                0x1f83d9ab, 0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_bits: 0,
        }
    }

    fn compress(state: &mut [u32; 8], block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[4 * i],
                block[4 * i + 1],
                block[4 * i + 2],
                block[4 * i + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(Self::K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_bits = self.total_bits.wrapping_add((data.len() as u64) * 8);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                Self::compress(&mut self.state, &block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let block: &[u8; 64] = data[..64].try_into().unwrap();
            Self::compress(&mut self.state, block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finalize(mut self) -> [u8; 32] {
        let total_bits = self.total_bits;
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            for b in &mut self.buf[self.buf_len..64] {
                *b = 0;
            }
            let block = self.buf;
            Self::compress(&mut self.state, &block);
            self.buf_len = 0;
        }
        for b in &mut self.buf[self.buf_len..56] {
            *b = 0;
        }
        self.buf[56..64].copy_from_slice(&total_bits.to_be_bytes());
        let block = self.buf;
        Self::compress(&mut self.state, &block);
        let mut out = [0u8; 32];
        for (i, word) in self.state.iter().enumerate() {
            out[4 * i..4 * i + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize()
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            hex_lower(&sha256_bytes(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex_lower(&sha256_bytes(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex_lower(&sha256_bytes(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn cold_source_hash_covers_every_wgsl_file_in_crate() {
        let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut on_disk = BTreeSet::new();
        fn walk(root: &Path, dir: &Path, out: &mut BTreeSet<String>) {
            for entry in fs::read_dir(dir).unwrap() {
                let p = entry.unwrap().path();
                if p.is_dir() {
                    walk(root, &p, out);
                } else if p.extension().and_then(|e| e.to_str()) == Some("wgsl") {
                    let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                    out.insert(rel);
                }
            }
        }
        walk(&src_dir, &src_dir, &mut on_disk);

        let mut covered = BTreeSet::new();
        for &f in crate::shader_hot::ALL_SHADER_FILES {
            covered.insert(f.to_owned());
        }
        for &(f, _) in EXTRA_COLD_WGSL {
            covered.insert(f.to_owned());
        }
        assert_eq!(
            on_disk, covered,
            "every WGSL file in crates/agf-render/src must be included in the pipeline cache cold-source hash"
        );
        assert_eq!(cold_source_hash().len(), 64);
    }

    #[test]
    fn cache_key_changes_with_adapter_driver_and_cold_source_hash() {
        let base = CacheKey::build(
            "vulkan",
            0x10de,
            0x2c02,
            "NVIDIA GeForce RTX 5080",
            "NVIDIA",
            "621.40",
            Some("wgpu_pipeline_cache_vulkan_4318_11266"),
            "aaaa",
            1,
            false,
        );
        let diff_driver = CacheKey::build(
            "vulkan",
            0x10de,
            0x2c02,
            "NVIDIA GeForce RTX 5080",
            "NVIDIA",
            "621.99",
            Some("wgpu_pipeline_cache_vulkan_4318_11266"),
            "aaaa",
            1,
            false,
        );
        let diff_adapter = CacheKey::build(
            "vulkan",
            0x10de,
            0x2c05,
            "NVIDIA GeForce RTX 5090",
            "NVIDIA",
            "621.40",
            Some("wgpu_pipeline_cache_vulkan_4318_11269"),
            "aaaa",
            1,
            false,
        );
        let diff_source = CacheKey::build(
            "vulkan",
            0x10de,
            0x2c02,
            "NVIDIA GeForce RTX 5080",
            "NVIDIA",
            "621.40",
            Some("wgpu_pipeline_cache_vulkan_4318_11266"),
            "bbbb",
            1,
            false,
        );
        assert_ne!(base.key_hash, diff_driver.key_hash);
        assert_ne!(base.key_hash, diff_adapter.key_hash);
        assert_ne!(base.key_hash, diff_source.key_hash);
        assert!(base.filename.starts_with("vulkan-10de-2c02-"));
    }

    #[test]
    fn foliage_coverage_pipeline_cache_key_roundtrip() {
        let key = |enabled| {
            CacheKey::build("vulkan", 1, 2, "adapter", "driver", "info", None, "source", 1, enabled)
        };
        let a = key(false);
        let b = key(true);
        assert_ne!(a.filename, b.filename);
        assert_eq!(a, key(false));
        let envelope = encode_envelope(&a.key_hash, b"off");
        assert_eq!(decode_and_verify(&envelope, &b.key_hash), DecodeResult::Mismatch);
    }

    #[test]
    fn envelope_roundtrip_and_corruption_or_mismatch_discard_and_rebuild() {
        let key = CacheKey::build(
            "vulkan",
            0x10de,
            0x2c02,
            "NVIDIA GeForce RTX 5080",
            "NVIDIA",
            "621.40",
            None,
            "hash-v1",
            1,
            false,
        );
        let other_key = CacheKey::build(
            "vulkan",
            0x10de,
            0x2c02,
            "NVIDIA GeForce RTX 5080",
            "NVIDIA",
            "621.99",
            None,
            "hash-v1",
            1,
            false,
        );
        let payload = b"synthetic-vk-pipeline-cache-bytes-0123456789";
        let encoded = encode_envelope(&key.key_hash, payload);
        assert_eq!(decode_and_verify(&encoded, &key.key_hash), DecodeResult::Ok(payload));
        assert_eq!(decode_and_verify(&encoded, &other_key.key_hash), DecodeResult::Mismatch);

        // Bitflip in payload is caught as Corrupt.
        let mut flipped = encoded.clone();
        *flipped.last_mut().unwrap() ^= 0x01;
        assert!(matches!(
            decode_and_verify(&flipped, &key.key_hash),
            DecodeResult::Corrupt("payload checksum mismatch")
        ));

        // Truncation is caught as Corrupt.
        assert!(matches!(
            decode_and_verify(&encoded[..12], &key.key_hash),
            DecodeResult::Corrupt("truncated header")
        ));

        // Disk lifecycle: miss -> write -> warm hit -> corrupt discarded -> mismatch discarded -> rebuild.
        let dir = std::env::temp_dir().join(format!(
            "agf-vk-pcache-test-{}-{}",
            std::process::id(),
            TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let path = dir.join(&key.filename);
        assert_eq!(load_or_discard_file(&path, &key.key_hash), DiskLoadOutcome::ColdMiss);

        write_atomic(&path, &encoded).unwrap();
        assert_eq!(
            load_or_discard_file(&path, &key.key_hash),
            DiskLoadOutcome::WarmHit(payload.to_vec())
        );

        // Corrupt bytes on disk -> discarded (deleted).
        write_atomic(&path, &flipped).unwrap();
        assert!(matches!(
            load_or_discard_file(&path, &key.key_hash),
            DiskLoadOutcome::CorruptDiscarded(_)
        ));
        assert!(!path.exists(), "corrupt cache file must be discarded");

        // Mismatched key on disk -> discarded (deleted).
        write_atomic(&path, &encoded).unwrap();
        assert_eq!(
            load_or_discard_file(&path, &other_key.key_hash),
            DiskLoadOutcome::MismatchDiscarded
        );
        assert!(!path.exists(), "mismatched cache file must be discarded");

        // Rebuild writes fresh valid cache cleanly.
        let rebuilt = encode_envelope(&other_key.key_hash, b"rebuilt-cache-bytes");
        write_atomic(&path, &rebuilt).unwrap();
        assert_eq!(
            load_or_discard_file(&path, &other_key.key_hash),
            DiskLoadOutcome::WarmHit(b"rebuilt-cache-bytes".to_vec())
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
