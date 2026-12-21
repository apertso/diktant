//! Optional end-to-end encrypted sync of selected provider keys.
//!
//! A random vault key encrypts records. Devices pair with a single-use
//! invitation whose secret never reaches the relay: the relay only sees its
//! hash. The joining device proves possession with an HMAC over its X25519
//! public key, and a trusted device approves it by wrapping the vault key for
//! that public key. Revocation rotates the vault key. Deleted records stay as
//! tombstones and stale writers get a conflict, so deletions are never undone.
//! Hosts store State in protected storage and decide which keys to push.
use crate::{fail, CoreError};
use base64::engine::general_purpose::{STANDARD as B64, URL_SAFE_NO_PAD as B64URL};
use base64::Engine as _;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305};
use ring::digest::{digest, SHA256};
use ring::rand::{SecureRandom, SystemRandom};
use ring::{hkdf, hmac};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;
use x25519_dalek::{x25519, X25519_BASEPOINT_BYTES};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct State {
    pub relay: String,
    pub group: String,
    pub device: String,
    pub token: String,
    pub name: String,
    secret: String,
    #[serde(default)]
    vault: Option<String>,
    #[serde(default)]
    pub epoch: u32,
    #[serde(default)]
    versions: BTreeMap<String, u32>,
    /// Outstanding invitation secrets created on this device.
    #[serde(default)]
    invites: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Device { pub id: String, pub name: String, pub approved: bool, pub verified: bool, pub current: bool }

/// value None means the key was deleted on another device.
#[derive(Debug, Clone, PartialEq)]
pub struct Change { pub name: String, pub value: Option<String> }

pub(crate) fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    SystemRandom::new().fill(&mut b).expect("system randomness");
    b
}

pub(crate) fn key32(b64: &str) -> Result<[u8; 32], CoreError> {
    B64.decode(b64).ok().and_then(|v| v.try_into().ok()).ok_or_else(|| fail("Invalid sync key"))
}

pub(crate) fn seal(key: &[u8; 32], aad: &str, plain: &[u8]) -> String {
    let k = LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, key).expect("key"));
    let nonce = random::<12>();
    let mut buf = plain.to_vec();
    k.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(aad.as_bytes()), &mut buf).expect("seal");
    let mut out = nonce.to_vec();
    out.extend(buf);
    B64.encode(out)
}

pub(crate) fn open(key: &[u8; 32], aad: &str, sealed: &str) -> Result<Vec<u8>, CoreError> {
    let data = B64.decode(sealed).map_err(|_| fail("Sync data damaged"))?;
    if data.len() < 12 + 16 { return Err(fail("Sync data damaged")); }
    let k = LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, key).expect("key"));
    let nonce = Nonce::try_assume_unique_for_key(&data[..12]).map_err(|_| fail("Sync data damaged"))?;
    let mut buf = data[12..].to_vec();
    let plain = k.open_in_place(nonce, Aad::from(aad.as_bytes()), &mut buf).map_err(|_| fail("Sync data failed verification"))?;
    Ok(plain.to_vec())
}

struct Len32;
impl hkdf::KeyType for Len32 { fn len(&self) -> usize { 32 } }

fn wrap_key(shared: &[u8; 32], salt: &[u8]) -> [u8; 32] {
    derive_key(shared, salt, b"diktant-wrap-v1")
}

pub(crate) fn derive_key(shared: &[u8], salt: &[u8], purpose: &[u8]) -> [u8; 32] {
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(shared);
    let mut out = [0u8; 32];
    prk.expand(&[purpose], Len32).expect("hkdf").fill(&mut out).expect("hkdf");
    out
}

/// Encrypt the vault key to a device's X25519 public key.
fn wrap(vault: &[u8; 32], their_public: &[u8; 32], aad: &str) -> Result<String, CoreError> {
    let eph = random::<32>();
    let eph_pub = x25519(eph, X25519_BASEPOINT_BYTES);
    let shared = x25519(eph, *their_public);
    if shared == [0u8; 32] { return Err(fail("Invalid device key")); }
    let key = wrap_key(&shared, &[eph_pub.as_slice(), their_public.as_slice()].concat());
    Ok(format!("{}.{}", B64.encode(eph_pub), seal(&key, aad, vault)))
}

