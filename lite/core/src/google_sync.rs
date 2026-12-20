//! Google authenticates the user and stores an encrypted file in appDataFolder.
//! Only the native credential store holds the refresh token and derived key.
mod data;
mod drive;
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
use std::num::NonZeroU32;

const AAD: &str = "diktant-google-drive-v1";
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
    fn encrypt(key: &[u8; 32], salt: String, snapshot: &Snapshot) -> Result<Self, CoreError> {
        snapshot.data.validate()?;
        let plain = serde_json::to_vec(snapshot).unwrap();
        if plain.len() > MAX_PLAINTEXT { return Err(fail("Dictionary too large to sync.")); }
        Ok(Self { version: 2, salt, ciphertext: seal(key, AAD, &plain) })
    }

    fn decrypt(&self, key: &[u8; 32]) -> Result<Snapshot, CoreError> {
        let bytes = open(key, AAD, &self.ciphertext)
            .map_err(|_| fail("Wrong sync passphrase or damaged sync file. No settings changed."))?;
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
            2 => serde_json::from_slice(&bytes).map_err(|_| fail(DAMAGED))?,
            _ => return Err(fail("Update Diktant to read this sync file.")),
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
        GoogleUpdate { state: self.encode(), data, alternative, conflicts }
    }

    fn reconcile(self, drive: &Drive, local: SyncData, vault: Vault, etag: Option<String>) -> Result<GoogleUpdate, CoreError> {
        let key = key32(&self.key)?;
        if vault.salt != self.salt { return Err(fail("Sync file changed. Sign out and unlock it again.")); }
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
        if vault.version == 2 && remote.data == data {
            return Ok(self.result(vault, data, None, conflicts));
        }
        let next = Vault::encrypt(&key, self.salt.clone(), &remote.updated(data.clone()))?;
        if etag.is_none() && drive.read(&self.file)?.0 != vault {
            return Err(fail("Settings changed on another computer. Sync again."));
        }
        drive.update(&self.file, &next, etag)?;
        Ok(self.result(next, data, None, conflicts))
    }
}

#[uniffi::export]
impl GoogleAccount {
    pub fn email(&self) -> String { self.email.clone() }
    pub fn existing(&self) -> bool { self.file.is_some() }

    pub fn unlock(&self, passphrase: String, confirmation: String, local: SyncData) -> Result<GoogleUpdate, CoreError> {
        local.validate()?;
        if !self.existing() {
            if passphrase.trim().chars().count() < 12 { return Err(fail("Choose a sync passphrase of at least 12 characters.")); }
            if passphrase != confirmation { return Err(fail("The passphrases don't match.")); }
        } else if passphrase.is_empty() {
            return Err(fail("Enter your sync passphrase."));
        }
        let drive = self.client.drive(&self.refresh)?;
        let existing = self.file.as_deref().map(|id| drive.read(id)).transpose()?;
        let salt = existing.as_ref().map(|(v, _)| v.salt.clone()).unwrap_or_else(|| B64.encode(random::<16>()));
        let key = derive(&passphrase, &salt)?;
        let mut state = State {
            client: self.client.clone(), refresh: self.refresh.clone(), email: self.email.clone(),
            file: self.file.clone().unwrap_or_default(), key: B64.encode(key), salt: salt.clone(),
            revision: String::new(), pending: None, base: None,
        };
        if let Some((vault, tag)) = existing {
            return state.reconcile(&drive, local, vault, tag);
        }
        let vault = Vault::encrypt(&key, salt, &Snapshot { data: local.clone(), ..Snapshot::default() })?;
        state.file = drive.create(&vault)?;
        Ok(state.result(vault, local, None, String::new()))
    }
}

#[uniffi::export]
pub fn google_email(state: String) -> Result<String, CoreError> {
    Ok(State::decode(&state)?.email)
}

#[uniffi::export]
pub fn google_automatic(state: String) -> bool {
    State::decode(&state).is_ok_and(|s| s.base.is_some())
}

#[uniffi::export]
pub fn google_sync(state: String, local: SyncData) -> Result<GoogleUpdate, CoreError> {
    local.validate()?;
    let s = State::decode(&state)?;
    let drive = s.client.drive(&s.refresh)?;
    let (vault, tag) = drive.read(&s.file)?;
    s.reconcile(&drive, local, vault, tag)
}
