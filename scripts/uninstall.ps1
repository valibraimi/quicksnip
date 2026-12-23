$ErrorActionPreference = 'Stop'

$folder = Join-Path $env:LOCALAPPDATA 'Programs\Quicksnip'
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'

Get-Process quicksnip -ErrorAction SilentlyContinue | Stop-Process -PassThru | Wait-Process
Remove-ItemProperty $runKey -Name Quicksnip -ErrorAction SilentlyContinue
if (Test-Path $folder) { Remove-Item $folder -Recurse }
Write-Output 'Uninstalled. Snipping Tool handles the shortcuts again.'
