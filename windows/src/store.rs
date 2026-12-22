//! Settings, Windows Credential Manager and DPAPI.
use serde::{Deserialize, Serialize};
use diktant_core::google_sync::{AzureCredential, SyncData};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{LocalFree, FILETIME};
use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN};
use windows_sys::Win32::Security::Credentials::{CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC};

pub const APP: &str = "Diktant";
pub const LEGACY_APP: &str = "Diktant Lite";

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub shortcut: String,
    pub device: String,
    pub use_azure: bool,
    pub cohere: bool, // Local offline preference. Sync still selects cloud vs offline.
    pub azure_resource: String,
    /// "raw", "ollama" or "groq". Diktant defaults to raw dictation.
    pub editor: String,
    pub bar: bool,
    /// Signals when Diktant starts and stops listening, and when a dictation fails. Never synced.
    pub sounds: bool,
    /// Edge the capsule is docked to and a point on its monitor. Never synced.
    pub dock: String,
    pub dock_screen: Option<(i32, i32)>,
    pub dictionary: BTreeMap<String, String>,
    pub check_updates: bool,
    pub relay: String, // Retain the old relay preference without connecting to it.
    pub skipped_build: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            shortcut: "Ctrl + Win".into(), device: "System default".into(), editor: "raw".into(), bar: true, sounds: true,
            dock: "bottom".into(), dock_screen: None,
            use_azure: true, cohere: false, azure_resource: String::new(),
            dictionary: BTreeMap::new(), check_updates: true, relay: String::new(), skipped_build: 0,
        }
    }
}

fn env_dir(var: &str) -> PathBuf { PathBuf::from(std::env::var(var).unwrap_or_else(|_| ".".into())).join(APP) }

pub fn config_dir() -> PathBuf { env_dir("APPDATA") }
pub fn data_dir() -> PathBuf { env_dir("LOCALAPPDATA") }
pub fn model_dir() -> PathBuf { data_dir().join("models").join(diktant_core::models::revision()) }

// Move just this app's data. The original Python desktop may already have a
// Recordings folder under Diktant, and the retired relay owned sync.bin.
fn move_missing(old: &Path, new: &Path, name: &str) -> std::io::Result<()> {
    let from = old.join(name);
    let to = new.join(name);
    if from.try_exists()? && !to.try_exists()? {
        std::fs::create_dir_all(new)?;
        std::fs::rename(from, to)?;
    }
    Ok(())
}

pub fn migrate_profile() -> Result<(), &'static str> {
    let config = config_dir();
    let old = config.with_file_name(LEGACY_APP);
    let data = data_dir();
    let old_data = data.with_file_name(LEGACY_APP);
    let error = "Could not move the existing Diktant profile.";
    let upgrading = old.is_dir() || old_data.is_dir();
    if !upgrading { return Ok(()); }
    if !config.join("settings.json").try_exists().map_err(|_| error)? {
        // Copy saved credentials only. Never import an environment key or
        // resurrect a removed key on subsequent launches.
        for name in ["azure", "groq"] {
            let old_target = wide(&format!("{LEGACY_APP}/{name}"));
            if let Some(value) = read_target(&old_target)? {
                if saved_secret(name)?.is_none() && !write_secret(name, &value) { return Err(error); }
                if saved_secret(name)?.as_deref() != Some(&value) { return Err(error); }
                unsafe { CredDeleteW(old_target.as_ptr(), CRED_TYPE_GENERIC, 0); }
            }
        }
        // settings.json completes the migration, even if a previous attempt
        // stopped after moving only some of the files.
        for name in ["google-client.json", "google-sync.bin", "settings.json"] {
            move_missing(&old, &config, name).map_err(|_| error)?;
        }
    }
    move_missing(&old_data, &data, "models").map_err(|_| error)?;
    for folder in [old, old_data] { let _ = std::fs::remove_dir(folder); }
    Ok(())
}

