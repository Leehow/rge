//! Where audio plugs into `agf play`. The audio runtime (ticket A-1) owns playback, the
//! private music asset and ducking; the demo only reports what the player asked for. Until A-1
//! lands the hook is silent ([`NoAudio`]); there is deliberately no second audio path here.
pub trait PlayAudio {
    /// Called once when the world is shown (exploration music starts with sound on).
    fn start(&mut self, master_volume: f32);
    fn set_muted(&mut self, muted: bool);
    /// Per-frame cue: world time, dragon routine state (for ducking or stingers), camera mode.
    fn frame(&mut self, _world_t: f32, _dragon_state: Option<&str>, _camera: &str) {}
    /// Motion events since the last frame (P-10 `ActorMotion::events`): footfalls, wingbeats,
    /// take-off, landing, roars, as `(actor id, event)`.
    fn events(&mut self, _events: &[(String, agf_core::actor_motion::MotionEvent)]) {}
}

/// No audio runtime in this build yet.
#[derive(Default)]
pub struct NoAudio {
    pub started: bool,
    pub muted: bool,
    pub volume: f32,
}
impl PlayAudio for NoAudio {
    fn start(&mut self, master_volume: f32) {
        self.started = true;
        self.volume = master_volume;
    }
    fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }
}
