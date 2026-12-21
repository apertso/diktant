# Runs the installed Diktant, for example: .\diktant.ps1 --history 3
$exe = Join-Path $env:LOCALAPPDATA 'Programs\Diktant\Diktant.exe'
if (-not (Test-Path -LiteralPath $exe)) {
    Write-Error 'Diktant is not installed. Build it and run target\release\Diktant.exe once.'
    exit 1
}
# The app prints UTF-8. Decode it as such, then restore the console setting.
# Piping makes PowerShell wait for this GUI-subsystem exe and collect its output.
$previous = [Console]::OutputEncoding
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
try { & $exe @args 2>&1 | ForEach-Object { "$_" } } finally { [Console]::OutputEncoding = $previous }
exit $LASTEXITCODE
