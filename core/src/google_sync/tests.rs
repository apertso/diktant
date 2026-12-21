use super::*;
use std::cell::Cell;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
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

fn serve(listener: TcpListener, file: String) {
    serve_drive(listener, file, true)
}

fn serve_drive(listener: TcpListener, mut file: String, tags: bool) {
    let mut mailbox = String::new();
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
            if line.contains("diktant-device-link") {
                if mailbox.is_empty() { r#"{"files":[]}"# } else { r#"{"files":[{"id":"link"}]}"# }
            } else if file.is_empty() { r#"{"files":[]}"# } else { r#"{"files":[{"id":"abc"}]}"# }
        } else if line.starts_with("POST /upload/drive/v3/files?uploadType=multipart") {
            assert!(body.contains(r#""parents":["appDataFolder"]"#));
            let value = body.split("\r\n\r\n").nth(2).unwrap().lines().next().unwrap().into();
            if body.contains("diktant-device-link") {
                assert!(mailbox.is_empty());
                mailbox = value;
                r#"{"id":"link"}"#
            } else {
                assert!(file.is_empty());
                file = value;
                r#"{"id":"abc"}"#
            }
        } else if line.starts_with("GET /drive/v3/files/link?alt=media ") {
            mailbox.as_str()
        } else if line.starts_with("PATCH /upload/drive/v3/files/link?uploadType=media") {
            assert_eq!(headers.contains("if-match: \"test\""), tags);
            mailbox = body;
            r#"{"id":"link"}"#
        } else if line.starts_with("GET /drive/v3/files/abc?alt=media ") {
            file.as_str()
        } else if line.starts_with("PATCH /upload/drive/v3/files/abc?uploadType=media") {
            assert_eq!(headers.contains("if-match: \"test\""), tags);
            file = body;
            r#"{"id":"abc"}"#
        } else { panic!("Unexpected request {line}") };
        let tag = if tags { "ETag: \"test\"\r\n" } else { "" };
        write!(socket, "HTTP/1.1 200 OK\r\n{tag}Content-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
    }
}

fn pair(account: &GoogleAccount, trusted: &GoogleUpdate, local: SyncData) -> GoogleUpdate {
    let guest = account.request().unwrap();
    let update = if State::decode(&trusted.state).unwrap().refresh.is_empty() {
        google_sync_token(trusted.state.clone(), "test-access".into(), trusted.data.clone())
    } else {
        google_sync(trusted.state.clone(), trusted.data.clone())
    }.unwrap();
    let host = update.request.unwrap();
    assert!(guest.prompt().poll && host.prompt().review && !host.prompt().poll);
    assert!(guest.finish(local.clone()).is_err());
    host.advance(true).unwrap(); // Review
    assert!(host.prompt().poll && !host.prompt().review);
    guest.advance(false).unwrap();
    host.advance(false).unwrap();
    let digits = |p: LinkPrompt| p.message.chars().filter(char::is_ascii_digit).collect::<String>();
    assert_eq!(digits(guest.prompt()).len(), 12);
    assert_eq!(digits(guest.prompt()), digits(host.prompt()));
    host.advance(false).unwrap();
    assert!(!host.prompt().closed);
    guest.advance(false).unwrap();
    assert!(!guest.prompt().finish);
    host.advance(true).unwrap(); // Allow
    assert!(host.prompt().closed);
    guest.advance(false).unwrap();
    assert!(guest.prompt().finish);
    let joined = guest.finish(local.clone()).unwrap();
    assert!(guest.finish(local).is_err());
    assert_eq!(State::decode(&joined.state).unwrap().key, State::decode(&trusted.state).unwrap().key);
    joined
}

#[test]
fn malformed_or_expired_links_cannot_approve_a_device() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    PORT.set(addr.port());
    let server = thread::spawn(move || serve(listener, String::new()));
    let first = google_sync(sign_in().create().unwrap(), SyncData::default()).unwrap();
    let trusted = || google_sync(first.state.clone(), first.data.clone()).unwrap().request;
    let account = sign_in();
    let drive = account.drive().unwrap();
    let edit = |change: fn(&mut serde_json::Value)| {
        let (mut mail, tag) = drive.read_json::<serde_json::Value>("link").unwrap();
        let stored = mail.to_string();
        assert!(!stored.contains(&State::decode(&first.state).unwrap().key));
        assert!(!stored.contains("offline"));
        change(&mut mail);
        drive.write_json("link", &mail, tag).unwrap();
    };
    let guest = account.request().unwrap();
    edit(|mail| mail["request"]["expires"] = 1.into());
    assert!(trusted().is_none() && guest.advance(false).is_err());
    let guest = account.request().unwrap();
    let host = trusted().unwrap();
    host.advance(true).unwrap();
    edit(|mail| mail["message"]["Challenge"] = serde_json::json!(vec![0u8; 32]));
    assert!(guest.advance(false).is_err());
    let guest = account.request().unwrap();
    let host = trusted().unwrap();
    host.advance(true).unwrap();
    guest.advance(false).unwrap();
    edit(|mail| mail["message"]["Compare"][1] = serde_json::json!(random::<32>()));
    assert!(host.advance(false).is_err());
    assert!(host.advance(true).is_err());
    let guest = account.request().unwrap();
    let host = trusted().unwrap();
    host.advance(true).unwrap();
    guest.advance(false).unwrap();
    host.advance(false).unwrap();
    host.advance(true).unwrap();
    edit(|mail| mail["message"]["Approved"][2] = B64.encode(random::<60>()).into());
    assert!(guest.advance(false).is_err());
    assert!(guest.finish(SyncData::default()).is_err());
    drop(TcpStream::connect(addr).unwrap());
    server.join().unwrap();
}

#[test]
fn declined_cancelled_and_superseded_requests_leave_the_vault_untouched() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    PORT.set(addr.port());
    let server = thread::spawn(move || serve(listener, String::new()));
    let token = "test-access".to_owned();
    let phone = GoogleAccount::from_token(token.clone()).unwrap();
    let original = SyncData { groq: Some(FIRST.into()), ..SyncData::default() };
    let session = google_sync_token(phone.create().unwrap(), token.clone(), original.clone()).unwrap().state;
    let trusted = || google_sync_token(session.clone(), token.clone(), original.clone()).unwrap();
    let pc = sign_in();
    let guest = pc.request().unwrap();
    let host = trusted().request.unwrap();
    host.cancel().unwrap();
    assert!(guest.advance(false).is_err());
    assert!(guest.finish(SyncData::default()).is_err());
    assert!(trusted().request.is_none());

    let guest = pc.request().unwrap();
    let host = trusted().request.unwrap();
    host.advance(true).unwrap();
    guest.advance(false).unwrap();
    host.advance(false).unwrap();
    guest.cancel().unwrap();
    assert!(host.advance(true).is_err());

    let guest = pc.request().unwrap();
    let host = trusted().request.unwrap();
    host.advance(true).unwrap();
    guest.advance(false).unwrap();
    host.advance(false).unwrap();
    let replacement = pc.request().unwrap();
    assert!(host.advance(true).is_err());
    assert!(guest.cancel().is_err());
    assert!(replacement.finish(SyncData::default()).is_err());
    assert!(trusted().request.is_some());
    replacement.cancel().unwrap();
    let unchanged = trusted();
    assert!(unchanged.data == original && unchanged.state == session);
    drop(TcpStream::connect(addr).unwrap());
    server.join().unwrap();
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
    assert!(a.request().is_err());
    let mut local = SyncData {
        groq: Some(FIRST.into()),
        azure: Some(AzureCredential { key: "secret-azure".into(), resource: "private-resource".into() }),
        use_azure: false, editor: "groq".into(), bar: false, check_updates: false,
        dictionary: [("private-word".into(), "Слово".into())].into(),
    };
    let protected = a.create().unwrap();
    let first = google_sync(protected.clone(), local.clone()).unwrap();
    // Interrupted creation can recover the same key and file.
    let retried = google_sync(protected, local.clone()).unwrap();
    assert_eq!(first.state, retried.state);
    assert!(google_automatic(first.state.clone()));
    for value in [PASS, FIRST, "private-resource", "secret-azure", "private-word"] {
        assert!(!first.state.contains(value));
    }
    assert_eq!(google_email(first.state.clone()).unwrap(), "sample@example.com");
    let b = sign_in();
    assert!(b.existing());
    let mut expired = State::decode(&first.state).unwrap();
    expired.refresh = "expired".into();
    assert_eq!(b.reconnect(expired.encode()).unwrap(), first.state);
    expired.email = "other@example.com".into();
    assert!(b.reconnect(expired.encode()).is_err());
    expired.email = b.email();
    expired.file = "different".into();
    assert!(b.reconnect(expired.encode()).is_err());
    assert!(b.create().is_err());
    assert!(b.recover(PASS.into(), empty.clone()).is_err());
    let second = pair(&b, &first, empty);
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
    let rejoin = pair(&b, &removed, local);
    assert!(rejoin.alternative.is_some() && rejoin.data.groq.is_none());
    assert!(rejoin.conflicts.contains("Azure") && rejoin.conflicts.contains("Groq"));
    let chosen = google_sync(rejoin.state, rejoin.alternative.unwrap()).unwrap();
    assert!(chosen.alternative.is_none() && chosen.data.azure.is_some());
    drop(TcpStream::connect(addr).unwrap());
    server.join().unwrap();
}

#[test]
fn newly_trusted_phone_can_approve_a_replacement_computer() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    PORT.set(addr.port());
    let server = thread::spawn(move || serve(listener, String::new()));
    let pc = google_sync(sign_in().create().unwrap(), SyncData {
        groq: Some(FIRST.into()), ..SyncData::default()
    }).unwrap();
    let phone = GoogleAccount::from_token("test-access".into()).unwrap();
    let mut trusted = pair(&phone, &pc, SyncData::default());
    drop(pc);
    // Saving a local change while a request awaits review still syncs it.
    trusted.data.dictionary.insert("private-word".into(), "Слово".into());
    let replacement = pair(&sign_in(), &trusted, SyncData::default());
    assert!(replacement.data == trusted.data);
    assert_eq!(replacement.data.groq.as_deref(), Some(FIRST));
    drop(TcpStream::connect(addr).unwrap());
    server.join().unwrap();
}

