#!/usr/bin/env bash
# Aulora first-run setup. Idempotent: safe to run on every deploy.
#
# It:
#   1. waits for the Convex backend and resolves the instance name/secret
#   2. generates any missing secrets (BETTER_AUTH_SECRET, SETUP_TOKEN, VAPID,
#      and the default local master key AULORA_ENCRYPTION_KEY)
#   3. mints the admin key with /convex/generate_key (needed for every CLI call)
#   4. sets the Convex deployment env vars
#   5. deploys packages/convex
#   6. initializes the workspace + owner once (refused by Convex otherwise)
#   7. writes the secret-free /.well-known/aulora.json into the web volume
#   8. persists generated secrets to HOST_ENV_FILE (infra/docker/.env on a plain
#      install, the `setup-state` volume under Coolify) and re-reads them on
#      later runs so a redeploy never regenerates the encryption master key
#
# Secrets are never printed. HTTP uses Node 26's built-in fetch and `convex run`
# drives the CLI, so there is no dependency on curl or on Node import rules.

set -euo pipefail

CONVEX_SELF_HOSTED_URL="${CONVEX_SELF_HOSTED_URL:-http://convex-backend:3210}"
CONVEX_HTTP_URL="${CONVEX_HTTP_URL:-http://convex-backend:3211}"
CONVEX_PROJECT_DIR="${CONVEX_PROJECT_DIR:-/app/packages/convex}"
HOST_ENV_FILE="${HOST_ENV_FILE:-/host/.env}"
WELL_KNOWN_DIR="${WELL_KNOWN_DIR:-/web-well-known}"

log() { printf '[setup] %s\n' "$*"; }
die() { printf '[setup] ERROR: %s\n' "$*" >&2; exit 1; }

# Check output mounts before changing deployment settings or creating an owner.
mkdir -p "$WELL_KNOWN_DIR"
[ -w "$WELL_KNOWN_DIR" ] || die "cannot write ${WELL_KNOWN_DIR}; check setup volume permissions"
if [ -f "$WELL_KNOWN_DIR/aulora.json" ] && [ ! -w "$WELL_KNOWN_DIR/aulora.json" ]; then
  die "cannot write ${WELL_KNOWN_DIR}/aulora.json; check setup volume permissions"
fi
HOST_ENV_DIR="$(dirname "$HOST_ENV_FILE")"
if [ -d "$HOST_ENV_DIR" ]; then
  [ -w "$HOST_ENV_DIR" ] || die "cannot write ${HOST_ENV_DIR}; check setup state permissions"
  if [ -f "$HOST_ENV_FILE" ] && [ ! -w "$HOST_ENV_FILE" ]; then
    die "cannot write ${HOST_ENV_FILE}; check setup state permissions"
  fi
fi

# --- tiny .env helpers (preserve comments; never echo secret values) --------
# Shared with the tests; see envfile.sh.
SETUP_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
export SETUP_DIR
# shellcheck source=/dev/null
source "$SETUP_DIR/envfile.sh"

# --- 0. reuse persisted secrets and read optional settings -------------------
# `setup` writes generated secrets to ${HOST_ENV_FILE} so later runs stay
# consistent. On a plain `docker compose` the operator's .env is re-injected via
# `env_file`; under an orchestrator that does not provide that file (Coolify),
# the persisted values must be re-read here. Otherwise a redeploy would
# regenerate AULORA_ENCRYPTION_KEY and make existing ciphertext unreadable.
# Only variables the environment left empty are filled, so an explicit value
# always wins over the persisted file.

restore_persisted_secret() {
  local key="$1" current persisted
  eval "current=\${$key:-}"
  if [ -z "$current" ]; then
    persisted="$(env_get "$key" "$HOST_ENV_FILE")"
    if [ -n "$persisted" ]; then
      export "$key=$persisted"
    fi
  fi
  return 0
}

# Optional settings live in the host .env on a plain install; fall back to the
# container environment so an orchestrator can pass them directly.
host_value() {
  local key="$1" value
  eval "value=\${$key:-}"
  if [ -n "$value" ]; then
    printf '%s' "$value"
    return 0
  fi
  env_get "$key" "$HOST_ENV_FILE"
}

for _persisted in \
  INSTANCE_SECRET BETTER_AUTH_SECRET VAPID_SUBJECT VAPID_PUBLIC_KEY \
  VAPID_PRIVATE_KEY AULORA_ENCRYPTION_KEY AULORA_KEK_WRAPPED \
  BOT_JWT_PRIVATE_JWK_B64 BOT_JWT_PUBLIC_JWK_B64 BOT_RUNNER_TOKEN \
  TRANSCRIBER_TOKEN; do
  restore_persisted_secret "$_persisted"
done

# --- 1. wait for the backend and resolve identity ---------------------------

wait_for_backend() {
  log "waiting for Convex backend at ${CONVEX_SELF_HOSTED_URL}"
  for _ in $(seq 1 60); do
    if node "$SETUP_DIR/backend-version.mjs" >/dev/null 2>&1; then
      return 0
    fi
    sleep 2
  done
  die "Convex backend did not become reachable"
}

# --- 2. secret generation helpers -------------------------------------------

random_hex() { openssl rand -hex "$1"; }
random_b64() { openssl rand -base64 "$1"; }
# File-based helpers: Bun's `node` shim drops arguments after `-e`, which made
# process.argv[1] undefined and aborted setup before any Convex work.
random_b64url() { node "$SETUP_DIR/b64url.mjs" random "$1"; }
b64url_encode() { node "$SETUP_DIR/b64url.mjs" encode "$1"; }

