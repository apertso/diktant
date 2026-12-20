//! GigaAM v4 E2E RNN-T on RTen. Greedy decoding mirrors android/native/speech.cpp.
use rten::{Model, NodeId};
use rten_tensor::prelude::*;
use rten_tensor::{NdTensor, Tensor};
use std::path::Path;

pub const RATE: usize = 16_000;
const BLANK: usize = 1024;
const N_FFT: usize = 320;
const HOP: usize = 160;
const BINS: usize = N_FFT / 2 + 1;
const MELS: usize = 64;
// Mel filterbank from onnx-asr 0.13.0 (fbanks.npz, gigaam_v4), little-endian f32 [161, 64].
const MEL: &[u8] = include_bytes!("../assets/gigaam_v4_mel.f32");

/// Log-mel features matching onnx-asr's GigaAM v4 preprocessor (no centering).
struct Frontend { window: Vec<f64>, cos: Vec<f64>, sin: Vec<f64>, mel: Vec<f32> }

impl Frontend {
    fn new() -> Self {
        let tau = std::f64::consts::TAU;
        let window = (0..N_FFT).map(|k| 0.5 - 0.5 * (tau * k as f64 / N_FFT as f64).cos()).collect();
        let cos = (0..N_FFT).map(|k| (tau * k as f64 / N_FFT as f64).cos()).collect();
        let sin = (0..N_FFT).map(|k| (tau * k as f64 / N_FFT as f64).sin()).collect();
        let mel = MEL.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect::<Vec<_>>();
        assert_eq!(mel.len(), BINS * MELS);
        Self { window, cos, sin, mel }
    }

    fn run(&self, signal: &[f32]) -> (NdTensor<f32, 3>, i32) {
        let frames = (signal.len() - N_FFT) / HOP + 1;
        let mut out = vec![0f32; MELS * frames];
        let mut x = [0f64; N_FFT];
        let mut power = [0f32; BINS];
        for t in 0..frames {
            for (k, v) in x.iter_mut().enumerate() { *v = (signal[t * HOP + k] as f32 * self.window[k] as f32) as f64; }
            for (b, p) in power.iter_mut().enumerate() {
                let (mut re, mut im) = (0f64, 0f64);
                for (k, v) in x.iter().enumerate() {
                    let i = (b * k) % N_FFT;
                    re += v * self.cos[i];
                    im -= v * self.sin[i];
                }
                let mag = ((re * re + im * im).sqrt()) as f32;
                *p = mag * mag;
            }
            for m in 0..MELS {
                let e: f32 = (0..BINS).map(|b| power[b] * self.mel[b * MELS + m]).sum();
                out[m * frames + t] = e.clamp(1e-9, 1e9).ln();
            }
        }
        (NdTensor::from_data([1, MELS, frames], out), frames as i32)
    }
}

#[derive(Debug)]
pub struct AsrError(pub String);
impl std::fmt::Display for AsrError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.0) }
}
impl std::error::Error for AsrError {}
fn err<E: std::fmt::Display>(e: E) -> AsrError { AsrError(e.to_string()) }

struct Graph { model: Model, inputs: Vec<NodeId>, outputs: Vec<NodeId> }

impl Graph {
    fn new(model: Model, inputs: &[&str], outputs: &[&str]) -> Result<Self, AsrError> {
        let id = |n: &&str| model.node_id(n).map_err(err);
        Ok(Self {
            inputs: inputs.iter().map(id).collect::<Result<_, _>>()?,
            outputs: outputs.iter().map(id).collect::<Result<_, _>>()?,
            model,
        })
    }
}

pub struct GigaAm { frontend: Frontend, encoder: Graph, decoder: Graph, joint: Graph, vocab: Vec<String> }

