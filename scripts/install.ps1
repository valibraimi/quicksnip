$ErrorActionPreference = 'Stop'

$project = Split-Path $PSScriptRoot
$folder = Join-Path $env:LOCALAPPDATA 'Programs\Quicksnip'
$exe = Join-Path $folder 'quicksnip.exe'
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'

cargo build --release --manifest-path (Join-Path $project 'Cargo.toml')
if ($LASTEXITCODE -ne 0) { throw 'Build failed' }

Get-Process quicksnip -ErrorAction SilentlyContinue | Stop-Process -PassThru | Wait-Process
New-Item -ItemType Directory -Force $folder | Out-Null
Copy-Item (Join-Path $project 'target\release\quicksnip.exe') $exe -Force
Set-ItemProperty $runKey -Name Quicksnip -Value "`"$exe`""
Start-Process $exe
Write-Output "Installed $exe"
