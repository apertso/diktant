//! Settings, Windows Credential Manager and DPAPI. Separate from the Python desktop.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{LocalFree, FILETIME};
use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN};
use windows_sys::Win32::Security::Credentials::{CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC};

pub const APP: &str = "Diktant Lite";
pub const DEFAULT_RELAY: &str = match option_env!("DIKTANT_RELAY_URL") { Some(u) => u, None => "" };

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub shortcut: String,
    pub device: String,
    pub use_azure: bool,
    pub azure_resource: String,
    /// "raw", "ollama" or "groq". Lite defaults to raw dictation.
    pub editor: String,
    pub bar: bool,
    pub dictionary: BTreeMap<String, String>,
    pub check_updates: bool,
    pub relay: String,
    /// Provider keys chosen for sync. Environment credentials are never synced.
    pub sync_groq: bool,
    pub skipped_build: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            shortcut: "Ctrl + Win".into(), device: "System default".into(), editor: "raw".into(), bar: true,
            use_azure: true, azure_resource: String::new(),
            dictionary: BTreeMap::new(), check_updates: true, relay: DEFAULT_RELAY.into(), sync_groq: false, skipped_build: 0,
        }
    }
}

fn env_dir(var: &str) -> PathBuf { PathBuf::from(std::env::var(var).unwrap_or_else(|_| ".".into())).join(APP) }

pub fn config_dir() -> PathBuf { env_dir("APPDATA") }
pub fn data_dir() -> PathBuf { env_dir("LOCALAPPDATA") }
pub fn model_dir() -> PathBuf { data_dir().join("models").join(diktant_core::models::revision()) }

fn write_atomic(path: &PathBuf, data: &[u8]) -> std::io::Result<()> {
    if let Some(p) = path.parent() { std::fs::create_dir_all(p)?; }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

impl Settings {
    pub fn azure(&self) -> Option<diktant_core::azure::Azure> {
        if !self.use_azure || self.azure_resource.is_empty() { return None; }
        diktant_core::azure::Azure::new(&self.azure_resource, read_secret("azure")?)
    }

    pub fn load() -> Settings {
        std::fs::read_to_string(config_dir().join("settings.json")).ok()
            .and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        let _ = write_atomic(&config_dir().join("settings.json"), serde_json::to_string_pretty(self).unwrap().as_bytes());
    }
}

pub fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }

fn target(name: &str) -> Vec<u16> { wide(&format!("{APP}/{name}")) }

pub fn read_secret(name: &str) -> Option<String> {
    unsafe {
        let mut cred: *mut CREDENTIALW = null_mut();
        if CredReadW(target(name).as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred) == 0 { return None; }
        let c = &*cred;
        let bytes = std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize);
        let units: Vec<u16> = bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        CredFree(cred as _);
        String::from_utf16(&units).ok().filter(|s| !s.is_empty())
    }
}

pub fn write_secret(name: &str, value: &str) -> bool {
    let t = target(name);
    let user = wide(APP);
    let mut blob: Vec<u8> = value.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let cred = CREDENTIALW {
        Flags: 0, Type: CRED_TYPE_GENERIC, TargetName: t.as_ptr() as _, Comment: null_mut(),
        LastWritten: FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 },
        CredentialBlobSize: blob.len() as u32, CredentialBlob: blob.as_mut_ptr(), Persist: CRED_PERSIST_LOCAL_MACHINE,
        AttributeCount: 0, Attributes: null_mut(), TargetAlias: null_mut(), UserName: user.as_ptr() as _,
    };
    unsafe { CredWriteW(&cred, 0) != 0 }
}

pub fn delete_secret(name: &str) { unsafe { CredDeleteW(target(name).as_ptr(), CRED_TYPE_GENERIC, 0); } }

/// Saved credential first, then the environment (never synced).
pub fn groq_key() -> Option<(String, bool)> {
    if let Some(k) = read_secret("groq") { return Some((k, true)); }
    std::env::var("GROQ_API_KEY").ok().filter(|k| !k.trim().is_empty()).map(|k| (k, false))
}

fn dpapi(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as _ };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
        let ok = if protect {
            CryptProtectData(&input, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        if ok == 0 { return None; }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as _);
        Some(v)
    }
}

fn sync_path() -> PathBuf { config_dir().join("sync.bin") }

pub fn load_sync() -> Option<String> {
    let data = std::fs::read(sync_path()).ok()?;
    String::from_utf8(dpapi(&data, false)?).ok()
}

pub fn save_sync(state: Option<&str>) {
    match state {
        Some(s) => if let Some(d) = dpapi(s.as_bytes(), true) { let _ = write_atomic(&sync_path(), &d); },
        None => { let _ = std::fs::remove_file(sync_path()); }
    }
}