fn unwrap(wrapped: &str, secret: &[u8; 32], aad: &str) -> Result<[u8; 32], CoreError> {
    let (eph, sealed) = wrapped.split_once('.').ok_or_else(|| fail("Sync data damaged"))?;
    let eph_pub = key32(eph)?;
    let mine = x25519(*secret, X25519_BASEPOINT_BYTES);
    let shared = x25519(*secret, eph_pub);
    let key = wrap_key(&shared, &[eph_pub.as_slice(), mine.as_slice()].concat());
    open(&key, aad, sealed)?.try_into().map_err(|_| fail("Sync data damaged"))
}

fn invite_id(secret: &[u8]) -> String {
    crate::net::hex(digest(&SHA256, &[b"diktant-invite-v1\0".as_slice(), secret].concat()).as_ref())
}

fn proof_message(public: &str, name: &str) -> Vec<u8> { format!("diktant-join-v1\0{public}\0{name}").into_bytes() }

fn record_aad(group: &str, name: &str, version: u32, epoch: u32) -> String { format!("record\0{group}\0{name}\0{version}\0{epoch}") }

fn wrap_aad(group: &str, device: &str, epoch: u32) -> String { format!("vault\0{group}\0{device}\0{epoch}") }

fn call(state_relay: &str, method: &str, path: &str, auth: Option<(&str, &str)>, body: Option<Value>) -> Result<Value, CoreError> {
    let agent = crate::net::agent(Duration::from_secs(15));
    let url = format!("{}{}", state_relay.trim_end_matches('/'), path);
    if !(url.starts_with("https://") || url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost")) {
        return Err(fail("Sync relay must use HTTPS"));
    }
    let bearer = auth.map(|(d, t)| format!("Bearer {d}.{t}"));
    let resp = match (method, body) {
        ("GET", _) => { let mut r = agent.get(&url); if let Some(b) = &bearer { r = r.header("Authorization", b); } r.call() }
        ("DELETE", _) => { let mut r = agent.delete(&url); if let Some(b) = &bearer { r = r.header("Authorization", b); } r.call() }
        (m, body) => {
            let mut r = if m == "PUT" { agent.put(&url) } else { agent.post(&url) };
            r = r.header("Content-Type", "application/json");
            if let Some(b) = &bearer { r = r.header("Authorization", b); }
            r.send(body.unwrap_or(json!({})).to_string())
        }
    };
    let mut resp = resp.map_err(|_| fail("Sync relay unavailable. Keys stay on this device."))?;
    let status = resp.status().as_u16();
    let text = resp.body_mut().with_config().limit(1 << 20).read_to_string().unwrap_or_default();
    match status {
        200 => serde_json::from_str(&text).map_err(|_| fail("Invalid relay reply")),
        401 | 403 => Err(fail("This device is no longer paired")),
        404 => Err(fail("Invitation or device not found")),
        409 => Err(fail("Changed on another device. Sync again.")),
        410 => Err(fail("Invitation expired or already used")),
        _ => Err(fail(format!("Sync relay error {status}"))),
    }
}

fn s(v: &Value, k: &str) -> String { v.get(k).and_then(Value::as_str).unwrap_or_default().to_string() }

impl State {
    pub fn to_json(&self) -> String { serde_json::to_string(self).expect("state") }

    pub fn from_json(s: &str) -> Result<State, CoreError> { serde_json::from_str(s).map_err(|_| fail("Sync state damaged")) }

    fn auth(&self) -> Option<(&str, &str)> { Some((&self.device, &self.token)) }

    fn public(&self) -> Result<String, CoreError> { Ok(B64.encode(x25519(key32(&self.secret)?, X25519_BASEPOINT_BYTES))) }

    pub fn paired(&self) -> bool { self.vault.is_some() }

    /// Start a new sync group on this device.
    pub fn create(relay: &str, name: &str) -> Result<State, CoreError> {
        let mut st = State { relay: relay.trim_end_matches('/').into(), name: name.into(), secret: B64.encode(random::<32>()), ..Default::default() };
        let r = call(&st.relay, "POST", "/v1/groups", None, Some(json!({"name": name, "public_key": st.public()?})))?;
        st.group = s(&r, "group");
        st.device = s(&r, "device");
        st.token = s(&r, "token");
        st.vault = Some(B64.encode(random::<32>()));
        st.epoch = r.get("epoch").and_then(Value::as_u64).unwrap_or(1) as u32;
        Ok(st)
    }

    /// Single-use invitation for QR or manual entry: "<relay>#<secret>".
    pub fn invite(&mut self) -> Result<String, CoreError> {
        let secret = random::<32>();
        call(&self.relay, "POST", "/v1/invites", self.auth(), Some(json!({"invite": invite_id(&secret)})))?;
        let code = B64URL.encode(secret);
        self.invites.push(code.clone());
        if self.invites.len() > 8 { self.invites.remove(0); }
        Ok(format!("{}#{}", self.relay, code))
    }

