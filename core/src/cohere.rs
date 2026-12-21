//! Cohere Transcribe 2 Nano, verbatim with automatic language detection.
use crate::models::{self, Entry, Progress};
use std::{fs, path::Path, sync::atomic::AtomicBool};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub const MODEL: &str = "cohere-transcribe-2-nano.int8.onnx";
const MODEL_URL: &str = "https://huggingface.co/gn64/cohere-transcribe-2-nano-onnx-int8/resolve/d8df1420ce818b73c4c422eed4074c93d58f7c46/cohere-transcribe-2-nano.int8.onnx";
pub fn model() -> Entry {
    Entry::pinned(
        573395794,
        "74a9968c0c22901cf722f6ed9db641baa3e9023f4b00e04a88fee9fb99823524".into(),
    )
}

/// What stays on disk. RTen needs a converted copy.
#[cfg(not(any(target_os = "android", target_os = "macos")))]
pub fn installed() -> (&'static str, Entry) {
    (MODEL, model())
}
#[cfg(any(target_os = "android", target_os = "macos"))]
pub fn installed() -> (&'static str, Entry) {
    (
        "cohere-transcribe-2-nano.int8.rten.onnx",
        Entry::pinned(
            573796833,
            "68129d042065a13eb6bb4c7a1c74588490c226d499d8e0243820b8870e453562".into(),
        ),
    )
}

#[cfg(not(any(target_os = "android", target_os = "macos")))]
fn install(download: &Path, target: &Path) -> Result<()> {
    Ok(fs::rename(download, target)?)
}
#[cfg(any(target_os = "android", target_os = "macos"))]
fn install(download: &Path, target: &Path) -> Result<()> {
    install_rten(download, target, &installed().1)
}

#[cfg(any(target_os = "android", target_os = "macos", test))]
fn install_rten(source: &Path, target: &Path, expected: &Entry) -> Result<()> {
    use std::io::{BufWriter, Write};
    let part = target.with_extension("part");
    let convert = || -> Result<()> {
        {
            let data = fs::read(source)?;
            let mut out = BufWriter::new(fs::File::create(&part)?);
            for chunk in crate::onnx::for_rten(&data)? {
                out.write_all(&chunk)?;
            }
            out.flush()?;
            out.get_ref().sync_all()?;
        }
        if !models::verified(&part, expected, &AtomicBool::new(false))? {
            return Err("Cohere conversion failed verification".into());
        }
        Ok(fs::rename(&part, target)?)
    };
    if let Err(e) = convert() {
        let _ = fs::remove_file(&part);
        return Err(e);
    }
    Ok(fs::remove_file(source)?)
}