# --- convex helpers ---------------------------------------------------------

convex() { ( cd "$CONVEX_PROJECT_DIR" && bunx convex "$@" ); }

set_env_if_present() {
  local key="$1" value="$2" secret="${3:-0}"
  [ -n "$value" ] || return 0
  if [ "$secret" = "1" ]; then
    log "setting env ${key}"
  else
    log "setting env ${key}=${value}"
  fi
  # Through stdin: as an argument, a value that starts with "-" is an option to the
  # CLI, which then stops setup. One in 64 generated tokens starts with it.
  printf '%s' "$value" | convex env set "$key" >/dev/null
}

# Runs a Convex function and prints its JSON result. Works for both a
# never-deployed deployment (returns nothing) and a deployed one.
run_function() {
  convex run "$1" "${2:-'{}'}" 2>/dev/null || true
}

wait_for_backend

INSTANCE_NAME_RESOLVED="$(node "$SETUP_DIR/resolve-instance.mjs" name)"
INSTANCE_SECRET_RESOLVED="$(node "$SETUP_DIR/resolve-instance.mjs" secret)"
[ -n "$INSTANCE_SECRET_RESOLVED" ] || die "could not resolve INSTANCE_SECRET"
log "instance name: ${INSTANCE_NAME_RESOLVED}"

BETTER_AUTH_SECRET_VALUE="${BETTER_AUTH_SECRET:-}"
[ -n "$BETTER_AUTH_SECRET_VALUE" ] || BETTER_AUTH_SECRET_VALUE="$(random_b64 48)"

# Optional automation override only. A fresh interactive install does not put
# an owner credential or a setup token in the deployment environment: the
# first-run screen claims the instance with a token the setup container prints
# once below (stored server-side only as a hash).
SETUP_TOKEN_VALUE="${SETUP_TOKEN:-}"

VAPID_PUBLIC_KEY_VALUE="${VAPID_PUBLIC_KEY:-}"
VAPID_PRIVATE_KEY_VALUE="${VAPID_PRIVATE_KEY:-}"
VAPID_SUBJECT_VALUE="${VAPID_SUBJECT:-mailto:owner@example.com}"
if [ -z "$VAPID_PUBLIC_KEY_VALUE" ] || [ -z "$VAPID_PRIVATE_KEY_VALUE" ]; then
  # VAPID key pair for Web Push (RFC 8292). Generated once; persisted back to
  # .env so it stays stable across restarts (rotating it drops subscriptions).
  VAPID_KEYS="$(node "$SETUP_DIR/vapid.mjs")"
  VAPID_PUBLIC_KEY_VALUE="$(printf '%s\n' "$VAPID_KEYS" | sed -n 1p)"
  VAPID_PRIVATE_KEY_VALUE="$(printf '%s\n' "$VAPID_KEYS" | sed -n 2p)"
  unset VAPID_KEYS
  [ -n "$VAPID_PUBLIC_KEY_VALUE" ] || die "VAPID key generation failed"
  log "generated VAPID key pair"
fi

# Bot JWTs (optional feature). A bot's Convex functions trust a second JWT
# provider, so the deployment needs an ES256 key pair plus the shared runner
# token. Generated once and persisted base64url-encoded: a JWK contains quotes
# and braces that a dotenv file does not round-trip, so `.env` holds the
# encoded form while `convex env set` below receives the raw JSON (the public
# JWK is read by auth.config.ts at deploy time). Explicit BOT_JWT_* values from
# the environment always win over the persisted file.
BOT_JWT_PRIVATE_JWK_VALUE="${BOT_JWT_PRIVATE_JWK:-}"
BOT_JWT_PUBLIC_JWK_VALUE="${BOT_JWT_PUBLIC_JWK:-}"
BOT_JWT_PRIVATE_JWK_B64_VALUE="${BOT_JWT_PRIVATE_JWK_B64:-}"
BOT_JWT_PUBLIC_JWK_B64_VALUE="${BOT_JWT_PUBLIC_JWK_B64:-}"
BOT_JWT_GENERATED=0
if [ -z "$BOT_JWT_PRIVATE_JWK_VALUE" ] || [ -z "$BOT_JWT_PUBLIC_JWK_VALUE" ]; then
  if [ -n "$BOT_JWT_PRIVATE_JWK_B64_VALUE" ] && [ -n "$BOT_JWT_PUBLIC_JWK_B64_VALUE" ]; then
    BOT_JWT_PRIVATE_JWK_VALUE="$(node "$SETUP_DIR/botkeys.mjs" decode "$BOT_JWT_PRIVATE_JWK_B64_VALUE")"
    BOT_JWT_PUBLIC_JWK_VALUE="$(node "$SETUP_DIR/botkeys.mjs" decode "$BOT_JWT_PUBLIC_JWK_B64_VALUE")"
  else
    BOT_JWT_KEYS="$(node "$SETUP_DIR/botkeys.mjs")"
    BOT_JWT_PRIVATE_JWK_VALUE="$(printf '%s\n' "$BOT_JWT_KEYS" | sed -n 1p)"
    BOT_JWT_PUBLIC_JWK_VALUE="$(printf '%s\n' "$BOT_JWT_KEYS" | sed -n 2p)"
    unset BOT_JWT_KEYS
    [ -n "$BOT_JWT_PRIVATE_JWK_VALUE" ] || die "BOT_JWT key generation failed"
    BOT_JWT_PRIVATE_JWK_B64_VALUE="$(b64url_encode "$BOT_JWT_PRIVATE_JWK_VALUE")"
    BOT_JWT_PUBLIC_JWK_B64_VALUE="$(b64url_encode "$BOT_JWT_PUBLIC_JWK_VALUE")"
    BOT_JWT_GENERATED=1
    log "generated BOT_JWT ES256 key pair"
  fi
