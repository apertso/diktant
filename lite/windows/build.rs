fn main() {
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string("../version.json").unwrap()).unwrap();
    let version = v["version"].as_str().unwrap();
    let build = v["build"].as_u64().unwrap();
    let parts: Vec<&str> = version.split('.').collect();
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let manifest = std::fs::canonicalize("res/app.manifest").unwrap();
    let icon = std::fs::canonicalize("res/diktant.ico").unwrap();
    let rc = format!(r#"#include <winver.h>
1 ICON "{icon}"
1 24 "{manifest}"
VS_VERSION_INFO VERSIONINFO
FILEVERSION {a},{b},{c},{build}
PRODUCTVERSION {a},{b},{c},{build}
FILEOS VOS_NT_WINDOWS32
FILETYPE VFT_APP
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Diktant"
      VALUE "FileDescription", "Diktant Lite"
      VALUE "FileVersion", "{version}.{build}"
      VALUE "ProductName", "Diktant Lite"
      VALUE "ProductVersion", "{version}"
      VALUE "OriginalFilename", "DiktantLite.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#, icon = icon.display().to_string().replace('\\', "/").trim_start_matches("//?/"), manifest = manifest.display().to_string().replace('\\', "/").trim_start_matches("//?/"), a = parts[0], b = parts[1], c = parts[2]);
    let path = out.join("app.rc");
    std::fs::write(&path, rc).unwrap();
    println!("cargo:rerun-if-changed=../version.json");
    println!("cargo:rerun-if-changed=res/app.manifest");
    println!("cargo:rerun-if-changed=res/diktant.ico");
    embed_resource::compile(&path, embed_resource::NONE).manifest_required().unwrap();
}
