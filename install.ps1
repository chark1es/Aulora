# Aulora one-command self-host installer (Windows PowerShell).
#
#   pwsh ./install.ps1 [options]
#
# Run it from a checkout of a release tag (vX.Y.Z). On any other ref with a
# clean tree it first checks out the newest published release and re-runs
# itself. It checks Docker, writes infra/docker/.env (reusing an existing one),
# pulls the release images from ghcr.io (a development checkout builds them
# instead), starts the Compose stack, runs first-run setup, and prints the URL.
# It is idempotent: re-running reuses .env and is a no-op for data.
#
# Options (or the matching AULORA_* environment variable):
#   -Name <name>        workspace name            (AULORA_WORKSPACE_NAME)
#   -Instance <name>    instance/database name    (AULORA_INSTANCE_NAME)
#   -Email <email>      owner email               (AULORA_OWNER_EMAIL)
#   -Password <pw>      owner password, 16+ chars (AULORA_OWNER_PASSWORD)
#   -Port <port>        host web port, default 8080 (AULORA_WEB_PORT)
#   -SiteUrl <url>      public origin             (AULORA_SITE_URL)
#   -Backups            also start the nightly backup runner
#   -NoStart            write .env and stop before docker compose
#   -DryRun             print the plan; change nothing
#   -AllowAnyBranch     install this checkout as is, even if it is not a release
#                       tag; builds images locally (AULORA_ALLOW_ANY_BRANCH)
#   -Help

[CmdletBinding()]
param(
  [string]$Name = $env:AULORA_WORKSPACE_NAME,
  [string]$Instance = $env:AULORA_INSTANCE_NAME,
  [string]$Email = $env:AULORA_OWNER_EMAIL,
  [Alias("Password")]
  [string]$OwnerPassword = $env:AULORA_OWNER_PASSWORD,
  [string]$Port = $(if ($env:AULORA_WEB_PORT) { $env:AULORA_WEB_PORT } else { "8080" }),
  [string]$SiteUrl = $env:AULORA_SITE_URL,
  [switch]$Backups,
  [switch]$NoStart,
  [switch]$DryRun,
  [switch]$AllowAnyBranch,
  [switch]$Help
)

$ErrorActionPreference = "Stop"
$ScriptParameters = $PSBoundParameters

$AllowAny = $AllowAnyBranch -or ($env:AULORA_ALLOW_ANY_BRANCH -match '^(1|true|yes|on)$')

