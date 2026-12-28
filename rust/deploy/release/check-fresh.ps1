# Installs the desktop app of a release on a Windows that never had Aulora, looks whether it
# starts and stays, and removes it again. Nothing goes out if this fails.
param(
  [Parameter(Mandatory)][string]$New,
  [Parameter(Mandatory)][string]$Version
)
$ErrorActionPreference = "Stop"

function Stop-Check([string]$Message) { Write-Output "::error::$Message"; exit 1 }
function Invoke-Program([string]$File, [string[]]$Arguments) {
  $process = Start-Process -FilePath $File -ArgumentList $Arguments -PassThru
  # A question would wait here forever.
  if (-not $process.WaitForExit(300000)) {
    $process.Kill()
    Stop-Check "$File $Arguments doesn't end by itself"
  }
  if ($process.ExitCode -ne 0) { Stop-Check "$File $Arguments ended with $($process.ExitCode)" }
}

$entry = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Aulora"
if (Test-Path $entry) { Stop-Check "this Windows has Aulora already, so it proves nothing" }
Invoke-Program (Join-Path (Resolve-Path $New) "Aulora_${Version}_x64-setup.exe") @("/S")
if (-not (Test-Path $entry)) { Stop-Check "the list of programs doesn't have it" }
$about = Get-ItemProperty $entry
if ($about.DisplayVersion -ne $Version) { Stop-Check "the list of programs says $($about.DisplayVersion)" }
$folder = $about.InstallLocation.Trim('"')
$program = Join-Path $folder "aulora-desktop.exe"
$app = Start-Process -FilePath $program -PassThru
Start-Sleep -Seconds 15
$app.Refresh()
if ($app.HasExited) { Stop-Check "the app ended by itself with $($app.ExitCode)" }
if ($app.MainWindowHandle -eq 0) { Write-Output "::notice::The app runs, and this machine doesn't say that it has a window" }
$app.Kill()
$app.WaitForExit()
# In place, because otherwise it copies itself and this would not wait for it.
Invoke-Program (Join-Path $folder "uninstall.exe") @("/S", "_?=$folder")
if (Test-Path $entry) { Stop-Check "the list of programs still has it" }
Write-Output "windows: $Version installs and starts on a system without Aulora"