fi

BOT_RUNNER_TOKEN_VALUE="${BOT_RUNNER_TOKEN:-}"
BOT_RUNNER_TOKEN_GENERATED=0
if [ -z "$BOT_RUNNER_TOKEN_VALUE" ]; then
  BOT_RUNNER_TOKEN_VALUE="$(random_b64url 48)"
  BOT_RUNNER_TOKEN_GENERATED=1
  log "generated BOT_RUNNER_TOKEN"
fi

# Transcription service (starts by default, models download on demand). The same
# shared secret authenticates both directions: clients never see it, Convex
# verifies transcriber posts and the transcriber verifies Convex-minted audio
# tokens (deriving a separate HMAC key from it).
TRANSCRIBER_TOKEN_VALUE="${TRANSCRIBER_TOKEN:-}"
TRANSCRIBER_TOKEN_GENERATED=0
if [ -z "$TRANSCRIBER_TOKEN_VALUE" ]; then
  TRANSCRIBER_TOKEN_VALUE="$(random_b64url 48)"
  TRANSCRIBER_TOKEN_GENERATED=1
  log "generated TRANSCRIBER_TOKEN"
fi

# --- 3. server-side encryption: local master key (default) ------------------

# The server seals all content with AES-256-GCM; the master key (the KEK) is the
# root of that confidentiality. AULORA_ENCRYPTION_KEY is the default root:
# generate a base64 32-byte key on first run and persist it. The `local` provider
# reads it directly and uses INSTANCE_SECRET only as a legacy fallback when it is
# absent. The remote providers (vault/aws-kms/gcp-kms/http) are optional/advanced
# and unwrap AULORA_KEK_WRAPPED instead, leaving the direct key unused.
AULORA_ENCRYPTION_KEY_VALUE="${AULORA_ENCRYPTION_KEY:-}"
ENCRYPTION_KEY_GENERATED=0
if [ -z "$AULORA_ENCRYPTION_KEY_VALUE" ]; then
  AULORA_ENCRYPTION_KEY_VALUE="$(random_b64 32)"
  ENCRYPTION_KEY_GENERATED=1
  log "generated AULORA_ENCRYPTION_KEY (32-byte base64 master key)"
fi

AULORA_EKM_PROVIDER_VALUE="${AULORA_EKM_PROVIDER:-local}"
AULORA_EKM_KEY_ID_VALUE="${AULORA_EKM_KEY_ID:-aulora-kek}"
AULORA_ENCRYPTION_KEY_VERSION_VALUE="${AULORA_ENCRYPTION_KEY_VERSION:-1}"
AULORA_ENCRYPTION_ENABLED_VALUE="${AULORA_ENCRYPTION_ENABLED:-true}"

# --- 4. admin key (must exist before any `convex env set`) ------------------

# Mint the admin key with the backend's own binary. It writes the
# "<instance>|<hex>" pair to stdout (stderr carries just the "Admin key:" label).
ADMIN_KEY="$(/usr/local/bin/generate_key "$INSTANCE_NAME_RESOLVED" "$INSTANCE_SECRET_RESOLVED" 2>/dev/null | tr -d '\r' | tail -n 1)"
case "$ADMIN_KEY" in
  *"|"*) : ;;
  *) die "generate_key did not produce an instance|key pair" ;;
esac
export CONVEX_SELF_HOSTED_URL
export CONVEX_SELF_HOSTED_ADMIN_KEY="$ADMIN_KEY"
log "minted admin key for instance ${INSTANCE_NAME_RESOLVED}"

# --- 5. deployment env vars -------------------------------------------------

SITE_URL_VALUE="${SITE_URL:-}"
CONVEX_SITE_ORIGIN_VALUE="${CONVEX_SITE_ORIGIN:-}"
CONVEX_CLOUD_ORIGIN_VALUE="${CONVEX_CLOUD_ORIGIN:-}"

set_env_if_present BETTER_AUTH_SECRET "$BETTER_AUTH_SECRET_VALUE" 1
set_env_if_present SETUP_TOKEN "$SETUP_TOKEN_VALUE" 1
set_env_if_present SITE_URL "$SITE_URL_VALUE"
# NOTE: CONVEX_CLOUD_URL / CONVEX_SITE_URL are built-in Convex env vars and are
# rejected by `convex env set`; the backend derives them from
# CONVEX_CLOUD_ORIGIN / CONVEX_SITE_ORIGIN. server:publicConfig reads the
# built-in, and the well-known document takes the origin explicitly below.
set_env_if_present CONVEX_SITE_ORIGIN "$CONVEX_SITE_ORIGIN_VALUE"
set_env_if_present TRUSTED_ORIGINS "${TRUSTED_ORIGINS:-}"
set_env_if_present AUTH_LOCAL_ENABLED "${AUTH_LOCAL_ENABLED:-}"
set_env_if_present AUTH_LOCAL_SIGNUP "${AUTH_LOCAL_SIGNUP:-}"
# Optional override of Better Auth's minimum password length (default 8); set to
# a small number only for throwaway test deployments with easy demo accounts.
set_env_if_present AUTH_MIN_PASSWORD_LENGTH "${AUTH_MIN_PASSWORD_LENGTH:-}"
set_env_if_present SMTP_GATEWAY_URL "http://smtp-gateway:8787/send"
set_env_if_present SMTP_GATEWAY_TOKEN "$INSTANCE_SECRET_RESOLVED" 1
set_env_if_present AULORA_EMAIL_PROVIDER "$(host_value AULORA_EMAIL_PROVIDER)"
set_env_if_present AULORA_EMAIL_FROM "$(host_value AULORA_EMAIL_FROM)"
set_env_if_present RESEND_API_KEY "$(host_value RESEND_API_KEY)" 1

