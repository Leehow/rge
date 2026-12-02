//! The portable audio import contract is little-endian PCM16 WAV.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
#[derive(Serialize, Deserialize)]
pub struct Clip {
    pub channels: u16,
    pub rate: u32,
    pub samples: Vec<i16>,
}
impl Clip {
    pub fn duration_ms(&self) -> u64 {
        (self.samples.len() as u64 * 1000) / (u64::from(self.channels) * u64::from(self.rate))
    }
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        ensure!(
            bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE",
            "unsupported WAV container"
        );
        let size = u32::from_le_bytes(bytes[4..8].try_into()?) as usize;
        ensure!(
            size.checked_add(8) == Some(bytes.len()),
            "invalid RIFF size"
        );
        let mut fmt = None;
        let mut data = None;
        let mut pos = 12usize;
        while pos < bytes.len() {
            let header = bytes
                .get(pos..pos + 8)
                .context("truncated WAV chunk header")?;
            let n = u32::from_le_bytes(header[4..].try_into()?) as usize;
            pos += 8;
            let chunk = bytes
                .get(pos..pos.checked_add(n).context("WAV size overflow")?)
                .context("truncated WAV chunk")?;
            match &header[..4] {
                b"fmt " => {
                    ensure!(fmt.is_none() && n >= 16, "invalid WAV format chunk");
                    let channels = u16::from_le_bytes(chunk[2..4].try_into()?);
                    let rate = u32::from_le_bytes(chunk[4..8].try_into()?);
                    ensure!(
                        chunk[..2] == [1, 0]
                            && chunk[14..16] == [16, 0]
                            && matches!(channels, 1 | 2)
                            && (8000..=48000).contains(&rate),
                        "unsupported WAV encoding, channel count or rate"
                    );
                    ensure!(
                        u16::from_le_bytes(chunk[12..14].try_into()?) == channels * 2
                            && u32::from_le_bytes(chunk[8..12].try_into()?)
                                == rate * u32::from(channels) * 2,
                        "invalid WAV block alignment"
                    );
                    fmt = Some((channels, rate));
                }
                b"data" => {
                    ensure!(data.replace(chunk).is_none(), "duplicate WAV data");
                }
                _ => {}
            }
            pos += n + n % 2;
            ensure!(pos <= bytes.len(), "missing WAV chunk padding");
        }
        let (channels, rate) = fmt.context("missing WAV format")?;
        let data = data.context("missing WAV data")?;
        ensure!(
            !data.is_empty()
                && data.len().is_multiple_of(usize::from(channels) * 2)
                && data.len() <= rate as usize * usize::from(channels) * 2 * 30,
            "invalid PCM frame count or duration"
        );
        Ok(Self {
            channels,
            rate,
            samples: data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|n| i16::from_le_bytes(*n))
                .collect(),
        })
    }
    pub fn limit(&self, ms: Option<u64>) -> &[i16] {
        let n = ms.map_or(self.samples.len(), |v| {
            ((v.min(30000) * u64::from(self.rate) / 1000) as usize * usize::from(self.channels))
                .min(self.samples.len())
        });
        &self.samples[..n]
    }
}
