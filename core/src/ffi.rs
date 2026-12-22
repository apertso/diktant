//! UniFFI surface for the Swift and Kotlin hosts. The Windows host uses the
//! Rust modules directly.
use crate::{asr::GigaAm, editing, fail, models, session, update, CoreError};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(uniffi::Record)]
pub struct VersionInfo { pub version: String, pub build: u32 }

#[uniffi::export]
pub fn core_version() -> VersionInfo { VersionInfo { version: crate::VERSION.into(), build: crate::build_number() } }

#[derive(uniffi::Object, Default)]
pub struct CancelToken(AtomicBool);

#[uniffi::export]
impl CancelToken {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> { Arc::new(Self::default()) }
    pub fn cancel(&self) { self.0.store(true, Ordering::Relaxed) }
    pub fn is_cancelled(&self) -> bool { self.0.load(Ordering::Relaxed) }
}

#[uniffi::export(with_foreign)]
pub trait ProgressListener: Send + Sync {
    fn on_progress(&self, done: u64, total: u64);
}

#[uniffi::export(with_foreign)]
pub trait TextListener: Send + Sync {
    fn on_text(&self, text: String);
}

// Speech

#[derive(uniffi::Object)]
pub struct Engine { asr: Backend }

enum Backend {
    Giga(Box<GigaAm>),
    #[cfg(any(target_os = "android", target_os = "macos"))]
    Cohere(Box<crate::cohere::Cohere>),
}

#[uniffi::export]
impl Engine {
    /// Load verified GigaAM files from dir and warm up with one second of silence.
    #[uniffi::constructor]
    pub fn new(dir: String) -> Result<Arc<Self>, CoreError> {
        let asr = GigaAm::load(Path::new(&dir))?;
        asr.recognize(&[0i16; crate::asr::RATE])?;
        Ok(Arc::new(Engine { asr: Backend::Giga(Box::new(asr)) }))
    }

    pub fn recognize(&self, pcm: Vec<i16>) -> Result<String, CoreError> { self.transcribe(&pcm) }
}

impl Engine {
    fn transcribe(&self, pcm: &[i16]) -> Result<String, CoreError> {
        match &self.asr {
            Backend::Giga(m) => Ok(m.recognize(pcm)?),
            #[cfg(any(target_os = "android", target_os = "macos"))]
            Backend::Cohere(m) => m.recognize(pcm).map_err(|e| fail(e.to_string())),
        }
    }
}

#[uniffi::export]
pub fn load_cohere(dir: String) -> Result<Arc<Engine>, CoreError> {
    #[cfg(any(target_os = "android", target_os = "macos"))]
    {
        let model = crate::cohere::Cohere::load(Path::new(&dir)).map_err(|e| fail(e.to_string()))?;
        model.recognize(&[0; 16000]).map_err(|e| fail(e.to_string()))?;
        Ok(Arc::new(Engine { asr: Backend::Cohere(Box::new(model)) }))
    }
    #[cfg(not(any(target_os = "android", target_os = "macos")))]
    {
        let _ = dir;
        Err(fail("Use the desktop model loader on this platform"))
    }
}

#[derive(uniffi::Record)]
pub struct Transcript { pub text: String, pub seconds: f64, pub finish_ms: u32, pub segments: u32, pub recognition_issue: String }

#[uniffi::export]
pub fn azure_resource_name(value: String) -> String {
    crate::azure::resource_name(&value).unwrap_or_default()
}

/// Held in memory. Only materialize a WAV when the user requests playback or export.
#[derive(uniffi::Object)]
pub struct Recording(Vec<i16>);

#[uniffi::export]
impl Recording {
    pub fn wav(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(44 + self.0.len() * 2);
        session::append_wav(&mut bytes, &self.0);
        bytes
    }

    pub fn seconds(&self) -> u32 { (self.0.len() / crate::asr::RATE) as u32 }
}

/// One take. Feed 20 ms frames of 16 kHz mono PCM16, then finish or cancel.
#[derive(uniffi::Object)]
pub struct Dictation {
    inner: Mutex<Option<session::Session>>,
    recording: OnceLock<Arc<Recording>>,
}

#[uniffi::export]
impl Dictation {
    #[uniffi::constructor]
    /// Without an engine the take needs Azure.
    pub fn new(engine: Option<Arc<Engine>>, listener: Option<Arc<dyn TextListener>>) -> Arc<Self> {
        let preview: Option<session::Preview> = listener.map(|l| Box::new(move |t: &str| l.on_text(t.to_string())) as session::Preview);
        let recognize = engine.map(|e| move |pcm: &[i16]| e.transcribe(pcm).map_err(|err| err.to_string()));
        let mut session = session::Session::with_recognizer(recognize, preview);
        session.keep_recording();
        Arc::new(Dictation { inner: Mutex::new(Some(session)), recording: OnceLock::new() })
    }

