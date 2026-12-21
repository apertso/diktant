//! Replay WAV files (16 kHz mono PCM16) through the same segmentation as a live take.
//! cargo run --release --example transcribe -- <model-dir> <file.wav>...
use std::sync::Arc;
use std::time::Instant;

fn wav(path: &str) -> Vec<i16> {
    let b = std::fs::read(path).expect("read wav");
    let mut i = 12;
    while i + 8 <= b.len() {
        let n = u32::from_le_bytes(b[i + 4..i + 8].try_into().unwrap()) as usize;
        if &b[i..i + 4] == b"data" {
            return b[i + 8..(i + 8 + n).min(b.len())].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        }
        i += 8 + n + (n & 1);
    }
    panic!("{path}: no PCM data")
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = args.next().expect("model directory");
    let model = Arc::new(diktant_core::asr::GigaAm::load(std::path::Path::new(&dir)).expect("load"));
    model.recognize(&[0; 16000]).unwrap();
    for f in args {
        let pcm = wav(&f);
        let mut s = diktant_core::session::Session::new(Some(model.clone()), None);
        // Real-time pacing would only add waiting; segments are queued as they complete.
        let started = Instant::now();
        for frame in pcm.chunks(diktant_core::session::FRAME) { s.add(frame); }
        let fed = started.elapsed();
        let t = s.finish().unwrap();
        println!("{f}\t{:.1}s\tfeed {:?}\tafter stop {} ms\t{} segments\t{}", t.seconds, fed, t.finish_ms, t.segments, t.text);
    }
}