// Older Android installs have the original ONNX file. Upgrade it locally
// before asking for a download. Only install() removes a verified source.
fn ensure_local(target: &Path, cancel: &AtomicBool) -> Result<bool> {
    if models::verified(target, &installed().1, cancel)? {
        return Ok(true);
    }
    #[cfg(target_os = "android")]
    {
        let original = target.with_file_name(MODEL);
        if models::verified(&original, &model(), cancel)? {
            install(&original, target)?;
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn prepare(dir: &Path, p: &dyn Progress, cancel: &AtomicBool, base: u64) -> Result<()> {
    fs::create_dir_all(dir)?;
    let total = base + model().bytes;
    let target = dir.join(installed().0);
    if !ensure_local(&target, cancel)? {
        let tmp = dir.join("cohere.onnx.part");
        models::download(
            MODEL_URL,
            &tmp,
            &model(),
            |n| p.progress(base + n, total, MODEL),
            cancel,
        )?;
        install(&tmp, &target)?;
    }
    p.progress(total, total, "");
    Ok(())
}

fn piece(s: &str) -> Vec<u8> {
    if let Some(hex) = s.strip_prefix("<0x").and_then(|v| v.strip_suffix('>')) {
        if let Ok(b) = u8::from_str_radix(hex, 16) {
            return vec![b];
        }
    }
    s.replace('▁', " ").into_bytes()
}
struct Tokenizer {
    prompt: Vec<i64>,
    pieces: Vec<Vec<u8>>,
}
impl Tokenizer {
    fn new(json: &str) -> Result<Self> {
        let t: serde_json::Value = serde_json::from_str(json)?;
        let vocab = t["model"]["vocab"]
            .as_object()
            .ok_or("Missing vocabulary")?;
        let prompt = [
            "▁",
            "<|startofcontext|>",
            "<|startoftranscript|>",
            "<|pnc|>",
            "<|verbatim|>",
            "<|unklang|>",
        ]
        .map(|s| vocab[s].as_i64().unwrap())
        .to_vec();
        let mut pieces = vec![Vec::new(); vocab.len()];
        for (s, id) in vocab {
            pieces[id.as_u64().unwrap() as usize] = piece(s);
        }
        for token in t["added_tokens"].as_array().unwrap() {
            if token["special"] == true {
                pieces[token["id"].as_u64().unwrap() as usize].clear();
            }
        }
        Ok(Self { prompt, pieces })
    }
    fn text(&self, ids: impl IntoIterator<Item = i64>) -> Result<String> {
        let mut bytes = Vec::new();
        for id in ids {
            bytes.extend_from_slice(self.pieces.get(id as usize).ok_or("Unknown Cohere token")?);
        }
        Ok(String::from_utf8_lossy(&bytes).trim().to_owned())
    }
}

fn check(weights: &Path) -> Result<()> {
    if !ensure_local(weights, &AtomicBool::new(false))? {
        return Err("Cohere files failed verification".into());
    }
    Ok(())
}
fn samples(pcm: &[i16]) -> Vec<f32> {
    pcm.iter().map(|&s| s as f32 / 32768.).collect()
}

#[cfg(not(any(target_os = "android", target_os = "macos")))]
pub struct Cohere {
    graph: std::sync::Mutex<ort::session::Session>,
    tokenizer: Tokenizer,
}
#[cfg(not(any(target_os = "android", target_os = "macos")))]
impl Cohere {
    pub fn load(dir: &Path, library: &Path) -> Result<Self> {
        let weights = dir.join(installed().0);
        check(&weights)?;
        let env = ort::init_from(library)?.build()?;
        let graph = ort::session::Session::builder(&env)?
            .with_intra_threads(4)?
            .commit_from_file(weights)?;
        let json = graph
            .metadata()?
            .custom("tokenizer")
            .ok_or("Missing Cohere tokenizer")?;
        Ok(Self {
            tokenizer: Tokenizer::new(&json)?,
            graph: std::sync::Mutex::new(graph),
        })
    }
    pub fn recognize(&self, pcm: &[i16]) -> Result<String> {
        use ort::value::Tensor;
        let audio = Tensor::from_array(([1, pcm.len()], samples(pcm)))?;
        let prompt = self.tokenizer.prompt.clone();
        let prompt = Tensor::from_array(([1, prompt.len()], prompt))?;
        let mut graph = self.graph.lock().map_err(|_| "Cohere worker stopped")?;
        let result = graph.run(ort::inputs!["audio"=>audio,"prompt"=>prompt])?;
        let (_, ids) = result["token_ids"].try_extract_tensor::<i64>()?;
        self.tokenizer.text(ids.iter().copied())
    }
}

/// RTen, like GigaAM, so Android and macOS need no separate runtime.
#[cfg(any(target_os = "android", target_os = "macos"))]
pub struct Cohere {
    graph: rten::Model,
    inputs: [rten::NodeId; 2],
    output: rten::NodeId,
    tokenizer: Tokenizer,
}
#[cfg(any(target_os = "android", target_os = "macos"))]
impl Cohere {
    pub fn load(dir: &Path) -> Result<Self> {
        let weights = dir.join(installed().0);
        check(&weights)?;
        let graph = rten::Model::load_file(weights)?;
        let json = graph.metadata().get("tokenizer").ok_or("Missing Cohere tokenizer")?;
        let tokenizer = Tokenizer::new(json)?;
        Ok(Self {
            inputs: [graph.node_id("audio")?, graph.node_id("prompt")?],
            output: graph.node_id("token_ids")?,
            graph,
            tokenizer,
        })
    }
    pub fn recognize(&self, pcm: &[i16]) -> Result<String> {
        use rten_tensor::{prelude::*, Tensor};
        let audio = Tensor::from_data(&[1, pcm.len()], samples(pcm));
        let prompt = self.tokenizer.prompt.iter().map(|&id| id as i32).collect::<Vec<_>>();
        let prompt = Tensor::from_data(&[1, prompt.len()], prompt);
        let inputs = vec![(self.inputs[0], audio.into()), (self.inputs[1], prompt.into())];
        let ids = self.graph.run(inputs, &[self.output], None)?.remove(0);
        let ids: Tensor<i32> = ids.try_into()?;
        self.tokenizer.text(ids.to_vec().into_iter().map(i64::from))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upgrade_keeps_the_original_until_conversion_is_verified() {
        let dir = std::env::temp_dir().join(format!("diktant-cohere-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let source = dir.join(MODEL);
        let target = dir.join("test.rten.onnx");
        let graph = [0x3a, 0]; // ModelProto with an empty graph
        fs::write(&source, graph).unwrap();
        let mut entry = Entry::pinned(2, "wrong".into());
        assert!(install_rten(&source, &target, &entry).is_err());
        assert_eq!(fs::read(&source).unwrap(), graph);
        assert!(!target.exists() && !target.with_extension("part").exists());
        entry.sha256 = crate::net::hex(ring::digest::digest(&ring::digest::SHA256, &graph).as_ref());
        install_rten(&source, &target, &entry).unwrap();
        assert_eq!(fs::read(&target).unwrap(), graph);
        assert!(!source.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn decode_spaces_and_byte_fallback() {
        let bytes = ["▁Hi", "<0xC3>", "<0xA9>"]
            .into_iter()
            .flat_map(piece)
            .collect::<Vec<_>>();
        assert_eq!(bytes, " Hié".as_bytes());
    }
}