for prefix in GITHUB GOOGLE MICROSOFT APPLE; do
  set_env_if_present "${prefix}_CLIENT_ID" "$(host_value "${prefix}_CLIENT_ID")"
  set_env_if_present "${prefix}_CLIENT_SECRET" "$(host_value "${prefix}_CLIENT_SECRET")" 1
done

set_env_if_present OIDC_DISPLAY_NAME "$(host_value OIDC_DISPLAY_NAME)"
set_env_if_present OIDC_ISSUER "$(host_value OIDC_ISSUER)"
set_env_if_present OIDC_DISCOVERY_URL "$(host_value OIDC_DISCOVERY_URL)"
set_env_if_present OIDC_CLIENT_ID "$(host_value OIDC_CLIENT_ID)"
set_env_if_present OIDC_CLIENT_SECRET "$(host_value OIDC_CLIENT_SECRET)" 1
set_env_if_present OIDC_SCOPES "$(host_value OIDC_SCOPES)"
set_env_if_present OIDC_TRUST_EMAIL "$(host_value OIDC_TRUST_EMAIL)"
set_env_if_present OIDC_GROUP_CLAIM "$(host_value OIDC_GROUP_CLAIM)"
set_env_if_present OIDC_GROUP_ROLE_MAP "$(host_value OIDC_GROUP_ROLE_MAP)"
set_env_if_present AUTH_RATE_LIMIT_MAX "$(host_value AUTH_RATE_LIMIT_MAX)"

# Deployment tuning read by Convex from the deployment environment. These are
# never UI overrides; an operator can still set them in `.env` (or the compose
# environment) and setup forwards them. Empty stays unset, so the built-in
# default applies.
for _tuning in \
  UPLOAD_MAX_BYTES UPLOAD_RATE_LIMIT UPLOAD_RATE_WINDOW_MS \
  SEND_RATE_LIMIT SEND_RATE_WINDOW_MS \
  INVITE_RATE_LIMIT INVITE_RATE_WINDOW_MS INVITE_PENDING_LIMIT \
  INVITE_REDEEM_RATE_LIMIT INVITE_REDEEM_RATE_WINDOW_MS \
  AUDIT_LOG_RETENTION_DAYS DEVICE_RETENTION_DAYS \
  AULORA_SERVER_ID PUSH_RELAY_URL AULORA_MIN_CLIENT_VERSION \
  AULORA_RECOMMENDED_CLIENT_VERSION; do
  set_env_if_present "$_tuning" "$(host_value "$_tuning")"
done
set_env_if_present PUSH_RELAY_TOKEN "$(host_value PUSH_RELAY_TOKEN)" 1
set_env_if_present BACKUP_TOKEN "$(host_value BACKUP_TOKEN)" 1
set_env_if_present SMTP_HOST "$(host_value SMTP_HOST)"

# Kill switch for the owner-editable environment overrides in Instance admin ->
# Environment. Only the exact value "false" disables them; blank keeps the
# default (on). The setting lives on the deployment env because the backend
# reads it when listing and saving overrides.
set_env_if_present AULORA_ALLOW_UI_ENV_OVERRIDES "$(host_value AULORA_ALLOW_UI_ENV_OVERRIDES)"

set_env_if_present VAPID_SUBJECT "$VAPID_SUBJECT_VALUE"
set_env_if_present VAPID_PUBLIC_KEY "$VAPID_PUBLIC_KEY_VALUE"
set_env_if_present VAPID_PRIVATE_KEY "$VAPID_PRIVATE_KEY_VALUE" 1

# Bot JWTs (optional). The public key is read by auth.config.ts at deploy time,
# so these must be set before `convex deploy` below.
set_env_if_present BOT_JWT_PRIVATE_JWK "$BOT_JWT_PRIVATE_JWK_VALUE" 1
set_env_if_present BOT_JWT_PUBLIC_JWK "$BOT_JWT_PUBLIC_JWK_VALUE"
set_env_if_present BOT_RUNNER_TOKEN "$BOT_RUNNER_TOKEN_VALUE" 1
set_env_if_present TRANSCRIBER_TOKEN "$TRANSCRIBER_TOKEN_VALUE" 1
set_env_if_present TRANSCRIBER_URL "$(host_value TRANSCRIBER_URL)"

# Optional WebRTC ICE servers (JSON array of RTCIceServer objects) so a
# self-hosted deployment can point calls at its own STUN/TURN. Blank leaves
# clients on their built-in public STUN defaults; calls need no media server.
set_env_if_present AULORA_ICE_SERVERS "$(host_value AULORA_ICE_SERVERS)"

