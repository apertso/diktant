# Releases Diktant for Windows, macOS and Android.
#   .\release.ps1                                  next patch version
#   .\release.ps1 "with pasting at the cursor"     adds a summary to the commit title
#   .\release.ps1 -Version 0.5.0                   a version you choose
#   .\release.ps1 -Check                           shows the plan and changes nothing
# If a release was interrupted, run it again to continue from where it stopped.
param(
    [ValidatePattern('^[^"]*$')][string]$Summary,
    [ValidatePattern('^(\d+\.\d+\.\d+)?$')][string]$Version,
    [switch]$Check
)
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot
$versionFile = Join-Path $PSScriptRoot 'version.json'
$siteFile = Join-Path $PSScriptRoot 'site/public/index.html'
$siteUrl = 'https://diktant.apertso.com/'

function Stop-Release($message) { Write-Host $message -ForegroundColor Red; exit 1 }
function Assert-Ok($message) { if ($LASTEXITCODE) { Stop-Release $message } }
# Windows PowerShell would otherwise misread UTF-8 without a BOM.
function Read-Utf8($path) { [IO.File]::ReadAllText($path) }
function Write-Utf8($path, $text) { [IO.File]::WriteAllText($path, $text, [Text.UTF8Encoding]::new($false)) }
function Test-Released($v) {
    $tags = gh release list --limit 100 --json tagName --jq '.[].tagName'
    Assert-Ok 'Could not list GitHub releases.'
    @($tags) -contains "v$v"
}
function Update-Site($v) {
    $old = Read-Utf8 $siteFile
    $new = $old -replace '/download/v\d+\.\d+\.\d+/Diktant-\d+\.\d+\.\d+-', "/download/v$v/Diktant-$v-" -replace 'Version \d+\.\d+\.\d+', "Version $v"
    if ($new -ne $old) {
        Write-Utf8 $siteFile $new
        git commit --quiet -m "Point website downloads to Diktant $v" -- site/public/index.html
        Assert-Ok 'Could not commit the website links.'
    }
    git push --quiet origin main
    Assert-Ok 'The release is published, but the website links were not pushed. Run: git push origin main'
    Write-Host 'Waiting for the website to update.'
    $ProgressPreference = 'SilentlyContinue'
    for ($i = 0; $i -lt 30; $i++) {
        if ($i) { Start-Sleep -Seconds 10 }
        # The query avoids a cached copy.
        try { $page = (Invoke-WebRequest "$siteUrl`?release=$v-$i" -UseBasicParsing -TimeoutSec 20).Content } catch { $page = '' }
        if ($page.Contains("/download/v$v/")) {
            Write-Host "Diktant $v is released and the website offers it." -ForegroundColor Green
            return
        }
    }
    Stop-Release "Diktant $v is published, but the website does not offer it yet. See: gh run list --workflow site.yml
Retry with: gh workflow run site.yml"
}

if ((git branch --show-current) -ne 'main') { Stop-Release 'Switch to main first.' }
git fetch --quiet --tags origin main
Assert-Ok 'Could not reach GitHub.'
if ([int](git rev-list --count HEAD..origin/main)) { Stop-Release 'GitHub has newer commits. Pull them first.' }

$current = Read-Utf8 $versionFile | ConvertFrom-Json
$released = Test-Released $current.version
$siteVersion = [regex]::Match((Read-Utf8 $siteFile), '/download/v(\d+\.\d+\.\d+)/').Groups[1].Value
$finishSite = $released -and $siteVersion -ne $current.version
if ($finishSite) {
    $next = $current.version
    Write-Host "Diktant $next is published. Only the website links are left."
} else {
    # A version without a release means an earlier attempt stopped midway.
    if (-not $released) {
        $next = $current.version
        if ($Version -and $Version -ne $next) { Stop-Release "Diktant $next was started but not published. Finish it first." }
    } elseif ($Version) {
        $next = $Version
        if ([version]$next -le [version]$current.version) { Stop-Release "Choose a version above $($current.version)." }
    } else {
        $v = [version]$current.version
        $next = "$($v.Major).$($v.Minor).$($v.Build + 1)"
    }
    $lastTag = git describe --tags --abbrev=0
    Assert-Ok 'No earlier release tag found.'
    $commits = @(git log --format='  %h %s' "$lastTag..HEAD")
    if (-not $commits) { Stop-Release "Nothing has changed since $lastTag." }
    Write-Host "Diktant $next, changes since ${lastTag}:"
    $commits | ForEach-Object { Write-Host $_ }
}

$dirty = @(git status --porcelain)
if ($dirty) {
    Write-Host 'Not committed:'
    $dirty | ForEach-Object { Write-Host "  $_" }
    Stop-Release 'Commit or stash these files first. They would not be in the release.'
}
if ($Check) { Write-Host 'Ready. Nothing was changed.'; exit 0 }
if ($finishSite) { Update-Site $next; exit 0 }
if ((Read-Host "Publish Diktant $next to everyone? (y/N)") -ne 'y') { Write-Host 'Cancelled.'; exit 1 }

cargo test --locked -p diktant-core -p diktant
Assert-Ok 'Tests failed. Nothing was published.'

if ($released) {
    $text = (Read-Utf8 $versionFile) -replace '(?<="version":\s*")[^"]+', $next -replace '(?<="build":\s*)\d+', ($current.build + 1)
    Write-Utf8 $versionFile $text
    $title = "Release Diktant $next $Summary".Trim()
    git commit --quiet -m $title -- version.json
    Assert-Ok 'Could not commit the new version.'
}
$sha = git rev-parse HEAD
git push --quiet origin main
Assert-Ok 'Could not push. Run this script again to retry.'

Write-Host 'Waiting for GitHub to build and publish. You can stop this and run the script again later.'
$run = $null
for ($i = 0; $i -lt 24 -and -not $run; $i++) {
    if ($i) { Start-Sleep -Seconds 5 }
    $run = gh run list --workflow apps.yml --commit $sha --event push --limit 1 --json databaseId --jq '.[].databaseId'
    Assert-Ok 'Could not list GitHub builds.'
}
if (-not $run) { Stop-Release "No build started for $sha. Check that its message has no [skip ci]." }
gh run watch $run --exit-status --interval 15
Assert-Ok "The build failed, so Diktant $next is not published. See: gh run view $run --log-failed
Retry with 'gh run rerun $run --failed', or commit a fix. Then run this script again."
if (-not (Test-Released $next)) { Stop-Release "The build finished but Diktant $next was not published." }
Update-Site $next
