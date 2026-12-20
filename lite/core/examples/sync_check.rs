//! Exercise key sync against a running relay: cargo run --example sync_check -- http://127.0.0.1:8787
use diktant_core::sync::State;

fn main() {
    let relay = std::env::args().nth(1).unwrap_or_else(|| "http://127.0.0.1:8787".into());
    let mut a = State::create(&relay, "Laptop").expect("create");
    let code = a.invite().expect("invite");
    let mut b = State::join(&code, "Phone").expect("join");
    assert!(State::join(&code, "Replay").is_err(), "invitation is single use");
    assert!(b.pull().unwrap().is_empty() && !b.paired(), "pending device cannot read");
    let pending = a.devices().unwrap();
    assert!(pending.iter().any(|d| d.id == b.device && d.verified && !d.approved));
    a.approve(&b.device).expect("approve");
    a.push("groq", Some("gsk_test_one")).expect("push");
    let got = b.pull().expect("pull");
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].value.as_deref(), Some("gsk_test_one"));
    println!("paired and synced: ok");

    // Concurrent edits: the second writer must pull first.
    b.push("groq", Some("gsk_test_two")).expect("b push");
    assert!(a.push("groq", Some("gsk_stale")).is_err(), "stale write rejected");
    assert_eq!(a.pull().unwrap()[0].value.as_deref(), Some("gsk_test_two"));
    println!("conflict detected: ok");

    // Deletion wins over a device that has not seen it.
    let mut c = State::join(&a.invite().unwrap(), "Tablet").unwrap();
    a.approve(&c.device).unwrap();
    c.pull().unwrap();
    b.push("groq", None).expect("delete");
    assert!(c.push("groq", Some("gsk_restored")).is_err(), "stale device cannot restore a deleted key");
    let seen = c.pull().unwrap();
    assert_eq!(seen[0].value, None);
    println!("deletion kept: ok");

    // Revocation rotates the vault key; the revoked device loses access.
    assert!(a.push("groq", Some("gsk_test_three")).is_err(), "a has not seen the deletion yet");
    assert_eq!(a.pull().unwrap()[0].value, None);
    a.push("groq", Some("gsk_test_three")).expect("explicit re-add after seeing the deletion");
    let old_epoch = a.epoch;
    a.revoke(&c.device).expect("revoke");
    assert_eq!(a.epoch, old_epoch + 1);
    assert!(c.pull().is_err(), "revoked device rejected");
    let after = b.pull().expect("pull after rotation");
    assert_eq!(after[0].value.as_deref(), Some("gsk_test_three"));
    assert_eq!(b.epoch, a.epoch);
    b.push("groq", Some("gsk_test_four")).expect("write with rotated key");
    assert_eq!(a.pull().unwrap()[0].value.as_deref(), Some("gsk_test_four"));
    println!("revocation and rotation: ok");

    let restored = State::from_json(&b.to_json()).unwrap();
    assert!(restored.paired());
    b.leave().unwrap();
    a.leave().unwrap();
    println!("all sync checks passed");
}
