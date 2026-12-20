//! Release signing for update metadata.
//!
//!   release keygen <private-key-file>      writes a new Ed25519 key; prints the public key
//!   release manifest <out.json> <version> <build> <notes> <platform>=<url>,<file> ...
//!   release sign <latest.json>              signs with DIKTANT_UPDATE_SIGNING_KEY (base64 PKCS#8)
//!
//! sign writes <latest.json>.sig and then verifies it exactly as the apps do.
use base64::Engine as _;
use ring::digest::{digest, SHA256};
use ring::signature::{Ed25519KeyPair, KeyPair};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let b64 = base64::engine::general_purpose::STANDARD;
    match args.first().map(String::as_str) {
        Some("keygen") if args.len() == 2 => {
            let pkcs8 = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).expect("keygen");
            let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
            std::fs::write(&args[1], b64.encode(pkcs8.as_ref())).expect("write private key");
            println!("{}", b64.encode(pair.public_key().as_ref()));
        }
        Some("manifest") if args.len() >= 6 => {
            let mut packages = serde_json::Map::new();
            for spec in &args[5..] {
                let (platform, rest) = spec.split_once('=').expect("platform=url,file");
                let (url, path) = rest.split_once(',').expect("platform=url,file");
                let data = std::fs::read(path).expect("read package");
                packages.insert(platform.into(), serde_json::json!({
                    "url": url, "size": data.len(), "sha256": diktant_core::net::hex(digest(&SHA256, &data).as_ref()),
                }));
            }
            let doc = serde_json::json!({
                "schema": 1, "version": args[2], "build": args[3].parse::<u32>().expect("build"),
                "notes": args[4], "packages": packages,
            });
            std::fs::write(&args[1], serde_json::to_vec_pretty(&doc).unwrap()).expect("write manifest");
        }
        Some("sign") if args.len() == 2 => {
            let key = std::env::var("DIKTANT_UPDATE_SIGNING_KEY").expect("DIKTANT_UPDATE_SIGNING_KEY is not set");
            let pair = Ed25519KeyPair::from_pkcs8(&b64.decode(key.trim()).expect("key is not base64")).expect("invalid signing key");
            let data = std::fs::read(&args[1]).expect("read metadata");
            let signature = b64.encode(pair.sign(&data));
            let public = b64.encode(pair.public_key().as_ref());
            if public != diktant_core::update::PUBLIC_KEY {
                panic!("signing key does not match lite/update-key.pub");
            }
            diktant_core::update::verify_signature(&data, &signature, &public).expect("verification failed");
            for platform in ["windows", "macos", "android"] {
                // Must be accepted by an older build of the same app.
                if let Err(e) = diktant_core::update::evaluate(&data, &signature, &public, platform, "0.0.0", 0) {
                    panic!("{platform}: {e}");
                }
            }
            std::fs::write(format!("{}.sig", args[1]), &signature).expect("write signature");
            println!("signed {}", args[1]);
        }
        _ => {
            eprintln!("usage: release keygen <file> | manifest <out> <version> <build> <notes> <platform>=<url>,<file>... | sign <latest.json>");
            std::process::exit(2);
        }
    }
}