fn write_atomic(path: &PathBuf, data: &[u8]) -> std::io::Result<()> {
    if let Some(p) = path.parent() { std::fs::create_dir_all(p)?; }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

impl Settings {
    pub fn speech_index(&self) -> usize {
        if self.use_azure { 0 } else if self.cohere && cfg!(target_arch = "x86_64") { 2 } else { 1 }
    }

    pub fn recognition_name(&self) -> &'static str {
        if self.speech_index() == 2 { "Cohere Nano" }
        else if !self.use_azure { "GigaAM" }
        else if self.azure().is_some() { "Azure MAI 2.5 Clean" }
        else { "Azure (setup required)" }
    }

    pub fn azure(&self) -> Option<diktant_core::azure::Azure> {
        if !self.use_azure || self.azure_resource.is_empty() { return None; }
        diktant_core::azure::Azure::new(&self.azure_resource, read_secret("azure")?)
    }

    pub fn load() -> Settings {
        std::fs::read_to_string(config_dir().join("settings.json")).ok()
            .and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        let _ = self.persist();
    }

    fn persist(&self) -> bool {
        write_atomic(&config_dir().join("settings.json"), serde_json::to_string_pretty(self).unwrap().as_bytes()).is_ok()
    }

    pub fn sync_data(&self) -> Result<SyncData, &'static str> {
        let azure = saved_secret("azure")?.map(|key| AzureCredential { resource: self.azure_resource.clone(), key });
        if azure.is_none() && !self.azure_resource.is_empty() {
            return Err("Check your saved Azure credentials before syncing.");
        }
        Ok(SyncData {
            groq: saved_secret("groq")?, azure, editor: self.editor.clone(), use_azure: self.use_azure,
            bar: self.bar, check_updates: self.check_updates, dictionary: self.dictionary.clone().into_iter().collect(),
        })
    }

    fn set_portable(&mut self, data: &SyncData) {
        self.azure_resource = data.azure.as_ref().map(|a| a.resource.clone()).unwrap_or_default();
        self.use_azure = data.use_azure;
        self.editor = data.editor.clone();
        self.bar = data.bar;
        self.check_updates = data.check_updates;
        self.dictionary = data.dictionary.clone().into_iter().collect();
    }

    pub fn apply_sync(&mut self, before: &SyncData, data: &SyncData, state: &str) -> Result<(), &'static str> {
        if self.sync_data()? != *before { return Err("Local settings changed. Sync again."); }
        let save = |name, value: Option<&str>| match value {
            Some(key) => write_secret(name, key),
            None => delete_secret(name),
        };
        let groq = before.groq != data.groq;
        let azure = before.azure != data.azure;
        if groq && !save("groq", data.groq.as_deref()) {
            return Err("Could not save your Groq key to Windows Credential Manager.");
        }
        let credentials_ok = !azure || save("azure", data.azure.as_ref().map(|a| a.key.as_str()));
        self.set_portable(data);
        if credentials_ok && (data == before || self.persist()) && save_sync(Some(state)) { return Ok(()); }
        self.set_portable(before);
        if groq { save("groq", before.groq.as_deref()); }
        if azure && credentials_ok { save("azure", before.azure.as_ref().map(|a| a.key.as_str())); }
        if data != before { self.persist(); }
        Err("Could not save synced settings on this PC. Check your credentials and retry.")
    }
}

pub fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }

// The earlier Python client used Diktant/Groq and Diktant/Azure.
fn target(name: &str) -> Vec<u16> { wide(&format!("{APP}/Desktop/{name}")) }

pub fn read_secret(name: &str) -> Option<String> {
    saved_secret(name).ok().flatten()
}

fn saved_secret(name: &str) -> Result<Option<String>, &'static str> {
    read_target(&target(name))
}

