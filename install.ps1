# Installs qr-send: copies the exe and adds "iPhone (QR)" to the right-click Send To menu
# and a "Send to iPhone" Start menu entry (opens a file picker).
$ErrorActionPreference = 'Stop'

$src = Join-Path $PSScriptRoot 'target\release\qr-send.exe'
if (-not (Test-Path $src)) {
    cargo build --release --manifest-path (Join-Path $PSScriptRoot 'Cargo.toml')
}

$dir = Join-Path $env:LOCALAPPDATA 'Programs\qr-send'
New-Item -ItemType Directory -Force $dir | Out-Null
$exe = Join-Path $dir 'qr-send.exe'
$running = Get-Process qr-send -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe }
$running | Stop-Process -Force
$running | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue
for ($i = 0; $i -lt 20; $i++) {
    try { Copy-Item $src $exe -Force; break }
    catch { if ($i -eq 19) { throw }; Start-Sleep -Milliseconds 250 }
}

$shell = New-Object -ComObject WScript.Shell
$targets = @(
    (Join-Path ([Environment]::GetFolderPath('SendTo')) 'iPhone (QR).lnk'),
    (Join-Path ([Environment]::GetFolderPath('Programs')) 'Send to iPhone.lnk')
)
foreach ($lnk in $targets) {
    $s = $shell.CreateShortcut($lnk)
    $s.TargetPath = $exe
    $s.WorkingDirectory = $dir
    $s.Description = 'Send files to iPhone with a QR code'
    $s.IconLocation = "$env:SystemRoot\System32\imageres.dll,-1023"
    $s.Save()
}

Write-Host "Installed to $exe"
Write-Host "Right-click files > Show more options > Send to > iPhone (QR)"
