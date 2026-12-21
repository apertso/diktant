//! Split 16 kHz mono PCM16 at pauses and transcribe completed segments on one worker.
//! Mirrors speech.py so every app segments speech the same way.
use crate::asr::GigaAm;
use crate::azure::Azure;
use crate::vad::Vad;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Instant;

pub const FRAME: usize = 320;
pub const FRAMES_PER_SECOND: usize = 50;
/// Five minutes per take.
pub const LIMIT: usize = 300 * FRAMES_PER_SECOND;
/// Give a continuous phrase a little more room before forcing a cut.
const MAX_SEGMENT: usize = 15 * FRAMES_PER_SECOND / 2;
const MIN_VOICED: usize = 4;

pub type Preview = Box<dyn Fn(&str) + Send>;

pub struct Transcript {
    pub text: String,
    pub seconds: f64,
    /// Time from finish() to the full transcript.
    pub finish_ms: u32,
    pub segments: u32,
    pub recognition_issue: String,
}

pub struct Session {
    azure: Option<(Azure, Vec<i16>)>,
    vad: Vad,
    frames: Vec<i16>,
    speech: Vec<bool>,
    quiet: usize,
    count: usize,
    jobs: usize,
    cancelled: Arc<AtomicBool>,
    tx: Option<Sender<Vec<i16>>>,
    rx: Receiver<Result<String, String>>,
    worker: Option<JoinHandle<()>>,
}

/// Meter level in 0..1, the same curve as the Windows desktop bar.
pub fn level(frame: &[i16]) -> f32 {
    if frame.is_empty() { return 0.0; }
    let rms = (frame.iter().map(|&s| (s as f64) * (s as f64)).sum::<f64>() / frame.len() as f64).sqrt();
    ((rms / 90.0).ln_1p() / 3.8).min(1.0) as f32
}

/// Skip silent cloud uploads without starting the local transcription worker.
pub fn has_speech(pcm: &[i16]) -> bool {
    let mut vad = Vad::new();
    pcm.chunks_exact(FRAME).filter(|frame| vad.voiced(frame)).take(MIN_VOICED).count() == MIN_VOICED
}

impl Session {
    pub fn new(model: Arc<GigaAm>, preview: Option<Preview>) -> Self {
        let (tx, jobs) = channel::<Vec<i16>>();
        let (done, rx) = channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        let worker = std::thread::Builder::new().name("diktant-asr".into()).spawn(move || {
            let mut partial = String::new();
            for pcm in jobs {
                if stop.load(Ordering::Relaxed) { break; }
                let result = model.recognize(&pcm).map_err(|e| e.0);
                if let (Ok(line), Some(preview)) = (&result, &preview) {
                    if !line.is_empty() {
                        if !partial.is_empty() { partial.push(' '); }
                        partial.push_str(line);
                        preview(&partial);
                    }
                }
                if done.send(result).is_err() { break; }
            }
        }).expect("speech worker");
        Session {
            azure: None,
            vad: Vad::new(), frames: Vec::with_capacity(MAX_SEGMENT * FRAME), speech: Vec::with_capacity(MAX_SEGMENT),
            quiet: 0, count: 0, jobs: 0, cancelled, tx: Some(tx), rx, worker: Some(worker),
        }
    }

    pub fn frames(&self) -> usize { self.count }

    pub fn use_azure(&mut self, azure: Azure) {
        if self.count == 0 { self.azure = Some((azure, Vec::new())); }
    }

    /// Add one 20 ms frame (320 samples). Returns the meter level.
    pub fn add(&mut self, frame: &[i16]) -> f32 {
        let mut chunk = [0i16; FRAME];
        let n = frame.len().min(FRAME);
        chunk[..n].copy_from_slice(&frame[..n]);
        if let Some((_, pcm)) = self.azure.as_mut() { pcm.extend_from_slice(&chunk); }
        let voiced = self.vad.voiced(&chunk);
        self.count += 1;
        self.frames.extend_from_slice(&chunk);
        self.speech.push(voiced);
        self.quiet = if voiced { 0 } else { self.quiet + 1 };
        let size = self.speech.len();
        if self.quiet == size && size > 10 {
            // Keep 200 ms of leading context while skipping long silences.
            self.cut(size - 10);
        } else if self.quiet >= 12 && size >= 150 {
            self.cut(size - 6);
        } else if size >= MAX_SEGMENT {
            // Cut in the middle of the quietest 120 ms in the last three seconds.
            let start = size - 150;
            let energy: Vec<f64> = (0..150).map(|i| {
                let f = &self.frames[(start + i) * FRAME..(start + i + 1) * FRAME];
                f.iter().map(|&s| (s as f64) * (s as f64)).sum::<f64>() / FRAME as f64
            }).collect();
            let valley = (0..=144).min_by(|&a, &b| {
                let sa: f64 = energy[a..a + 6].iter().sum();
                let sb: f64 = energy[b..b + 6].iter().sum();
                sa.total_cmp(&sb)
            }).unwrap_or(0);
            self.cut(start + valley + 3);
        }
        level(&chunk)
    }

    fn cut(&mut self, end: usize) {
        if self.speech[..end].iter().filter(|&&v| v).count() >= MIN_VOICED {
            if let Some(tx) = &self.tx {
                if tx.send(self.frames[..end * FRAME].to_vec()).is_ok() { self.jobs += 1; }
            }
        }
        self.frames.drain(..end * FRAME);
        self.speech.drain(..end);
        self.quiet = self.quiet.min(self.speech.len());
    }

    pub fn finish(mut self) -> Result<Transcript, String> {
        let started = Instant::now();
        let size = self.speech.len();
        if size > 0 { self.cut(size); }
        self.tx = None;
        let mut recognition_issue = String::new();
        let seconds = self.count as f64 / FRAMES_PER_SECOND as f64;
        // The local worker can finish its last segment during the upload.
        if let Some((azure, pcm)) = self.azure.take().filter(|_| self.jobs > 0) {
            match azure.recognize(&pcm) {
                Ok(text) => return Ok(Transcript {
                    text, seconds, finish_ms: started.elapsed().as_millis() as u32, segments: 1, recognition_issue,
                }),
                Err(reason) => recognition_issue = format!("{reason} · Used GigaAM"),
            }
        }
        let mut lines = Vec::with_capacity(self.jobs);
        for _ in 0..self.jobs {
            match self.rx.recv() {
                Ok(Ok(line)) => if !line.is_empty() { lines.push(line) },
                Ok(Err(e)) => return Err(e),
                Err(_) => return Err("Speech worker stopped".into()),
            }
        }
        if let Some(w) = self.worker.take() { let _ = w.join(); }
        Ok(Transcript {
            text: lines.join(" "),
            seconds, recognition_issue,
            finish_ms: started.elapsed().as_millis() as u32,
            segments: self.jobs as u32,
        })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Cancellation: skip queued segments and let the worker exit on its own.
        self.cancelled.store(true, Ordering::Relaxed);
        self.tx = None;
    }
}
