//! Dictation sounds and detection of a start sound picked up by the microphone.
use crate::{asr::RATE, session};

#[derive(Clone, Copy, PartialEq, Debug, uniffi::Enum)]
pub enum Cue { Start, Stop, Problem }

impl Cue {
    /// Notes as frequency in Hz, start and length in milliseconds.
    fn notes(self) -> [(f32, usize, usize); 2] {
        match self {
            Cue::Start => [(700.0, 0, 45), (1050.0, 35, 55)],
            Cue::Stop => [(1050.0, 0, 45), (700.0, 35, 55)],
            Cue::Problem => [(392.0, 0, 110), (294.0, 120, 170)],
        }
    }

    fn pcm(self) -> Vec<i16> { render(&self.notes()) }
}

/// The same 16 kHz WAV on every platform.
#[uniffi::export]
pub fn cue_wav(cue: Cue) -> Vec<u8> {
    let mut wav = Vec::new();
    session::append_wav(&mut wav, &cue.pcm());
    wav
}

/// Whether a take holds nothing but a start cue the microphone picked up. Otherwise a take with
/// nothing said could be transcribed as a stray word.
pub fn only_cue(pcm: &[i16]) -> bool {
    use crate::session::{FRAME, FRAMES_PER_SECOND};
    if !pcm.chunks_exact(FRAME).take(FRAMES_PER_SECOND).any(mostly_cue) { return false; }
    let levels: Vec<f32> = pcm.chunks_exact(FRAME).map(|f| (f.iter().map(|&s| (s as f32).powi(2)).sum::<f32>() / FRAME as f32).sqrt()).collect();
    let mut sorted = levels.clone();
    sorted.sort_by(f32::total_cmp);
    let loud = (2.0 * sorted[sorted.len() / 5]).max(30.0);
    // The edges of the cue can spill into a few frames of their own.
    pcm.chunks_exact(FRAME).zip(levels).filter(|(f, level)| *level > loud && !mostly_cue(f)).take(5).count() < 5
}

/// Whether the start cue's two notes hold most of a 20 ms frame's energy. Speech spreads wider.
fn mostly_cue(frame: &[i16]) -> bool {
    use std::f32::consts::TAU;
    let n = frame.len() as f32;
    let mean = frame.iter().map(|&s| s as f32).sum::<f32>() / n;
    let x: Vec<f32> = frame.iter().enumerate().map(|(i, &s)| (s as f32 - mean) * (0.5 - 0.5 * (TAU * i as f32 / n).cos())).collect();
    let total: f32 = x.iter().map(|v| v * v).sum::<f32>() * n / 2.0;
    let notes: f32 = Cue::Start.notes().iter().flat_map(|note| [note.0 - 50.0, note.0, note.0 + 50.0]).map(|hz| {
        let step = TAU * hz / RATE as f32;
        let (re, im) = x.iter().enumerate().fold((0f32, 0f32), |(re, im), (i, v)| (re + v * (step * i as f32).cos(), im + v * (step * i as f32).sin()));
        re * re + im * im
    }).sum();
    notes > CUE_SHARE * total
}
const CUE_SHARE: f32 = 0.8;

/// Quiet sine notes with a soft attack and decay, so they never click.
fn render(notes: &[(f32, usize, usize)]) -> Vec<i16> {
    let rate = RATE;
    let end = notes.iter().map(|n| n.1 + n.2).max().unwrap_or(0);
    let mut out = vec![0f32; end * rate / 1000];
    for &(hz, start, length) in notes {
        let n = length * rate / 1000;
        for (i, s) in out[start * rate / 1000..].iter_mut().take(n).enumerate() {
            let (t, left) = (i as f32 / rate as f32, 1.0 - i as f32 / n as f32);
            *s += (t * hz * std::f32::consts::TAU).sin() * (t / 0.005).min(1.0) * left * left;
        }
    }
    out.iter().map(|s| (s * 5000.0) as i16).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cues_are_short_quiet_and_never_click() {
        for (cue, longest) in [(Cue::Start, 100), (Cue::Stop, 100), (Cue::Problem, 300)] {
            let pcm = cue.pcm();
            assert!(!pcm.is_empty() && pcm.len() <= longest * RATE / 1000);
            assert!(pcm.iter().all(|s| s.abs() < 8000));
            assert!(pcm[0].abs() < 50 && pcm[pcm.len() - 1].abs() < 50);
        }
    }

    fn noise(n: usize, peak: i32) -> Vec<i16> {
        let mut seed = 1u32;
        (0..n).map(|_| { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); ((seed >> 16) as i32 % (2 * peak + 1) - peak) as i16 }).collect()
    }

    #[test]
    fn a_leaked_start_cue_is_not_speech() {
        let cue = Cue::Start.pcm();
        for peak in [0, 1, 5, 20, 100] {
            assert!(!only_cue(&noise(24000, peak)));
            for gain in [1.0f32, 0.3, 0.1] {
                for at in (1200..6000).step_by(170) {
                    let mut pcm = noise(24000, peak);
                    // The cue itself and two room echoes.
                    for (delay, level) in [(0, 1.0), (310, 0.4), (890, 0.2)] {
                        for (i, s) in cue.iter().enumerate() { pcm[at + delay + i] += (*s as f32 * gain * level) as i16; }
                    }
                    assert!(only_cue(&pcm), "noise {peak}, gain {gain}, at {at}");
                }
            }
        }
    }

    #[test]
    fn short_speech_over_the_start_cue_still_counts() {
        let cue = Cue::Start.pcm();
        let clips = concat!(env!("CARGO_MANIFEST_DIR"), "/../evals/fixtures/audio");
        let mut checked = 0;
        for path in std::fs::read_dir(clips).unwrap().map(|f| f.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "wav")) {
            let bytes = std::fs::read(&path).unwrap();
            let clip: Vec<i16> = bytes[44..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
            let onset = clip.iter().position(|s| s.abs() > 500).unwrap();
            assert!(!only_cue(&clip));
            // A quarter of a second of speech from several places, right where the cue plays.
            for start in (onset..clip.len() - 4000).step_by(8000) {
                let mut pcm = noise(16000, 1);
                for (i, s) in clip[start..start + 4000].iter().enumerate() { pcm[1200 + i] += *s; }
                // Skip pauses between words.
                if clip[start..start + 4000].chunks_exact(320).filter(|f| f.iter().any(|s| s.abs() > 500)).count() < 6 { continue; }
                assert!(!only_cue(&pcm), "{} at {start}", path.display());
                for gain in [0.1, 0.3] {
                    let mut pcm = pcm.clone();
                    for (i, s) in cue.iter().enumerate() { pcm[1500 + i] += (*s as f32 * gain) as i16; }
                    assert!(!only_cue(&pcm), "{} at {start} with the cue at {gain}", path.display());
                }
                checked += 1;
            }
        }
        assert!(checked > 50, "{checked}");
        println!("checked {checked} quarter-second pieces");
    }
}