function Write-Log([string]$Message) { Write-Output "[install] $Message" }
function Write-InstallError([string]$Message) { Write-Error "[install] $Message"; exit 1 }
function Get-Slug([string]$Value) {
  return ($Value.ToLower() -replace "[^a-z0-9]+", "-").Trim("-")
}
# Never 2.0, which is another server with an installer of its own.
$StableTagPattern = '^v1\.(0|[1-9]\d*)\.(0|[1-9]\d*)$'
function Get-HeadStableTag {
  $tags = @(& git -C $Root tag --points-at HEAD 2>$null | Where-Object { $_ -match $StableTagPattern })
  if ($tags.Count -eq 0) { return $null }
  return ($tags | Sort-Object { [version]($_.Substring(1)) } | Select-Object -Last 1)
}
# Installs come from a GitHub release: a checkout whose HEAD is exactly a stable
# vX.Y.Z tag. On any other ref a clean checkout moves to the newest stable tag
# (detached) and the installer runs again from there. A dirty tree, a failed
# fetch, or -AllowAnyBranch leaves the checkout alone.
function Initialize-ReleaseCheckout {
  if ($AllowAny) { return }
  if (-not (Get-Command git -ErrorAction SilentlyContinue)) { return }
  & git -C $Root rev-parse --is-inside-work-tree *> $null
  if ($LASTEXITCODE -ne 0) { return }
  if (Get-HeadStableTag) { return }
  $ref = (& git -C $Root rev-parse --abbrev-ref HEAD 2>$null)
  if (-not $ref) { $ref = "HEAD" }
  if (& git -C $Root status --porcelain 2>$null) {
    Write-Warning "[install] this checkout is on '$ref' with local changes, so it cannot switch to a release. Commit or discard them, or clone a release: git clone https://github.com/chark1es/Aulora.git (-AllowAnyBranch installs this checkout as is; images are built locally)."
    return
  }
  $env:GIT_TERMINAL_PROMPT = "0"
  & git -C $Root fetch --tags --force --quiet origin *> $null
  if ($LASTEXITCODE -ne 0) {
    Write-Warning "[install] could not fetch release tags from origin; installing '$ref' as is (images are built locally)."
    return
  }
  $latest = @(& git -C $Root tag --list 'v*' 2>$null | Where-Object { $_ -match $StableTagPattern } |
    Sort-Object { [version]($_.Substring(1)) } | Select-Object -Last 1)[0]
  if (-not $latest) {
    Write-Warning "[install] no stable release tag found; installing '$ref' as is (images are built locally)."
    return
  }
  if ($DryRun) {
    Write-Log "DRY RUN: would check out release $latest (currently on '$ref') and re-run the installer"
    return
  }
  if ($env:AULORA_INSTALL_REEXEC) { Write-InstallError "still not on a release tag after checkout" }
  Write-Log "checking out release $latest (was on '$ref')"
  & git -C $Root -c advice.detachedHead=false checkout --quiet --detach "refs/tags/$latest"
  if ($LASTEXITCODE -ne 0) { Write-InstallError "could not check out $latest" }
  # The checkout replaced this script; run the release's installer instead.
  # Values go through the environment. As an argument, one that starts with "-" would be
  # an option, quotes could get lost, and others could read the password.
  $variables = @{
    Name          = "AULORA_WORKSPACE_NAME"
    Instance      = "AULORA_INSTANCE_NAME"
    Email         = "AULORA_OWNER_EMAIL"
    OwnerPassword = "AULORA_OWNER_PASSWORD"
    Port          = "AULORA_WEB_PORT"
    SiteUrl       = "AULORA_SITE_URL"
  }
  $forward = @(foreach ($entry in $ScriptParameters.GetEnumerator()) {
    $variable = $variables[$entry.Key]
    if ($variable) {
      [Environment]::SetEnvironmentVariable($variable, $entry.Value)
    } elseif ($entry.Value) {
      "-$($entry.Key)"
      if ($entry.Value -isnot [System.Management.Automation.SwitchParameter]) { [string]$entry.Value }
    }
  })
  $env:AULORA_INSTALL_REEXEC = "1"
  & (Get-Process -Id $PID).Path -NoProfile -File (Join-Path $Root "install.ps1") @forward
  exit $LASTEXITCODE
}
# Release images exist only for the release this checkout is exactly at.
# Anything else builds locally (AULORA_IMAGE_TAG=local) so it never runs a stale one.
function Test-AtReleaseTag {
  $envTs = Join-Path $Root "packages/convex/convex/lib/env.ts"
  if (-not (Test-Path -LiteralPath $envTs)) { return $false }
  $m = Select-String -LiteralPath $envTs -Pattern '^export const AULORA_VERSION = "([^"]*)";' | Select-Object -First 1
  if (-not $m) { return $false }
  if (-not (Get-Command git -ErrorAction SilentlyContinue)) { return $false }
  & git -C $Root describe --tags --exact-match --match "v$($m.Matches[0].Groups[1].Value)" HEAD *> $null
  return ($LASTEXITCODE -eq 0)
}

if ($Help) {
  Get-Content -LiteralPath $MyInvocation.MyCommand.Path | Select-Object -Skip 1 -First 24 |
    ForEach-Object { $_ -replace "^# ?", "" }
  exit 0
}

$Root = Split-Path -Parent $MyInvocation.MyCommand.Path
$DockerDir = Join-Path $Root "infra/docker"
$EnvFile = if ($env:AULORA_ENV_FILE) { $env:AULORA_ENV_FILE } else { Join-Path $DockerDir ".env" }
$EnvExample = Join-Path $DockerDir ".env.example"

Initialize-ReleaseCheckout

if (-not (Get-Command docker -ErrorAction SilentlyContinue)) {
  Write-InstallError "Docker is not installed or not on PATH"
}
docker compose version *> $null
if ($LASTEXITCODE -ne 0) { Write-InstallError "Docker Compose v2 is required (docker compose)" }
$ComposeVersion = (docker compose version --short 2>$null | Out-String).Trim()
if ($ComposeVersion -notmatch '^v?(\d+)\.(\d+)' -or [int]$Matches[1] -lt 2 -or ([int]$Matches[1] -eq 2 -and [int]$Matches[2] -lt 24)) {
  Write-InstallError "Docker Compose 2.24 or newer is required (found $(if ($ComposeVersion) { $ComposeVersion } else { 'unknown' })). Upgrade the Compose plugin."
}
docker compose wait --help *> $null
if ($LASTEXITCODE -ne 0) { Write-InstallError "update Docker Compose: the installer requires the wait command" }
if (-not (Test-Path -LiteralPath $EnvExample)) { Write-InstallError "missing $EnvExample" }

