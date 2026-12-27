//! GigaAM download, reuse and verification. The host chooses the directory.
use crate::{fail, CoreError};
use ring::digest::{Context, SHA256};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const MANIFEST: &str = include_str!("../assets/gigaam-v4.json");
const MARKER: &str = "diktant-ready.json";

#[derive(Deserialize)]
struct Manifest { repository: String, revision: String, files: BTreeMap<String, Entry> }

#[derive(Deserialize, Clone)]
pub struct Entry {
    pub bytes: u64,
    pub sha256: String,
    /// Files limited to some platforms are not needed by RTen.
    #[serde(default)]
    platforms: Option<Vec<String>>,
}

impl Entry {
    pub fn pinned(bytes: u64, sha256: String) -> Entry { Entry { bytes, sha256, platforms: None } }
}

fn manifest() -> Manifest { serde_json::from_str(MANIFEST).expect("valid gigaam-v4.json") }

pub fn revision() -> String { manifest().revision }

/// Speech weights required by the core, with expected size and digest.
pub fn required() -> Vec<(String, Entry)> {
    manifest().files.into_iter().filter(|(_, e)| e.platforms.is_none()).collect()
}

pub fn total_bytes() -> u64 { required().iter().map(|(_, e)| e.bytes).sum() }

/// Hugging Face snapshots used by the Python desktop and android/device.py.
pub fn default_candidates() -> Vec<String> {
    let m = manifest();
    let folder = format!("models--{}", m.repository.replace('/', "--"));
    let mut hubs = Vec::new();
    if let Ok(h) = std::env::var("HF_HUB_CACHE") { hubs.push(PathBuf::from(h)); }
    if let Ok(h) = std::env::var("HUGGINGFACE_HUB_CACHE") { hubs.push(PathBuf::from(h)); }
    if let Ok(h) = std::env::var("HF_HOME") { hubs.push(PathBuf::from(h).join("hub")); }
    let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME"));
    if let Ok(home) = home { hubs.push(PathBuf::from(home).join(".cache").join("huggingface").join("hub")); }
    hubs.into_iter().map(|h| h.join(&folder).join("snapshots").join(&m.revision).to_string_lossy().into_owned()).collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State { Ready, Missing { bytes: u64 } }

fn size(path: &Path) -> Option<u64> { fs::metadata(path).ok().filter(|m| m.is_file()).map(|m| m.len()) }

/// Fast check after a verified install: marker plus expected sizes.
pub fn status(dir: &Path) -> State {
    let marker = fs::read_to_string(dir.join(MARKER)).unwrap_or_default();
    let mut missing = 0;
    for (name, e) in required() {
        if size(&dir.join(&name)) != Some(e.bytes) { missing += e.bytes; }
    }
    if missing == 0 && marker.trim() == revision() { State::Ready } else { State::Missing { bytes: missing } }
}

/// Whether prepare would have to download a file, judging by size like status.
pub fn needs_download(dir: &Path, candidates: &[String]) -> bool {
    required().iter().any(|(name, e)| {
        size(&dir.join(name)) != Some(e.bytes) && !candidates.iter().any(|c| size(&Path::new(c).join(name)) == Some(e.bytes))
    })
}

fn digest_file(path: &Path, cancel: &AtomicBool) -> Result<String, CoreError> {
    let mut f = File::open(path)?;
    let mut ctx = Context::new(&SHA256);
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if cancel.load(Ordering::Relaxed) { return Err(CoreError::Cancelled); }
        let n = f.read(&mut buf)?;
        if n == 0 { break; }
        ctx.update(&buf[..n]);
    }
    Ok(crate::net::hex(ctx.finish().as_ref()))
}

pub fn verified(path: &Path, e: &Entry, cancel: &AtomicBool) -> Result<bool, CoreError> {
    if size(path) != Some(e.bytes) { return Ok(false); }
    Ok(digest_file(path, cancel)? == e.sha256)
}

pub trait Progress { fn progress(&self, done: u64, total: u64, file: &str); }

