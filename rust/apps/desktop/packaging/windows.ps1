# Makes the installer for Windows.
# docs/rust-redesign/desktop-packages.md says what a 1.x app expects of it.
#
#   windows.ps1 resources <version> <folder with icons> <new file.res>
#   windows.ps1 installer <version> <program> <folder with icons> <folder for the package>
#   windows.ps1 trial     the same, as trial-setup.exe. It can be told to end halfway
#
# The first one comes before the program is linked: its icon and its version. GPUI brings the
# manifest, which says that the app follows the size of each screen. There can be only one.
param(
  [Parameter(Mandatory)][ValidateSet("resources", "installer", "trial")][string]$What,
  [Parameter(Mandatory)][string]$Version,
  [Parameter(Mandatory)][string]$First,
  [Parameter(Mandatory)][string]$Second,
  [string]$Third
)
$ErrorActionPreference = "Stop"
$here = $PSScriptRoot
$work = Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid())
New-Item -ItemType Directory $work | Out-Null

# Windows knows only numbers, so a preview loses its ending there.
$numbers = ($Version -split "-")[0]
if ($numbers -notmatch '^\d+\.\d+\.\d+$') { throw "$Version is no version" }

function Invoke-Tool([string]$File, [string[]]$Arguments) {
  & $File @Arguments
  if ($LASTEXITCODE -ne 0) { throw "$File ended with $LASTEXITCODE" }
}

function New-Resources([string]$Icons, [string]$Target) {
  $kits = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\rc.exe" |
    Sort-Object { [Version]$_.Directory.Parent.Name }
  if (-not $kits) { throw "there is no rc.exe" }
  Copy-Item (Join-Path $Icons "icon.ico") (Join-Path $work "icon.ico")
  $commas = $numbers.Replace(".", ",") + ",0"
  # GPUI looks for the icon under number 1.
  @"
1 ICON "icon.ico"
1 VERSIONINFO
FILEVERSION $commas
PRODUCTVERSION $commas
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "CompanyName", "SPWND"
      VALUE "FileDescription", "Aulora"
      VALUE "FileVersion", "$Version"
      VALUE "InternalName", "aulora-desktop"
      VALUE "LegalCopyright", "Copyright 2026 Aulora"
      VALUE "OriginalFilename", "aulora-desktop.exe"
      VALUE "ProductName", "Aulora"
      VALUE "ProductVersion", "$Version"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"@ | Set-Content -Encoding ascii (Join-Path $work "aulora.rc")
  Push-Location $work
  try { Invoke-Tool $kits[-1].FullName @("/nologo", "/fo", $Target, "aulora.rc") } finally { Pop-Location }
}

function Get-Nsis {
  # The same as Tauri takes for 1.x.
  $address = "https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.13/nsis-3.13.zip"
  $expected = "ba63dffc4410ee89193e1cb5a41989991bd77c61068da17e3156d136b7b0b3d8"
  $archive = Join-Path $work "nsis.zip"
  Invoke-WebRequest $address -OutFile $archive -MaximumRetryCount 5 -RetryIntervalSec 5
  if ((Get-FileHash $archive -Algorithm SHA256).Hash -ne $expected) { throw "NSIS is another one" }
  Expand-Archive $archive $work
  return Join-Path $work "nsis-3.13\makensis.exe"
}

function New-Installer([string]$Program, [string]$Icons, [string]$Out) {
  New-Item -ItemType Directory -Force $Out | Out-Null
  $legal = Join-Path $work "legal"
  Invoke-Tool "python" @((Join-Path $here "legal.py"), "windows", $legal)
  $name, $more = "Aulora_${Version}_x64-setup.exe", @()
  if ($What -eq "trial") { $name, $more = "trial-setup.exe", @("-DTRIAL") }
  $target = Join-Path (Resolve-Path $Out) $name
  # A warning is mostly a name that is written wrong, so it counts as an error.
  Invoke-Tool (Get-Nsis) (@("-V3", "-WX", "-INPUTCHARSET", "UTF8") + $more + @(
    "-DVERSION=$Version", "-DNUMBERS=$numbers.0",
    "-DPROGRAM=$(Resolve-Path $Program)", "-DICON=$(Resolve-Path (Join-Path $Icons 'icon.ico'))",
    "-DLEGAL=$legal", "-DTARGET=$target",
    (Join-Path $here "aulora.nsi")
  ))
  Get-Item $target
}

try {
  if ($What -eq "resources") {
    New-Resources (Resolve-Path $First) ([IO.Path]::GetFullPath($Second, (Get-Location).Path))
  } else {
    if (-not $Third) { throw "where shall the package go?" }
    New-Installer $First $Second $Third
  }
} finally {
  Remove-Item -Recurse -Force -LiteralPath $work
}
