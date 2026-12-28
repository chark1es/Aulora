#!/usr/bin/env bash
# shellcheck disable=SC2016 # Single quotes keep code for a shell in a container.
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
# Needs Docker with Compose, and root to read the private .env, like an operator.
# Everything it creates has a name of its own.

set -euo pipefail

REGISTRY="${1:?registry of the image to test}"
TAG="${2:?tag of the image to test}"
NEW="$REGISTRY/aulora-backup:$TAG"
PUBLISHED="ghcr.io/chark1es"
OLD="$PUBLISHED/aulora-backup:1.9.1"
OLD_SETUP="$PUBLISHED/aulora-setup:1.9.1"

[ "$(id -u)" = 0 ] || { printf 'run this as root\n' >&2; exit 1; }

DOCKER_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PROJECT="aulora-runner-image-$$"
WORK="$(mktemp -d)"
VOLUMES=()
STACKS=()

# Compose on the current stack: compose [-f <second file>] <command>…
COMPOSE_YML=docker-compose.yml
compose() {
  AULORA_IMAGE_REGISTRY="$REGISTRY" AULORA_IMAGE_TAG="$TAG" \
    docker compose --project-directory "$HOST" -f "$HOST/$COMPOSE_YML" \
    -p "$PROJECT-$STACK" --profile backups "$@"
}

cleanup() {
  docker rm --force "$PROJECT-loop" >/dev/null 2>&1 || true
  for STACK in "${STACKS[@]}"; do
    HOST="$WORK/host-$STACK"
    compose down --volumes >/dev/null 2>&1 || true
  done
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
: > "$WORK/state/privileges"
chmod 666 "$WORK/state/reports" "$WORK/state/privileges"

cat > "$WORK/fake/backend-version.mjs" <<'EOF'
process.exit(0);
EOF
cat > "$WORK/fake/resolve-instance.mjs" <<'EOF'
process.stdout.write(process.argv[2] === "secret" ? "0123456789abcdef".repeat(4) : "aulora");
EOF
cat > "$WORK/fake/bin/bunx" <<'EOF'
#!/bin/sh
# bunx convex env set <name> < value | export … --path <file> | run backups:record <json>
{
  awk '/^(Uid|CapEff|CapBnd|NoNewPrivs):/ { printf "%s ", $2 }' /proc/self/status
  if [ -w "$HOME" ]; then echo home-writable; else echo home-read-only; fi
} > /state/privileges
if [ "$2 $3" = "env set" ]; then
  cat > /dev/null
elif [ "$2" = run ]; then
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

IMAGE_PATH="$(docker image inspect --format '{{range .Config.Env}}{{println .}}{{end}}' "$NEW" |
  sed -n 's/^PATH=//p')"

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

# Sets STACK, HOST and VOLUME to a Compose project of its own, after 1.9.1's setup.
new_stack() {
  STACK="$1"
  STACKS+=("$STACK")
  host_after_setup "$STACK"
  cp "$DOCKER_DIR/docker-compose.yml" "$HOST/"
  # The service as releases up to 1.9.1 defined it.
  sed '/^  backup:$/,/^    profiles:/ { /user: "0:0"/d }' "$HOST/docker-compose.yml" \
    > "$HOST/older-compose.yml"
  # The name Compose gives the service's volume.
  VOLUME="$PROJECT-${STACK}_backup-data"
  VOLUMES+=("$VOLUME")
}

# Runs a command below as on a server with release 1.9.1: its image and service.
on_1_9_1() {
  local REGISTRY="$PUBLISHED" TAG=1.9.1 COMPOSE_YML=older-compose.yml
  "$@"
}