    pub fn use_azure(&self, resource: String, key: String) {
        if let Some(s) = self.inner.lock().unwrap().as_mut() {
            if let Some(azure) = crate::azure::Azure::new(&resource, key) {
                azure.warm_up();
                s.use_azure(azure);
            }
        }
    }

    /// Accepts any number of samples; returns the meter level of the last frame.
    pub fn add(&self, pcm: Vec<i16>) -> f32 {
        let mut guard = self.inner.lock().unwrap();
        let Some(s) = guard.as_mut() else { return 0.0 };
        let mut level = 0.0;
        for frame in pcm.chunks(session::FRAME) {
            if s.frames() >= session::LIMIT { break; }
            level = s.add(frame);
        }
        level
    }

    pub fn seconds(&self) -> f64 {
        self.inner.lock().unwrap().as_ref().map_or(0.0, |s| s.frames() as f64 / session::FRAMES_PER_SECOND as f64)
    }

    pub fn at_limit(&self) -> bool { self.inner.lock().unwrap().as_ref().is_some_and(|s| s.frames() >= session::LIMIT) }

    pub fn replay(&self, recording: Arc<Recording>) {
        if let Some(s) = self.inner.lock().unwrap().as_mut().filter(|s| s.frames() == 0) {
            for frame in recording.0.chunks(session::FRAME) { s.add(frame); }
        }
    }

    pub fn recording(&self) -> Option<Arc<Recording>> { self.recording.get().cloned() }

    pub fn finish(&self, filter_cue: bool) -> Result<Transcript, CoreError> {
        let s = self.inner.lock().unwrap().take().ok_or(CoreError::Cancelled)?;
        let (result, pcm) = s.finish_recorded(filter_cue);
        if !pcm.is_empty() { let _ = self.recording.set(Arc::new(Recording(pcm))); }
        let t = result.map_err(fail)?;
        Ok(Transcript { text: t.text, seconds: t.seconds, finish_ms: t.finish_ms, segments: t.segments, recognition_issue: t.recognition_issue })
    }

    pub fn cancel(&self) { self.inner.lock().unwrap().take(); }
}

// Models

#[derive(uniffi::Record)]
pub struct ModelStatus { pub ready: bool, pub missing_bytes: u64, pub total_bytes: u64 }

#[uniffi::export]
pub fn cohere_status(dir: String) -> ModelStatus {
    let size = crate::cohere::model().bytes;
    let (name, entry) = crate::cohere::installed();
    let ready = Path::new(&dir).join(name).metadata().is_ok_and(|m| m.len() == entry.bytes);
    #[cfg(target_os = "android")]
    let ready = ready || models::verified(&Path::new(&dir).join(crate::cohere::MODEL),
        &crate::cohere::model(), &AtomicBool::new(false)).unwrap_or(false);
    ModelStatus { ready, missing_bytes: if ready { 0 } else { size }, total_bytes: size }
}

#[uniffi::export]
pub fn prepare_cohere(dir: String, listener: Arc<dyn ProgressListener>, cancel: Arc<CancelToken>) -> Result<(), CoreError> {
    crate::cohere::prepare(Path::new(&dir), &Forward(listener), &cancel.0, 0).map_err(|e| fail(e.to_string()))
}

#[uniffi::export]
pub fn model_status(dir: String) -> ModelStatus {
    let total = models::total_bytes();
    match models::status(Path::new(&dir)) {
        models::State::Ready => ModelStatus { ready: true, missing_bytes: 0, total_bytes: total },
        models::State::Missing { bytes } => ModelStatus { ready: false, missing_bytes: bytes, total_bytes: total },
    }
}

#[uniffi::export]
pub fn default_model_candidates() -> Vec<String> { models::default_candidates() }

/// Whether preparing the model needs a download, so the host can ask first.
#[uniffi::export]
pub fn model_needs_download(dir: String, candidates: Vec<String>) -> bool { models::needs_download(Path::new(&dir), &candidates) }

struct Forward(Arc<dyn ProgressListener>);
impl models::Progress for Forward {
    fn progress(&self, done: u64, total: u64, _file: &str) { self.0.on_progress(done, total) }
}

/// Reuse verified copies from candidates, download the rest, verify and test.
#[uniffi::export]
pub fn prepare_models(dir: String, candidates: Vec<String>, listener: Arc<dyn ProgressListener>, cancel: Arc<CancelToken>) -> Result<(), CoreError> {
    models::prepare(Path::new(&dir), &candidates, &Forward(listener), &cancel.0)
}

