//! Signed release metadata and verified package downloads.
//! latest.json is signed with Ed25519; the public key is compiled in from
//! lite/update-key.pub. Hosts install the verified file with normal OS confirmation.
use crate::{fail, CoreError};
use base64::Engine as _;
use ring::digest::{Context, SHA256};
use ring::signature::{UnparsedPublicKey, ED25519};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Default metadata location; CI sets DIKTANT_UPDATE_URL to the repository's latest release.
pub const METADATA_URL: Option<&str> = option_env!("DIKTANT_UPDATE_URL");
pub const PUBLIC_KEY: &str = env!("DIKTANT_UPDATE_KEY");
/// Upper bound for any package, well above the CI limits.
const MAX_PACKAGE: u64 = 64_000_000;

#[derive(Deserialize, Debug, Clone)]
pub struct Package { pub url: String, pub size: u64, pub sha256: String }

#[derive(Deserialize, Debug, Clone)]
pub struct Metadata {
    pub schema: u32,
    pub version: String,
    pub build: u32,
    #[serde(default)]
    pub notes: String,
    pub packages: BTreeMap<String, Package>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Update { pub version: String, pub build: u32, pub notes: String, pub url: String, pub size: u64, pub sha256: String }

pub fn parse_version(v: &str) -> Option<(u32, u32, u32)> {
    let mut it = v.split('.').map(|p| p.parse::<u32>().ok());
    let r = (it.next()??, it.next()??, it.next()??);
    if it.next().is_some() { return None; }
    Some(r)
}

pub fn verify_signature(data: &[u8], signature_b64: &str, public_key_b64: &str) -> Result<(), CoreError> {
    let b64 = base64::engine::general_purpose::STANDARD;
    let key = b64.decode(public_key_b64.trim()).map_err(|_| fail("Update key missing"))?;
    let sig = b64.decode(signature_b64.trim()).map_err(|_| fail("Invalid update signature"))?;
    if key.len() != 32 { return Err(fail("Update key missing")); }
    UnparsedPublicKey::new(&ED25519, key).verify(data, &sig).map_err(|_| fail("Update signature rejected"))
}

/// Verify, parse and select a strictly newer package for this platform.
pub fn evaluate(data: &[u8], signature: &str, public_key: &str, platform: &str, version: &str, build: u32) -> Result<Option<Update>, CoreError> {
    verify_signature(data, signature, public_key)?;
    let m: Metadata = serde_json::from_slice(data).map_err(|_| fail("Invalid update metadata"))?;
    if m.schema != 1 { return Ok(None); }
    let (Some(new), Some(cur)) = (parse_version(&m.version), parse_version(version)) else { return Err(fail("Invalid update version")) };
    // Reject downgrades and replays of the current release.
    if new < cur || m.build <= build { return Ok(None); }
    let Some(p) = m.packages.get(platform) else { return Ok(None) };
    if !p.url.starts_with("https://") || p.size == 0 || p.size > MAX_PACKAGE || p.sha256.len() != 64 {
        return Err(fail("Invalid update package"));
    }
    Ok(Some(Update { version: m.version, build: m.build, notes: m.notes, url: p.url.clone(), size: p.size, sha256: p.sha256.to_lowercase() }))
}

pub fn check(platform: &str, url: Option<&str>) -> Result<Option<Update>, CoreError> {
    let url = url.or(METADATA_URL).filter(|_| !PUBLIC_KEY.is_empty()).ok_or_else(|| fail("Updates are not configured for this build"))?;
    let agent = crate::net::agent(Duration::from_secs(20));
    let fetch = |u: &str| -> Result<Vec<u8>, CoreError> {
        let mut r = agent.get(u).call().map_err(|e| fail(format!("Update check failed: {e}")))?;
        if r.status().as_u16() != 200 { return Err(fail(format!("Update check failed: HTTP {}", r.status().as_u16()))); }
        r.body_mut().with_config().limit(256 * 1024).read_to_vec().map_err(|e| fail(format!("Update check failed: {e}")))
    };
    let data = fetch(url)?;
    let sig = fetch(&format!("{url}.sig"))?;
    evaluate(&data, &String::from_utf8_lossy(&sig), PUBLIC_KEY, platform, crate::VERSION, crate::build_number())
}

/// Download to dest, enforcing the signed size and SHA-256 before the final rename.
pub fn download(update: &Update, dest: &Path, mut progress: impl FnMut(u64, u64), cancel: &AtomicBool) -> Result<(), CoreError> {
    let part = dest.with_extension("part");
    let agent = crate::net::download_agent();
    let mut resp = agent.get(&update.url).call().map_err(|e| fail(format!("Download failed: {e}")))?;
    if resp.status().as_u16() != 200 { return Err(fail(format!("Download failed: HTTP {}", resp.status().as_u16()))); }
    let mut out = fs::File::create(&part)?;
    let mut body = resp.body_mut().with_config().limit(update.size + 1).reader();
    let mut ctx = Context::new(&SHA256);
    let mut have = 0u64;
    let mut buf = vec![0u8; 1 << 16];
    let result = (|| {
        loop {
            if cancel.load(Ordering::Relaxed) { return Err(CoreError::Cancelled); }
            let n = body.read(&mut buf).map_err(|e| fail(format!("Download interrupted: {e}")))?;
            if n == 0 { break; }
            have += n as u64;
            if have > update.size { return Err(fail("Update larger than signed size")); }
            out.write_all(&buf[..n])?;
            ctx.update(&buf[..n]);
            progress(have, update.size);
        }
        out.sync_all()?;
        if have != update.size { return Err(fail("Update incomplete")); }
        if crate::net::hex(ctx.finish().as_ref()) != update.sha256 { return Err(fail("Update failed verification")); }
        Ok(())
    })();
    drop(out);
    match result {
        Ok(()) => { let _ = fs::remove_file(dest); fs::rename(&part, dest)?; Ok(()) }
        Err(e) => { let _ = fs::remove_file(&part); Err(e) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    fn signed(json: &str) -> (Vec<u8>, String, String) {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let b64 = base64::engine::general_purpose::STANDARD;
        (json.as_bytes().to_vec(), b64.encode(pair.sign(json.as_bytes())), b64.encode(pair.public_key().as_ref()))
    }

    const META: &str = r#"{"schema":1,"version":"0.4.0","build":9,"notes":"Fixes","packages":{"windows":{"url":"https://example.com/a.exe","size":10,"sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}}"#;

    #[test]
    fn accepts_signed_newer_release() {
        let (d, s, k) = signed(META);
        let u = evaluate(&d, &s, &k, "windows", "0.3.0", 5).unwrap().unwrap();
        assert_eq!((u.version.as_str(), u.build, u.size), ("0.4.0", 9, 10));
        assert_eq!(evaluate(&d, &s, &k, "macos", "0.3.0", 5).unwrap(), None);
    }

    #[test]
    fn rejects_downgrade_tampering_and_other_keys() {
        let (d, s, k) = signed(META);
        assert_eq!(evaluate(&d, &s, &k, "windows", "0.4.0", 9).unwrap(), None);
        assert_eq!(evaluate(&d, &s, &k, "windows", "0.5.0", 5).unwrap(), None);
        let mut t = d.clone();
        t[20] ^= 1;
        assert!(evaluate(&t, &s, &k, "windows", "0.3.0", 5).is_err());
        let (_, _, other) = signed(META);
        assert!(evaluate(&d, &s, &other, "windows", "0.3.0", 5).is_err());
    }
}
