//! Google authenticates the user and stores an encrypted file in appDataFolder.
//! Only the native credential store holds the refresh token and sync key.
mod data;
mod drive;
mod link;
pub use link::{GoogleLink, LinkPrompt};
pub use data::{AzureCredential, SyncData};
use data::Snapshot;
mod oauth;
pub use oauth::GoogleLogin;
#[cfg(test)]
mod tests;

use crate::{fail, sync::{key32, open, random, seal}, CoreError};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use drive::Drive;
use oauth::Client;
use ring::{digest, pbkdf2};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::Arc;

const AAD: &str = "diktant-google-drive-v1";
const DEVICE_AAD: &str = "diktant-google-drive-v3";
const DAMAGED: &str = "Invalid sync file. Your local settings are unchanged.";
const MAX_PLAINTEXT: usize = 512 * 1024;

#[derive(Serialize, Deserialize, PartialEq)]
struct Vault {
    version: u8,
    salt: String,
    ciphertext: String,
}

#[derive(Deserialize, Serialize)]
enum LegacyKey { Empty, Saved(String), Deleted }

fn derive(passphrase: &str, salt: &str) -> Result<[u8; 32], CoreError> {
    let salt = B64.decode(salt).ok().filter(|v| v.len() == 16).ok_or_else(|| fail(DAMAGED))?;
    let mut key = [0; 32];
    pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, NonZeroU32::new(600_000).unwrap(),
        &salt, passphrase.as_bytes(), &mut key);
    Ok(key)
}

impl Vault {
    fn encrypt(version: u8, key: &[u8; 32], salt: String, snapshot: &Snapshot) -> Result<Self, CoreError> {
        snapshot.data.validate()?;
        let plain = serde_json::to_vec(snapshot).unwrap();
        if plain.len() > MAX_PLAINTEXT { return Err(fail("Dictionary too large to sync.")); }
        let aad = if version == 3 { DEVICE_AAD } else { AAD };
        Ok(Self { version, salt, ciphertext: seal(key, aad, &plain) })
    }

    fn decrypt(&self, key: &[u8; 32]) -> Result<Snapshot, CoreError> {
        let aad = match self.version {
            1 | 2 => AAD,
            3 => DEVICE_AAD,
            _ => return Err(fail("Update Diktant to read this sync file.")),
        };
        let bytes = open(key, aad, &self.ciphertext).map_err(|_| fail(DAMAGED))?;
        let snapshot = match self.version {
            1 => {
                let mut old = Snapshot::default();
                match serde_json::from_slice(&bytes).map_err(|_| fail(DAMAGED))? {
                    LegacyKey::Empty => {}
                    LegacyKey::Saved(value) => old.data.groq = Some(value),
                    LegacyKey::Deleted => old.groq_deleted = true,
                }
                old
            }
            _ => serde_json::from_slice(&bytes).map_err(|_| fail(DAMAGED))?,
        };
        snapshot.data.validate()?;
        Ok(snapshot)
    }

    fn revision(&self) -> String {
        B64.encode(digest::digest(&digest::SHA256, self.ciphertext.as_bytes()))
    }
}

#[derive(uniffi::Object)]
pub struct GoogleAccount {
    client: Client,
    refresh: String,
    // Android supplies a short-lived token instead of a refresh token.
    token: Option<String>,
    email: String,
    file: Option<String>,
}

#[derive(Serialize, Deserialize)]
enum Edit { Save, Delete }

#[derive(Serialize, Deserialize)]
struct State {
    client: Client,
    refresh: String,
    email: String,
    file: String,
    key: String,
    salt: String,
    #[serde(default)]
    revision: String,
    pending: Option<Edit>,
    // Absent on Groq-only sessions. Never start automatic sync before consent.
    // The sealed snapshot also lets us recover missed edits after a restart.
    base: Option<Vault>,
}

#[derive(uniffi::Record)]
pub struct GoogleUpdate {
    pub state: String,
    pub data: SyncData,
    /// Both choices preserve unrelated changes. No upload until the user chooses.
    pub alternative: Option<SyncData>,
    pub conflicts: String,
    pub request: Option<Arc<GoogleLink>>,
}

