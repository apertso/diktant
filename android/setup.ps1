$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
function Get-PinnedArchive([string]$Url, [string]$Name, [string]$Hash) {
    if (!(Test-Path $Name)) {
        curl.exe --retry 3 -fLsS $Url -o $Name
        if ($LASTEXITCODE) {throw "Download failed for $Name"}
    }
    if ((Get-FileHash $Name).Hash -ne $Hash) {throw "Wrong SHA-256 for $Name"}
}
try {
    New-Item -ItemType Directory -Force deps | Out-Null
    Set-Location deps
    Get-PinnedArchive 'https://codeload.github.com/ggml-org/llama.cpp/tar.gz/refs/tags/b13171' 'llama.tar.gz' '87436FB8D5C089EB4949CB6CC5374108DFB30617B9F57CF4F886295CC4133499'
    Get-PinnedArchive 'https://repo.maven.apache.org/maven2/com/microsoft/onnxruntime/onnxruntime-android/1.32.0/onnxruntime-android-1.32.0.aar' 'ort.aar' '8E8DBB412ED4939675A157702F0C1E3621B436A645AF7F7244536AC20BFAD628'
    Get-PinnedArchive 'https://files.pythonhosted.org/packages/5a/8d/0597fa376df2f11dbd28fd4dca333d063d6f8fd993eb32563b80d09c6fc6/webrtcvad_wheels-2.0.14.post1.tar.gz' 'vad.tar.gz' 'C740E93D24B5D0D7ECDD5548C43E37E2C88564826E869C861D5E3FA7F1CEE7FF'
    foreach ($archive in @('llama.tar.gz', 'vad.tar.gz')) {
        tar.exe -xf $archive
        if ($LASTEXITCODE) {throw "Unpacking $archive failed"}
    }
    tar.exe -xf ort.aar headers jni/arm64-v8a/libonnxruntime.so
    if ($LASTEXITCODE) {throw 'Unpacking ONNX Runtime failed'}
    uv pip install --target tools 'cmake==3.31.6' 'ninja==1.13.0'
    if ($LASTEXITCODE) {throw 'CMake/Ninja setup failed'}
} finally { Pop-Location }
