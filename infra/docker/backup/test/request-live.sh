#!/usr/bin/env bash
# shellcheck disable=SC2016 # Single quotes keep code for a shell in a container.
# One backup from the owner's request to the finished files, on a real stack:
# the pinned Convex engine, Postgres, MinIO, setup's deployment and the runner.
#
#   request-live.sh <registry> <tag>    aulora-setup and aulora-backup images
#                                       that exist locally
#
# The owner's calls go through the Convex CLI with the owner's identity, not
# through a browser. Needs Docker with Compose, jq, the default ports, and root
# to read the private .env. All data is synthetic, and the stack is removed.

set -euo pipefail

[ "$(id -u)" = 0 ] || { printf 'run this as root\n' >&2; exit 1; }

export AULORA_IMAGE_REGISTRY="${1:?registry of the images to test}"
export AULORA_IMAGE_TAG="${2:?tag of the images to test}"
export COMPOSE_PROJECT_NAME="aulora-request-$$"
# Half a day away, so no nightly backup joins in.
BACKUP_HOUR_UTC="$(( (10#$(date -u +%H) + 12) % 24 ))"
export BACKUP_HOUR_UTC

WORK="$(mktemp -d)"
cp -r "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)" "$WORK/docker"
cd "$WORK/docker"

compose() { docker compose --profile backups "$@"; }

# Hides values on lines that may hold a secret, but keeps the line.
mask() { sed -E '/token|secret|password/I s#[A-Za-z0-9_+/=-]{20,}#***#g'; }

cleanup() {
  status=$?
  if [ "$status" != 0 ]; then
    compose logs --no-color --tail=60 postgres-init minio-init backup convex-backend | mask || true
  fi
  compose down --volumes --timeout 5 > /dev/null 2>&1 || true
  cd / && rm -rf "$WORK"
}
trap cleanup EXIT

step() { printf '\n== %s (%ss)\n' "$*" "$SECONDS"; }
bad() { printf 'NOT OK: %s\n' "$*" >&2; exit 1; }

# wait_for <seconds> <what> <command…>
wait_for() {
  local deadline=$((SECONDS + $1)) what="$2"
  shift 2
  until "$@"; do
    [ "$SECONDS" -lt "$deadline" ] || bad "$what took too long"
    sleep 2
  done
}

# Runs a function with the deployment's key: convex_run <name> <args> [options]
convex_run() {
  compose run --rm --no-deps -T --entrypoint bash setup -c '
    set -euo pipefail
    cd /app/packages/convex
    export HOME=/tmp
    key="$(generate_key "$INSTANCE_NAME" "$INSTANCE_SECRET" | tail -n 1)"
    export CONVEX_SELF_HOSTED_ADMIN_KEY="$key"
    exec bunx convex run "$@"
  ' convex "$@" 2> "$WORK/convex.log" || { cat "$WORK/convex.log" >&2; return 1; }
}

as_owner() { convex_run "$1" "$2" --identity "{\"subject\":\"$OWNER\"}"; }

step "deploying to a new stack, with a Postgres that starts slowly"
cp .env.example .env
# Postgres runs this on an empty volume while it only listens on its own socket,
# so the health check passes long before the database can be created.
printf 'echo "holding back the first start"\nsleep 15\n' > slow-postgres.sh
cat > slow-postgres.yml <<'EOT'
services:
  postgres:
    volumes:
      - ./slow-postgres.sh:/docker-entrypoint-initdb.d/slow-postgres.sh:ro
EOT
export COMPOSE_FILE=docker-compose.yml:slow-postgres.yml
printf 'OWNER_EMAIL=owner@example.test\nOWNER_PASSWORD=synthetic-%s\n' \
  "$(openssl rand -hex 16)" >> .env
# The buckets and the upload of the backup need it, and it looks like an option.
echo 'MINIO_ROOT_PASSWORD=--synthetic-secret' >> .env
# Starts the engine, Postgres and MinIO, and waits for them.
compose run --rm -T setup > "$WORK/setup.log" 2>&1 ||
  { tail -n 60 "$WORK/setup.log" | mask >&2; bad "setup failed"; }
