# Install launchers for the current Windows user. No startup or system-wide changes.
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot
$pythonw = Join-Path $PSScriptRoot '.venv\Scripts\pythonw.exe'
$python = Join-Path $PSScriptRoot '.venv\Scripts\python.exe'
$entry = Join-Path $PSScriptRoot 'diktant_desktop.pyw'
if (-not (Test-Path -LiteralPath $pythonw)) {
    throw 'Create the Python environment first. See README.md.'
}
$icon = Join-Path $PSScriptRoot 'desktop\diktant.ico'
& $python -c "from PySide6.QtWidgets import QApplication; from desktop.art import logo; app=QApplication([]); assert logo().pixmap(256,256).save('desktop/diktant.ico','ICO')"
if ($LASTEXITCODE -ne 0) { throw 'Install requirements-windows.txt before creating shortcuts.' }
$shell = New-Object -ComObject WScript.Shell
foreach ($folder in 'Desktop','Programs') {
    $link = Join-Path ([Environment]::GetFolderPath($folder)) 'Diktant.lnk'
    $shortcut = $shell.CreateShortcut($link)
    if ((Test-Path -LiteralPath $link) -and $shortcut.Arguments -ne ('"' + $entry + '"')) {
        throw "$link already points to a different application."
    }
    $shortcut.TargetPath = $pythonw
    $shortcut.Arguments = '"' + $entry + '"'
    $shortcut.WorkingDirectory = $PSScriptRoot
    $shortcut.Description = 'Diktant — local Russian and English dictation'
    $shortcut.IconLocation = "$icon,0"
    $shortcut.Save()
    Write-Output $link
}
