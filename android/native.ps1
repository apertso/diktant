param([string]$Target = "diktant", [switch]$SkipCore)
$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    $ndk = "$env:ANDROID_HOME/ndk/29.0.14206865"
    $exe = if ($IsLinux -or $IsMacOS) { '' } else { '.exe' }
    $hostTag = if ($IsLinux) { 'linux-x86_64' } elseif ($IsMacOS) { 'darwin-x86_64' } else { 'windows-x86_64' }
    $cmake = "$PSScriptRoot/deps/tools/cmake/data/bin/cmake$exe"
    $env:PATH = "$PSScriptRoot/deps/tools/bin$([IO.Path]::PathSeparator)$env:PATH"
    & $cmake -S native -B build/cpu -G Ninja "-DCMAKE_TOOLCHAIN_FILE=$ndk/build/cmake/android.toolchain.cmake" -DANDROID_ABI=arm64-v8a -DANDROID_PLATFORM=android-30 -DANDROID_STL=c++_static -DCMAKE_BUILD_TYPE=Release
    if ($LASTEXITCODE) {throw 'Native configuration failed'}
    & $cmake --build build/cpu --target $Target -j 5
    if ($LASTEXITCODE) {throw 'Native build failed'}
    if ($Target -eq "diktant") {
        $lib = 'app/src/main/jniLibs/arm64-v8a'
        New-Item -ItemType Directory -Force $lib | Out-Null
        Remove-Item -ErrorAction SilentlyContinue "$lib/libonnxruntime.so"
        & "$ndk/toolchains/llvm/prebuilt/$hostTag/bin/llvm-strip$exe" --strip-unneeded build/cpu/libdiktant.so -o "$lib/libdiktant.so"
        if ($LASTEXITCODE) {throw 'Native strip failed'}
        # Speech core and Kotlin bindings.
        if (!$SkipCore) { & "$PSScriptRoot/core.ps1" }
    }
} finally { Pop-Location }
