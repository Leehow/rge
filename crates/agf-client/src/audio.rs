//! A device is opened lazily, only for the first audible event.
use agf_assets::audio::Clip;
use agf_core::transient::Cue;
use std::collections::{BTreeMap, BTreeSet};

trait Output {
    fn active(&mut self) -> usize;
    fn play(&mut self, clip: &Clip, samples: &[i16]) -> Result<(), String>;
    fn silence(&mut self);
}
#[derive(Default)]
struct Device {
    #[cfg(feature = "audio")]
    handle: Option<rodio::MixerDeviceSink>,
    #[cfg(feature = "audio")]
    players: Vec<rodio::Player>,
}
impl Output for Device {
    fn active(&mut self) -> usize {
        #[cfg(feature = "audio")]
        {
            self.players.retain(|p| !p.empty());
            self.players.len()
        }
        #[cfg(not(feature = "audio"))]
        {
            0
        }
    }
    fn play(&mut self, clip: &Clip, samples: &[i16]) -> Result<(), String> {
        #[cfg(feature = "audio")]
        {
            if self.handle.is_none() {
                self.handle =
                    Some(rodio::DeviceSinkBuilder::open_default_sink().map_err(|e| e.to_string())?);
            }
            let player = rodio::Player::connect_new(self.handle.as_ref().unwrap().mixer());
            let data: Vec<_> = samples.iter().map(|n| f32::from(*n) / 32768.).collect();
            player.append(rodio::buffer::SamplesBuffer::new(
                clip.channels.try_into().unwrap(),
                clip.rate.try_into().unwrap(),
                data,
            ));
            self.players.push(player);
            Ok(())
        }
        #[cfg(not(feature = "audio"))]
        {
            let _ = (clip, samples);
            Err("此构建未启用音频".into())
        }
    }
    fn silence(&mut self) {
        #[cfg(feature = "audio")]
        for p in self.players.drain(..) {
            p.stop()
        }
    }
}
#[derive(Default)]
struct Mixer<S> {
    output: S,
    heard: BTreeSet<String>,
    muted: bool,
    unavailable: bool,
    note: Option<String>,
}
impl<S: Output> Mixer<S> {
    fn update<'a>(
        &mut self,
        cues: impl Iterator<Item = &'a Cue> + Clone,
        sounds: &BTreeMap<String, Clip>,
        now: u64,
    ) {
        self.heard
            .retain(|id| cues.clone().any(|c| c.payload["event_id"] == *id));
        for cue in cues {
            if cue.payload["kind"] != "sound" {
                continue;
            }
            let id = cue.payload["event_id"].as_str().unwrap();
            if !self.heard.insert(id.into())
                || self.muted
                || self.unavailable
                || cue.deadline_ms <= now
                || cue.until_ms <= now
            {
                continue;
            }
            let name = cue.payload["asset_id"].as_str().unwrap();
            let Some(clip) = sounds.get(name) else {
                self.note = Some(format!("ASSET_NOT_FOUND · {name}"));
                continue;
            };
            let samples = clip.limit(cue.payload["duration_ms"].as_u64());
            if samples.is_empty() {
                continue;
            }
            if self.output.active() >= 16 {
                self.note = Some("AUDIO_VOICE_LIMIT · 已达到 16 个同时播放的音效".into());
                continue;
            }
            if let Err(e) = self.output.play(clip, samples) {
                self.unavailable = true;
                self.note = Some(format!("AUDIO_UNAVAILABLE · {e}"));
            }
        }
    }
}
#[derive(Default)]
pub struct Audio {
    mixer: Mixer<Device>,
}
impl Audio {
    pub fn update<'a>(
        &mut self,
        cues: impl Iterator<Item = &'a Cue> + Clone,
        sounds: &BTreeMap<String, Clip>,
        now: u64,
    ) {
        self.mixer.update(cues, sounds, now)
    }
    pub fn panel(&mut self, ui: &mut crate::egui::Ui) {
        if ui.checkbox(&mut self.mixer.muted, "静音").changed() && self.mixer.muted {
            self.mixer.output.silence()
        }
        if let Some(note) = &self.mixer.note {
            ui.label(note);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[derive(Default)]
    struct Memory(Vec<usize>);
    impl Output for Memory {
        fn active(&mut self) -> usize {
            self.0.len()
        }
        fn play(&mut self, _: &Clip, samples: &[i16]) -> Result<(), String> {
            self.0.push(samples.len());
            Ok(())
        }
        fn silence(&mut self) {
            self.0.clear()
        }
    }
    #[cfg(feature = "audio")]
    #[test]
    #[ignore = "opens the real default audio endpoint for a short quiet test tone"]
    fn default_output_consumes_one_public_sound_cue() {
        let rate = 24_000;
        let length = rate as usize / 6;
        let samples = (0..length)
            .map(|i| {
                let phase = std::f32::consts::TAU * 440. * i as f32 / rate as f32;
                let envelope = (i.min(length - 1 - i) as f32 / 150.).min(1.);
                (phase.sin() * envelope * 480.) as i16
            })
            .collect();
        let sounds = BTreeMap::from([(
            "bell".to_owned(),
            Clip {
                channels: 1,
                rate,
                samples,
            },
        )]);
        let sound = Cue {
            started_ms: 0,
            deadline_ms: 1000,
            until_ms: 1000,
            payload: json!({"kind":"sound","event_id":"output-test","asset_id":"bell"}),
        };
        let mut mixer = Mixer::<Device>::default();
        mixer.update(std::iter::once(&sound), &sounds, 0);
        assert!(mixer.output.handle.is_some(), "{:?}", mixer.note);
        assert_eq!(mixer.output.active(), 1);
        mixer.update(std::iter::once(&sound), &sounds, 1);
        assert_eq!(mixer.output.active(), 1);
        let started = std::time::Instant::now();
        while mixer.output.active() > 0 {
            assert!(
                started.elapsed() < std::time::Duration::from_secs(3),
                "system output failed to consume the clip"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        eprintln!(
            "Default output consumed one {length}-sample PCM clip in {:?}; acoustic listening was not measured.",
            started.elapsed()
        );
    }
    #[test]
    fn sound_dedup_natural_length_mute_and_voice_limit() {
        let sounds = BTreeMap::from([(
            "bell".into(),
            Clip {
                channels: 2,
                rate: 8000,
                samples: vec![0; 16000],
            },
        )]);
        let mut mixer = Mixer::<Memory>::default();
        let cues: Vec<_> = (0..21)
            .map(|i| {
                let mut payload =
                    json!({"kind":"sound","event_id":i.to_string(),"asset_id":"bell"});
                if i == 1 {
                    payload["duration_ms"] = json!(100)
                }
                if i == 2 {
                    payload["duration_ms"] = json!(0)
                }
                Cue {
                    payload,
                    started_ms: 0,
                    until_ms: 1000,
                    deadline_ms: 10,
                }
            })
            .collect();
        mixer.muted = true;
        mixer.update(cues[..1].iter(), &sounds, 1);
        mixer.muted = false;
        mixer.update(cues.iter(), &sounds, 1);
        mixer.update(cues.iter(), &sounds, 2);
        assert_eq!(mixer.output.0.len(), 16);
        assert_eq!(mixer.output.0[0], 1600);
        assert_eq!(mixer.output.0[1], 16000);
        assert!(mixer.note.unwrap().contains("AUDIO_VOICE_LIMIT"));
    }
}