    /// Join with an invitation. The device waits for approval on a trusted device.
    pub fn join(invitation: &str, name: &str) -> Result<State, CoreError> {
        let (relay, code) = invitation.trim().rsplit_once('#').ok_or_else(|| fail("Invalid invitation"))?;
        let secret = B64URL.decode(code).ok().filter(|s| s.len() == 32).ok_or_else(|| fail("Invalid invitation"))?;
        let mut st = State { relay: relay.trim_end_matches('/').into(), name: name.into(), secret: B64.encode(random::<32>()), ..Default::default() };
        let public = st.public()?;
        let proof = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, &secret), &proof_message(&public, name));
        let r = call(&st.relay, "POST", "/v1/join", None, Some(json!({
            "invite": invite_id(&secret), "name": name, "public_key": public, "proof": B64.encode(proof.as_ref()),
        })))?;
        st.group = s(&r, "group");
        st.device = s(&r, "device");
        st.token = s(&r, "token");
        Ok(st)
    }

    fn verify_proof(&self, d: &Value) -> Option<String> {
        let proof = B64.decode(s(d, "proof")).ok()?;
        let msg = proof_message(&s(d, "public_key"), &s(d, "name"));
        self.invites.iter().find(|code| {
            B64URL.decode(code).map(|secret| hmac::verify(&hmac::Key::new(hmac::HMAC_SHA256, &secret), &msg, &proof).is_ok()).unwrap_or(false)
        }).cloned()
    }

    pub fn devices(&self) -> Result<Vec<Device>, CoreError> {
        let r = call(&self.relay, "GET", "/v1/devices", self.auth(), None)?;
        Ok(r["devices"].as_array().cloned().unwrap_or_default().iter().map(|d| Device {
            id: s(d, "id"), name: s(d, "name"),
            approved: d["approved"].as_bool().unwrap_or(false),
            verified: d["approved"].as_bool().unwrap_or(false) || self.verify_proof(d).is_some(),
            current: s(d, "id") == self.device,
        }).collect())
    }

    /// Approve a pending device that proved it holds one of this device's invitations.
    pub fn approve(&mut self, id: &str) -> Result<(), CoreError> {
        let vault = key32(self.vault.as_deref().ok_or_else(|| fail("Not paired"))?)?;
        let r = call(&self.relay, "GET", "/v1/devices", self.auth(), None)?;
        let list = r["devices"].as_array().cloned().unwrap_or_default();
        let d = list.iter().find(|d| s(d, "id") == id).ok_or_else(|| fail("Device not found"))?;
        let code = self.verify_proof(d).ok_or_else(|| fail("Device did not use an invitation from this device"))?;
        let wrapped = wrap(&vault, &key32(&s(d, "public_key"))?, &wrap_aad(&self.group, id, self.epoch))?;
        call(&self.relay, "POST", &format!("/v1/devices/{id}/approve"), self.auth(), Some(json!({"wrapped": wrapped, "epoch": self.epoch})))?;
        self.invites.retain(|c| *c != code);
        Ok(())
    }

    fn refresh_vault(&mut self) -> Result<(), CoreError> {
        let me = call(&self.relay, "GET", "/v1/me", self.auth(), None)?;
        let epoch = me["epoch"].as_u64().unwrap_or(0) as u32;
        if me["approved"].as_bool() != Some(true) { return Ok(()); }
        if self.vault.is_none() || epoch != self.epoch {
            let vault = unwrap(&s(&me, "wrapped"), &key32(&self.secret)?, &wrap_aad(&self.group, &self.device, epoch))?;
            self.vault = Some(B64.encode(vault));
            self.epoch = epoch;
        }
        Ok(())
    }

    /// Fetch remote changes. Returns keys to store or delete locally.
    pub fn pull(&mut self) -> Result<Vec<Change>, CoreError> {
        self.refresh_vault()?;
        let Some(vault) = self.vault.as_deref().map(key32).transpose()? else { return Ok(Vec::new()) };
        let r = call(&self.relay, "GET", "/v1/records", self.auth(), None)?;
        let mut changes = Vec::new();
        for rec in r["records"].as_array().cloned().unwrap_or_default() {
            let name = s(&rec, "name");
            let version = rec["version"].as_u64().unwrap_or(0) as u32;
            if self.versions.get(&name) == Some(&version) { continue; }
            let value = if rec["deleted"].as_bool() == Some(true) { None } else {
                let epoch = rec["epoch"].as_u64().unwrap_or(0) as u32;
                let plain = open(&vault, &record_aad(&self.group, &name, version, epoch), &s(&rec, "ciphertext"))?;
                Some(String::from_utf8(plain).map_err(|_| fail("Sync data damaged"))?)
            };
            self.versions.insert(name.clone(), version);
            changes.push(Change { name, value });
        }
        Ok(changes)
    }

    /// Upload a selected key, or delete it with None. Conflicts require a pull first.
    pub fn push(&mut self, name: &str, value: Option<&str>) -> Result<(), CoreError> {
        let vault = key32(self.vault.as_deref().ok_or_else(|| fail("Waiting for approval"))?)?;
        let base = self.versions.get(name).copied().unwrap_or(0);
        let version = base + 1;
        let ciphertext = value.map(|v| seal(&vault, &record_aad(&self.group, name, version, self.epoch), v.as_bytes())).unwrap_or_default();
        call(&self.relay, "PUT", &format!("/v1/records/{name}"), self.auth(), Some(json!({
            "base": base, "epoch": self.epoch, "deleted": value.is_none(), "ciphertext": ciphertext,
        })))?;
        self.versions.insert(name.to_string(), version);
        Ok(())
    }

    /// Replace the vault key and re-encrypt every live record for the remaining devices.
    pub fn rotate(&mut self) -> Result<(), CoreError> {
        let old = key32(self.vault.as_deref().ok_or_else(|| fail("Not paired"))?)?;
        let new = random::<32>();
        let epoch = self.epoch + 1;
        let records = call(&self.relay, "GET", "/v1/records", self.auth(), None)?;
        let mut out = Vec::new();
        for rec in records["records"].as_array().cloned().unwrap_or_default() {
            if rec["deleted"].as_bool() == Some(true) { continue; }
            let (name, version) = (s(&rec, "name"), rec["version"].as_u64().unwrap_or(0) as u32);
            let plain = open(&old, &record_aad(&self.group, &name, version, rec["epoch"].as_u64().unwrap_or(0) as u32), &s(&rec, "ciphertext"))?;
            out.push(json!({"name": name, "version": version, "ciphertext": seal(&new, &record_aad(&self.group, &name, version, epoch), &plain)}));
        }
        let devices = call(&self.relay, "GET", "/v1/devices", self.auth(), None)?;
        let mut wrapped = serde_json::Map::new();
        for d in devices["devices"].as_array().cloned().unwrap_or_default() {
            if d["approved"].as_bool() != Some(true) { continue; }
            let id = s(&d, "id");
            wrapped.insert(id.clone(), json!(wrap(&new, &key32(&s(&d, "public_key"))?, &wrap_aad(&self.group, &id, epoch))?));
        }
        call(&self.relay, "POST", "/v1/rotate", self.auth(), Some(json!({"epoch": epoch, "wrapped": wrapped, "records": out})))?;
        self.vault = Some(B64.encode(new));
        self.epoch = epoch;
        Ok(())
    }

    /// Remove another device and rotate so it cannot read later changes.
    pub fn revoke(&mut self, id: &str) -> Result<(), CoreError> {
        call(&self.relay, "DELETE", &format!("/v1/devices/{id}"), self.auth(), None)?;
        self.rotate()
    }

    /// Leave the group. Local keys stay on this device.
    pub fn leave(&self) -> Result<(), CoreError> {
        call(&self.relay, "DELETE", &format!("/v1/devices/{}", self.device), self.auth(), None).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_roundtrip_and_binding() {
        let secret = random::<32>();
        let public = x25519(secret, X25519_BASEPOINT_BYTES);
        let vault = random::<32>();
        let w = wrap(&vault, &public, "a").unwrap();
        assert_eq!(unwrap(&w, &secret, "a").unwrap(), vault);
        assert!(unwrap(&w, &secret, "b").is_err());
        assert!(unwrap(&w, &random::<32>(), "a").is_err());
    }

    #[test]
    fn records_are_bound_to_version() {
        let k = random::<32>();
        let c = seal(&k, &record_aad("g", "groq", 2, 1), b"secret");
        assert_eq!(open(&k, &record_aad("g", "groq", 2, 1), &c).unwrap(), b"secret");
        assert!(open(&k, &record_aad("g", "groq", 3, 1), &c).is_err());
    }
}
