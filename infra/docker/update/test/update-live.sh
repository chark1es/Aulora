#!/usr/bin/env bash
# shellcheck disable=SC2016 # Single quotes keep dollar signs as they are.
# Updates a real server from the published release 1.9.1 to this checkout, the
# way an operator does, with the Compose version of this machine.
#
#   update-live.sh apply      ./update.sh --apply, then a new server with install.sh
#   update-live.sh restart    ./update.sh --download, then --restart
#
# This checkout becomes a synthetic release in a scratch Git repository, with its
# images in a local registry. Nothing is published, and the version of this
# repository doesn't change. A registry mirror is a supported setup, so 1.9.1's
# published images are copied there too, unchanged.
#
# Needs Docker with Compose and Buildx, Bun, Git, jq, Python, the default ports,
# the history back to v1.9.1, and root, like an operator. All data is synthetic.
set -euo pipefail

SCENARIO="${1:?apply or restart}"
[ "$(id -u)" = 0 ] || { printf 'run this as root\n' >&2; exit 1; }
# The job's own output, for whatever fails while a block below writes to a log.
exec 3>&1 4>&2

FROM=1.9.1
TO=1.99.0
SOURCE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)"
MIRROR=localhost:5000/aulora
SERVICES=(web setup smtp-gateway bot-runner transcriber backup)
WORK="$(mktemp -d)"
SERVER="$WORK/server"
FEED=8099

# Git settings and the updater's caches stay in here.
export HOME="$WORK/home"
mkdir "$HOME"
git config --global --add safe.directory '*'
git config --global user.name ci
git config --global user.email ci@example.test
git config --global advice.detachedHead false

step() { printf '\n== %s (%ss)\n' "$*" "$SECONDS"; }
ok() { printf 'ok: %s\n' "$*"; }
bad() { printf 'NOT OK: %s\n' "$*" >&2; exit 1; }

# Compose in the server's checkout, as an operator types it there.
server() { ( cd "$SERVER/infra/docker" && "$@" ); }
compose() { server docker compose --profile backups "$@" 2> /dev/null; }

# Hides values on lines that may hold a secret, but keeps the line: a registry's
# "failed to fetch anonymous token" is a reason to know.
mask() { sed -E '/token|secret|password/I s#[A-Za-z0-9_+/=-]{20,}#***#g'; }

# A download from the internet, tried three times. Nothing that this tests is
# tried again.
download() {
  local attempt
  for attempt in 1 2 3; do
    if "$@"; then return 0; fi
    printf 'download failed (attempt %s of 3): %s\n' "$attempt" "$*" >&3
    [ "$attempt" = 3 ] || sleep "$((attempt * 10))"
  done
  return 1
}

# A command on the server that notes in the log when it began.
run() {
  printf '\n+ %s (%ss)\n' "$*" "$SECONDS"
  server "$@"
}

