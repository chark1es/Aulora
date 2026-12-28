#!/usr/bin/env bash
# Shows on real images and volumes that the backup runner can write where it must.
#
#   runner-image.sh <registry> <tag>    an aulora-backup image that exists locally
#
# Release 1.9.1 runs first and has to fail, so these checks are known to notice
# the two faults they cover:
#   - a new backup volume belongs to root, but the runner is not root
#   - setup makes .env private to its own user, and the runner was another one
#
# The image's real entrypoint and backup.sh run. Only the server is replaced:
# `bunx` and `pg_dump` are small stand-ins that write files and note reports.
# Needs Docker with Compose. Everything it creates has a name of its own.

set -euo pipefail

REGISTRY="${1:?registry of the image to test}"
TAG="${2:?tag of the image to test}"
NEW="$REGISTRY/aulora-backup:$TAG"
PUBLISHED="ghcr.io/chark1es"
OLD="$PUBLISHED/aulora-backup:1.9.1"
OLD_SETUP="$PUBLISHED/aulora-setup:1.9.1"

DOCKER_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PROJECT="aulora-runner-image-$$"
WORK="$(mktemp -d)"
VOLUMES=()

compose() {
  AULORA_IMAGE_REGISTRY="$REGISTRY" AULORA_IMAGE_TAG="$TAG" \
    docker compose --project-directory "$DOCKER_DIR" -f "$DOCKER_DIR/docker-compose.yml" \
    -p "$PROJECT" --profile backups "$@"
}

cleanup() {
  docker rm --force "$PROJECT-loop" >/dev/null 2>&1 || true
  compose down --volumes >/dev/null 2>&1 || true
  if [ "${#VOLUMES[@]}" -gt 0 ]; then
    docker volume rm --force "${VOLUMES[@]}" >/dev/null 2>&1 || true
  fi
  # Setup gave these files to its own user.
  docker run --rm --user 0 -v "$WORK:/work" --entrypoint sh "$NEW" -c 'rm -rf /work/*' || true
  rm -rf "$WORK"
}
trap cleanup EXIT

step() { printf '\n== %s\n' "$*"; }
ok() { printf 'ok: %s\n' "$*"; }
bad() {
  printf 'NOT OK: %s\n--- runner log\n' "$*" >&2
  cat "$WORK/log" >&2 || true
  exit 1
}

# --- Stand-ins for the server -------------------------------------------------
mkdir -p "$WORK/fake/bin" "$WORK/state"
: > "$WORK/state/reports"
chmod 666 "$WORK/state/reports"

cat > "$WORK/fake/backend-version.mjs" <<'EOF'
process.exit(0);
EOF
cat > "$WORK/fake/resolve-instance.mjs" <<'EOF'
process.stdout.write(process.argv[2] === "secret" ? "0123456789abcdef".repeat(4) : "aulora");
EOF
cat > "$WORK/fake/bin/bunx" <<'EOF'
#!/bin/sh
# bunx convex env set | export … --path <file> | run backups:record <json>
if [ "$2" = run ]; then
  printf '%s\n' "$4" | sed 's/"token":"[^"]*"/"token":"hidden"/' >> /state/reports
elif [ "$2" = export ]; then
  while [ "$#" -gt 1 ]; do
    if [ "$1" = --path ]; then echo snapshot > "$2" || exit 1; fi
    shift
  done
fi
EOF
cat > "$WORK/fake/bin/pg_dump" <<'EOF'
#!/bin/sh
while [ "$#" -gt 1 ]; do
  if [ "$1" = --file ]; then echo dump > "$2" || exit 1; exit 0; fi
  shift
done
exit 2
EOF
chmod -R a+rX "$WORK/fake"
chmod 755 "$WORK/fake/bin/bunx" "$WORK/fake/bin/pg_dump"

# --- Helpers ------------------------------------------------------------------
# Sets VOLUME to a volume that doesn't exist yet; Docker makes it on first use.
new_volume() {
  VOLUME="${PROJECT}_$1"
  VOLUMES+=("$VOLUME")
}

# Sets HOST to a copy of infra/docker as release 1.9.1's setup leaves it.
host_after_setup() {
  HOST="$WORK/host-$1"
  mkdir "$HOST"
  printf 'INSTANCE_NAME=aulora\nBACKUP_TOKEN=\n' > "$HOST/.env"
  docker run --rm --user 0:0 --network none -v "$HOST:/host" "$OLD_SETUP" true
}

