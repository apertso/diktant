//! Cohere Transcribe 2 Nano, verbatim with automatic language detection.
use crate::models::{self, Entry, Progress};
use ort::{session::Session as Graph, value::Tensor};
use std::{
    fs,
    path::Path,
    sync::{atomic::AtomicBool, Mutex},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub const MODEL: &str = "cohere-transcribe-2-nano.int8.onnx";
const MODEL_URL: &str = "https://huggingface.co/gn64/cohere-transcribe-2-nano-onnx-int8/resolve/d8df1420ce818b73c4c422eed4074c93d58f7c46/cohere-transcribe-2-nano.int8.onnx";
pub fn model() -> Entry {
    Entry::pinned(
        573395794,
        "74a9968c0c22901cf722f6ed9db641baa3e9023f4b00e04a88fee9fb99823524".into(),
    )
}

pub fn prepare(dir: &Path, p: &dyn Progress, cancel: &AtomicBool, base: u64) -> Result<()> {
    fs::create_dir_all(dir)?;
    let total = base + model().bytes;
    let target = dir.join(MODEL);
    if !models::verified(&target, &model(), cancel)? {
        let tmp = dir.join("cohere.onnx.part");
        models::download(
            MODEL_URL,
            &tmp,
            &model(),
            |n| p.progress(base + n, total, MODEL),
            cancel,
        )?;
        fs::rename(tmp, target)?;
    }
    p.progress(total, total, "");
    Ok(())
}

pub struct Cohere {
    graph: Mutex<Graph>,
    prompt: Vec<i64>,
    pieces: Vec<Vec<u8>>,
}
fn piece(s: &str) -> Vec<u8> {
    if let Some(hex) = s.strip_prefix("<0x").and_then(|v| v.strip_suffix('>')) {
        if let Ok(b) = u8::from_str_radix(hex, 16) {
            return vec![b];
        }
    }
    s.replace('▁', " ").into_bytes()
}
impl Cohere {
    pub fn load(dir: &Path, library: &Path) -> Result<Self> {
        let weights = dir.join(MODEL);
        let cancel = AtomicBool::new(false);
        if !models::verified(&weights, &model(), &cancel)? {
            return Err("Cohere files failed verification".into());
        }
        let env = ort::init_from(library)?.build()?;
        let graph = Graph::builder(&env)?
            .with_intra_threads(4)?
            .commit_from_file(weights)?;
        let tokenizer = graph
            .metadata()?
            .custom("tokenizer")
            .ok_or("Missing Cohere tokenizer")?;
        let t: serde_json::Value = serde_json::from_str(&tokenizer)?;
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
        Ok(Self {
            graph: Mutex::new(graph),
            pieces,
            prompt,
        })
    }
    pub fn recognize(&self, pcm: &[i16]) -> Result<String> {
        let samples = pcm.iter().map(|&s| s as f32 / 32768.).collect::<Vec<_>>();
        let audio = Tensor::from_array(([1, pcm.len()], samples))?;
        let prompt = Tensor::from_array(([1, self.prompt.len()], self.prompt.clone()))?;
        let mut graph = self.graph.lock().map_err(|_| "Cohere worker stopped")?;
        let result = graph.run(ort::inputs!["audio"=>audio,"prompt"=>prompt])?;
        let (_, ids) = result["token_ids"].try_extract_tensor::<i64>()?;
        let mut bytes = Vec::new();
        for &id in ids {
            bytes.extend_from_slice(self.pieces.get(id as usize).ok_or("Unknown Cohere token")?);
        }
        Ok(String::from_utf8_lossy(&bytes).trim().to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decode_spaces_and_byte_fallback() {
        let bytes = ["▁Hi", "<0xC3>", "<0xA9>"]
            .into_iter()
            .flat_map(piece)
            .collect::<Vec<_>>();
        assert_eq!(bytes, " Hié".as_bytes());
    }
}