# Optional TURN relay. `turn.credentials` mints short-lived HMAC credentials
# from TURN_SECRET, so the backend needs the secret and the URLs clients should
# try. Without all of them, clients keep their public-STUN default. Under
# Coolify, TURN_GENERATED_SECRET is the generated value the bundled coturn also
# falls back to; an explicit TURN_SECRET wins in both places.
set_env_if_present TURN_URLS "$(host_value TURN_URLS)"
TURN_SECRET_VALUE="$(host_value TURN_SECRET)"
set_env_if_present TURN_SECRET "${TURN_SECRET_VALUE:-${TURN_GENERATED_SECRET:-}}" 1
set_env_if_present TURN_TTL_SECONDS "$(host_value TURN_TTL_SECONDS)"

# Optional screen-streaming server (compose profile `streaming`). Convex only
# mints room tokens from these; the media never passes through it. With the
# profile on, `livekit-init` has already written the key pair to a volume and the
# `web` container proxies `<SITE_URL>/livekit` to the server, so nothing needs to
# be configured. `bootstrap.sh` reads that root-only key file before dropping
# privileges and passes the pair down through the environment, so it arrives
# here already set. Explicit LIVEKIT_* values win, for a LiveKit server you run
# yourself (or LiveKit Cloud). With neither, every share stays on the peer mesh.
LIVEKIT_KEYS_FILE="${LIVEKIT_KEYS_FILE:-/livekit-keys/keys}"

# The file is one `name: "secret"` line written by livekit/init-keys.sh.
livekit_key_name() { sed -n '1s/:.*//p' "$LIVEKIT_KEYS_FILE"; }
livekit_key_secret() { sed -n '1s/^[^:]*:[[:space:]]*//p' "$LIVEKIT_KEYS_FILE" | tr -d '"[:space:]'; }

# `https://chat.example.com` -> `wss://chat.example.com/livekit`
livekit_url_from_site() {
  local site="${1%/}"
  case "$site" in
    https://*) printf 'wss://%s/livekit' "${site#https://}" ;;
    http://*) printf 'ws://%s/livekit' "${site#http://}" ;;
  esac
}

LIVEKIT_URL_VALUE="$(host_value LIVEKIT_URL)"
LIVEKIT_API_KEY_VALUE="$(host_value LIVEKIT_API_KEY)"
LIVEKIT_API_SECRET_VALUE="$(host_value LIVEKIT_API_SECRET)"
if [ -z "$LIVEKIT_API_KEY_VALUE$LIVEKIT_API_SECRET_VALUE" ] && [ -s "$LIVEKIT_KEYS_FILE" ]; then
  LIVEKIT_API_KEY_VALUE="$(livekit_key_name)"
  LIVEKIT_API_SECRET_VALUE="$(livekit_key_secret)"
  [ -n "$LIVEKIT_API_KEY_VALUE" ] && [ -n "$LIVEKIT_API_SECRET_VALUE" ] \
    || die "the streaming key pair in ${LIVEKIT_KEYS_FILE} is unreadable"
fi
if [ -n "$LIVEKIT_API_KEY_VALUE" ] && [ -n "$LIVEKIT_API_SECRET_VALUE" ]; then
  if [ -z "$LIVEKIT_URL_VALUE" ]; then
    LIVEKIT_URL_VALUE="$(livekit_url_from_site "$SITE_URL_VALUE")"
    [ -n "$LIVEKIT_URL_VALUE" ] \
      || log "warning: SITE_URL is not an http(s) origin; set LIVEKIT_URL to enable streaming"
  fi
  log "screen streaming: using the server at ${LIVEKIT_URL_VALUE:-<unset>}"
fi
set_env_if_present LIVEKIT_URL "$LIVEKIT_URL_VALUE"
set_env_if_present LIVEKIT_API_KEY "$LIVEKIT_API_KEY_VALUE" 1
set_env_if_present LIVEKIT_API_SECRET "$LIVEKIT_API_SECRET_VALUE" 1

set_env_if_present AULORA_LICENSE_SERVER_URL "$(host_value AULORA_LICENSE_SERVER_URL)"
set_env_if_present AULORA_LICENSE_PUBLIC_KEY "$(host_value AULORA_LICENSE_PUBLIC_KEY)"

# Update checks. The host updater reads the same values from .env; copying
# them into the deployment lets the instance admin panel say whether
# auto-update is on and which feed it uses.
set_env_if_present AULORA_UPDATE_MANIFEST_URL "$(host_value AULORA_UPDATE_MANIFEST_URL)"
set_env_if_present AULORA_UPDATE_GITHUB_REPO "$(host_value AULORA_UPDATE_GITHUB_REPO)"
set_env_if_present AULORA_UPDATE_CHANNEL "$(host_value AULORA_UPDATE_CHANNEL)"
set_env_if_present AULORA_AUTO_UPDATE "$(host_value AULORA_AUTO_UPDATE)"
set_env_if_present AULORA_UPDATE_PROVIDER "$(host_value AULORA_UPDATE_PROVIDER)"
set_env_if_present AULORA_COOLIFY_URL "$(host_value AULORA_COOLIFY_URL)"
set_env_if_present AULORA_COOLIFY_APPLICATION_UUID "$(host_value AULORA_COOLIFY_APPLICATION_UUID)"
set_env_if_present AULORA_COOLIFY_API_TOKEN "$(host_value AULORA_COOLIFY_API_TOKEN)" 1