as_root() {
  docker run --rm --user 0 --network none -v "$VOLUME:/backup" -v "$HOST:/host" \
    --entrypoint sh "$NEW" -c "$1"
}

# One backup through the image's own entrypoint: run_once <image> [docker options]
run_once() {
  local image="$1"
  shift
  : > "$WORK/state/reports"
  docker run --rm --network none \
    -v "$VOLUME:/backup" -v "$HOST:/host" \
    -v "$WORK/fake:/fake:ro" -v "$WORK/state:/state" \
    -e SETUP_DIR=/fake -e BACKUP_RUN_ONCE=1 -e BACKUP_SKIP_UPLOAD=1 \
    "$@" --entrypoint bash "$image" -c 'PATH="/fake/bin:$PATH" exec /app/backup/entrypoint.sh' \
    > "$WORK/log" 2>&1
}

reported() { grep -qF -- "$1" "$WORK/state/reports"; }

# --- Release 1.9.1: both faults ------------------------------------------------
step "1.9.1 cannot write to a new volume"
new_volume old-new-volume
if docker run --rm --network none -v "$VOLUME:/backup" --entrypoint touch "$OLD" /backup/probe \
  > "$WORK/log" 2>&1; then
  bad "1.9.1 wrote to a new volume; this test no longer shows the fault"
fi
grep -qi 'permission denied' "$WORK/log" || bad "writing failed for another reason"
cat "$WORK/log"
ok "writing to /backup is refused"

HOST="$WORK/host-empty"
mkdir "$HOST"
run_once "$OLD" || true
reported '"status":"failed"' || bad "1.9.1 was expected to report a failed backup"
cat "$WORK/state/reports"
ok "its backup fails, and the report doesn't name the volume"

step "1.9.1 stops at the private .env, even with a volume it owns"
new_volume old-private-env
host_after_setup old
docker run --rm --user 0 -v "$VOLUME:/backup" --entrypoint chown "$OLD" aulora:aulora /backup
if run_once "$OLD"; then
  bad "1.9.1 got past the private .env; this test no longer shows the fault"
fi
grep -qi 'permission denied' "$WORK/log" || bad "it stopped for another reason"
[ ! -s "$WORK/state/reports" ] || bad "1.9.1 was expected to stop without a report"
cat "$WORK/log"
ok "the runner exits before the backup and reports nothing"

step "1.9.1 as root, the way out until an update"
# The options of the one-off command in apps/docs/content/backups.md. Without the
# second one, root would replace the private .env with a readable copy.
new_volume old-as-root
run_once "$OLD" --user 0 -e HOST_ENV_FILE=/dev/null || bad "the backup failed as root"
reported '"status":"succeeded"' || bad "no success was reported as root"
[ "$(as_root 'stat -c "%a %u:%g" /host/.env')" = "600 10001:10001" ] \
  || bad "the run as root changed .env"
ok "the backup is written and reported, and .env is untouched"

# --- This branch ---------------------------------------------------------------
step "this image: new volume, private .env"
new_volume new-volume
host_after_setup new
# Twice: the first run adds the token's value, the second finds one to replace.
for _ in 1 2; do
  run_once "$NEW" || bad "the backup failed"
  reported '"status":"succeeded"' || bad "no success was reported"
done
as_root 'cd /backup && for run in */; do ls -l "$run"; done
  test -s "$(ls -d */ | head -n 1)postgres.dump" && test -s "$(ls -d */ | head -n 1)convex.zip"' \
  || bad "the backup's files are missing"
as_root 'grep -qx "INSTANCE_NAME=aulora" /host/.env && grep -qE "^BACKUP_TOKEN=.{20,}" /host/.env' \
  || bad "the token was not saved, or .env lost a line"
[ "$(as_root 'stat -c "%a %u:%g" /host/.env')" = "600 10001:10001" ] \
  || bad ".env is no longer private to setup's user"
ok "the backup is written and reported, and .env stays private"

step "this image: a volume that an older release made as root"
# Images from before 1.0.1 ran as root but are no longer published, so 1.9.1
# plays that part. The name is the one Compose gives the service's volume.
new_volume backup-data
host_after_setup upgraded
docker run --rm --user 0 -v "$VOLUME:/backup" --entrypoint sh "$OLD" \
  -c 'mkdir /backup/2026-01-01T00-00-00Z && echo old > /backup/2026-01-01T00-00-00Z/postgres.dump'