compose logs --no-color postgres-init > "$WORK/postgres-init.log" 2>&1
cat "$WORK/postgres-init.log"
grep -q 'waiting for Postgres' "$WORK/postgres-init.log" ||
  bad "Postgres answered at once; this test no longer shows the early health check"
# Not `config --images convex-backend`: many Compose versions also list the images
# of the services it depends on.
engine="$(compose config --format json 2> /dev/null | jq -er '.services["convex-backend"].image')"
pinned="$(docker image inspect --format '{{.Id}}' "$engine")"
running="$(docker inspect --format '{{.Image}}' "$(compose ps -q convex-backend 2> /dev/null)")"
printf 'engine: %s\npinned:  %s\nrunning: %s\n' "$engine" "$pinned" "$running"
[ "$running" = "$pinned" ] || bad "the stack does not run the pinned engine"
printf 'Compose %s lists for "config --images convex-backend":\n%s\n' \
  "$(docker compose version --short)" "$(compose config --images convex-backend 2> /dev/null)"
OWNER="$(convex_run bridge:readiness '{}' | jq -er '.ownerIds[0]')"

step "a request without a runner is refused"
if as_owner backups:request '{}' > /dev/null 2> "$WORK/refusal"; then
  bad "the server accepted a request that nobody would answer"
fi
grep -q 'No backup runner takes requests' "$WORK/refusal" || { cat "$WORK/refusal"; bad "wrong reason"; }

step "starting the runner"
compose up -d --no-deps backup > "$WORK/up.log" 2>&1 ||
  { mask < "$WORK/up.log" >&2; bad "the runner did not start"; }
checked_in() { as_owner backups:status '{}' | jq -e '.runner.seenAt != null' > /dev/null; }
wait_for 90 "the runner's first check-in" checked_in

step "requesting a backup, twice"
request="$(as_owner backups:request '{}' | jq -er .)"
[ "$(as_owner backups:request '{}' | jq -er .)" = "$request" ] || bad "a second request was added"
requested_at=$SECONDS
finished() {
  row="$(as_owner backups:list '{}' | jq -c --arg id "$request" '.[] | select(.id == $id)')"
  printf '%s %ss\n' "$(jq -r .status <<< "$row")" "$((SECONDS - requested_at))"
  [[ "$(jq -r .status <<< "$row")" =~ ^(succeeded|failed)$ ]]
}
wait_for 180 "the requested backup" finished
jq . <<< "$row"
[ "$(jq -r .status <<< "$row")" = succeeded ] || bad "the backup failed"
[ "$(as_owner backups:list '{}' | jq length)" = 1 ] || bad "there is more than one run"
[ "$(as_owner backups:status '{}' | jq -r .request)" = null ] || bad "the request is still open"

step "checking its files"
location="$(jq -r .location <<< "$row")"
compose run --rm --no-deps -T --entrypoint bash backup -c '
  set -euo pipefail
  cd "/backup/${1#backups/}" && ls -l
  pg_restore --list postgres.dump > /dev/null
  export HOME=/tmp
  printf "%s\n" "$AWS_ACCESS_KEY_ID" "$AWS_SECRET_ACCESS_KEY" |
    mc alias set store "$S3_ENDPOINT_URL" > /dev/null
  for file in postgres.dump convex.zip encryption.json; do
    test -s "$file"
    mc stat "store/$BACKUP_BUCKET/$1/$file" > /dev/null
  done
' check "$location" 2> "$WORK/files.log" || { cat "$WORK/files.log" >&2; bad "a file is missing"; }

step "turning nightly backups off reaches the running runner"
as_owner instance:updateBackups '{"enabled":false}' > /dev/null
told() { [[ "$(compose logs --no-color backup 2>&1)" == *"nightly backups are off in Instance admin"* ]]; }
wait_for 60 "the change of the setting" told

step "done"
