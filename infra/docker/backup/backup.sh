#!/usr/bin/env bash
# One Aulora backup run: Postgres dump + Convex export, uploaded to S3, with a
# result recorded back in Convex (`backups:record`).
#
# The caller (entrypoint.sh) has already exported CONVEX_SELF_HOSTED_URL,
# CONVEX_SELF_HOSTED_ADMIN_KEY and BACKUP_TOKEN. Usage:
#
#   backup.sh [cron|manual]
#
# Message content stays encrypted, but artifacts include sensitive metadata.
# Raw database dumps can also contain backend configuration. A non-secret
# encryption manifest records which provider/key version recovery requires.
# Exit code is 0 on success and 1 on failure; a failure is also recorded so the
# admin panel shows it. Nothing here prints secret values.

set -uo pipefail

TRIGGER="${1:-cron}"

INSTANCE_NAME="${INSTANCE_NAME:-aulora}"
BACKUP_DIR="${BACKUP_DIR:-/backup}"
BACKUP_BUCKET="${BACKUP_BUCKET:-aulora-backups}"
BACKUP_RETENTION="${BACKUP_RETENTION:-7}"
POSTGRES_HOST="${POSTGRES_HOST:-postgres}"
POSTGRES_PORT="${POSTGRES_PORT:-5432}"
POSTGRES_USER="${POSTGRES_USER:-convex}"
POSTGRES_PASSWORD="${POSTGRES_PASSWORD:-}"
CONVEX_PROJECT_DIR="${CONVEX_PROJECT_DIR:-/app/packages/convex}"
BACKUP_PLAN="${BACKUP_PLAN:-/app/backup/backup-plan.mjs}"

log() { printf '[backup] %s\n' "$*"; }

# One backup at a time on this volume, whichever container runs it. The lock is on
# the directory itself, so it leaves no file, and it ends with this process.
LOCKED_OUT=0
if [ -r "$BACKUP_DIR" ] && command -v flock >/dev/null 2>&1; then
  exec 9< "$BACKUP_DIR"
  if ! flock -n 9; then
    log "waiting for another backup to finish"
    flock -w "${BACKUP_LOCK_WAIT:-21600}" 9 || LOCKED_OUT=1
  fi
fi

TS="$(node "$BACKUP_PLAN" timestamp)"
DB="$(node "$BACKUP_PLAN" db "$INSTANCE_NAME")"
RUN_DIR="$BACKUP_DIR/$TS"
LOCATION="$(node "$BACKUP_PLAN" prefix "$TS")"
STARTED="$(date +%s)000"
SIZE_BYTES=""
STATUS="failed"
MESSAGE=""

convex() { ( cd "$CONVEX_PROJECT_DIR" && bunx convex "$@" ); }

record() {
  local json
  json="$(
    TOKEN="${BACKUP_TOKEN:-}" \
    STATUS="$STATUS" \
    STARTED="$STARTED" \
    FINISHED="$(date +%s)000" \
    SIZE="$SIZE_BYTES" \
    LOCATION="$LOCATION" \
    MESSAGE="$MESSAGE" \
    TRIGGER="$TRIGGER" \
    REQUEST_ID="${BACKUP_REQUEST_ID:-}" \
    node "$BACKUP_PLAN" record
  )"
  # Recording is best-effort: a missing token or deployment is logged, not fatal.
  if ! convex run backups:record "$json" >/dev/null 2>&1; then
    log "could not record backup result"
  fi
}

fail() {
  STATUS="failed"
  MESSAGE="$1"
  log "FAILED: $1"
  record
  exit 1
}

log "starting ${TRIGGER} backup ${TS} (database ${DB})"

if [ "$LOCKED_OUT" = 1 ]; then
  LOCATION=""
  fail "another backup is still running"
fi

if ! mkdir -p "$RUN_DIR"; then
  LOCATION=""
  fail "cannot write to ${BACKUP_DIR}; check who owns the volume and its free space (see \"If a backup fails\" in the backup guide)"
fi

# 1. Postgres logical dump (custom format, restorable with pg_restore).
if ! PGPASSWORD="$POSTGRES_PASSWORD" pg_dump \
  -h "$POSTGRES_HOST" -p "$POSTGRES_PORT" -U "$POSTGRES_USER" \
  --format=custom --file "$RUN_DIR/postgres.dump" "$DB"; then
  fail "pg_dump failed"
fi

# 2. Convex logical export (also covers S3-backed file storage).
if ! convex export --include-file-storage --path "$RUN_DIR/convex.zip" >/dev/null 2>&1; then
  fail "convex export failed"
fi

# 2b. Non-secret encryption manifest: records which EKM holds the KEK and which
# key version sealed the data, so a restore knows what it needs. Deliberately
# contains no key material (never AULORA_ENCRYPTION_KEY / AULORA_KEK_WRAPPED).
printf '{"provider":"%s","kekId":"%s","keyVersion":"%s","algorithm":"AES-256-GCM","keyMaterialIncluded":false,"note":"Encrypted content requires its original key to restore. Treat all backup artifacts as sensitive."}\n' \
  "${AULORA_EKM_PROVIDER:-local}" \
  "${AULORA_EKM_KEY_ID:-aulora-kek}" \
  "${AULORA_ENCRYPTION_KEY_VERSION:-1}" \
  > "$RUN_DIR/encryption.json"

SIZE_BYTES="$(du -sb "$RUN_DIR" 2>/dev/null | cut -f1)"
SIZE_BYTES="${SIZE_BYTES:-0}"

# 3. Upload both artifacts to S3/MinIO.
if [ "${BACKUP_SKIP_UPLOAD:-0}" != "1" ]; then
  if [ -z "${S3_ENDPOINT_URL:-}" ] || [ -z "${AWS_ACCESS_KEY_ID:-}" ]; then
    fail "no S3 endpoint or credentials configured"
  fi
  # Through stdin: mc takes an argument that starts with "-" for an option.
  if ! printf '%s\n' "$AWS_ACCESS_KEY_ID" "$AWS_SECRET_ACCESS_KEY" |
    mc alias set aulora "$S3_ENDPOINT_URL" >/dev/null 2>&1; then
    fail "could not reach the S3 endpoint"
  fi
  mc mb --ignore-existing "aulora/$BACKUP_BUCKET" >/dev/null 2>&1 || true
  if ! mc cp "$RUN_DIR/postgres.dump" "aulora/$BACKUP_BUCKET/$LOCATION/postgres.dump" >/dev/null 2>&1; then
    fail "uploading the Postgres dump failed"
  fi
  if ! mc cp "$RUN_DIR/convex.zip" "aulora/$BACKUP_BUCKET/$LOCATION/convex.zip" >/dev/null 2>&1; then
    fail "uploading the Convex export failed"
  fi
  if ! mc cp "$RUN_DIR/encryption.json" "aulora/$BACKUP_BUCKET/$LOCATION/encryption.json" >/dev/null 2>&1; then
    fail "uploading the encryption manifest failed"
  fi
fi

# 4. Prune old local run directories (the S3 copies are the durable backups).
if [ "${BACKUP_KEEP_LOCAL:-1}" = "1" ]; then
  node "$BACKUP_PLAN" prune "$BACKUP_DIR" "$BACKUP_RETENTION" >/dev/null 2>&1 || true
fi

STATUS="succeeded"
MESSAGE="postgres dump + convex export uploaded"
record
log "backup ${TS} complete (${SIZE_BYTES} bytes)"