if run_once "$NEW"; then
  bad "a volume of root was expected to refuse the backup"
fi
reported 'cannot write to /backup' || bad "the report doesn't name the volume"
cat "$WORK/state/reports"
ok "the failure is reported and names the volume"

# The command from apps/docs/content/backups.md, through the real Compose file.
compose run --rm --no-deps --user 0 --entrypoint chown backup -R aulora:aulora /backup
run_once "$NEW" || bad "the backup still fails after the guide's command"
reported '"status":"succeeded"' || bad "no success was reported after the guide's command"
as_root 'grep -qx old /backup/2026-01-01T00-00-00Z/postgres.dump' \
  || bad "the old backup is gone"
ok "the guide's command repairs it and keeps the old backup"

step "this image: a request from Instance admin, next to a one-off backup"
# The loop runs in one container and a one-off backup in another. Both slow
# backups use the same volume, and pg_dump notes when each begins and ends.
new_volume requests
host_after_setup requests
: > "$WORK/state/dumps"
chmod 666 "$WORK/state/dumps"
cat > "$WORK/fake/server.mjs" <<'EOF'
// Answers the runner like a server with one waiting request.
import { createServer } from "node:http";
let waiting = true;
createServer(async (request, response) => {
  let text = "";
  for await (const chunk of request) text += chunk;
  const { path } = JSON.parse(text);
  let value = null;
  if (path === "backups:poll") value = { frozen: false, requested: waiting };
  if (path === "backups:claim") {
    value = waiting ? "request1" : null;
    waiting = false;
  }
  response.end(JSON.stringify({ status: "success", value }));
}).listen(3210, "127.0.0.1");
EOF
mkdir "$WORK/fake/slow"
cat > "$WORK/fake/slow/pg_dump" <<'EOF'
#!/bin/sh
echo begin >> /state/dumps
sleep 15
/fake/bin/pg_dump "$@"
echo end >> /state/dumps
EOF
chmod -R a+rX "$WORK/fake"
chmod 755 "$WORK/fake/slow/pg_dump"
: > "$WORK/state/reports"
# Not the hour that comes next, so no nightly backup joins in.
hour="$(( (10#$(date -u +%H) + 12) % 24 ))"
LOOP="$PROJECT-loop"
docker run --detach --name "$LOOP" --network none \
  -v "$VOLUME:/backup" -v "$HOST:/host" \
  -v "$WORK/fake:/fake:ro" -v "$WORK/state:/state" \
  -e SETUP_DIR=/fake -e BACKUP_SKIP_UPLOAD=1 -e BACKUP_HOUR_UTC="$hour" \
  -e CONVEX_SELF_HOSTED_URL=http://127.0.0.1:3210 \
  --entrypoint bash "$NEW" -c 'node /fake/server.mjs &
    PATH="/fake/slow:/fake/bin:$PATH" exec /app/backup/entrypoint.sh' > /dev/null
for _ in $(seq 60); do
  [ -s "$WORK/state/dumps" ] && break
  sleep 1
done
docker logs "$LOOP" > "$WORK/log" 2>&1
[ -s "$WORK/state/dumps" ] || bad "the request was not picked up within a minute"
docker run --rm --network none -v "$VOLUME:/backup" -v "$HOST:/host" \
  -v "$WORK/fake:/fake:ro" -v "$WORK/state:/state" \
  -e SETUP_DIR=/fake -e BACKUP_RUN_ONCE=1 -e BACKUP_SKIP_UPLOAD=1 \
  --entrypoint bash "$NEW" -c 'PATH="/fake/slow:/fake/bin:$PATH" exec /app/backup/entrypoint.sh' \
  > "$WORK/log" 2>&1 || bad "the one-off backup failed"
grep -q 'waiting for another backup' "$WORK/log" || bad "the two backups did not meet"
[ "$(tr '\n' ' ' < "$WORK/state/dumps")" = "begin end begin end " ] \
  || bad "two backups ran at once: $(tr '\n' ' ' < "$WORK/state/dumps")"
reported '"requestId":"request1"' || bad "the result doesn't name the request"
docker stop --time 5 "$LOOP" > /dev/null
[ "$(docker inspect --format '{{.State.ExitCode}}' "$LOOP")" = 0 ] \
  || bad "the runner did not stop when asked"
ok "the request ran once, the one-off backup waited for it, and the runner stops cleanly"

printf '\nAll runner image checks passed.\n'
