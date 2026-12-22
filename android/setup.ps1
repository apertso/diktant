$ErrorActionPreference = 'Stop'
$exe = if ($IsLinux -or $IsMacOS) { '' } else { '.exe' }
Push-Location $PSScriptRoot
function Get-PinnedArchive([string]$Url, [string]$Name, [string]$Hash) {
    if (!(Test-Path $Name)) {
        & "curl$exe" --retry 3 -fLsS $Url -o $Name
        if ($LASTEXITCODE) {throw "Download failed for $Name"}
    }
    if ((Get-FileHash $Name).Hash -ne $Hash) {throw "Wrong SHA-256 for $Name"}
}
try {
    New-Item -ItemType Directory -Force deps | Out-Null
    Set-Location deps
    Get-PinnedArchive 'https://codeload.github.com/ggml-org/llama.cpp/tar.gz/refs/tags/b13171' 'llama.tar.gz' '87436FB8D5C089EB4949CB6CC5374108DFB30617B9F57CF4F886295CC4133499'
    & "tar$exe" -xf llama.tar.gz
    if ($LASTEXITCODE) {throw "Unpacking llama.tar.gz failed"}
    uv pip install --target tools 'cmake==3.31.6' 'ninja==1.13.0'
    if ($LASTEXITCODE) {throw 'CMake/Ninja setup failed'}
} finally { Pop-Location }
