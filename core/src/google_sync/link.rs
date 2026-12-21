//! One short-lived pairing at a time in a separate Drive file. Like Matrix
//! SAS, commit to the joining public key before the other device sends its
//! ephemeral public key. Both users must verify the same comparison number.
//! https://spec.matrix.org/latest/client-server-api/#short-authentication-string-sas-verification
use super::*;
use crate::sync::derive_key;
use ring::agreement::{agree_ephemeral, EphemeralPrivateKey, UnparsedPublicKey, X25519};
use ring::rand::SystemRandom;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const MAILBOX: &str = "diktant-device-link-v1.json";
const CHANGED: &str = "Device request changed or was cancelled. Request approval again.";
const EXPIRED: &str = "Device request expired. Request approval again.";
const TTL: u64 = 600;
type Public = [u8; 32];

fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() }

fn ephemeral() -> Result<(EphemeralPrivateKey, Public), CoreError> {
    let error = || fail("Could not create a device key. Try again.");
    let secret = EphemeralPrivateKey::generate(&X25519, &SystemRandom::new()).map_err(|_| error())?;
    let public = secret.compute_public_key().map_err(|_| error())?;
    Ok((secret, public.as_ref().try_into().map_err(|_| error())?))
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
enum Device { Windows, Mac, Android }

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct Request {
    file: String,
    salt: String,
    device: Device,
    expires: u64,
    commitment: String,
}

impl Request {
    fn commit(&self, guest: &Public) -> String {
        let bytes = serde_json::to_vec(&("diktant-link-v1", &self.file, &self.salt, &self.device, self.expires, guest)).unwrap();
        B64.encode(digest::digest(&digest::SHA256, &bytes))
    }

    fn live(&self) -> bool {
        let time = now();
        self.expires > time && self.expires <= time + TTL
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
enum Message {
    Request,
    Challenge(Public),
    Compare(Public, Public),
    Approved(Public, Public, String),
    Closed,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct Mail { request: Request, message: Message }

enum Phase {
    Review,
    Waiting,
    Compare { code: String, key: [u8; 32] },
    Finish { code: String, key: [u8; 32] },
    Approved(String),
    Closed,
}

struct Progress { mail: Mail, phase: Phase, secret: Option<EphemeralPrivateKey> }

#[derive(uniffi::Object)]
pub struct GoogleLink {
    drive: Drive,
    mailbox: String,
    state: String,
    guest: bool,
    legacy: bool,
    public: Public,
    progress: Mutex<Progress>,
}

#[derive(uniffi::Record)]
pub struct LinkPrompt {
    pub message: String,
    pub button: String,
    /// An unsolicited request must not pause automatic settings sync.
    pub review: bool,
    pub poll: bool,
    pub finish: bool,
    pub closed: bool,
    pub legacy: bool,
}

impl GoogleLink {
    pub(super) fn join(drive: Drive, state: State, legacy: bool) -> Result<Arc<Self>, CoreError> {
        let (secret, public) = ephemeral()?;
        let device = if cfg!(target_os = "android") { Device::Android }
            else if cfg!(target_os = "macos") { Device::Mac } else { Device::Windows };
        let mut request = Request {
            device, file: state.file.clone(), salt: state.salt.clone(), expires: now() + TTL, commitment: String::new(),
        };
        request.commitment = request.commit(&public);
        let mail = Mail { request, message: Message::Request };
        let mailbox = match drive.find_named(MAILBOX)? {
            Some(id) => {
                if id == state.file { return Err(fail(DAMAGED)); }
                let (_, tag) = drive.read_json::<Mail>(&id)?;
                drive.write_json(&id, &mail, tag)?;
                id
            }
            None => drive.create_named(MAILBOX, &mail)?,
        };
        Ok(Arc::new(Self {
            drive, mailbox, state: state.encode(), guest: true, legacy, public,
            progress: Mutex::new(Progress { mail, phase: Phase::Waiting, secret: Some(secret) }),
        }))
    }

    pub(super) fn incoming(drive: &Drive, state: &str) -> Result<Option<Arc<Self>>, CoreError> {
        let Some(mailbox) = drive.find_named(MAILBOX)? else { return Ok(None) };
        let (mail, _) = drive.read_json::<Mail>(&mailbox)?;
        let s = State::decode(state)?;
        if mail.message != Message::Request || !mail.request.live() || mail.request.file != s.file
            || mail.request.salt != s.salt || mailbox == s.file { return Ok(None); }
        key32(&mail.request.commitment)?;
        let (secret, public) = ephemeral()?;
        Ok(Some(Arc::new(Self {
            drive: drive.clone(), mailbox, state: state.to_owned(), guest: false, legacy: false, public,
            progress: Mutex::new(Progress { mail, phase: Phase::Review, secret: Some(secret) }),
        })))
    }

    fn compare(&self, p: &mut Progress, host: Public, guest: Public) -> Result<Phase, CoreError> {
        let request = &p.mail.request;
        if request.commit(&guest) != request.commitment { return Err(fail(CHANGED)); }
        let peer = UnparsedPublicKey::new(&X25519, if self.guest { host } else { guest });
        let transcript = serde_json::to_vec(&(request, host, guest)).unwrap();
        let secret = p.secret.take().ok_or_else(|| fail(CHANGED))?;
        let (key, sas) = agree_ephemeral(secret, &peer, |shared| (
            derive_key(shared, &transcript, b"diktant-link-v1/wrap"),
            derive_key(shared, &transcript, b"diktant-link-v1/compare"),
        )).map_err(|_| fail(CHANGED))?;
        // 39 bits as three groups of four digits, as in Matrix decimal SAS.
        let bits = u64::from_be_bytes(sas[..8].try_into().unwrap());
        let group = |shift: u32| 1000 + ((bits >> shift) & 8191);
        let code = format!("{} {} {}", group(51), group(38), group(25));
        Ok(Phase::Compare { code, key })
    }

    fn read(&self, p: &Progress) -> Result<(Message, Option<String>), CoreError> {
        let (mail, tag) = self.drive.read_json::<Mail>(&self.mailbox)?;
        if mail.request != p.mail.request { return Err(fail(CHANGED)); }
        if !mail.request.live() { return Err(fail(EXPIRED)); }
        Ok((mail.message, tag))
    }

    fn send(&self, p: &mut Progress, message: Message, tag: Option<String>) -> Result<(), CoreError> {
        if !p.mail.request.live() { return Err(fail(EXPIRED)); }
        if tag.is_none() && self.read(p)?.0 != p.mail.message { return Err(fail(CHANGED)); }
        p.mail.message = message;
        // The peer may have already replied by the time our write returns.
        self.drive.write_json(&self.mailbox, &p.mail, tag)
    }

    fn step(&self, p: &mut Progress, confirm: bool, message: Message, tag: Option<String>) -> Result<Phase, CoreError> {
        let public = self.public;
        // Only accept the next message in this exchange. In particular, never
        // change the host key once the committed public key has been revealed.
        if message == p.mail.message {
            match &p.phase {
                Phase::Review if confirm => {
                    self.send(p, Message::Challenge(public), tag)?;
                    return Ok(Phase::Waiting);
                }
                Phase::Compare { key, code } if confirm && !self.guest => {
                    let Message::Compare(host, guest) = message else { return Err(fail(CHANGED)) };
                    let vault_key = key32(&State::decode(&self.state)?.key)?;
                    let wrapped = seal(key, &p.mail.request.commitment, &vault_key);
                    let code = code.clone();
                    self.send(p, Message::Approved(host, guest, wrapped), tag)?;
                    return Ok(Phase::Approved(code));
                }
                _ => return Err(fail(CHANGED)),
            }
        }
        if confirm { return Err(fail(CHANGED)); }
        match (&p.phase, &p.mail.message, &message) {
            (Phase::Waiting, Message::Request, Message::Challenge(host)) if self.guest => {
                let phase = self.compare(p, *host, public)?;
                p.mail.message = Message::Challenge(*host);
                self.send(p, Message::Compare(*host, public), tag)?;
                Ok(phase)
            }
            (Phase::Waiting, Message::Challenge(expected), Message::Compare(host, guest))
                if !self.guest && host == expected => {
                let phase = self.compare(p, *host, *guest)?;
                p.mail.message = message;
                Ok(phase)
            }
            (Phase::Compare { code, key }, Message::Compare(a, b), Message::Approved(host, guest, wrapped))
                if self.guest && host == a && guest == b => {
                let bytes = open(key, &p.mail.request.commitment, wrapped)?;
                let key = bytes.try_into().map_err(|_| fail(CHANGED))?;
                p.mail.message = message;
                Ok(Phase::Finish { code: code.clone(), key })
            }
            _ => Err(fail(CHANGED)),
        }
    }
}

#[uniffi::export]
impl GoogleLink {
    pub fn expired(&self) -> bool {
        !self.progress.lock().unwrap().mail.request.live()
    }

    pub fn prompt(&self) -> LinkPrompt {
        let p = self.progress.lock().unwrap();
        let device = match p.mail.request.device {
            Device::Windows => "a Windows PC", Device::Mac => "a Mac", Device::Android => "an Android device",
        };
        let (message, button) = match &p.phase {
            Phase::Review => (format!("Sync request from {device}. Review only if you just signed in there."), "Review"),
            Phase::Waiting if self.guest => ("On a trusted device, open Settings → Google Drive sync and select Review. Try Sync now if needed.".into(), ""),
            Phase::Waiting => ("Connecting to the new device…".into(), ""),
            Phase::Compare { code, .. } if self.guest => (format!("{code}\nApprove on the trusted device only if both codes match."), ""),
            Phase::Compare { code, .. } => (format!("{code}\nAllow only if the new device shows the same code."), "Allow"),
            Phase::Finish { code, .. } => (format!("{code}\nConfirm the code matches your trusted device to start sync."), "Codes match"),
            Phase::Approved(code) => (format!("{code}\nApproved. Finish on the new device."), ""),
            Phase::Closed => ("Device request closed.".into(), ""),
        };
        LinkPrompt {
            review: matches!(p.phase, Phase::Review),
            message, button: button.into(), poll: matches!(p.phase, Phase::Waiting) || (self.guest && matches!(p.phase, Phase::Compare { .. })),
            finish: matches!(p.phase, Phase::Finish { .. }), closed: matches!(p.phase, Phase::Closed | Phase::Approved(_)), legacy: self.legacy,
        }
    }

    /// Run on a worker. Polling alone can never approve a device.
    pub fn advance(&self, confirm: bool) -> Result<(), CoreError> {
        let mut p = self.progress.lock().unwrap();
        let (message, tag) = self.read(&p)?;
        if !confirm && message == p.mail.message { return Ok(()); }
        match self.step(&mut p, confirm, message, tag) {
            Ok(phase) => { p.phase = phase; Ok(()) }
            Err(e) => { p.phase = Phase::Closed; Err(e) }
        }
    }

    pub fn cancel(&self) -> Result<(), CoreError> {
        let mut p = self.progress.lock().unwrap();
        p.phase = Phase::Closed;
        let (message, tag) = self.read(&p)?;
        if !self.guest && message != p.mail.message && !matches!((&p.mail.message, &message),
            (Message::Challenge(a), Message::Compare(b, _)) if a == b) {
            return Err(fail(CHANGED));
        }
        p.mail.message = message;
        self.send(&mut p, Message::Closed, tag)
    }

    /// Only called after explicit confirmation on the joining device. Until
    /// then, never merge or upload its local credentials, even after approval.
    pub fn finish(&self, local: SyncData) -> Result<GoogleUpdate, CoreError> {
        local.validate()?;
        let mut p = self.progress.lock().unwrap();
        let Phase::Finish { key, .. } = &p.phase else { return Err(fail(CHANGED)) };
        let mut state = State::decode(&self.state)?;
        state.key = B64.encode(key);
        let (message, tag) = self.read(&p)?;
        if message != p.mail.message { return Err(fail(CHANGED)); }
        let (vault, etag) = self.drive.read(&state.file)?;
        let update = state.reconcile(&self.drive, local, vault, etag)?;
        p.phase = Phase::Closed;
        let _ = self.send(&mut p, Message::Closed, tag);
        Ok(update)
    }
}