cleanup() {
  local status=$?
  # A block's redirection is still in place if a command in it failed.
  exec >&3 2>&4
  if [ "$status" != 0 ]; then
    printf '\nfailed with status %s after %ss\n' "$status" "$SECONDS"
    # The newest last, each under its name.
    for file in $(ls -tr "$WORK"/*.log 2> /dev/null); do
      printf '\n--- %s\n' "$(basename "$file")"
      tail -n 40 "$file" | mask || true
    done
    printf '\n--- containers\n'
    compose ps -a || true
    compose logs --no-color --tail=30 \
      postgres postgres-init minio minio-init setup backup web convex-backend | mask || true
  fi
  compose down --volumes --timeout 5 > /dev/null || true
  docker rm --force aulora-ci-registry > /dev/null 2>&1 || true
  kill "$(cat "$WORK/feed.pid" 2> /dev/null)" 2> /dev/null || true
  cd / && rm -rf "$WORK"
}
trap cleanup EXIT

# --- The synthetic release -------------------------------------------------------
step "preparing release $TO from $(git -C "$SOURCE" rev-parse --short HEAD)"
git init --quiet --bare "$WORK/origin.git"
git -C "$SOURCE" push --quiet "$WORK/origin.git" "HEAD:refs/heads/main" "refs/tags/v$FROM"
git clone --quiet --branch main "$WORK/origin.git" "$WORK/release"
(
  cd "$WORK/release"
  bun scripts/set-version.mjs "$TO"
  git commit --quiet --all --message "synthetic release for this test"
  git tag "v$TO"
  git push --quiet origin main "v$TO"
)

mkdir "$WORK/feed"
printf '{"version":"%s","notes":"synthetic"}\n' "$TO" > "$WORK/feed/latest.json"
python3 -m http.server "$FEED" --bind 127.0.0.1 --directory "$WORK/feed" \
  > /dev/null 2>&1 3>&- 4>&- &
printf '%s' "$!" > "$WORK/feed.pid"

# registry:2.8.3
REGISTRY=registry@sha256:a3d8aaa63ed8681a604f1dea0aa03f100d5895b6a58ace528858a7b332415373
download docker pull --quiet "$REGISTRY"
docker run --detach --name aulora-ci-registry --publish 127.0.0.1:5000:5000 "$REGISTRY" > /dev/null
for service in "${SERVICES[@]}"; do
  image="aulora-$service"
  download docker pull --quiet "ghcr.io/chark1es/$image:$FROM"
  docker tag "ghcr.io/chark1es/$image:$FROM" "$MIRROR/$image:$FROM"
  docker push --quiet "$MIRROR/$image:$FROM"
done > "$WORK/mirror.log" 2>&1

step "building its images"
(
  cd "$WORK/release/infra/docker"
  export AULORA_IMAGE_REGISTRY="$MIRROR" AULORA_IMAGE_TAG="$TO"
  docker compose --profile backups build "${SERVICES[@]}"
  docker compose --profile backups push "${SERVICES[@]}"
) > "$WORK/build.log" 2>&1
# The server has to pull them, not find them here.
for service in "${SERVICES[@]}"; do
  docker image rm "$MIRROR/aulora-$service:$TO" > /dev/null
done

# --- The server ------------------------------------------------------------------
version() {
  curl -fsS http://127.0.0.1:3210/api/query -H 'content-type: application/json' \
    -d '{"path":"server:publicConfig","args":{},"format":"json"}' | jq -er .value.version
}

container() { compose ps -a -q "$1"; }
state() { docker inspect --format "{{$2}}" "$(container "$1")"; }

# Says what is wrong with the server, or nothing.
trouble() {
  local service
  for service in convex-backend web; do
    [ "$(state "$service" .State.Health.Status)" = healthy ] || echo "$service is not healthy"
  done
  for service in smtp-gateway bot-runner transcriber; do
    [ "$(state "$service" .State.Status)" = running ] || echo "$service is not running"
  done
  curl -fsS -o /dev/null http://127.0.0.1:8080/ 2> /dev/null || echo "the web app does not answer"
  version > /dev/null 2>&1 || echo "the backend does not answer"
}

healthy() {
  local found
  for _ in $(seq 60); do
    found="$(trouble)"
    [ -n "$found" ] || return 0
    sleep 2
  done
  bad "$found"
}

step "installing the published $FROM"
git clone --quiet --branch "v$FROM" "$WORK/origin.git" "$SERVER"
cp "$SERVER/infra/docker/.env.example" "$SERVER/infra/docker/.env"
cat >> "$SERVER/infra/docker/.env" <<EOF
AULORA_IMAGE_REGISTRY=$MIRROR
AULORA_UPDATE_MANIFEST_URL=http://127.0.0.1:$FEED/latest.json
OWNER_EMAIL=owner@example.test
OWNER_PASSWORD=synthetic-$(openssl rand -hex 16)
EOF
# Its setup stops when a token that it generates starts with "-", which happens to
# one new server in 21. It has not saved any by then, so the next try gets others.
first_start() {
  local setup
  for _ in 1 2 3; do
    ! run docker compose up -d --no-build || return 0
    setup="$(compose logs --no-color setup)"
    [[ "$setup" == *"error: unknown option '-"* ]] || return 1
    echo "a generated token starts with a dash; trying again"
  done
  return 1
}
# The commands of its install.sh, including the backup runner.
{
  # Also gets the engine, Postgres and MinIO, from ghcr.io and Docker Hub.
  download run docker compose pull --quiet
  first_start
  run docker compose up -d --no-deps --force-recreate bot-runner transcriber
  run docker compose --profile backups pull --quiet backup
  run docker compose --profile backups up -d --no-build
} > "$WORK/install.log" 2>&1
healthy
[ "$(version)" = "$FROM" ] || bad "the server reports $(version)"
[ "$(state backup .Config.Image)" = "$MIRROR/aulora-backup:$FROM" ] || bad "another backup image runs"
# The update has to cope with a runner that restarts forever, so wait until it does.
for _ in $(seq 60); do
  [ "$(state backup .RestartCount)" -lt 2 ] || break
  sleep 2
done
[ "$(state backup .RestartCount)" -ge 2 ] || bad "the backup runner of $FROM was expected to restart"
ok "$FROM runs, and its backup runner keeps restarting"
printf 'its backup runner: %s, %s restarts\n' "$(state backup .State.Status)" \
  "$(state backup .RestartCount)"
printf 'Compose %s lists %s images for "config --images convex-backend"\n' \
  "$(docker compose version --short)" "$(compose config --images convex-backend | wc -l)"

updated() {
  healthy
  [ "$(version)" = "$TO" ] || bad "the server reports $(version) instead of $TO"
  for service in web smtp-gateway bot-runner transcriber backup; do
    [ "$(state "$service" .Config.Image)" = "$MIRROR/aulora-$service:$TO" ] ||
      bad "$service still runs $(state "$service" .Config.Image)"
  done
  [ "$(cat "$SERVER/infra/docker/.deployed-version")" = "$TO" ] || bad "the version stamp is wrong"
  sleep 20
  [ "$(state backup .State.Status) $(state backup .RestartCount)" = "running 0" ] ||
    bad "the backup runner is $(state backup .State.Status)"
  ok "the server and its backup runner run $TO"

  server docker compose --profile backups run --rm --no-deps -T -e BACKUP_RUN_ONCE=1 backup \
    > "$WORK/backup.log" 2>&1 || bad "the backup failed"
  grep -E '^\[backup\] backup [^ ]+ complete' "$WORK/backup.log" || bad "the backup did not finish"
  if grep -q 'could not record' "$WORK/backup.log"; then bad "the result was not recorded"; fi
  ok "a backup finished on the volume that $FROM left behind, and is recorded"
}

# Prints the status of a sign-in: sign_in <password>
sign_in() {
  jq -n --arg password "$1" '{email: "first@example.test", $password}' |
    curl -sS -o "$WORK/sign-in.json" -w '%{http_code}' -H 'content-type: application/json' \
      -H 'origin: http://localhost:8080' --data-binary @- \
      http://127.0.0.1:3211/api/auth/sign-in/email
}

# What the mail gateway answers to an empty mail with the server's secret: 400 if
# it knows the secret, and 401 if not.
gateway_answer() {
  local secret
  # shellcheck source=../../helpers.sh
  secret="$(. "$SERVER/infra/docker/helpers.sh" && env_get INSTANCE_SECRET "$SERVER/infra/docker/.env")"
  compose exec -T -e GIVEN="$secret" smtp-gateway python -c '
import os, urllib.error, urllib.request
given = {"Authorization": "Bearer " + os.environ["GIVEN"]}
try:
    print(urllib.request.urlopen(urllib.request.Request("http://127.0.0.1:8787/send", b"{}", given)).status)
except urllib.error.HTTPError as error:
    print(error.code)
'
}

# The runner is the last thing that install.sh starts. It saves its token first,
# which must not meet the next run of setup.
runner_ready() {
  for _ in $(seq 60); do
    [[ "$(compose logs --no-color backup)" != *"backup runner ready"* ]] || return 0
    sleep 2
  done
  bad "the backup runner did not get ready"
}

# The owner given to install.sh can sign in, also after it runs a second time.
installed() {
  local words team attempt started
  # Everything that .env treats in its own way.
  words=' two $words, ${ONE} #more "quoted" and '"'single'"' \ at the end\'
  team='Theo "T" #1 $team'
  step "a new server, with install.sh of $TO"
  compose down --volumes --timeout 5 > /dev/null || bad "the first server did not stop"
  SERVER="$WORK/new-server"
  git clone --quiet --branch "v$TO" "$WORK/origin.git" "$SERVER"
  for attempt in first second; do
    started="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
    AULORA_IMAGE_REGISTRY="$MIRROR" "$SERVER/install.sh" --name "$team" --backups \
      --email first@example.test --password "$words" > "$WORK/new-$attempt.log" 2>&1 ||
      bad "install.sh failed the $attempt time"
    healthy
    [ "$(sign_in "$words")" = 200 ] || bad "the owner can't sign in after the $attempt time"
    jq -e '.user.email == "first@example.test"' "$WORK/sign-in.json" > /dev/null ||
      bad "someone else signed in"
    grep 'sign in as first@example.test' "$WORK/new-$attempt.log" || bad "it names another owner"
    runner_ready
    [ "$(gateway_answer)" = 400 ] || bad "the mail gateway refuses the server after the $attempt time"
    # Only this run: Compose may keep the container of the one before.
    compose logs --no-color --since "$started" setup > "$WORK/setup-$attempt.log" 2>&1
  done
  # The sign-in proves the first run, whose log goes away with its container.
  grep 'already initialized; skipping owner' "$WORK/setup-second.log" ||
    bad "setup did something else the second time"
  [ "$(sign_in "${words% *}")" = 401 ] || bad "another password was not refused"
  [ "$(version)" = "$TO" ] || bad "the new server reports $(version)"
  [ "$(state backup .State.Status)" = running ] || bad "the backup runner has stopped again"
  curl -fsS http://127.0.0.1:3210/api/query -H 'content-type: application/json' \
    -d '{"path":"server:publicConfig","args":{},"format":"json"}' |
    jq -e --arg team "$team" '.value.name == $team' > /dev/null || bad "the workspace has another name"
  if grep -qF -- "$words" "$WORK"/new-*.log "$WORK"/setup-*.log; then bad "a log shows the password"; fi
  ok "the owner given to install.sh signs in, and a second run changes nothing"
}

case "$SCENARIO" in
  apply)
    # Setup has to pass on what looks like an option.
    echo 'TURN_SECRET=--synthetic-secret' >> "$SERVER/infra/docker/.env"
    step "./update.sh --apply"
    server ./update.sh --apply > "$WORK/update.log" 2>&1 || bad "the update failed"
    tail -n 5 "$WORK/update.log"
    updated
    installed
    ;;
  restart)
    step "./update.sh --download"
    server ./update.sh --download > "$WORK/download.log" 2>&1 || bad "the download failed"
    before="$(compose ps -q | sort)"

    step "./update.sh --restart, run by the updater of $FROM"
    if server ./update.sh --restart > "$WORK/restart.log" 2>&1; then
      bad "$FROM's updater got past its check; correct the guide"
    fi
    grep 'Expected one engine image' "$WORK/restart.log" || bad "it stopped for another reason"
    [ "$(git -C "$SERVER" describe --tags --exact-match)" = "v$TO" ] ||
      bad "the checkout was expected to have moved"
    [ "$(compose ps -q | sort)" = "$before" ] || bad "containers were changed"
    [ "$(version)" = "$FROM" ] || bad "the server reports $(version)"
    healthy
    jq -e '.state == "ready" and .error != null' "$SERVER/infra/docker/.update-status.json" \
      > /dev/null || bad "the update can't be tried again"
    ok "the checkout moved, and the server still runs $FROM in the same containers"

    grep -q serviceImage "$SERVER/infra/docker/update/stage.mjs" || bad "the updater is still the old one"
    step "./update.sh --restart again, now with the code of $TO"
    server ./update.sh --restart > "$WORK/again.log" 2>&1 || bad "the second attempt failed"
    updated
    ;;
  *) bad "unknown scenario $SCENARIO" ;;
esac
step "done"