/// Download any pinned file (for example Android's Polish model) with resume,
/// size limit and SHA-256 verification before it takes its final name.
#[uniffi::export]
pub fn download_verified(url: String, dest: String, size: u64, sha256: String, listener: Arc<dyn ProgressListener>, cancel: Arc<CancelToken>) -> Result<(), CoreError> {
    if !url.starts_with("https://") { return Err(fail("Downloads must use HTTPS")); }
    let dest = Path::new(&dest);
    let part = dest.with_extension("part");
    let entry = models::Entry::pinned(size, sha256.to_lowercase());
    models::download(&url, &part, &entry, |d| listener.on_progress(d, size), &cancel.0)?;
    std::fs::rename(&part, dest)?;
    Ok(())
}

// Editing

#[uniffi::export]
pub fn apply_dictionary(text: String, dictionary: HashMap<String, String>) -> String { editing::substitute(&text, &dictionary) }

#[derive(uniffi::Record)]
pub struct EditResult { pub text: String, pub issue: String, pub changed: bool }

/// Open the Groq connection while the user is still speaking.
#[uniffi::export]
pub fn warm_groq() { editing::warm_groq() }

/// editor: "raw", "ollama" or "groq". deadline_ms counts from now; 0 uses the default.
#[uniffi::export]
pub fn edit_text(text: String, editor: String, key: Option<String>, deadline_ms: u64) -> EditResult {
    let deadline = (deadline_ms > 0).then(|| Instant::now() + Duration::from_millis(deadline_ms));
    let r = editing::edit(&text, editing::Editor::parse(&editor), key.as_deref(), deadline);
    EditResult { text: r.text, issue: r.issue, changed: r.changed }
}

// Updates

#[derive(uniffi::Record)]
pub struct UpdateInfo { pub version: String, pub build: u32, pub notes: String, pub url: String, pub size: u64, pub sha256: String }

impl From<update::Update> for UpdateInfo {
    fn from(u: update::Update) -> Self { UpdateInfo { version: u.version, build: u.build, notes: u.notes, url: u.url, size: u.size, sha256: u.sha256 } }
}

/// platform: "windows", "macos" or "android". Only strictly newer signed releases.
#[uniffi::export]
pub fn check_for_update(platform: String) -> Result<Option<UpdateInfo>, CoreError> {
    Ok(update::check(&platform, None)?.map(Into::into))
}

#[uniffi::export]
pub fn download_update(info: UpdateInfo, dest: String, listener: Arc<dyn ProgressListener>, cancel: Arc<CancelToken>) -> Result<(), CoreError> {
    let u = update::Update { version: info.version, build: info.build, notes: info.notes, url: info.url, size: info.size, sha256: info.sha256 };
    update::download(&u, Path::new(&dest), |d, t| listener.on_progress(d, t), &cancel.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{cue_wav, Cue};

    #[test]
    fn recordings_survive_finish_and_replay_but_not_cancel() {
        let take = Dictation::new(None, None);
        let pcm = vec![1200; session::FRAME * 20];
        take.add(pcm.clone());
        assert!(take.recording().is_none());
        // Even a failed transcription must be available to retry.
        assert!(take.finish(false).is_err());
        let recording = take.recording().unwrap();
        drop(take);
        let wav = recording.wav();
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[24..28], &16000u32.to_le_bytes());
        assert_eq!(&wav[40..44], &((pcm.len() * 2) as u32).to_le_bytes());
        assert_eq!(&wav[44..], pcm.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<_>>());
        let retry = Dictation::new(None, None);
        retry.replay(recording);
        assert!(retry.finish(false).is_err());
        assert_eq!(retry.recording().unwrap().wav(), wav);
        let cancelled = Dictation::new(None, None);
        cancelled.add(pcm);
        cancelled.cancel();
        assert!(cancelled.finish(false).is_err());
        assert!(cancelled.recording().is_none());
    }

    #[test]
    fn a_start_sound_alone_never_reaches_recognition() {
        let wav = cue_wav(Cue::Start);
        let mut pcm = vec![0; session::FRAME * 5];
        pcm.extend(wav[44..].chunks_exact(2).map(|p| i16::from_le_bytes([p[0], p[1]])));
        pcm.resize(crate::asr::RATE, 0);
        let take = Dictation::new(None, None);
        take.add(pcm);
        let result = take.finish(true).unwrap();
        assert_eq!((result.text.as_str(), result.segments), ("", 0));
    }
}
