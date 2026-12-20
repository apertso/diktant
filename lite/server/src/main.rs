//! Diktant Lite key sync relay.
//!
//! The relay stores encrypted records, wrapped vault keys, device public keys
//! and SHA-256 hashes of device tokens and invitation ids. It never sees an
//! invitation secret, a vault key or a provider key, so it cannot read or
//! recover synced keys. Terminate TLS in front of it (see deploy/).
//!
//!   DIKTANT_RELAY_ADDR  listen address (default 127.0.0.1:8787)
//!   DIKTANT_RELAY_DB    SQLite path (default relay.db)
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use ring::digest::{digest, SHA256};
use ring::rand::{SecureRandom, SystemRandom};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

type Db = Arc<Mutex<Connection>>;
type Reply = Result<Json<Value>, StatusCode>;

const INVITE_SECONDS: i64 = 600;
const MAX_CIPHERTEXT: usize = 8 * 1024;
const MAX_DEVICES: i64 = 16;

fn now() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) }

fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }

fn random_id(n: usize) -> String {
    let mut b = vec![0u8; n];
    SystemRandom::new().fill(&mut b).expect("randomness");
    hex(&b)
}

fn hash(s: &str) -> String { hex(digest(&SHA256, s.as_bytes()).as_ref()) }

fn valid_name(n: &str) -> bool { !n.is_empty() && n.len() <= 32 && n.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_') }

fn short(s: &str, max: usize) -> Result<(), StatusCode> { if s.len() > max { Err(StatusCode::PAYLOAD_TOO_LARGE) } else { Ok(()) } }

fn db_err<E>(_: E) -> StatusCode { StatusCode::INTERNAL_SERVER_ERROR }

pub fn open(path: &str) -> rusqlite::Result<Connection> {
    let c = Connection::open(path)?;
    c.execute_batch("
        PRAGMA journal_mode = WAL;
        PRAGMA foreign_keys = ON;
        CREATE TABLE IF NOT EXISTS groups (id TEXT PRIMARY KEY, epoch INTEGER NOT NULL, created INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS devices (
            id TEXT PRIMARY KEY, grp TEXT NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
            name TEXT NOT NULL, public_key TEXT NOT NULL, proof TEXT NOT NULL DEFAULT '',
            token_hash TEXT NOT NULL, approved INTEGER NOT NULL, wrapped TEXT, wrapped_epoch INTEGER, created INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS invites (
            id TEXT PRIMARY KEY, grp TEXT NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
            expires INTEGER NOT NULL, used INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE IF NOT EXISTS records (
            grp TEXT NOT NULL REFERENCES groups(id) ON DELETE CASCADE, name TEXT NOT NULL,
            version INTEGER NOT NULL, epoch INTEGER NOT NULL, deleted INTEGER NOT NULL, ciphertext TEXT NOT NULL,
            PRIMARY KEY (grp, name));
    ")?;
    Ok(c)
}

struct Caller { device: String, group: String, approved: bool }

fn auth(c: &Connection, headers: &HeaderMap) -> Result<Caller, StatusCode> {
    let value = headers.get("authorization").and_then(|v| v.to_str().ok()).ok_or(StatusCode::UNAUTHORIZED)?;
    let (device, token) = value.strip_prefix("Bearer ").and_then(|t| t.split_once('.')).ok_or(StatusCode::UNAUTHORIZED)?;
    let row: Option<(String, String, bool)> = c.query_row("SELECT grp, token_hash, approved FROM devices WHERE id = ?1", [device],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional().map_err(db_err)?;
    match row {
        Some((group, h, approved)) if h == hash(token) => Ok(Caller { device: device.into(), group, approved }),
        _ => Err(StatusCode::UNAUTHORIZED),
    }
}

fn approved(c: &Connection, headers: &HeaderMap) -> Result<Caller, StatusCode> {
    let caller = auth(c, headers)?;
    if caller.approved { Ok(caller) } else { Err(StatusCode::FORBIDDEN) }
}

fn epoch(c: &Connection, group: &str) -> Result<i64, StatusCode> {
    c.query_row("SELECT epoch FROM groups WHERE id = ?1", [group], |r| r.get(0)).map_err(db_err)
}

#[derive(Deserialize)]
struct NewGroup { name: String, public_key: String }

async fn create_group(State(db): State<Db>, Json(b): Json<NewGroup>) -> Reply {
    short(&b.name, 64)?; short(&b.public_key, 64)?;
    let c = db.lock().unwrap();
    let (group, device, token) = (random_id(16), random_id(16), random_id(32));
    c.execute("INSERT INTO groups (id, epoch, created) VALUES (?1, 1, ?2)", params![group, now()]).map_err(db_err)?;
    c.execute("INSERT INTO devices (id, grp, name, public_key, token_hash, approved, created) VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6)",
        params![device, group, b.name, b.public_key, hash(&token), now()]).map_err(db_err)?;
    Ok(Json(json!({"group": group, "device": device, "token": token, "epoch": 1})))
}

#[derive(Deserialize)]
struct NewInvite { invite: String }

async fn create_invite(State(db): State<Db>, headers: HeaderMap, Json(b): Json<NewInvite>) -> Reply {
    short(&b.invite, 64)?;
    let c = db.lock().unwrap();
    let caller = approved(&c, &headers)?;
    c.execute("DELETE FROM invites WHERE expires < ?1", [now()]).map_err(db_err)?;
    let open: i64 = c.query_row("SELECT COUNT(*) FROM invites WHERE grp = ?1 AND used = 0", [&caller.group], |r| r.get(0)).map_err(db_err)?;
    if open >= 8 { return Err(StatusCode::TOO_MANY_REQUESTS); }
    c.execute("INSERT INTO invites (id, grp, expires) VALUES (?1, ?2, ?3)", params![b.invite, caller.group, now() + INVITE_SECONDS])
        .map_err(|_| StatusCode::CONFLICT)?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct Join { invite: String, name: String, public_key: String, proof: String }

async fn join(State(db): State<Db>, Json(b): Json<Join>) -> Reply {
    short(&b.name, 64)?; short(&b.public_key, 64)?; short(&b.proof, 64)?;
    let mut c = db.lock().unwrap();
    let tx = c.transaction().map_err(db_err)?;
    let group: Option<String> = tx.query_row("SELECT grp FROM invites WHERE id = ?1 AND used = 0 AND expires >= ?2",
        params![b.invite, now()], |r| r.get(0)).optional().map_err(db_err)?;
    let Some(group) = group else { return Err(StatusCode::GONE) };
    let count: i64 = tx.query_row("SELECT COUNT(*) FROM devices WHERE grp = ?1", [&group], |r| r.get(0)).map_err(db_err)?;
    if count >= MAX_DEVICES { return Err(StatusCode::TOO_MANY_REQUESTS); }
    tx.execute("UPDATE invites SET used = 1 WHERE id = ?1", [&b.invite]).map_err(db_err)?;
    let (device, token) = (random_id(16), random_id(32));
    tx.execute("INSERT INTO devices (id, grp, name, public_key, proof, token_hash, approved, created) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7)",
        params![device, group, b.name, b.public_key, b.proof, hash(&token), now()]).map_err(db_err)?;
    tx.commit().map_err(db_err)?;
    Ok(Json(json!({"group": group, "device": device, "token": token})))
}

async fn devices(State(db): State<Db>, headers: HeaderMap) -> Reply {
    let c = db.lock().unwrap();
    let caller = approved(&c, &headers)?;
    let mut s = c.prepare("SELECT id, name, public_key, proof, approved FROM devices WHERE grp = ?1 ORDER BY created").map_err(db_err)?;
    let list: Vec<Value> = s.query_map([&caller.group], |r| Ok(json!({
        "id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "public_key": r.get::<_, String>(2)?,
        "proof": r.get::<_, String>(3)?, "approved": r.get::<_, bool>(4)?,
    }))).map_err(db_err)?.filter_map(Result::ok).collect();
    Ok(Json(json!({"devices": list})))
}

#[derive(Deserialize)]
struct Approve { wrapped: String, epoch: i64 }

async fn approve(State(db): State<Db>, headers: HeaderMap, Path(id): Path<String>, Json(b): Json<Approve>) -> Reply {
    short(&b.wrapped, 512)?;
    let c = db.lock().unwrap();
    let caller = approved(&c, &headers)?;
    if b.epoch != epoch(&c, &caller.group)? { return Err(StatusCode::CONFLICT); }
    let n = c.execute("UPDATE devices SET approved = 1, wrapped = ?1, wrapped_epoch = ?2 WHERE id = ?3 AND grp = ?4 AND approved = 0",
        params![b.wrapped, b.epoch, id, caller.group]).map_err(db_err)?;
    if n == 0 { return Err(StatusCode::NOT_FOUND); }
    Ok(Json(json!({})))
}

async fn me(State(db): State<Db>, headers: HeaderMap) -> Reply {
    let c = db.lock().unwrap();
    let caller = auth(&c, &headers)?;
    let (wrapped, wrapped_epoch): (Option<String>, Option<i64>) = c.query_row("SELECT wrapped, wrapped_epoch FROM devices WHERE id = ?1",
        [&caller.device], |r| Ok((r.get(0)?, r.get(1)?))).map_err(db_err)?;
    Ok(Json(json!({"approved": caller.approved, "wrapped": wrapped, "epoch": wrapped_epoch.unwrap_or(epoch(&c, &caller.group)?)})))
}

async fn remove_device(State(db): State<Db>, headers: HeaderMap, Path(id): Path<String>) -> Reply {
    let c = db.lock().unwrap();
    let caller = auth(&c, &headers)?;
    // Pending devices may only remove themselves.
    if id != caller.device && !caller.approved { return Err(StatusCode::FORBIDDEN); }
    let n = c.execute("DELETE FROM devices WHERE id = ?1 AND grp = ?2", params![id, caller.group]).map_err(db_err)?;
    if n == 0 { return Err(StatusCode::NOT_FOUND); }
    let left: i64 = c.query_row("SELECT COUNT(*) FROM devices WHERE grp = ?1 AND approved = 1", [&caller.group], |r| r.get(0)).map_err(db_err)?;
    if left == 0 { c.execute("DELETE FROM groups WHERE id = ?1", [&caller.group]).map_err(db_err)?; }
    Ok(Json(json!({})))
}

async fn records(State(db): State<Db>, headers: HeaderMap) -> Reply {
    let c = db.lock().unwrap();
    let caller = approved(&c, &headers)?;
    let mut s = c.prepare("SELECT name, version, epoch, deleted, ciphertext FROM records WHERE grp = ?1 ORDER BY name").map_err(db_err)?;
    let list: Vec<Value> = s.query_map([&caller.group], |r| Ok(json!({
        "name": r.get::<_, String>(0)?, "version": r.get::<_, i64>(1)?, "epoch": r.get::<_, i64>(2)?,
        "deleted": r.get::<_, bool>(3)?, "ciphertext": r.get::<_, String>(4)?,
    }))).map_err(db_err)?.filter_map(Result::ok).collect();
    Ok(Json(json!({"records": list})))
}

#[derive(Deserialize)]
struct Put { base: i64, epoch: i64, deleted: bool, ciphertext: String }

async fn put_record(State(db): State<Db>, headers: HeaderMap, Path(name): Path<String>, Json(b): Json<Put>) -> Reply {
    if !valid_name(&name) { return Err(StatusCode::BAD_REQUEST); }
    short(&b.ciphertext, MAX_CIPHERTEXT)?;
    if b.deleted != b.ciphertext.is_empty() { return Err(StatusCode::BAD_REQUEST); }
    let mut c = db.lock().unwrap();
    let caller = approved(&c, &headers)?;
    let tx = c.transaction().map_err(db_err)?;
    if b.epoch != epoch(&tx, &caller.group)? { return Err(StatusCode::CONFLICT); }
    let current: i64 = tx.query_row("SELECT version FROM records WHERE grp = ?1 AND name = ?2", params![caller.group, name], |r| r.get(0))
        .optional().map_err(db_err)?.unwrap_or(0);
    // Writers must have seen the latest version, including deletions.
    if current != b.base { return Err(StatusCode::CONFLICT); }
    tx.execute("INSERT INTO records (grp, name, version, epoch, deleted, ciphertext) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
        ON CONFLICT (grp, name) DO UPDATE SET version = excluded.version, epoch = excluded.epoch, deleted = excluded.deleted, ciphertext = excluded.ciphertext",
        params![caller.group, name, b.base + 1, b.epoch, b.deleted, b.ciphertext]).map_err(db_err)?;
    tx.commit().map_err(db_err)?;
    Ok(Json(json!({"version": b.base + 1})))
}

#[derive(Deserialize)]
struct Rotated { name: String, version: i64, ciphertext: String }

#[derive(Deserialize)]
struct Rotate { epoch: i64, wrapped: BTreeMap<String, String>, records: Vec<Rotated> }

async fn rotate(State(db): State<Db>, headers: HeaderMap, Json(b): Json<Rotate>) -> Reply {
    let mut c = db.lock().unwrap();
    let caller = approved(&c, &headers)?;
    let tx = c.transaction().map_err(db_err)?;
    if b.epoch != epoch(&tx, &caller.group)? + 1 { return Err(StatusCode::CONFLICT); }
    // The new key must reach exactly the approved devices, and every live record must be re-encrypted.
    let devices: BTreeSet<String> = tx.prepare("SELECT id FROM devices WHERE grp = ?1 AND approved = 1").map_err(db_err)?
        .query_map([&caller.group], |r| r.get(0)).map_err(db_err)?.filter_map(Result::ok).collect();
    if devices != b.wrapped.keys().cloned().collect() { return Err(StatusCode::CONFLICT); }
    let live: BTreeMap<String, i64> = tx.prepare("SELECT name, version FROM records WHERE grp = ?1 AND deleted = 0").map_err(db_err)?
        .query_map([&caller.group], |r| Ok((r.get(0)?, r.get(1)?))).map_err(db_err)?.filter_map(Result::ok).collect();
    let sent: BTreeMap<String, i64> = b.records.iter().map(|r| (r.name.clone(), r.version)).collect();
    if live != sent || sent.len() != b.records.len() { return Err(StatusCode::CONFLICT); }
    for (id, w) in &b.wrapped {
        short(w, 512)?;
        tx.execute("UPDATE devices SET wrapped = ?1, wrapped_epoch = ?2 WHERE id = ?3", params![w, b.epoch, id]).map_err(db_err)?;
    }
    for r in &b.records {
        short(&r.ciphertext, MAX_CIPHERTEXT)?;
        tx.execute("UPDATE records SET ciphertext = ?1, epoch = ?2 WHERE grp = ?3 AND name = ?4", params![r.ciphertext, b.epoch, caller.group, r.name]).map_err(db_err)?;
    }
    tx.execute("UPDATE groups SET epoch = ?1 WHERE id = ?2", params![b.epoch, caller.group]).map_err(db_err)?;
    tx.commit().map_err(db_err)?;
    Ok(Json(json!({})))
}

pub fn router(db: Db) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/v1/groups", post(create_group))
        .route("/v1/invites", post(create_invite))
        .route("/v1/join", post(join))
        .route("/v1/devices", get(devices))
        .route("/v1/devices/{id}", delete(remove_device))
        .route("/v1/devices/{id}/approve", post(approve))
        .route("/v1/me", get(me))
        .route("/v1/records", get(records))
        .route("/v1/records/{name}", put(put_record))
        .route("/v1/rotate", post(rotate))
        .layer(DefaultBodyLimit::max(256 * 1024))
        .with_state(db)
}

#[tokio::main]
async fn main() {
    let addr = std::env::var("DIKTANT_RELAY_ADDR").unwrap_or_else(|_| "127.0.0.1:8787".into());
    let path = std::env::var("DIKTANT_RELAY_DB").unwrap_or_else(|_| "relay.db".into());
    let db = Arc::new(Mutex::new(open(&path).expect("open database")));
    let listener = tokio::net::TcpListener::bind(&addr).await.expect("bind");
    eprintln!("diktant-relay {} listening on {addr}", env!("CARGO_PKG_VERSION"));
    axum::serve(listener, router(db)).with_graceful_shutdown(async { let _ = tokio::signal::ctrl_c().await; }).await.expect("serve");
}
