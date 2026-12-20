use super::*;
use std::cell::Cell;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;

thread_local! { static PORT: Cell<u16> = const { Cell::new(0) }; }
pub(super) fn endpoint(path: &str) -> String {
    format!("http://127.0.0.1:{}{path}", PORT.get())
}

const PASS: &str = "a local passphrase";
const FIRST: &str = "gsk_test_first";
const SECOND: &str = "gsk_test_next";

/// Exercise the actual browser callback, token exchange and Drive requests without a Google account.
fn sign_in() -> Arc<GoogleAccount> {
    let client = serde_json::from_str(r#"{"client_id":"test","client_secret":"desktop"}"#).unwrap();
    let login = GoogleLogin::start(client).unwrap();
    let url = login.url();
    let params: std::collections::HashMap<_,_> = form_urlencoded::parse(url.split_once('?').unwrap().1.as_bytes()).collect();
    let address = params["redirect_uri"].trim_start_matches("http://").trim_end_matches('/');
    let mut socket = TcpStream::connect(address).unwrap();
    write!(socket, "GET /?code=test%2Bcode&state={} HTTP/1.1\r\nHost: {address}\r\n\r\n", params["state"]).unwrap();
    login.finish().unwrap()
}

fn serve(listener: TcpListener, mut file: String) {
    for stream in listener.incoming() {
        let mut socket = stream.unwrap();
        let mut reader = BufReader::new(&socket);
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap() == 0 { break; }
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert_ne!(reader.read_line(&mut headers).unwrap(), 0);
        }
        let headers = headers.to_ascii_lowercase();
        let length = headers.lines().find_map(|s| s.strip_prefix("content-length: ")).unwrap_or("0").parse().unwrap();
        let mut body = vec![0u8; length];
        reader.read_exact(&mut body).unwrap();
        let body = String::from_utf8(body).unwrap();
        assert!(!body.contains("gsk_") && !body.contains(PASS) && !body.contains("private-resource") && !body.contains("private-word") && !body.contains("secret-azure"));
        if !line.starts_with("POST /token ") { assert!(headers.contains("authorization: bearer test-access")); }
        let reply = if line.starts_with("POST /token ") {
            if body.contains("grant_type=authorization_code") {
                assert!(body.contains("code=test%2Bcode") && body.contains("code_verifier="));
            } else { assert!(body.contains("refresh_token=offline")); }
            r#"{"access_token":"test-access","refresh_token":"offline"}"#
        } else if line.starts_with("GET /drive/v3/about?") {
            r#"{"user":{"emailAddress":"sample@example.com"}}"#
        } else if line.starts_with("GET /drive/v3/files?") {
            assert!(line.contains("spaces=appDataFolder"));
            if file.is_empty() { r#"{"files":[]}"# } else { r#"{"files":[{"id":"abc"}]}"# }
        } else if line.starts_with("POST /upload/drive/v3/files?uploadType=multipart") {
            assert!(file.is_empty() && body.contains(r#""parents":["appDataFolder"]"#));
            file = body.split("\r\n\r\n").nth(2).unwrap().lines().next().unwrap().into();
            r#"{"id":"abc"}"#
        } else if line.starts_with("GET /drive/v3/files/abc?alt=media ") {
            file.as_str()
        } else if line.starts_with("PATCH /upload/drive/v3/files/abc?uploadType=media") {
            assert!(headers.contains("if-match: \"test\""));
            file = body;
            r#"{"id":"abc"}"#
        } else { panic!("Unexpected request {line}") };
        write!(socket, "HTTP/1.1 200 OK\r\nETag: \"test\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
    }
}

#[test]
fn desktop_roundtrip_and_conflicts() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    PORT.set(addr.port());
    let server = thread::spawn(move || serve(listener, String::new()));
    let a = sign_in();
    assert!(!a.existing());
    let empty = SyncData::default();
    assert!(a.unlock(PASS.into(), "mismatch".into(), empty.clone()).is_err());
    assert!(a.unlock("too short".into(), "too short".into(), empty.clone()).is_err());
    let mut local = SyncData {
        groq: Some(FIRST.into()),
        azure: Some(AzureCredential { key: "secret-azure".into(), resource: "private-resource".into() }),
        use_azure: false, editor: "groq".into(), bar: false, check_updates: false,
        dictionary: [("private-word".into(), "Слово".into())].into(),
    };
    let first = a.unlock(PASS.into(), PASS.into(), local.clone()).unwrap();
    assert!(google_automatic(first.state.clone()));
    for value in [PASS, FIRST, "private-resource", "secret-azure", "private-word"] {
        assert!(!first.state.contains(value));
    }
    assert_eq!(google_email(first.state.clone()).unwrap(), "sample@example.com");
    let b = sign_in();
    assert!(b.existing());
    assert!(b.unlock("wrong passphrase".into(), String::new(), empty.clone()).is_err());
    let second = b.unlock(PASS.into(), String::new(), empty).unwrap();
    assert!(second.data == local && second.alternative.is_none());
    let mut other = second.data;
    other.groq = Some(SECOND.into());
    other.dictionary.insert("два".into(), "two".into());
    let updated = google_sync(second.state, other.clone()).unwrap();
    local.bar = true;
    local.dictionary.insert("one".into(), "один".into());
    let pull = google_sync(first.state.clone(), local.clone()).unwrap();
    assert!(pull.alternative.is_none() && pull.data.bar);
    assert_eq!(pull.data.groq.as_deref(), Some(SECOND));
    assert_eq!(pull.data.dictionary.len(), 3);
    other.azure = None;
    other.groq = None;
    other.dictionary.remove("private-word");
    let removed = google_sync(updated.state, other).unwrap();
    assert!(removed.data.groq.is_none() && removed.data.azure.is_none() && removed.data.bar);
    let stale = google_sync(first.state, local.clone()).unwrap();
    assert!(stale.data.groq.is_none() && stale.data.azure.is_none());
    assert_eq!(stale.data.dictionary.len(), 2);
    let rejoin = b.unlock(PASS.into(), String::new(), local).unwrap();
    assert!(rejoin.alternative.is_some() && rejoin.data.groq.is_none());
    assert!(rejoin.conflicts.contains("Azure") && rejoin.conflicts.contains("Groq"));
    let chosen = google_sync(rejoin.state, rejoin.alternative.unwrap()).unwrap();
    assert!(chosen.alternative.is_none() && chosen.data.azure.is_some());
    drop(TcpStream::connect(addr).unwrap());
    server.join().unwrap();
}

#[test]
fn upgrades_a_real_v1_file_and_preserves_a_queued_change() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    PORT.set(addr.port());
    let salt = B64.encode(random::<16>());
    let key = derive(PASS, &salt).unwrap();
    let vault = Vault {
        version: 1,
        salt: salt.clone(),
        ciphertext: seal(&key, AAD, &serde_json::to_vec(&LegacyKey::Saved(FIRST.into())).unwrap()),
    };
    let session = serde_json::json!({
        "client": {"client_id":"test","client_secret":"desktop"}, "refresh":"offline",
        "email":"sample@example.com", "file":"abc", "key":B64.encode(key), "salt":salt,
        "revision":vault.revision(), "pending":"Save"
    }).to_string();
    let server = thread::spawn(move || serve(listener, serde_json::to_string(&vault).unwrap()));
    assert!(!google_automatic(session.clone()));
    let local = SyncData {
        groq: Some(SECOND.into()), editor: "groq".into(),
        dictionary: [("private-word".into(), "synced".into())].into(), ..SyncData::default()
    };
    let synced = google_sync(session, local.clone()).unwrap();
    assert!(google_automatic(synced.state.clone()) && synced.alternative.is_none());
    let read = sign_in().unlock(PASS.into(), String::new(), SyncData::default()).unwrap();
    assert!(read.data == local);
    // A restart without any edits should reuse the exact same encrypted file.
    let again = google_sync(synced.state.clone(), local).unwrap();
    assert!(again.state == synced.state);
    drop(TcpStream::connect(addr).unwrap());
    server.join().unwrap();
}

#[test]
fn conflicting_edits_leave_unrelated_changes_on_both_choices() {
    let mut base = SyncData::default();
    base.dictionary.insert("term".into(), "base".into());
    let mut here = base.clone();
    here.bar = false;
    here.dictionary.remove("term");
    here.editor = "groq".into();
    let mut remote = Snapshot::default();
    remote.data.check_updates = false;
    remote.data.editor = "ollama".into();
    remote.data.dictionary.insert("term".into(), "remote".into());
    let (a, b, names) = remote.merge(Some(&base), &here);
    let b = b.unwrap();
    assert_eq!(names, "editing mode, dictionary");
    assert_eq!(a.dictionary["term"], "remote");
    assert!(b.dictionary.is_empty());
    assert!(!a.bar && !a.check_updates && !b.bar && !b.check_updates);
    assert_eq!(a.editor, "ollama");
    assert_eq!(b.editor, "groq");
}

#[test]
fn legacy_keys_migrate_only_after_consent() {
    let key = random::<32>();
    let salt = B64.encode(random::<16>());
    for old in [LegacyKey::Empty, LegacyKey::Saved(FIRST.into()), LegacyKey::Deleted] {
        let file = Vault { version: 1, salt: salt.clone(), ciphertext: seal(&key, AAD, &serde_json::to_vec(&old).unwrap()) };
        let remote = file.decrypt(&key).unwrap();
        let mut local = SyncData::default();
        local.editor = "ollama".into();
        local.groq = Some(FIRST.into());
        let (data, alternative, _) = remote.merge(None, &local);
        assert_eq!(alternative.is_some(), matches!(old, LegacyKey::Deleted));
        assert_eq!(data.editor, "ollama");
        assert_eq!(data.groq.is_none(), matches!(old, LegacyKey::Deleted));
    }
    let old = r#"{"client":{"client_id":"test","client_secret":"desktop"},"refresh":"test","email":"a","file":"a","key":"k","salt":"s","revision":"r","pending":"Save"}"#;
    assert!(State::decode(old).is_ok() && !google_automatic(old.into()));
}

#[test]
fn damaged_or_unknown_vault_fails_closed() {
    let key = random::<32>();
    let mut file = Vault::encrypt(&key, B64.encode(random::<16>()), &Snapshot::default()).unwrap();
    file.version += 1;
    assert!(file.decrypt(&key).is_err());
    file.version = 2;
    file.ciphertext.pop();
    assert!(file.decrypt(&key).is_err());
    assert!(State::decode(r#"{"relay":"legacy"}"#).is_err());
    let mut data = SyncData::default();
    data.azure = Some(AzureCredential { resource: "other.example".into(), key: "secret".into() });
    assert!(data.validate().is_err());
    data.azure = None;
    data.dictionary.insert("word".into(), "x".repeat(MAX_PLAINTEXT));
    assert!(Vault::encrypt(&key, B64.encode(random::<16>()), &Snapshot::default().updated(data)).is_err());
}