fn read_target(target: &[u16]) -> Result<Option<String>, &'static str> {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_NOT_FOUND};
    unsafe {
        let mut cred: *mut CREDENTIALW = null_mut();
        if CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred) == 0 {
            return if GetLastError() == ERROR_NOT_FOUND { Ok(None) } else { Err("Windows Credential Manager is unavailable.") };
        }
        let c = &*cred;
        let bytes = std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize);
        let units: Vec<u16> = bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        CredFree(cred as _);
        String::from_utf16(&units).ok().filter(|s| !s.is_empty()).map(Some).ok_or("Could not read the saved key.")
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

pub fn delete_secret(name: &str) -> bool {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_NOT_FOUND};
    unsafe { CredDeleteW(target(name).as_ptr(), CRED_TYPE_GENERIC, 0) != 0 || GetLastError() == ERROR_NOT_FOUND }
}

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

// Never load, overwrite or delete the old relay's sync.bin.
fn sync_path() -> PathBuf { config_dir().join("google-sync.bin") }

pub fn load_sync() -> Option<String> {
    let data = std::fs::read(sync_path()).ok()?;
    String::from_utf8(dpapi(&data, false)?).ok()
}

pub fn save_sync(state: Option<&str>) -> bool {
    match state {
        Some(s) => dpapi(s.as_bytes(), true).is_some_and(|d| write_atomic(&sync_path(), &d).is_ok()),
        None => match std::fs::remove_file(sync_path()) {
            Ok(()) => true,
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrade_moves_only_missing_files_and_keeps_recordings() {
        let root = std::env::temp_dir().join(format!("diktant-profile-{}", std::process::id()));
        let old = root.join(LEGACY_APP);
        let new = root.join(APP);
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir_all(old.join("models")).unwrap();
        std::fs::create_dir_all(new.join("Recordings")).unwrap();
        std::fs::write(old.join("models/marker"), b"verified").unwrap();
        std::fs::write(old.join("settings.json"), b"previous").unwrap();
        std::fs::write(new.join("settings.json"), b"current").unwrap();
        std::fs::write(old.join("google-sync.bin"), b"protected").unwrap();
        std::fs::write(old.join("sync.bin"), b"untouched").unwrap();
        for _ in 0..2 {
            for name in ["models", "settings.json", "google-client.json", "google-sync.bin"] {
                move_missing(&old, &new, name).unwrap();
            }
        }
        assert_eq!(std::fs::read(new.join("settings.json")).unwrap(), b"current");
        assert_eq!(std::fs::read(new.join("google-sync.bin")).unwrap(), b"protected");
        assert_eq!(std::fs::read(new.join("models/marker")).unwrap(), b"verified");
        assert!(new.join("Recordings").is_dir() && old.join("sync.bin").is_file());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn portable_preferences_leave_device_settings_and_legacy_relay_alone() {
        let mut settings: Settings = serde_json::from_str(r#"{"sync_groq":true,"shortcut":"F8","device":"USB","dock":"left","relay":"old","skipped_build":12}"#).unwrap();
        let data = SyncData {
            groq: Some("example-groq".into()),
            azure: Some(AzureCredential { key: "example-azure".into(), resource: "test-resource".into() }),
            use_azure: false, editor: "ollama".into(), bar: false, check_updates: false,
            dictionary: [("one".into(), "один".into())].into(),
        };
        settings.set_portable(&data);
        assert_eq!(settings.shortcut, "F8");
        assert_eq!(settings.device, "USB");
        assert_eq!(settings.skipped_build, 12);
        assert_eq!(settings.dock, "left");
        assert_eq!(settings.relay, "old");
        assert_eq!(settings.azure_resource, "test-resource");
        assert_eq!(settings.editor, "ollama");
        assert_eq!(settings.dictionary["one"], "один");
        assert!(!settings.use_azure && !settings.check_updates && !settings.bar);
        let json = serde_json::to_string(&settings).unwrap();
        assert!(!json.contains("example-") && !json.contains("sync_groq"));
    }
}