/// Reuse verified copies, download what is missing, then run inference.
/// Files are verified before they take their final name. A failed run leaves
/// any existing verified files in place, so retry resumes.
pub fn prepare(dir: &Path, candidates: &[String], progress: &dyn Progress, cancel: &AtomicBool) -> Result<(), CoreError> {
    fs::create_dir_all(dir)?;
    let files = required();
    let total: u64 = files.iter().map(|(_, e)| e.bytes).sum();
    let mut done = 0u64;
    let m = manifest();
    for (name, e) in &files {
        let target = dir.join(name);
        progress.progress(done, total, name);
        if verified(&target, e, cancel)? {
            done += e.bytes;
            continue;
        }
        let part = dir.join(format!("{name}.part"));
        let mut reused = false;
        for c in candidates {
            // Hugging Face caches use symlinks into blobs/. Link the real file.
            let source = Path::new(c).join(name);
            let source = fs::canonicalize(&source).unwrap_or(source);
            if source == target || !verified(&source, e, cancel)? { continue; }
            let _ = fs::remove_file(&part);
            // A hard link avoids a second 250 MB copy on the same volume.
            if fs::hard_link(&source, &part).is_err() { fs::copy(&source, &part)?; }
            if verified(&part, e, cancel)? { reused = true; break; }
        }
        if !reused {
            let url = format!("https://huggingface.co/{}/resolve/{}/{}", m.repository, m.revision, name);
            download(&url, &part, e, |n| progress.progress(done + n, total, name), cancel)?;
        }
        let _ = fs::remove_file(&target);
        fs::rename(&part, &target)?;
        done += e.bytes;
    }
    progress.progress(total, total, "");
    // Prove the graphs run before the host switches to them.
    let model = crate::asr::GigaAm::load(dir)?;
    model.recognize(&[0i16; crate::asr::RATE])?;
    fs::write(dir.join(MARKER), m.revision)?;
    Ok(())
}

/// Resumable download that hashes as it writes and refuses oversized bodies.
pub fn download(url: &str, part: &Path, e: &Entry, mut progress: impl FnMut(u64), cancel: &AtomicBool) -> Result<(), CoreError> {
    let mut have = size(part).unwrap_or(0);
    if have > e.bytes { fs::remove_file(part)?; have = 0; }
    let mut ctx = Context::new(&SHA256);
    if have > 0 {
        let mut f = File::open(part)?;
        let mut buf = vec![0u8; 1 << 20];
        let mut left = have;
        while left > 0 {
            let n = f.read(&mut buf[..(left.min(1 << 20)) as usize])?;
            if n == 0 { break; }
            ctx.update(&buf[..n]);
            left -= n as u64;
        }
    }
    if have < e.bytes {
        let agent = crate::net::download_agent();
        let mut req = agent.get(url);
        if have > 0 { req = req.header("Range", format!("bytes={have}-")); }
        let mut resp = req.call().map_err(|e| fail(format!("Download failed: {e}")))?;
        let status = resp.status().as_u16();
        let append = match status {
            206 => true,
            200 => { have = 0; ctx = Context::new(&SHA256); false }
            _ => return Err(fail(format!("Download failed: HTTP {status}"))),
        };
        let mut out = fs::OpenOptions::new().create(true).write(true).append(append).truncate(!append).open(part)?;
        let mut body = resp.body_mut().with_config().limit(e.bytes - have + 1).reader();
        let mut buf = vec![0u8; 1 << 16];
        loop {
            if cancel.load(Ordering::Relaxed) { return Err(CoreError::Cancelled); }
            let n = body.read(&mut buf).map_err(|e| fail(format!("Download interrupted: {e}")))?;
            if n == 0 { break; }
            have += n as u64;
            if have > e.bytes { drop(out); let _ = fs::remove_file(part); return Err(fail("Download larger than expected")); }
            out.write_all(&buf[..n])?;
            ctx.update(&buf[..n]);
            progress(have);
        }
        out.sync_all()?;
    }
    if have != e.bytes { return Err(fail("Download incomplete. Try again.")); }
    if crate::net::hex(ctx.finish().as_ref()) != e.sha256 {
        let _ = fs::remove_file(part);
        return Err(fail("Downloaded file failed verification"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_complete_copies_avoid_a_download() {
        let root = std::env::temp_dir().join(format!("diktant-models-{}", std::process::id()));
        let (dir, cache) = (root.join("models"), root.join("cache"));
        fs::create_dir_all(&dir).unwrap();
        // The usual Hugging Face locations are listed even when nothing is there.
        let candidates = vec![cache.to_string_lossy().into_owned()];
        assert!(needs_download(&dir, &candidates));
        fs::create_dir_all(&cache).unwrap();
        assert!(needs_download(&dir, &candidates));

        let files = required();
        let put = |folder: &Path, name: &str, bytes: u64| File::create(folder.join(name)).unwrap().set_len(bytes).unwrap();
        for (name, e) in &files { put(&cache, name, e.bytes); }
        assert!(!needs_download(&dir, &candidates));

        let (name, e) = &files[0];
        put(&cache, name, e.bytes - 1);
        assert!(needs_download(&dir, &candidates));
        put(&dir, name, e.bytes);
        assert!(!needs_download(&dir, &candidates));
        fs::remove_dir_all(&root).unwrap();
    }
}