# The Compose service with the stand-ins:
#   in_service [--user <id>] [-e <variable>] [arguments]
in_service() {
  local options=()
  while [ "${1:-}" = --user ] || [ "${1:-}" = -e ]; do
    options+=("$1" "$2")
    shift 2
  done
  compose run --rm --no-deps -T "${options[@]}" \
    -v "$WORK/fake:/fake:ro" -v "$WORK/state:/state" \
    -e SETUP_DIR=/fake -e PATH="/fake/bin:$IMAGE_PATH" \
    -e BACKUP_RUN_ONCE=1 -e BACKUP_SKIP_UPLOAD=1 backup "$@"
}

# One backup through the Compose service, with its own entrypoint and user.
run_service() {
  : > "$WORK/state/reports"
  : > "$WORK/state/privileges"
  in_service "$@" > "$WORK/log" 2>&1
}

# Looks at or prepares the files, in the old image on purpose: Docker gives an
# empty volume the owner that /backup has in the image, and only the new one has
# a /backup. Mounting it there first would repair the volume before the test.
as_root() {
  docker run --rm --user 0 --network none -v "$VOLUME:/backup" -v "$HOST:/host" \
    --entrypoint sh "$OLD" -c "$1"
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

# --- This branch, through the Compose service -----------------------------------
# Every volume below must end with a finished backup without a manual command.
OLD_ID="$(docker run --rm --entrypoint id "$OLD" -u aulora)"
[ "$OLD_ID" != 10001 ] || bad "1.9.1 already has the new id; these checks show nothing"
# HOME is where the MinIO client keeps its settings, so it must be writable.
AS_RUNNER="10001 0000000000000000 0000000000000000 1 home-writable"

backs_up() {
  run_service || bad "the backup failed"
  reported '"status":"succeeded"' || bad "no success was reported"
  [ "$(cat "$WORK/state/privileges")" = "$AS_RUNNER" ] ||
    bad "the backup ran as: $(cat "$WORK/state/privileges")"
}

step "Compose service: new volume, private .env"
new_stack new
# Twice: the first run adds the token's value, the second finds one to replace.
backs_up
backs_up
as_root 'cd /backup && for run in */; do ls -l "$run"; done
  test -s "$(ls -d */ | head -n 1)postgres.dump" && test -s "$(ls -d */ | head -n 1)convex.zip"' ||
  bad "the backup's files are missing"
as_root 'grep -qx "INSTANCE_NAME=aulora" /host/.env && grep -qE "^BACKUP_TOKEN=.{20,}" /host/.env' ||
  bad "the token was not saved, or .env lost a line"
[ "$(as_root 'stat -c "%a %u:%g" /host/.env')" = "600 10001:10001" ] ||
  bad ".env is no longer private to setup's user"
ok "the backup is written and reported without privileges, and .env stays private"

step "Compose service: a volume that 1.9.1 left to root"
new_stack root-volume
# The server as it is today: its runner can't start, but Docker made the volume.
if on_1_9_1 run_service; then
  bad "1.9.1 got past the private .env"
fi
grep -qi 'permission denied' "$WORK/log" || bad "1.9.1 stopped for another reason"
[ "$(as_root 'stat -c %u /backup')" = 0 ] || bad "the volume was expected to belong to root"
# Its operator then used the one-off command from the backup guide.
on_1_9_1 run_service --user 0 -e HOST_ENV_FILE=/dev/null || bad "1.9.1 failed as root"
reported '"status":"succeeded"' || bad "1.9.1 reported no success as root"
first="$(as_root 'cd /backup && ls -d 2*')"
[ "$(as_root "stat -c %u /backup/$first")" = 0 ] || bad "the backup was expected to belong to root"
mkdir "$HOST/outside"
echo untouched > "$HOST/outside/file"
as_root "chown -R 0:0 /host/outside
  ln -s /host/outside /backup/link && ln -s /host/outside/file /backup/$first/link"
backs_up
grep -q 'giving /backup to the runner' "$WORK/log" || bad "the volume was not taken over"
[ -z "$(as_root 'find /backup ! -user 10001')" ] || bad "some files still belong to another user"
[ "$(as_root 'stat -c %u /host/outside /host/outside/file | sort -u')" = 0 ] ||
  bad "a link led out of the volume"
as_root "test -s /backup/$first/postgres.dump" || bad "the first backup is gone"
ok "it is taken over with its backup, and links are not followed"

# A wrong owner deep inside would only be seen, and changed, by a full walk.
as_root "chown 0:0 /backup/$first/postgres.dump"
backs_up
[ "$(as_root "stat -c %u /backup/$first/postgres.dump")" = 0 ] ||
  bad "the whole volume was walked again"
ok "later starts don't walk the volume"

step "Compose service: a volume repaired by hand, with a backup from 1.9.1"
new_stack old-id
# This server works today: the volume was given to 1.9.1's runner, and .env is
# out of its way.
on_1_9_1 compose run --rm --no-deps --user 0 --entrypoint chown backup -R aulora:aulora /backup
on_1_9_1 run_service -e HOST_ENV_FILE=/dev/null || bad "1.9.1 could not make the first backup"
reported '"status":"succeeded"' || bad "1.9.1 did not report the first backup"
first="$(as_root 'cd /backup && ls -d 2*')"
[ "$(as_root "stat -c %u /backup /backup/$first | sort -u")" = "$OLD_ID" ] ||
  bad "the volume or the backup has another owner"
backs_up
as_root "test -s /backup/$first/postgres.dump" || bad "the first backup is gone"
[ -z "$(as_root 'find /backup ! -user 10001')" ] || bad "some files still have the old id"
ok "it is taken over, and the first backup is still there"

step "Compose service: started with --user, and the bridge command"
run_service --user 10001:10001 || bad "the backup failed with --user"
reported '"status":"succeeded"' || bad "no success was reported with --user"
if in_service bridge unknown > "$WORK/log" 2>&1; then
  bad "an unknown bridge command was accepted"
fi
grep -q 'usage: bridge' "$WORK/log" || bad "the bridge command was not reached"
ok "both work"

step "an older Compose file with this image"
# It starts the runner as aulora, so nothing can take the volume over.
new_stack old-compose
on_1_9_1 compose run --rm --no-deps --user 0 --entrypoint sh backup -c 'echo old > /backup/kept'
[ "$(as_root 'stat -c %u /backup')" = 0 ] || bad "the volume was expected to belong to root"
COMPOSE_YML=older-compose.yml
if run_service; then
  bad "a volume of root was expected to refuse the backup"
fi
reported 'cannot write to /backup' || bad "the report doesn't name the volume"
cat "$WORK/state/reports"
# The command from apps/docs/content/backups.md.
compose run --rm --no-deps --user 0 --entrypoint chown backup -R aulora:aulora /backup
run_service || bad "the backup still fails after the guide's command"
reported '"status":"succeeded"' || bad "no success was reported after the guide's command"
COMPOSE_YML=docker-compose.yml
as_root 'grep -qx old /backup/kept' || bad "the old file is gone"
ok "the failure names the volume, and the guide's command repairs it"

step "an update finds a runner that keeps restarting"
# deploy.sh and the updater recreate the runner if this lists one.
new_stack restarting
printf 'services:\n  backup:\n    entrypoint: ["false"]\n' > "$HOST/crash.yml"
compose -f "$HOST/crash.yml" up -d --no-deps backup > "$WORK/log" 2>&1 || bad "it did not start"
for _ in $(seq 20); do
  state="$(docker inspect --format '{{.State.Status}}' "$(compose ps -a -q backup)")"
  [ "$state" != restarting ] || break
  sleep 1
done
[ "$state" = restarting ] || bad "the container is $state"
[ -n "$(compose ps -q backup)" ] || bad "a restarting runner is not listed"
compose stop backup > /dev/null 2>&1
[ -z "$(compose ps -q backup)" ] || bad "a stopped runner is listed"
ok "a restarting runner is listed, and a stopped one is not"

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