# Server-side encryption: the default local master key is set as a secret.
# Optional/advanced external-provider settings are read from the host .env and
# applied only when present. No key material is ever logged.
set_env_if_present AULORA_ENCRYPTION_ENABLED "$AULORA_ENCRYPTION_ENABLED_VALUE"
set_env_if_present AULORA_EKM_PROVIDER "$AULORA_EKM_PROVIDER_VALUE"
set_env_if_present AULORA_EKM_KEY_ID "$AULORA_EKM_KEY_ID_VALUE"
set_env_if_present AULORA_ENCRYPTION_KEY_VERSION "$AULORA_ENCRYPTION_KEY_VERSION_VALUE"
set_env_if_present AULORA_ENCRYPTION_KEY "$AULORA_ENCRYPTION_KEY_VALUE" 1
set_env_if_present AULORA_KEK_WRAPPED "$(host_value AULORA_KEK_WRAPPED)" 1
set_env_if_present VAULT_ADDR "$(host_value VAULT_ADDR)"
set_env_if_present VAULT_TOKEN "$(host_value VAULT_TOKEN)" 1
set_env_if_present VAULT_TRANSIT_MOUNT "$(host_value VAULT_TRANSIT_MOUNT)"
set_env_if_present VAULT_NAMESPACE "$(host_value VAULT_NAMESPACE)"
set_env_if_present AWS_REGION "$(host_value AWS_REGION)"
set_env_if_present AWS_KMS_KEY_ID "$(host_value AWS_KMS_KEY_ID)"
set_env_if_present GCP_KMS_KEY_NAME "$(host_value GCP_KMS_KEY_NAME)"
set_env_if_present EKM_PROXY_URL "$(host_value EKM_PROXY_URL)"
set_env_if_present EKM_PROXY_TOKEN "$(host_value EKM_PROXY_TOKEN)" 1

# --- 6. deploy --------------------------------------------------------------

# Convex refuses a deployment if an environment variable changed meanwhile, for
# example because a backup runner started and saved its token. That is over by the
# next attempt. Any other failure ends setup at once.
deploy_functions() {
  local output attempt
  output="$(mktemp)"
  for attempt in 1 2 3; do
    log "deploying ${CONVEX_PROJECT_DIR} (attempt ${attempt})"
    if convex deploy --yes 2>&1 | tee "$output"; then
      rm -f "$output"
      return 0
    fi
    grep -q 'Environment variables have changed during push' "$output" || break
    log "a setting changed during the deployment"
  done
  rm -f "$output"
  return 1
}
deploy_functions || die "could not deploy the functions"