impl State {
    fn decode(state: &str) -> Result<Self, CoreError> {
        serde_json::from_str(state).map_err(|_| fail("Invalid Google session. Sign out and sign in again."))
    }

    fn encode(&self) -> String { serde_json::to_string(self).unwrap() }

    fn result(mut self, vault: Vault, data: SyncData, alternative: Option<SyncData>, conflicts: String) -> GoogleUpdate {
        self.base = Some(vault);
        self.revision.clear();
        self.pending = None;
        GoogleUpdate { state: self.encode(), data, alternative, conflicts, request: None }
    }

    fn sync(mut self, drive: &Drive, local: SyncData) -> Result<GoogleUpdate, CoreError> {
        // The native host saves the random key *before* the first upload. If
        // the reply was lost, retry against the same file, never replace it.
        if self.file.is_empty() {
            if let Some(id) = drive.find()? {
                self.file = id;
            } else {
                let vault = Vault::encrypt(3, &key32(&self.key)?, self.salt.clone(),
                    &Snapshot { data: local.clone(), ..Snapshot::default() })?;
                self.file = drive.create(&vault)?;
                return Ok(self.result(vault, local, None, String::new()));
            }
        }
        let (vault, tag) = drive.read(&self.file)?;
        let mut update = self.reconcile(drive, local, vault, tag)?;
        if update.alternative.is_none() {
            // A problem with device linking must not break ordinary sync.
            update.request = GoogleLink::incoming(drive, &update.state).ok().flatten();
        }
        Ok(update)
    }

    fn reconcile(self, drive: &Drive, local: SyncData, vault: Vault, etag: Option<String>) -> Result<GoogleUpdate, CoreError> {
        let key = key32(&self.key)?;
        if vault.salt != self.salt { return Err(fail("Sync file changed. Sign out and sign in again.")); }
        let remote = vault.decrypt(&key)?;
        let mut base = self.base.as_ref().map(|b| b.decrypt(&key)).transpose()?;
        let legacy_edit = base.is_none() && self.pending.is_some();
        if legacy_edit && vault.version == 1 && self.revision == vault.revision() {
            // Honor an explicit offline save or deletion queued by the old client.
            if matches!(self.pending, Some(Edit::Save)) && local.groq.is_none() {
                return Err(fail("Could not read the Groq key waiting to be synced."));
            }
            base = Some(vault.decrypt(&key)?);
        }
        let (mut data, mut alternative, mut conflicts) = remote.merge(base.as_ref().map(|b| &b.data), &local);
        if legacy_edit && base.is_none() && local.groq != remote.data.groq && !conflicts.contains("Groq key") {
            alternative.get_or_insert_with(|| data.clone()).groq = local.groq;
            data.groq = remote.data.groq.clone();
            if !conflicts.is_empty() { conflicts.push_str(", "); }
            conflicts.push_str("Groq key");
        }
        if alternative.is_some() {
            return Ok(self.result(vault, data, alternative, conflicts));
        }
        if vault.version >= 2 && remote.data == data {
            return Ok(self.result(vault, data, None, conflicts));
        }
        let next = Vault::encrypt(vault.version.max(2), &key, self.salt.clone(), &remote.updated(data.clone()))?;
        if etag.is_none() && drive.read(&self.file)?.0 != vault {
            return Err(fail("Settings changed on another device. Sync again."));
        }
        drive.update(&self.file, &next, etag)?;
        Ok(self.result(next, data, None, conflicts))
    }
}

#[uniffi::export]
impl GoogleAccount {
    /// Android signs in through Google Play services, which owns the refresh token.
    #[uniffi::constructor]
    pub fn from_token(token: String) -> Result<Arc<Self>, CoreError> {
        let drive = Drive::new(token.clone());
        let email = drive.email()?;
        let file = drive.find()?;
        Ok(Arc::new(Self { client: Client::default(), refresh: String::new(), token: Some(token), email, file }))
    }

    pub fn email(&self) -> String { self.email.clone() }
    pub fn existing(&self) -> bool { self.file.is_some() }

