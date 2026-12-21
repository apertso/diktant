# Build the Rust core for Android ARM64 and generate the Kotlin bindings.
# Needs ANDROID_HOME with NDK 29.0.14033849 and: rustup target add aarch64-linux-android
param([string]$Profile = "release")
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $ndk = "$env:ANDROID_HOME/ndk/29.0.14033849"
    $hostTag = if ($IsLinux) { 'linux-x86_64' } elseif ($IsMacOS) { 'darwin-x86_64' } else { 'windows-x86_64' }
    $bin = "$ndk/toolchains/llvm/prebuilt/$hostTag/bin"
    $ext = if ($IsLinux -or $IsMacOS) { '' } else { '.cmd' }
    $env:CC_aarch64_linux_android = "$bin/aarch64-linux-android30-clang$ext"
    $env:AR_aarch64_linux_android = "$bin/llvm-ar$(if ($ext) {'.exe'})"
    $env:CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER = $env:CC_aarch64_linux_android
    # Keep symbols so UniFFI can read its metadata; the copy in jniLibs is stripped below.
    $env:CARGO_PROFILE_RELEASE_STRIP = 'false'
    cargo rustc --locked --profile $Profile --target aarch64-linux-android -p diktant-core --lib --crate-type cdylib
    if ($LASTEXITCODE) { throw 'Rust core build failed' }
    $so = "target/aarch64-linux-android/$Profile/libdiktant_core.so"
    $lib = "$root/android/app/src/main/jniLibs/arm64-v8a"
    New-Item -ItemType Directory -Force $lib | Out-Null
    & "$bin/llvm-strip$(if ($ext) {'.exe'})" --strip-unneeded $so -o "$lib/libdiktant_core.so"
    if ($LASTEXITCODE) { throw 'Strip failed' }
    cargo run --locked -q -p uniffi-bindgen -- generate --library $so --language kotlin --no-format --out-dir "$root/android/app/src/main/java"
    if ($LASTEXITCODE) { throw 'Kotlin bindings failed' }
} finally { Pop-Location }
