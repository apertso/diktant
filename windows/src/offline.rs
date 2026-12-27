//! Windows offline backends. Only the optional Cohere download needs ONNX Runtime.
use crate::store::{self, Settings};
use diktant_core::cohere::{self, model, Cohere, MODEL};
use diktant_core::{
    asr::GigaAm,
    models::{self, Entry, Progress, State},
    session::Session,
};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const DLL: &str = "onnxruntime.dll";
// Microsoft's x64 CPU wheel is a ZIP. Extract just the native library, never run Python.
const RUNTIME_URL: &str = "https://files.pythonhosted.org/packages/a9/3e/27039badc39a1b01628b6b40b1ff1bf4a886e6dfb2f311c483606b7c86f7/onnxruntime-1.32.0-cp312-cp312-win_amd64.whl";
fn runtime() -> Entry {
    Entry::pinned(
        16698767,
        "efe7456952c243a05a53d5b8732953625144642c2f3989094277f6217f0c0c40".into(),
    )
}
fn dll() -> Entry {
    Entry::pinned(
        22668640,
        "443c0065fcdba17618ddef05050308f4b471893c5c7da0337d6957c9073ad8a7".into(),
    )
}

#[derive(Clone, Copy)]
pub enum Kind {
    Giga,
    Cohere,
}
impl Kind {
    pub fn selected(s: &Settings) -> Self {
        if s.cohere && cfg!(target_arch = "x86_64") {
            Self::Cohere
        } else {
            Self::Giga
        }
    }
    pub fn dir(self) -> PathBuf {
        match self {
            Self::Giga => store::model_dir(),
            Self::Cohere => store::data_dir().join("models/cohere-nano-d8df1420-ort132"),
        }
    }
    pub fn bytes(self) -> u64 {
        match self {
            Self::Giga => models::total_bytes(),
            Self::Cohere => model().bytes + runtime().bytes,
        }
    }
    pub fn status(self) -> State {
        let dir = self.dir();
        if matches!(self, Self::Giga) {
            return models::status(&dir);
        }
        let mut bytes = 0;
        for (name, size, download) in [
            (MODEL, model().bytes, model().bytes),
            (DLL, dll().bytes, runtime().bytes),
        ] {
            if !dir.join(name).metadata().is_ok_and(|m| m.len() == size) {
                bytes += download;
            }
        }
        if bytes == 0 {
            State::Ready
        } else {
            State::Missing { bytes }
        }
    }
    pub fn prepare(self, p: &dyn Progress, cancel: &AtomicBool) -> Result<()> {
        let dir = self.dir();
        match self {
            Self::Giga => Ok(models::prepare(
                &dir,
                &models::default_candidates(),
                p,
                cancel,
            )?),
            Self::Cohere => prepare_cohere(&dir, p, cancel),
        }
    }
    pub fn load(self) -> std::result::Result<Offline, String> {
        let dir = self.dir();
        let backend = match self {
            Self::Giga => Offline::Giga(Box::new(GigaAm::load(&dir).map_err(|e| e.0)?)),
            Self::Cohere => {
                let library = dir.join(DLL);
                if !models::verified(&library, &dll(), &AtomicBool::new(false))
                    .map_err(|e| e.to_string())?
                {
                    return Err("Cohere runtime failed verification".into());
                }
                Offline::Cohere(Box::new(
                    Cohere::load(&dir, &library).map_err(|e| e.to_string())?,
                ))
            }
        };
        backend.recognize(&[0; 16000])?;
        Ok(backend)
    }
}

fn prepare_cohere(dir: &Path, p: &dyn Progress, cancel: &AtomicBool) -> Result<()> {
    fs::create_dir_all(dir)?;
    let total = Kind::Cohere.bytes();
    let target = dir.join(DLL);
    if !models::verified(&target, &dll(), cancel)? {
        let archive = dir.join("runtime.zip.part");
        models::download(
            RUNTIME_URL,
            &archive,
            &runtime(),
            |n| p.progress(n, total, DLL),
            cancel,
        )?;
        let tmp = dir.join("runtime.dll.part");
        {
            let mut zip = zip::ZipArchive::new(fs::File::open(&archive)?)?;
            io::copy(
                &mut zip.by_name("onnxruntime/capi/onnxruntime.dll")?,
                &mut fs::File::create(&tmp)?,
            )?;
        }
        if !models::verified(&tmp, &dll(), cancel)? {
            return Err("Cohere runtime failed verification".into());
        }
        fs::rename(tmp, target)?;
        let _ = fs::remove_file(archive);
    }
    cohere::prepare(dir, p, cancel, runtime().bytes)
}

pub enum Offline {
    Giga(Box<GigaAm>),
    Cohere(Box<Cohere>),
}
impl Offline {
    fn recognize(&self, pcm: &[i16]) -> std::result::Result<String, String> {
        match self {
            Self::Giga(m) => m.recognize(pcm).map_err(|e| e.0),
            Self::Cohere(m) => m.recognize(pcm).map_err(|e| e.to_string()),
        }
    }
    pub fn session(self: &Arc<Self>) -> Session {
        let m = self.clone();
        Session::with_recognizer(Some(move |pcm: &[i16]| m.recognize(pcm)), None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_offline_settings_still_select_gigaam() {
        let mut settings: Settings = serde_json::from_str(r#"{"use_azure":false}"#).unwrap();
        assert_eq!(settings.speech_index(), 1);
        assert!(matches!(Kind::selected(&settings), Kind::Giga));
        if cfg!(target_arch = "x86_64") {
            settings.cohere = true;
            let saved = serde_json::to_string(&settings).unwrap();
            let restored: Settings = serde_json::from_str(&saved).unwrap();
            assert_eq!(restored.speech_index(), 2);
            assert!(matches!(Kind::selected(&restored), Kind::Cohere));
            settings.use_azure = true;
            assert_eq!(settings.speech_index(), 0);
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    #[ignore = "Downloads the optional model into the Windows model cache"]
    fn cohere_english_session() {
        struct Quiet;
        impl Progress for Quiet {
            fn progress(&self, _: u64, _: u64, _: &str) {}
        }
        let kind = Kind::Cohere;
        kind.prepare(&Quiet, &AtomicBool::new(false)).unwrap();
        assert_eq!(kind.status(), State::Ready);
        let model = Arc::new(kind.load().unwrap());
        let wav = include_bytes!("../../evals/fixtures/audio/en-question.wav");
        let pcm = wav[44..]
            .chunks_exact(2)
            .map(|p| i16::from_le_bytes([p[0], p[1]]))
            .collect::<Vec<_>>();
        let mut session = model.session();
        for frame in pcm.chunks(diktant_core::session::FRAME) {
            session.add(frame);
        }
        let t = session.finish().unwrap();
        println!("{} ({} ms)", t.text, t.finish_ms);
        assert!(t.text.to_lowercase().contains("why the build failed"));
    }
}