# Self-check: every local module that defines a Convex function must be present
# on the deployment. This catches a stale `aulora-setup` image (one that predates
# a code change) instead of silently serving an old API to a new client.
verify_deployed_functions() {
  local spec_file missing=""
  spec_file="$(mktemp)"
  # Stream to a file: `$(...)` truncates this >64 KiB document at the 64 KiB
  # pipe boundary, which would make later modules look missing.
  if ! convex function-spec >"$spec_file" 2>/dev/null || [ ! -s "$spec_file" ]; then
    rm -f "$spec_file"
    log "warning: could not read the deployment's function spec; skipping self-check"
    return 0
  fi
  local file mod
  for file in "${CONVEX_PROJECT_DIR}"/convex/*.ts; do
    [ -e "$file" ] || continue
    mod="$(basename "$file" .ts)"
    # Only modules that actually export a Convex function (query/mutation/action).
    if grep -qE 'export const [A-Za-z0-9_]+ = (query|mutation|action|internalQuery|internalMutation|internalAction)\(' "$file"; then
      if ! grep -qF "\"${mod}.js:" "$spec_file"; then
        missing="${missing} ${mod}"
      fi
    fi
  done
  rm -f "$spec_file"
  if [ -n "$missing" ]; then
    die "the deployment is missing functions for:${missing} — the setup image is stale. Rebuild it: docker compose build setup"
  fi
  log "deployed functions match the local source"
}

verify_deployed_functions

# Idempotent data upgrades for workspaces that predate a feature. Safe to run
# on every deploy.
if convex run setupState:ensureVoicePermissions '{}' >/dev/null 2>&1; then
  log "voice permissions on @everyone are up to date"
else
  log "voice permission migration skipped"
fi

if convex run setupState:restrictKanbanEditing '{}' >/dev/null 2>&1; then
  log "Kanban editing on @everyone requires an explicit grant"
else
  log "Kanban editing migration skipped"
fi

# The Scheduled tab is the one call-addon surface granted to @everyone once.
if convex run setupState:grantScheduledCallsView '{}' >/dev/null 2>&1; then
  log "scheduled-calls view permission is up to date"
else
  log "scheduled-calls view migration skipped"
fi

# Records the legacy single owner in `server.ownerIds`. Readers already fall
# back to `ownerId`, so a failure is not fatal; a later run retries it.
if convex run setupState:ensureOwnerIds '{}' >/dev/null 2>&1; then
  log "owner list migration applied"
else
  log "owner list migration skipped or already complete"
fi

# --- 7. one-time initialize -------------------------------------------------

initialized() {
  run_function setup:status '{}' | grep -q '"initialized"[: ]*true'
}

# Prints the one-time token. Only its hash is stored in Convex; this is the
# single place the plaintext is displayed. An operator-provided SETUP_TOKEN is
# never printed.
#
# A redeploy must not invalidate a token the operator already printed, so the
# default call never rotates: it reuses the stored token when one exists and
# only issues a new one when there is no live row. Pass "1" to rotate
# explicitly (the legacy OWNER_* seeding path, or SETUP_TOKEN_ROTATE=true).
issue_setup_token() {
  local force="${1:-0}" result status
  if [ "$force" != "1" ]; then
    result="$(convex run setupState:issueSetupToken '{}' 2>/dev/null)" || return 1
    status="$(printf '%s' "$result" | node "$SETUP_DIR/setup-token.mjs" status)" || return 1
    if [ "$status" = "existing" ]; then
      # A live token exists but its plaintext cannot be recovered. Never
      # silently rotate it here; the caller prints the explicit-rotation hint.
      printf '%s' ""
      return 0
    fi
    printf '%s' "$result" | node "$SETUP_DIR/setup-token.mjs" token
    return 0
  fi
  result="$(convex run setupState:issueSetupToken '{"rotate":true}' 2>/dev/null)" || return 1
  printf '%s' "$result" | node "$SETUP_DIR/setup-token.mjs" token
}

if initialized; then
  log "server already initialized; skipping owner/workspace creation"
else
  WORKSPACE="${WORKSPACE_NAME:-Aulora}"
  OWNER_EMAIL_VALUE="${OWNER_EMAIL:-}"
  OWNER_PASSWORD_VALUE="${OWNER_PASSWORD:-}"
  OWNER_NAME_VALUE="${OWNER_NAME:-$WORKSPACE}"

  # Legacy automation path: deployments that still seed the owner from
  # OWNER_EMAIL/OWNER_PASSWORD keep working. New installs leave both unset and
  # register the owner in the app instead.
  LEGACY_OWNER_SEED=0
  if [ -n "$OWNER_EMAIL_VALUE" ] || [ -n "$OWNER_PASSWORD_VALUE" ]; then
    [ -n "$OWNER_EMAIL_VALUE" ] || die "set both OWNER_EMAIL and OWNER_PASSWORD, or neither"
    [ -n "$OWNER_PASSWORD_VALUE" ] || die "set both OWNER_EMAIL and OWNER_PASSWORD, or neither"
    LEGACY_OWNER_SEED=1
  fi

  if [ "$LEGACY_OWNER_SEED" = "1" ]; then
    log "legacy OWNER_* credentials configured; seeding the owner from the environment"
    if [ -z "$SETUP_TOKEN_VALUE" ]; then
      # Legacy seeding needs the plaintext, so an explicit rotation is part of
      # this operator-requested path.
      SETUP_TOKEN_VALUE="$(issue_setup_token 1)" \
        || die "could not issue a setup token for legacy owner initialization"
      [ -n "$SETUP_TOKEN_VALUE" ] || die "the backend did not return a setup token"
    fi

    log "initializing workspace '${WORKSPACE}' with owner ${OWNER_EMAIL_VALUE}"

    RESPONSE_FILE="$(mktemp)"
    # Pass the token/value explicitly; it is never written to .env or the
    # deployment environment on this path.
    CODE="$(
      SETUP_TOKEN="$SETUP_TOKEN_VALUE" \
      WORKSPACE_NAME="$WORKSPACE" \
      OWNER_EMAIL="$OWNER_EMAIL_VALUE" \
      OWNER_PASSWORD="$OWNER_PASSWORD_VALUE" \
      OWNER_NAME="$OWNER_NAME_VALUE" \
      node "$SETUP_DIR/initialize.mjs" "$RESPONSE_FILE"
    )" || die "initialize.mjs could not run"

    if [ "$CODE" = "200" ]; then
      log "workspace initialized"
    elif [ "$CODE" = "400" ] && grep -q 'SETUP_FAILED' "$RESPONSE_FILE" 2>/dev/null; then
      # Likely already initialized (a concurrent or previous partial run).
      if initialized; then
        log "server already initialized; continuing"
      else
        rm -f "$RESPONSE_FILE"
        die "setup/initialize failed and the server is not initialized"
      fi
    else
      # Never print the response body: it could echo request data.
      rm -f "$RESPONSE_FILE"
      die "setup/initialize returned HTTP ${CODE}"
    fi
    rm -f "$RESPONSE_FILE"
  elif [ -n "$SETUP_TOKEN_VALUE" ]; then
    log "SETUP_TOKEN override configured; use it on the first-run screen"
  else
    # Interactive first run: no owner credentials in the environment. Print a
    # one-time claim token for the app's "Set up your instance" screen. A plain
    # redeploy reuses an existing live token; rotation is explicit.
    if [ "${SETUP_TOKEN_ROTATE:-}" = "true" ]; then
      log "SETUP_TOKEN_ROTATE=true; replacing the existing first-run token"
      SETUP_TOKEN_VALUE="$(issue_setup_token 1)" \
        || die "could not rotate the first-run setup token"
    else
      SETUP_TOKEN_VALUE="$(issue_setup_token)" \
        || die "could not issue the first-run setup token"
    fi
    if [ -n "$SETUP_TOKEN_VALUE" ]; then
      log "first-run setup is waiting in the app: ${SITE_URL_VALUE:-open the web app}"
      log "setup token (shown once, valid for 24 hours): ${SETUP_TOKEN_VALUE}"
      log "if you missed it, run setup again with SETUP_TOKEN_ROTATE=true to print a new one"
    else
      log "a setup token was already issued; set SETUP_TOKEN_ROTATE=true and re-run setup to replace it"
    fi
  fi
fi

# Repairs the key-version registry after a transient key-manager failure during
# the first-run claim. Idempotent and cheap for the local provider. Runs after
# the initialize block so a failure in this run is retried immediately.
if convex run encryptionKeys:ensureRegistered '{}' >/dev/null 2>&1; then
  log "encryption key version registered"
else
  log "encryption key registration will be retried on the next setup run"
fi

# --- 8. well-known document -------------------------------------------------

log "writing well-known document"
PUBLIC_CONFIG_JSON="$(run_function server:publicConfig '{}')"
[ -n "$PUBLIC_CONFIG_JSON" ] || die "could not read server:publicConfig"
# The volume is mounted by the web container at /var/www/.well-known, so the
# document lives at the volume root (nginx `root /var/www` + `/.well-known/...`).
mkdir -p "$WELL_KNOWN_DIR"
PUBLIC_CONFIG="$PUBLIC_CONFIG_JSON" \
  NAME_VALUE="${WORKSPACE_NAME:-}" \
  SITE_URL_VALUE="$SITE_URL_VALUE" \
  CONVEX_URL_VALUE="$CONVEX_CLOUD_ORIGIN_VALUE" \
  node "$SETUP_DIR/well-known.mjs" > "$WELL_KNOWN_DIR/aulora.json"
log "well-known written to ${WELL_KNOWN_DIR}/aulora.json"

# --- 9. persist generated secrets -------------------------------------------

# On a plain install /host is the repo checkout and .env already exists. On a
# named volume (Coolify) it is empty on the first run; create it so the
# generated secrets are actually written and can be reused on the next deploy.
# Creation (and env_set's temp-file swap) run under a restrictive umask so the
# generated secrets are never world-readable. Failing to create or write the
# file is fatal: silently skipping persistence would let a redeploy regenerate
# AULORA_ENCRYPTION_KEY and make existing ciphertext unreadable.
HOST_ENV_DIR="$(dirname "$HOST_ENV_FILE")"
if [ -d "$HOST_ENV_DIR" ]; then
  UMASK_PREV="$(umask)"
  umask 077
  if [ ! -f "$HOST_ENV_FILE" ]; then
    if ! : > "$HOST_ENV_FILE"; then
      die "cannot create ${HOST_ENV_FILE}"
    fi
    log "created ${HOST_ENV_FILE}"
  fi
  if ! : >> "$HOST_ENV_FILE"; then
    die "cannot write ${HOST_ENV_FILE}"
  fi
  env_set INSTANCE_NAME "$INSTANCE_NAME_RESOLVED" "$HOST_ENV_FILE"
  env_set INSTANCE_SECRET "$INSTANCE_SECRET_RESOLVED" "$HOST_ENV_FILE"
  env_set BETTER_AUTH_SECRET "$BETTER_AUTH_SECRET_VALUE" "$HOST_ENV_FILE"
  [ -n "$VAPID_PUBLIC_KEY_VALUE" ] && env_set VAPID_PUBLIC_KEY "$VAPID_PUBLIC_KEY_VALUE" "$HOST_ENV_FILE"
  [ -n "$VAPID_PRIVATE_KEY_VALUE" ] && env_set VAPID_PRIVATE_KEY "$VAPID_PRIVATE_KEY_VALUE" "$HOST_ENV_FILE"
  env_set VAPID_SUBJECT "$VAPID_SUBJECT_VALUE" "$HOST_ENV_FILE"
  env_set AULORA_EKM_PROVIDER "$AULORA_EKM_PROVIDER_VALUE" "$HOST_ENV_FILE"
  env_set AULORA_EKM_KEY_ID "$AULORA_EKM_KEY_ID_VALUE" "$HOST_ENV_FILE"
  env_set AULORA_ENCRYPTION_KEY_VERSION "$AULORA_ENCRYPTION_KEY_VERSION_VALUE" "$HOST_ENV_FILE"
  env_set AULORA_ENCRYPTION_ENABLED "$AULORA_ENCRYPTION_ENABLED_VALUE" "$HOST_ENV_FILE"
  # Only write the master key back when this run generated it; an operator-set
  # key stays where they put it. Never echo it.
  if [ "$ENCRYPTION_KEY_GENERATED" = "1" ]; then
    env_set AULORA_ENCRYPTION_KEY "$AULORA_ENCRYPTION_KEY_VALUE" "$HOST_ENV_FILE"
  fi
  # Bot secrets: the JWKs go back base64url-encoded (never the raw JSON), and
  # only when this run generated them, so an operator-provided value stays put.
  if [ "$BOT_JWT_GENERATED" = "1" ]; then
    env_set BOT_JWT_PRIVATE_JWK_B64 "$BOT_JWT_PRIVATE_JWK_B64_VALUE" "$HOST_ENV_FILE"
    env_set BOT_JWT_PUBLIC_JWK_B64 "$BOT_JWT_PUBLIC_JWK_B64_VALUE" "$HOST_ENV_FILE"
  fi
  if [ "$BOT_RUNNER_TOKEN_GENERATED" = "1" ]; then
    env_set BOT_RUNNER_TOKEN "$BOT_RUNNER_TOKEN_VALUE" "$HOST_ENV_FILE"
  fi
  if [ "$TRANSCRIBER_TOKEN_GENERATED" = "1" ]; then
    env_set TRANSCRIBER_TOKEN "$TRANSCRIBER_TOKEN_VALUE" "$HOST_ENV_FILE"
  fi
  umask "$UMASK_PREV"
  log "persisted generated secrets to ${HOST_ENV_FILE}"
else
  log "host .env directory not mounted; skipped persisting generated secrets"
fi

# A generated setup token is never stored in the deployment environment. Remove
# one left behind by an older setup image, but keep an explicit operator
# override where they put it.
if [ -z "${SETUP_TOKEN:-}" ] && initialized; then
  convex env remove SETUP_TOKEN >/dev/null 2>&1 || true
fi

log "done"
