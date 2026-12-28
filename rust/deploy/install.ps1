# Fetches auloractl for Windows, checks it and starts the installer.
#
#   pwsh ./install.ps1 [options of auloractl install]
#
# A release puts its version and the digest of its program into this file, so
# whoever trusts the script can trust what it fetches. $env:AULORACTL uses a
# program that is already here.
$ErrorActionPreference = "Stop"

$Version = "@VERSION@"
$Digests = "@DIGESTS@"
$Name = "auloractl-windows-x86_64.exe"

function Stop-Install([string]$Message) {
  [Console]::Error.WriteLine("install: $Message")
  exit 1
}

if ($env:AULORACTL) {
  & $env:AULORACTL install @args
  exit $LASTEXITCODE
}

$Match = [regex]::Match($Digests, "([0-9a-f]{64})  " + [regex]::Escape($Name))
if (-not $Match.Success) {
  Stop-Install "this copy names no version. Take install.ps1 from a release, or set AULORACTL"
}

$Folder = if ($env:AULORA_BIN) { $env:AULORA_BIN } else { Join-Path $env:LOCALAPPDATA "Aulora" }
New-Item -ItemType Directory -Force -Path $Folder | Out-Null
$New = Join-Path $Folder ("auloractl-" + [guid]::NewGuid().ToString("N") + ".tmp")
$Program = Join-Path $Folder "auloractl.exe"
$Url = "https://github.com/chark1es/Aulora/releases/download/aulora-$Version/$Name"
try {
  for ($Try = 1; ; $Try++) {
    try {
      Invoke-WebRequest -Uri $Url -OutFile $New -UseBasicParsing
      break
    } catch {
      if ($Try -ge 3) { throw }
      Start-Sleep -Seconds 5
    }
  }
  $Got = (Get-FileHash -Algorithm SHA256 -LiteralPath $New).Hash.ToLowerInvariant()
  if ($Got -ne $Match.Groups[1].Value) {
    Stop-Install "the download isn't the released program. Nothing was installed"
  }
  Move-Item -Force -LiteralPath $New -Destination $Program
} finally {
  if (Test-Path -LiteralPath $New) { Remove-Item -Force -LiteralPath $New }
}
Write-Output "Installed $Program"
& $Program install @args
$Code = $LASTEXITCODE
# At the end, where somebody reads it.
if (($env:PATH -split ";") -notcontains $Folder) {
  Write-Output ""
  Write-Output "This terminal doesn't find auloractl yet, because $Folder isn't in its PATH. For now:"
  Write-Output "    `$env:PATH += `";$Folder`""
  Write-Output "To keep it, add the folder to Path under `"Edit environment variables for your account`"."
}
exit $Code
