# Removes what install.ps1 added.
$dir = Join-Path $env:LOCALAPPDATA 'Programs\qr-send'
Get-Process qr-send -ErrorAction SilentlyContinue | Stop-Process -Force
Remove-Item (Join-Path ([Environment]::GetFolderPath('SendTo')) 'iPhone (QR).lnk') -ErrorAction SilentlyContinue
Remove-Item (Join-Path ([Environment]::GetFolderPath('Programs')) 'Send to iPhone.lnk') -ErrorAction SilentlyContinue
Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue
Write-Host 'Removed.'
