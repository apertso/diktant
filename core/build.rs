use std::path::PathBuf;

fn main() {
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("..");
    let version = root.join("version.json");
    let key = root.join("update-key.pub");
    println!("cargo:rerun-if-changed={}", version.display());
    println!("cargo:rerun-if-changed={}", key.display());
    println!("cargo:rerun-if-env-changed=DIKTANT_UPDATE_URL");
    let url = std::env::var("DIKTANT_UPDATE_URL").ok().filter(|u| !u.is_empty())
        .unwrap_or_else(|| "https://github.com/apertso/diktant/releases/latest/download/latest.json".into());
    println!("cargo:rustc-env=DIKTANT_UPDATE_URL={url}");
    let data: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&version).unwrap()).unwrap();
    let v = data["version"].as_str().expect("version");
    assert!(v.split('.').count() == 3 && v.split('.').all(|p| p.parse::<u32>().is_ok()), "version must be major.minor.patch");
    println!("cargo:rustc-env=DIKTANT_VERSION={v}");
    println!("cargo:rustc-env=DIKTANT_BUILD={}", data["build"].as_u64().expect("build"));
    let key = std::fs::read_to_string(&key).map(|k| k.trim().to_string()).unwrap_or_default();
    println!("cargo:rustc-env=DIKTANT_UPDATE_KEY={key}");
}
