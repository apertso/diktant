//! UniFFI surface for the Swift and Kotlin hosts. The Windows host uses the
//! Rust modules directly.
use crate::{asr::GigaAm, editing, fail, models, session, sync, update, CoreError};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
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
pub struct Engine { pub(crate) asr: Arc<GigaAm> }

#[uniffi::export]
impl Engine {
    /// Load verified GigaAM files from dir and warm up with one second of silence.
    #[uniffi::constructor]
    pub fn new(dir: String) -> Result<Arc<Self>, CoreError> {
        let asr = GigaAm::load(Path::new(&dir))?;
        asr.recognize(&[0i16; crate::asr::RATE])?;
        Ok(Arc::new(Engine { asr: Arc::new(asr) }))
    }

    pub fn recognize(&self, pcm: Vec<i16>) -> Result<String, CoreError> { Ok(self.asr.recognize(&pcm)?) }
}

#[derive(uniffi::Record)]
pub struct Transcript { pub text: String, pub seconds: f64, pub finish_ms: u32, pub segments: u32, pub recognition_issue: String }

#[uniffi::export]
pub fn azure_resource_name(value: String) -> String {
    crate::azure::resource_name(&value).unwrap_or_default()
}

/// One take. Feed 20 ms frames of 16 kHz mono PCM16, then finish or cancel.
#[derive(uniffi::Object)]
pub struct Dictation { inner: Mutex<Option<session::Session>> }

#[uniffi::export]
impl Dictation {
    #[uniffi::constructor]
    pub fn new(engine: Arc<Engine>, listener: Option<Arc<dyn TextListener>>) -> Arc<Self> {
        let preview: Option<session::Preview> = listener.map(|l| Box::new(move |t: &str| l.on_text(t.to_string())) as session::Preview);
        Arc::new(Dictation { inner: Mutex::new(Some(session::Session::new(engine.asr.clone(), preview))) })
    }

    pub fn use_azure(&self, resource: String, key: String) {
        if let Some(s) = self.inner.lock().unwrap().as_mut() {
            if let Some(azure) = crate::azure::Azure::new(&resource, key) { s.use_azure(azure); }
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

    pub fn finish(&self) -> Result<Transcript, CoreError> {
        let s = self.inner.lock().unwrap().take().ok_or(CoreError::Cancelled)?;
        let t = s.finish().map_err(fail)?;
        Ok(Transcript { text: t.text, seconds: t.seconds, finish_ms: t.finish_ms, segments: t.segments, recognition_issue: t.recognition_issue })
    }

    pub fn cancel(&self) { self.inner.lock().unwrap().take(); }
}

// Models

#[derive(uniffi::Record)]
pub struct ModelStatus { pub ready: bool, pub missing_bytes: u64, pub total_bytes: u64 }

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

// Key sync

#[derive(uniffi::Record)]
pub struct SyncDevice { pub id: String, pub name: String, pub approved: bool, pub verified: bool, pub current: bool }

#[derive(uniffi::Record)]
pub struct SyncChange { pub name: String, pub value: Option<String> }

/// Holds sync state. Persist state() in protected storage after every call.
#[derive(uniffi::Object)]
pub struct SyncClient { state: Mutex<sync::State> }

#[uniffi::export]
impl SyncClient {
    #[uniffi::constructor]
    pub fn restore(state: String) -> Result<Arc<Self>, CoreError> { Ok(Arc::new(SyncClient { state: Mutex::new(sync::State::from_json(&state)?) })) }

    #[uniffi::constructor]
    pub fn create(relay: String, device_name: String) -> Result<Arc<Self>, CoreError> {
        Ok(Arc::new(SyncClient { state: Mutex::new(sync::State::create(&relay, &device_name)?) }))
    }

    #[uniffi::constructor]
    pub fn join(invitation: String, device_name: String) -> Result<Arc<Self>, CoreError> {
        Ok(Arc::new(SyncClient { state: Mutex::new(sync::State::join(&invitation, &device_name)?) }))
    }

    pub fn state(&self) -> String { self.state.lock().unwrap().to_json() }
    pub fn paired(&self) -> bool { self.state.lock().unwrap().paired() }
    pub fn invite(&self) -> Result<String, CoreError> { self.state.lock().unwrap().invite() }
    pub fn devices(&self) -> Result<Vec<SyncDevice>, CoreError> {
        Ok(self.state.lock().unwrap().devices()?.into_iter().map(|d| SyncDevice { id: d.id, name: d.name, approved: d.approved, verified: d.verified, current: d.current }).collect())
    }
    pub fn approve(&self, id: String) -> Result<(), CoreError> { self.state.lock().unwrap().approve(&id) }
    pub fn pull(&self) -> Result<Vec<SyncChange>, CoreError> {
        Ok(self.state.lock().unwrap().pull()?.into_iter().map(|c| SyncChange { name: c.name, value: c.value }).collect())
    }
    pub fn push(&self, name: String, value: Option<String>) -> Result<(), CoreError> { self.state.lock().unwrap().push(&name, value.as_deref()) }
    pub fn rotate(&self) -> Result<(), CoreError> { self.state.lock().unwrap().rotate() }
    pub fn revoke(&self, id: String) -> Result<(), CoreError> { self.state.lock().unwrap().revoke(&id) }
    pub fn leave(&self) -> Result<(), CoreError> { self.state.lock().unwrap().leave() }
}