# Compose cuts at " #", reads quotes and backslashes, and replaces `$NAME`. This
# writes a value so that Compose passes on exactly what was typed. Like env_quote
# in infra/docker/helpers.sh.
function ConvertTo-EnvValue([string]$Value) {
  if ($Value -cmatch '^[A-Za-z0-9_@%+:,./=-]*$') { return $Value }
  return '"' + $Value.Replace('\', '\\').Replace('"', '\"').Replace('$', '$$') + '"'
}
function ConvertFrom-EnvValue([string]$Written) {
  $value = $Written.Trim()
  if ($value -match '^"((?:[^"\\]|\\.)*)"') {
    return [regex]::Replace($Matches[1], '\\(["\\$])|\$(\$)', { param($m) $m.Groups[1].Value + $m.Groups[2].Value })
  }
  if ($value -match "^'([^']*)'") { return $Matches[1] }
  return ($value -split ' #', 2)[0].TrimEnd().Replace('$$', '$')
}
# Replaces the active line. Without one it takes the place of the commented
# example, and without that it goes to the end.
function Write-EnvValue([string]$Path, [string]$Key, [string]$Value) {
  $name = [regex]::Escape($Key)
  $new = "$Key=" + (ConvertTo-EnvValue $Value)
  $lines = @(Get-Content -LiteralPath $Path)
  $pattern = "^\s*(export\s+)?$name="
  if (-not ($lines -match $pattern)) { $pattern = "^\s*#\s*$name=" }
  $found = $false
  $updated = @(foreach ($line in $lines) {
    if ($line -notmatch $pattern) { $line }
    elseif (-not $found) { $found = $true; $new }
    elseif ($line -match '^\s*#') { $line }
  })
  if (-not $found) { $updated += $new }
  Set-Content -LiteralPath $Path -Value $updated -Encoding utf8
}

if (Test-Path -LiteralPath $EnvFile) {
  Write-Log "using the existing $EnvFile (idempotent re-run)"
  if ($Email -or $OwnerPassword) {
    Write-Log "keeping the owner of this installation; an email or password given now is not used"
  }
  $Email = ""
  foreach ($line in (Get-Content -LiteralPath $EnvFile)) {
    if ($line -match '^\s*(?:export\s+)?(SITE_URL|WEB_PORT|OWNER_EMAIL)=(.*)$') {
      $key = $Matches[1]
      $value = ConvertFrom-EnvValue $Matches[2]
      switch ($key) {
        'SITE_URL' { $SiteUrl = $value }
        'WEB_PORT' { if ($value) { $Port = $value } }
        'OWNER_EMAIL' { $Email = $value }
      }
    }
  }
} else {
  if (-not $Name) { $Name = "Aulora" }
  if (-not $Instance) { $Instance = Get-Slug $Name; if (-not $Instance) { $Instance = "aulora" } }
  if (-not $Email) { $Email = Read-Host "Owner email" }
  if (-not $Email) { Write-InstallError "set -Email (or AULORA_OWNER_EMAIL) for the owner account" }
  if (-not $OwnerPassword) {
    $secure = Read-Host "Owner password (16+ chars)" -AsSecureString
    $OwnerPassword = [Runtime.InteropServices.Marshal]::PtrToStringBSTR(
      [Runtime.InteropServices.Marshal]::SecureStringToBSTR($secure)
    )
  }
  if (-not $OwnerPassword) { Write-InstallError "set -Password (or AULORA_OWNER_PASSWORD)" }
  if ($OwnerPassword.Length -lt 16) { Write-InstallError "owner password must be at least 16 characters" }
}

if (-not $SiteUrl) { $SiteUrl = "http://localhost:$Port" }
$OwnerName = if ($env:AULORA_OWNER_NAME) { $env:AULORA_OWNER_NAME } else { $Name }
# .env has one line for each value.
foreach ($given in @($Name, $Instance, $Email, $OwnerName, $OwnerPassword, $SiteUrl, $Port)) {
  if ($given -match '[\x00-\x1f\x7f]') {
    Write-InstallError "names, the email, the password, the URL and the port must not contain a line break or another control character"
  }
}

# Leaves the result in $LASTEXITCODE.
function Invoke-ComposeCommand([string[]]$Arguments) {
  Push-Location $DockerDir
  try { & docker compose --env-file $EnvFile @Arguments } finally { Pop-Location }
}
function Invoke-Compose([string[]]$Arguments) {
  Invoke-ComposeCommand $Arguments
  if ($LASTEXITCODE -ne 0) { Write-InstallError "docker compose $($Arguments -join ' ') failed" }
}

# Up to three times, with a short pause that grows, because a registry or the
# network may fail for a moment. Leaves the last result in $LASTEXITCODE. Like
# try_download in infra/docker/helpers.sh; 130 means that Compose was interrupted.
function Invoke-Download([string[]]$Arguments) {
  $pause = 5
  foreach ($attempt in 1..3) {
    Invoke-ComposeCommand $Arguments
    if ($LASTEXITCODE -eq 130) { exit 130 }
    if ($LASTEXITCODE -eq 0 -or $attempt -eq 3) { return }
    Write-Log "The download failed (attempt $attempt of 3). Trying again in $pause seconds."
    Start-Sleep -Seconds $pause
    $pause *= 3
  }
}

# Hides the values of secrets in .env, the password that was typed, and long
# values on every line that mentions a secret. The line itself stays, because it
# may be the reason. The same rule as mask_secrets in infra/docker/helpers.sh.
function Hide-Secret([string[]]$Lines) {
  $secrets = @($OwnerPassword)
  foreach ($line in (Get-Content -LiteralPath $EnvFile)) {
    if ($line -notmatch '^\s*([^#=]+)=(.*)$') { continue }
    $key = $Matches[1]
    $written = $Matches[2].Trim()
    if ($key -notmatch 'TOKEN|SECRET|PASSWORD|KEY|JWK') { continue }
    $secrets += ConvertFrom-EnvValue $written
    # As it is written, too: Compose quotes a line that it cannot read.
    $secrets += $written -replace '^(["''])(.*)\1$', '$2'
  }
  $secrets = @($secrets | Where-Object { $_ -and $_.Length -ge 8 })
  foreach ($line in $Lines) {
    foreach ($secret in $secrets) { $line = $line.Replace($secret, '***') }
    if ($line -match 'token|secret|password|key') { $line = $line -replace '[A-Za-z0-9_+/=-]{20,}', '***' }
    $line
  }
}

# `web` waits for `setup`, so Compose itself fails when one of the first steps
# does, and it only names the step. Its log has the reason.
function Stop-FailedStart([string]$What) {
  # Windows PowerShell would stop at the first line that Docker writes to stderr.
  $ErrorActionPreference = "Continue"
  $log = @(Invoke-ComposeCommand @("logs", "--no-color", "--tail=60", "postgres-init", "minio-init", "setup") 2>&1 |
    ForEach-Object { "$_" })
  Write-Host "[install] The end of the log of the first steps, without secrets:"
  Hide-Secret $log | ForEach-Object { Write-Host $_ }
  $ErrorActionPreference = "Stop"
  Write-InstallError "$What Correct the reason above and run the installer again; it keeps your settings and data."
}

if ($DryRun) {
  if (Test-Path -LiteralPath $EnvFile) {
    Write-Log "DRY RUN: would reuse $EnvFile"
  } else {
    Write-Log "DRY RUN: would write $EnvFile (workspace=$Name, instance=$Instance, site=$SiteUrl, port=$Port)"
  }
  if (Test-AtReleaseTag) {
    Write-Log "DRY RUN: docker compose pull (release images from ghcr.io)"
    Write-Log "DRY RUN: docker compose up -d --no-build"
  } else {
    Write-Log "DRY RUN: docker compose up -d --build (local images; this checkout is not a release tag)"
  }
  Write-Log "DRY RUN: docker compose wait setup"
  if ($Backups) { Write-Log "DRY RUN: docker compose --profile backups up -d --no-deps backup" }
  Write-Log "DRY RUN: done; no changes made"
  exit 0
}

if (-not (Test-Path -LiteralPath $EnvFile)) {
  Copy-Item -LiteralPath $EnvExample -Destination $EnvFile
  # Generate the tokens of the bot runner and the transcriber now so Compose has
  # them when it first creates both; `setup` keeps an existing value instead of
  # generating its own.
  foreach ($key in @("BOT_RUNNER_TOKEN", "TRANSCRIBER_TOKEN")) {
    $tokenBytes = New-Object byte[] 48
    $rng = [System.Security.Cryptography.RandomNumberGenerator]::Create()
    try { $rng.GetBytes($tokenBytes) } finally { $rng.Dispose() }
    Write-EnvValue $EnvFile $key ([Convert]::ToBase64String($tokenBytes).TrimEnd('=').Replace('+', '-').Replace('/', '_'))
  }
  Write-EnvValue $EnvFile "INSTANCE_NAME" $Instance
  Write-EnvValue $EnvFile "WORKSPACE_NAME" $Name
  Write-EnvValue $EnvFile "OWNER_EMAIL" $Email
  Write-EnvValue $EnvFile "OWNER_PASSWORD" $OwnerPassword
  Write-EnvValue $EnvFile "OWNER_NAME" $OwnerName
  Write-EnvValue $EnvFile "SITE_URL" $SiteUrl
  Write-EnvValue $EnvFile "WEB_PORT" $Port
  Write-Log "wrote $EnvFile"
}

if ($NoStart) {
  Write-Log "config ready; skipping docker compose (-NoStart)"
  exit 0
}

# A release checkout pulls the published images. Anything else (or a failed
# pull) builds from source, tagged `local` so it never reuses a release image.
$UpFlag = "--no-build"
if (Test-AtReleaseTag) {
  Write-Log "pulling the release images (this can take a few minutes)..."
  Invoke-Download @("pull", "web", "setup", "smtp-gateway", "bot-runner", "transcriber")
  if ($LASTEXITCODE -ne 0) {
    Write-Log "WARNING: could not pull the published images in three attempts; see Docker's message above."
    Write-Log "WARNING: building them from source now instead. This takes much longer and needs more memory."
    Write-Log "         To wait for the download instead, press Ctrl+C and run the installer again later."
    $env:AULORA_IMAGE_TAG = "local"
    $UpFlag = "--build"
  }
} else {
  $env:AULORA_IMAGE_TAG = "local"
  $UpFlag = "--build"
}
Write-Log "starting the stack..."
Invoke-ComposeCommand @("up", "-d", $UpFlag)
if ($LASTEXITCODE -ne 0) { Stop-FailedStart "the stack did not start." }
Write-Log "waiting for first-run setup (idempotent)..."
# `up` has usually waited for setup already. Compose before 5.6 only looks for a
# running container and calls that an error, so ask Docker how it ended.
$SetupContainer = @(Invoke-ComposeCommand @("ps", "-a", "-q", "setup"))[0]
$SetupResult = if ($SetupContainer) { (& docker wait $SetupContainer | Out-String).Trim() } else { "" }
if ($SetupResult -ne "0") { Stop-FailedStart "setup failed." }
# The mail gateway's token is INSTANCE_SECRET, which `setup` has only now written
# to the env file. With the empty one of its first start it refuses every mail.
Write-Log "starting the mail gateway..."
Invoke-Compose @("up", "-d", "--no-deps", "--force-recreate", "smtp-gateway")
# A fresh install already has BOT_RUNNER_TOKEN in the env file. An older env file
# may not, and `setup` writes one then, but Compose resolved the token when the
# stack was created. Recreate the runner so it reads the current value; it idles
# safely if no token exists or BOT_RUNNER_ENABLED=false.
Write-Log "starting the bot runner..."
Invoke-Compose @("up", "-d", "--no-deps", "--force-recreate", "bot-runner")
# Setup may have generated the shared token after Compose resolved the env file.
Write-Log "starting the transcriber (models download only on request)..."
Invoke-Compose @("up", "-d", "--no-deps", "--force-recreate", "transcriber")
if ($Backups) {
  Write-Log "starting the nightly backup runner..."
  if ($UpFlag -eq "--no-build") {
    Invoke-Download @("--profile", "backups", "pull", "backup")
    if ($LASTEXITCODE -ne 0) { Write-InstallError "could not download the backup runner; run the installer again later" }
  }
  # Only the runner: all it depends on is up. Without --no-deps Compose would see
  # the secrets that setup wrote, and start the engine and setup once more.
  Invoke-Compose @("--profile", "backups", "up", "-d", "--no-deps", $UpFlag, "backup")
}

if ($Email) {
  Write-Log "ready. Open $SiteUrl and sign in as $Email."
} else {
  Write-Log "ready. Open $SiteUrl and sign in."
  Write-Log "No owner yet? Create one there with the setup token from: (cd infra/docker; docker compose logs setup)"
}
Write-Log "Logs: (cd infra/docker; docker compose logs -f setup)"
