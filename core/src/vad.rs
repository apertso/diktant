//! WebRTC VAD, mode 1 at 16 kHz, matching the desktop and Android apps.
use webrtc_vad::{SampleRate, VadMode};

pub struct Vad(webrtc_vad::Vad);

// The C state is owned by one session and never shared between threads at once.
unsafe impl Send for Vad {}

impl Vad {
    pub fn new() -> Self { Vad(webrtc_vad::Vad::new_with_rate_and_mode(SampleRate::Rate16kHz, VadMode::LowBitrate)) }

    pub fn voiced(&mut self, frame: &[i16]) -> bool { self.0.is_voice_segment(frame).unwrap_or(false) }
}

impl Default for Vad {
    fn default() -> Self { Self::new() }
}