#[test]
fn phone_sync_preserves_desktop_only_settings() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    PORT.set(addr.port());
    let server = thread::spawn(move || serve_drive(listener, String::new(), false));
    let azure = Some(AzureCredential { key: "secret-azure".into(), resource: "private-resource".into() });
    let desktop = SyncData {
        groq: Some(FIRST.into()), azure: azure.clone(), editor: "groq".into(), bar: false, check_updates: false,
        dictionary: [("private-word".into(), "Слово".into())].into(), ..SyncData::default()
    };
    let first = google_sync(sign_in().create().unwrap(), desktop.clone()).unwrap();

    let phone = GoogleAccount::from_token("test-access".into()).unwrap();
    assert!(phone.existing() && phone.email() == "sample@example.com");
    let local = google_phone_data(None, None, true, HashMap::new()).unwrap();
    let joined = pair(&phone, &first, local);
    assert!(joined.data == desktop && joined.alternative.is_none());

    // The phone changes its own fields. Desktop-only values stay in Drive.
    let mut words = joined.data.dictionary;
    words.insert("два".into(), "two".into());
    let local = google_phone_data(Some(joined.state.clone()), None, false, words).unwrap();
    assert_eq!(local.groq.as_deref(), Some(FIRST));
    let sent = google_sync_token(joined.state, "test-access".into(), local).unwrap();
    assert!(sent.alternative.is_none());
    let pulled = google_sync(first.state, desktop.clone()).unwrap().data;
    assert!(pulled.azure.is_none() && !pulled.use_azure && pulled.dictionary.len() == 2);
    assert!(pulled.groq == desktop.groq && pulled.editor == "groq" && !pulled.bar && !pulled.check_updates);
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
    let old = sign_in();
    let linked = pair(&old, &synced, SyncData::default());
    assert!(linked.data == local);
    assert!(old.recover("wrong".into(), SyncData::default()).is_err());
    let read = old.recover(PASS.into(), SyncData::default()).unwrap();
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
    let mut file = Vault::encrypt(3, &key, B64.encode(random::<16>()), &Snapshot::default()).unwrap();
    file.version += 1;
    assert!(file.decrypt(&key).is_err());
    file.version = 2;
    assert!(file.decrypt(&key).is_err());
    file.version = 3;
    file.ciphertext.pop();
    assert!(file.decrypt(&key).is_err());
    assert!(State::decode(r#"{"relay":"legacy"}"#).is_err());
    let mut data = SyncData::default();
    data.azure = Some(AzureCredential { resource: "other.example".into(), key: "secret".into() });
    assert!(data.validate().is_err());
    data.azure = None;
    data.dictionary.insert("word".into(), "x".repeat(MAX_PLAINTEXT));
    assert!(Vault::encrypt(3, &key, B64.encode(random::<16>()), &Snapshot::default().updated(data)).is_err());
}