    /// Renew Google access without discarding the only trusted key.
    pub fn reconnect(&self, state: String) -> Result<String, CoreError> {
        let mut saved = State::decode(&state)?;
        if self.email != saved.email || (!saved.file.is_empty() && self.file.as_ref() != Some(&saved.file)) {
            return Err(fail("Choose the same Google account and sync file to reconnect."));
        }
        saved.client = self.client.clone();
        saved.refresh = self.refresh.clone();
        Ok(saved.encode())
    }

    /// Persist this state in native protected storage, then call google_sync.
    pub fn create(&self) -> Result<String, CoreError> {
        if self.existing() { return Err(fail("Use a trusted device to approve sync.")); }
        Ok(self.state(B64.encode(random::<16>()), B64.encode(random::<32>())).encode())
    }

    pub fn request(&self) -> Result<Arc<GoogleLink>, CoreError> {
        let drive = self.drive()?;
        let (vault, _) = drive.read(self.file.as_deref().ok_or_else(|| fail(DAMAGED))?)?;
        if !matches!(vault.version, 1..=3) { return Err(fail("Update Diktant to read this sync file.")); }
        GoogleLink::join(drive, self.state(vault.salt, String::new()), vault.version < 3)
    }

    /// Older vaults can still be recovered without a signed-in device.
    pub fn recover(&self, passphrase: String, local: SyncData) -> Result<GoogleUpdate, CoreError> {
        local.validate()?;
        let drive = self.drive()?;
        let (vault, tag) = drive.read(self.file.as_deref().ok_or_else(|| fail(DAMAGED))?)?;
        if !matches!(vault.version, 1 | 2) { return Err(fail("Use a trusted device to approve sync.")); }
        let key = derive(&passphrase, &vault.salt)?;
        vault.decrypt(&key).map_err(|_| fail("Wrong sync passphrase or damaged sync file. No settings changed."))?;
        self.state(vault.salt.clone(), B64.encode(key)).reconcile(&drive, local, vault, tag)
    }
}

impl GoogleAccount {
    fn drive(&self) -> Result<Drive, CoreError> {
        match &self.token {
            Some(token) => Ok(Drive::new(token.clone())),
            None => self.client.drive(&self.refresh),
        }
    }

    fn state(&self, salt: String, key: String) -> State {
        State {
            client: self.client.clone(), refresh: self.refresh.clone(), email: self.email.clone(),
            file: self.file.clone().unwrap_or_default(), key, salt,
            revision: String::new(), pending: None, base: None,
        }
    }
}

#[uniffi::export]
pub fn google_email(state: String) -> Result<String, CoreError> {
    Ok(State::decode(&state)?.email)
}

#[uniffi::export]
pub fn google_automatic(state: String) -> bool {
    State::decode(&state).is_ok_and(|s| s.file.is_empty() || s.base.is_some())
}

#[uniffi::export]
pub fn google_sync(state: String, local: SyncData) -> Result<GoogleUpdate, CoreError> {
    local.validate()?;
    let s = State::decode(&state)?;
    let drive = s.client.drive(&s.refresh)?;
    s.sync(&drive, local)
}

/// Sync a session created with `GoogleAccount::from_token`.
#[uniffi::export]
pub fn google_sync_token(state: String, token: String, local: SyncData) -> Result<GoogleUpdate, CoreError> {
    local.validate()?;
    State::decode(&state)?.sync(&Drive::new(token), local)
}

/// The phone edits only these fields. Carry the last synced desktop-only values
/// through, so a phone never reports a Groq key or preference as removed.
#[uniffi::export]
pub fn google_phone_data(state: Option<String>, azure: Option<AzureCredential>, use_azure: bool,
                         dictionary: HashMap<String, String>) -> Result<SyncData, CoreError> {
    let base = match state {
        Some(state) => {
            let s = State::decode(&state)?;
            let key = key32(&s.key)?;
            s.base.as_ref().map(|b| b.decrypt(&key)).transpose()?.unwrap_or_default().data
        }
        None => SyncData::default(),
    };
    Ok(SyncData { azure, use_azure, dictionary, ..base })
}