impl GigaAm {
    pub fn load(dir: &Path) -> Result<Self, AsrError> {
        let load = |name: &str| Model::load_file(dir.join(name)).map_err(|e| AsrError(format!("{name}: {e}")));
        let vocab = std::fs::read_to_string(dir.join("v4_rnnt_e2e_vocab.txt")).map_err(err)?;
        let mut words = Vec::with_capacity(BLANK + 1);
        for (i, line) in vocab.lines().filter(|l| !l.trim().is_empty()).enumerate() {
            let (word, idx) = line.rsplit_once(' ').ok_or_else(|| err("Invalid vocabulary"))?;
            if idx.trim().parse::<usize>().ok() != Some(i) { return Err(err("Token ID mismatch")); }
            words.push(word.replace('\u{2581}', " "));
        }
        if words.len() != BLANK + 1 || words[BLANK] != "<blk>" { return Err(err("Invalid vocabulary")); }
        Ok(Self {
            frontend: Frontend::new(),
            encoder: Graph::new(load("v4_rnnt_encoder.int8.onnx")?, &["audio_signal", "length"], &["encoded", "encoded_len"])?,
            decoder: Graph::new(load("v4_rnnt_e2e_decoder.int8.onnx")?, &["x", "h.1", "c.1"], &["dec", "h", "c"])?,
            joint: Graph::new(load("v4_rnnt_e2e_joint.int8.onnx")?, &["enc", "dec"], &["joint"])?,
            vocab: words,
        })
    }

    /// 16 kHz mono PCM16. Short input is padded to one second like the desktop.
    pub fn recognize(&self, pcm: &[i16]) -> Result<String, AsrError> {
        let (features, frames) = self.features(pcm)?;
        let (encoded, len) = self.encode(features, frames)?;
        self.decode(encoded.view(), len)
    }

    #[doc(hidden)]
    pub fn features(&self, pcm: &[i16]) -> Result<(NdTensor<f32, 3>, i32), AsrError> {
        let n = pcm.len().max(RATE);
        let mut signal = vec![0f32; n];
        for (d, s) in signal.iter_mut().zip(pcm) { *d = *s as f32 / 32768.0; }
        Ok(self.frontend.run(&signal))
    }

    #[doc(hidden)]
    pub fn encode(&self, features: NdTensor<f32, 3>, frames: i32) -> Result<(NdTensor<f32, 3>, usize), AsrError> {
        let e = &self.encoder;
        let enc = e.model.run(vec![(e.inputs[0], features.into()), (e.inputs[1], Tensor::from_data(&[1], vec![frames]).into())], &e.outputs, None).map_err(err)?;
        let mut enc = enc.into_iter();
        let encoded: NdTensor<f32, 3> = enc.next().unwrap().try_into().map_err(err)?;
        let len_t: Tensor<i32> = enc.next().unwrap().try_into().map_err(err)?;
        let len = len_t.to_vec()[0] as usize;
        let [_, dim, frames] = encoded.shape();
        if dim != 768 || len > frames { return Err(err("Unexpected encoder shape")); }
        Ok((encoded, len))
    }

    #[doc(hidden)]
    pub fn decode(&self, encoded: rten_tensor::NdTensorView<f32, 3>, len: usize) -> Result<String, AsrError> {
        let (d, j) = (&self.decoder, &self.joint);
        let mut token = BLANK;
        let mut h = Tensor::<f32>::zeros(&[1, 1, 320]);
        let mut c = Tensor::<f32>::zeros(&[1, 1, 320]);
        let mut pred = Tensor::<f32>::zeros(&[1, 320, 1]);
        let mut update = true;
        let mut text = String::new();
        for t in 0..len {
            let frame: Vec<f32> = (0..768).map(|i| encoded[[0, i, t]]).collect();
            let frame = Tensor::from_data(&[1, 768, 1], frame);
            for _ in 0..10 {
                if update {
                    let out = d.model.run(vec![
                        (d.inputs[0], Tensor::from_data(&[1, 1], vec![token as i32]).into()),
                        (d.inputs[1], h.view().into()),
                        (d.inputs[2], c.view().into()),
                    ], &d.outputs, None).map_err(err)?;
                    let mut out = out.into_iter();
                    let dec: Tensor<f32> = out.next().unwrap().try_into().map_err(err)?;
                    pred = Tensor::from_data(&[1, 320, 1], dec.to_vec());
                    h = out.next().unwrap().try_into().map_err(err)?;
                    c = out.next().unwrap().try_into().map_err(err)?;
                }
                let out = j.model.run(vec![(j.inputs[0], frame.view().into()), (j.inputs[1], pred.view().into())], &j.outputs, None).map_err(err)?;
                let logits: Tensor<f32> = out.into_iter().next().unwrap().try_into().map_err(err)?;
                let logits = logits.to_vec();
                token = logits.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map(|(i, _)| i).unwrap_or(BLANK);
                update = token != BLANK;
                if !update { break; }
                text.push_str(self.vocab.get(token).ok_or_else(|| err("Token out of range"))?);
            }
        }
        Ok(text.trim().to_string())
    }
}
