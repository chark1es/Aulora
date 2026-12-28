# Can an installed 1.x app on Windows replace itself with this installer? Installs a
# real 1.x release and then does what its updater does.
# docs/rust-redesign/desktop-packages.md says why each of these matters.
param(
  [Parameter(Mandatory)][string]$Old,
  [Parameter(Mandatory)][string]$New,
  [Parameter(Mandatory)][string]$Version
)
$ErrorActionPreference = "Stop"

function Stop-Check([string]$Message) { Write-Output "::error::$Message"; exit 1 }
function Get-Installer([string]$Folder) {
  $found = @(Get-ChildItem -LiteralPath $Folder -Filter "Aulora_*_x64-setup.exe")
  if ($found.Count -ne 1) { Stop-Check "there isn't exactly one installer in $Folder" }
  return $found[0].FullName
}
function Invoke-Installer([string]$File, [string[]]$Arguments) {
  $process = Start-Process -FilePath $File -ArgumentList $Arguments -PassThru
  # A question would wait here forever.
  if (-not $process.WaitForExit(300000)) {
    $process.Kill()
    Stop-Check "$File $Arguments doesn't end by itself"
  }
  if ($process.ExitCode -ne 0) { Stop-Check "$File $Arguments ended with $($process.ExitCode)" }
}
function Get-Entries {
  return @(Get-ChildItem "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall", "HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall" |
    Get-ItemProperty | Where-Object { $_.DisplayName -like "Aulora*" })
}

Invoke-Installer (Get-Installer $Old) @("/S")
$before = Get-Entries
if ($before.Count -ne 1) { Stop-Check "1.x itself has $($before.Count) entries, so this proves nothing" }

# Exactly these, in this order.
Invoke-Installer (Get-Installer $New) @("/P", "/UPDATE", "/R", "/ARGS")
$after = Get-Entries
if ($after.Count -ne 1) { Stop-Check "the list of programs has $($after.Count) entries for Aulora and not one" }
$entry = $after[0]
if ($entry.PSPath -ne $before[0].PSPath) { Stop-Check "it has another entry than 1.x" }
if ($entry.DisplayVersion -ne $Version) { Stop-Check "the entry says $($entry.DisplayVersion) and not $Version" }
$folder = $entry.InstallLocation.Trim('"')
if ($folder -ne $before[0].InstallLocation.Trim('"')) { Stop-Check "it went to $folder, away from 1.x" }
$program = Join-Path $folder "aulora-desktop.exe"
if (-not (Test-Path -LiteralPath $program)) { Stop-Check "$program is missing. Shortcuts and links point to it" }
$command = (Get-Item "HKCU:\Software\Classes\aulora\shell\open\command").GetValue("")
if ($command -ne "`"$program`" `"%1`"") { Stop-Check "aulora:// links start $command" }

# The machine of this job has no desktop of a person, so this only says it.
Start-Sleep -Seconds 5
$running = @(Get-Process -Name "aulora-desktop" -ErrorAction SilentlyContinue)
if ($running.Count -eq 0) { Write-Output "::notice::The app didn't start here after the update. Look at it on a real computer" }
$running | Stop-Process -Force
if (-not $Version.StartsWith("1.")) {
  # Nothing of 1.x remains, and nothing of 2.0 after it is removed.
  $left = @(Get-ChildItem -LiteralPath $folder -Recurse -File | ForEach-Object { $_.FullName.Substring($folder.Length + 1) } | Sort-Object)
  $wanted = @("aulora-desktop.exe", "legal\COMMERCIAL.md", "legal\LICENSE", "legal\NOTICE", "legal\THIRD_PARTY_NOTICES.txt", "uninstall.exe")
  if (Compare-Object $left $wanted) { Stop-Check "the folder has $left" }
  $about = (Get-Item -LiteralPath $program).VersionInfo
  if ($about.ProductVersion -ne $Version) { Stop-Check "the program calls itself $($about.ProductVersion)" }
  # The manifest that GPUI brings. Without it, windows are blurry on most screens and the
  # system's dialogs look like those of Windows 2000.
  $text = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($program))
  foreach ($wanted in "PerMonitorV2", "Microsoft.Windows.Common-Controls", "8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a") {
    if (-not $text.Contains($wanted)) { Stop-Check "the program's manifest lacks $wanted" }
  }
  # In place, because otherwise it copies itself and this would not wait for it.
  Invoke-Installer (Join-Path $folder "uninstall.exe") @("/S", "_?=$folder")
  if (@(Get-Entries).Count -ne 0) { Stop-Check "the list of programs still has it" }
  if (Test-Path -LiteralPath $program) { Stop-Check "the program is still there" }
  if (Test-Path "HKCU:\Software\Classes\aulora") { Stop-Check "aulora:// links still lead to it" }
  if (Test-Path (Join-Path ([Environment]::GetFolderPath("Programs")) "Aulora.lnk")) { Stop-Check "its shortcut is still there" }
}
Write-Output "windows: 1.x can take $Version"
