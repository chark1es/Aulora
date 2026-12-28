#!/usr/bin/env bash
# Rehearses the move to 2.0 on a disposable 1.9.1 server, one step at a time.
# docs/rust-redesign/bridge-rehearsal.md says what each step proves and what to
# do when it fails. The manual workflow runs the same steps in the same order.
#
#   sudo scripts/ci/bridge-rehearsal.sh <step>
#
# It uses its own directory, Compose project names and ports, so it never
# touches another Aulora server on the machine.
set -euo pipefail

FROM_TAG="v1.9.1"
REPOSITORY="${REHEARSAL_REPOSITORY:-https://github.com/chark1es/Aulora.git}"
ROOT="${REHEARSAL_DIR:-/srv/aulora-bridge-rehearsal}"
SOURCE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
LIVE_PROJECT="aulora-rehearsal"
RESTORED_PROJECT="aulora-rehearsal-restored"
# 2.0. The version only has to look like one of 2.x, because old apps are told it.
NEXT_REF="${REHEARSAL_NEXT_REF:-main}"
NEXT_VERSION="2.0.0-rehearsal.1"
NEXT_PROJECT="aulora-rehearsal-next"
SITE="$ROOT/site"
REPORT="$ROOT/report"

say() { printf '\n==> %s\n' "$*"; }
die() { printf 'FAILED: %s\n' "$*" >&2; exit 1; }

# Says how long a command took, and passes its result on.
timed() {
  local from="$SECONDS" code=0
  "$@" || code=$?
  printf '    took %s seconds: %s\n' "$((SECONDS - from))" "${*:1:3}" >&2
  return "$code"
}

[ "$(id -u)" = 0 ] || die "run this as root: setup takes ownership of the stack's .env file"

# --- one stack ---------------------------------------------------------------

set_env() {
  local file="$1" key="$2" value="$3"
  sed -i "/^#* *${key}=/d" "$file"
  printf '%s=%s\n' "$key" "$value" >> "$file"
}

# Ports are the defaults plus an offset, so the two stacks can run together.
configure() {
  local file="$1" project="$2" offset="$3"
  set_env "$file" COMPOSE_PROJECT_NAME "$project"
  set_env "$file" SITE_URL "http://localhost:$((8080 + offset))"
  set_env "$file" CONVEX_CLOUD_ORIGIN "http://localhost:$((3210 + offset))"
  set_env "$file" CONVEX_URL "http://localhost:$((3210 + offset))"
  set_env "$file" WEB_PORT "$((8080 + offset))"
  set_env "$file" CONVEX_API_PORT "$((3210 + offset))"
  set_env "$file" CONVEX_SITE_PORT "$((3211 + offset))"
  set_env "$file" DASHBOARD_PORT "$((6791 + offset))"
  set_env "$file" POSTGRES_PORT "$((5432 + offset))"
  set_env "$file" MINIO_PORT "$((9000 + offset))"
  set_env "$file" MINIO_CONSOLE_PORT "$((9001 + offset))"
}

checkout() {
  local directory="$1" ref="$2"
  [ -d "$directory" ] || git clone --quiet "$REPOSITORY" "$directory"
  git -C "$directory" fetch --quiet --tags origin
  git -C "$directory" checkout --quiet --detach "$ref"
}

bridge_ref() { git -c safe.directory="$SOURCE" -C "$SOURCE" rev-parse HEAD; }

# in_stack <live|restored> <command...>: runs in that stack's Compose directory.
in_stack() {
  local stack="$1"
  shift
  (cd "$ROOT/$stack/infra/docker" && "$@")
}

bridge() {
  local stack="$1"
  shift
  in_stack "$stack" docker compose --profile backups run -T --rm --no-deps \
    -e BRIDGE_ALLOW_UNRELEASED=1 backup bridge "$@"
}

driver() {
  local offset=10000
  if [ "$1" = restored ]; then offset=20000; fi
  shift
  REHEARSAL_DIR="$ROOT" \
    REHEARSAL_WEB="http://localhost:$((8080 + offset))" \
    REHEARSAL_API="http://localhost:$((3210 + offset))" \
    REHEARSAL_SITE="http://localhost:$((3211 + offset))" \
    REHEARSAL_NEXT="http://localhost:38080" \
    REHEARSAL_OWNER_PASSWORD="$(cat "$ROOT/owner-password")" \
    node "$SOURCE/scripts/ci/bridge-rehearsal.mjs" "$@"
}

# take_export <stack> <target>: exports, then copies the result out of the volume.
take_export() {
  local stack="$1" target="$2" project="$3" output directory
  output="$(bridge "$stack" export 2>&1)" || { printf '%s\n' "$output"; die "the export was refused"; }
  printf '%s\n' "$output"
  directory="$(printf '%s\n' "$output" | sed -n 's|.*export ready in /backup/||p' | tr -d '\r')"
  [ -n "$directory" ] || die "the export did not say where it is"
  rm -rf "$target"
  mkdir -p "$target"
  docker run --rm --entrypoint cp -v "${project}_backup-data:/from:ro" -v "$target:/to" \
    postgres:17-alpine -a "/from/$directory/." /to/
  chmod 0755 "$target"
  printf '%s\n' "$output" | sed -n 's|.*manifest SHA-256: \([0-9a-f]\{64\}\).*|\1|p' > "$target.sha256"
  [ -s "$target.sha256" ] || die "the export did not print its digest"
}

# --- 2.0 ---------------------------------------------------------------------

ctl() { "$ROOT/auloractl" "$@" --dir "$SITE"; }

# setting <file> <name>: as the file has it, without quotes around it.
setting() { sed -n "s/^$2=//p" "$1" | tail -n 1 | tr -d "'\""; }

answers_with() {
  local expected="$1" address="$2" status _
  for _ in {1..90}; do
    status="$(curl -s -o /dev/null -w '%{http_code}' --max-time 5 "$address")" || true
    if [ "$status" = "$expected" ]; then return; fi
    sleep 2
  done
  die "$address answered $status and not $expected"
}

# It knows that a rehearsal sends no test mail on purpose, and calls that a success.
start_next() {
  local code=0
  ctl install --yes --local-images "$NEXT_VERSION" || code=$?
  [ "$code" = 0 ] || die "auloractl ended with $code"
  answers_with 200 http://localhost:38080/health/ready
}

# --- steps -------------------------------------------------------------------

# The setup of 1.9.1 stops when a token that it generates starts with "-", which
# happens to one new server in 21. It has not saved any by then, so the next try
# gets others. Later releases don't have this fault.
first_start() {
  local setup _
  for _ in 1 2 3; do
    if in_stack live docker compose up -d --no-build; then return 0; fi
    setup="$(in_stack live docker compose logs --no-color setup)"
    [[ "$setup" == *"error: unknown option '-"* ]] || return 1
    say "a generated token starts with a dash; trying again"
  done
  return 1
}

step_start() {
  [ ! -e "$ROOT" ] || die "$ROOT exists; run the clean step first"
  mkdir -p "$REPORT"
  chmod 0700 "$ROOT"
  (umask 077 && printf 'synthetic-%s' "$(openssl rand -hex 16)" > "$ROOT/owner-password")
  checkout "$ROOT/live" "$FROM_TAG"
  local file="$ROOT/live/infra/docker/.env"
  cp "$ROOT/live/infra/docker/.env.example" "$file"
  configure "$file" "$LIVE_PROJECT" 10000
  set_env "$file" WORKSPACE_NAME "Rehearsal"
  set_env "$file" OWNER_EMAIL "owner@example.test"
  set_env "$file" OWNER_PASSWORD "$(cat "$ROOT/owner-password")"
  set_env "$file" SEND_RATE_LIMIT 100000
  set_env "$file" UPLOAD_RATE_LIMIT 100000
  # As install.sh does it. The deploy.sh of 1.9.1 stops with "Expected one engine
  # image": its Compose call also lists the images of the engine's dependencies.
  in_stack live docker compose pull --quiet
  first_start || die "1.9.1 did not start; its log says why"
  # `setup` may have just made the tokens these two read.
  in_stack live docker compose up -d --no-deps --force-recreate bot-runner transcriber
  local web
  web="$(in_stack live docker compose ps -q web)"
  docker inspect --format '{{.Config.Image}}' "$web" | grep -q 'aulora-web:1\.9\.1$' \
    || die "the stack does not run the published 1.9.1 images"
}

step_seed() {
  driver live seed
  driver live check
}

step_upgrade() {
  checkout "$ROOT/live" "$(bridge_ref)"
  set_env "$ROOT/live/infra/docker/.env" AULORA_IMAGE_TAG local
  in_stack live ./deploy.sh --build
  in_stack live docker compose --profile backups build backup
  bridge live status
  driver live check
}

step_accounts() {
  driver live accounts
  driver live check
}

step_prepare() {
  local before after from="$SECONDS" rows
  before="$(bridge live status)"
  bridge live prepare
  say "the backfills took $((SECONDS - from)) seconds"
  after="$(bridge live status)"
  printf '%s\n' "$after"
  # The cron finishes a server by itself if it sees all messages in one tick.
  if grep -q 'attachmentScopes: NOT finished' <<< "$before"; then
    rows="$(sed -n 's/.*attachmentScopes: finished (\([0-9]*\) rows).*/\1/p' <<< "$after")"
    driver live prepared "$rows"
  else
    say "attachmentScopes had finished before, so this run says nothing about its pages"
  fi
}

step_freeze() {
  local traffic
  driver live keep-session
  rm -f "$ROOT/load.stop"
  driver live traffic &
  traffic=$!
  # Whatever fails below, the load must stop with it.
  trap 'touch "$ROOT/load.stop"' EXIT
  sleep 5
  bridge live drain
  driver live draining
  timed bridge live freeze
  sleep 5
  touch "$ROOT/load.stop"
  wait "$traffic"
  in_stack live docker compose stop bot-runner transcriber
  bridge live gate 2.0.0
}

step_frozen() { driver live frozen; }

step_export() {
  say "an unreleased image must be refused unless it is allowed"
  local output
  if output="$(in_stack live docker compose --profile backups run -T --rm --no-deps \
    backup bridge export 2>&1)"; then
    die "an unreleased image was accepted"
  fi
  grep -q 'not a release build' <<< "$output" || { printf '%s\n' "$output"; die "refused for another reason"; }
  local from="$SECONDS"
  take_export live "$ROOT/export" "$LIVE_PROJECT"
  say "the export took $((SECONDS - from)) seconds"
  ls -lh "$ROOT/export"
  cp "$ROOT/export/manifest.json" "$REPORT/manifest.json"
  driver live exported "$ROOT/export"
}

step_verify() {
  local verify=(docker compose --profile backups run -T --rm --no-deps -v)
  in_stack live "${verify[@]}" "$ROOT/export:/copy:ro" backup bridge verify /copy
  say "a changed copy must be refused"
  rm -rf "$ROOT/changed"
  cp -a "$ROOT/export" "$ROOT/changed"
  printf 'x' >> "$ROOT/changed/convex.zip"
  if in_stack live "${verify[@]}" "$ROOT/changed:/copy:ro" backup bridge verify /copy; then
    die "a changed archive was accepted"
  fi
  rm -rf "$ROOT/changed"
}

# A branch on GitHub, a tag or a commit.
step_build() {
  local ref="$NEXT_REF" rust target
  mkdir -p "$REPORT"
  checkout "$ROOT/next" "$(bridge_ref)"
  if git -C "$ROOT/next" rev-parse --quiet --verify "origin/$ref^{commit}" > /dev/null; then
    ref="origin/$ref"
  fi
  git -C "$ROOT/next" checkout --quiet --detach "$ref"
  git -C "$ROOT/next" log -1 --format='2.0 is %H, %cd' | tee "$REPORT/next-commit.txt"
  # `--local-images` looks for these names.
  for target in server tools proxy; do
    docker build -f "$ROOT/next/rust/deploy/Dockerfile" --target "$target" \
      --build-arg "AULORA_VERSION=$NEXT_VERSION" -t "aulora-$target:$NEXT_VERSION" "$ROOT/next/rust"
  done
  # The compiler of the images, on a system that is older than the ones that run this.
  rust="$(sed -n 's/^FROM rust:\([0-9.]*\)-.*/\1/p' "$ROOT/next/rust/deploy/Dockerfile" | head -n 1)"
  [ -n "$rust" ] || die "the Dockerfile of 2.0 names no Rust version"
  docker run --rm -v "$ROOT/next:/src" -w /src/rust -e "RUSTUP_TOOLCHAIN=$rust" \
    "rust:$rust-slim-bookworm" cargo build -p aulora-operator --locked
  install -m 0755 "$ROOT/next/rust/target/debug/auloractl" "$ROOT/auloractl"
}

# From one machine to another, because the workflow builds 2.0 while 1.9.1 runs.
step_pack() {
  docker save -o "$ROOT/next-images.tar" \
    "aulora-server:$NEXT_VERSION" "aulora-tools:$NEXT_VERSION" "aulora-proxy:$NEXT_VERSION"
  tar -C "$ROOT" -czf "$ROOT/next.tar.gz" next-images.tar auloractl report/next-commit.txt
  rm "$ROOT/next-images.tar"
}

step_unpack() {
  tar -C "$ROOT" -xzf "$ROOT/next.tar.gz"
  docker load -i "$ROOT/next-images.tar"
  rm "$ROOT/next-images.tar" "$ROOT/next.tar.gz"
  cat "$REPORT/next-commit.txt"
}

# As operators do it who use the machine of the old server. See import.md, "Procedure".
step_import() {
  local old="$ROOT/old.env" name code=0
  (umask 077 && cat > "$ROOT/answers" <<ANSWERS
AULORA_SITE_URL=http://localhost:18080
COMPOSE_PROJECT_NAME=$NEXT_PROJECT
AULORA_HTTP_BIND=127.0.0.1:38080
AULORA_HTTPS_BIND=127.0.0.1:38443
OWNER_EMAIL=owner@example.test
AULORA_EMAIL_FROM='Aulora <aulora@example.test>'
SMTP_HOST=mail.example.test
SMTP_TLS=starttls
ANSWERS
  )
  ctl install --yes --no-start --local-images "$NEXT_VERSION" --answers "$ROOT/answers"
  say "the settings of the old server"
  (umask 077 && cp "$ROOT/live/infra/docker/.env" "$old")
  printf 'yes\n%.0s' {1..20} | ctl import --old-env "$old"
  for name in AULORA_ENCRYPTION_KEY BETTER_AUTH_SECRET VAPID_PUBLIC_KEY VAPID_PRIVATE_KEY \
    SEND_RATE_LIMIT UPLOAD_RATE_LIMIT; do
    [ -n "$(setting "$old" "$name")" ] || die "the old server has no $name"
    [ "$(setting "$SITE/.env" "$name")" = "$(setting "$old" "$name")" ] \
      || die "$name of the old server was not taken over"
  done
  say "the export"
  timed ctl import "$ROOT/export" --digest "$(cat "$ROOT/export.sha256")" --rehearsal
  say "the comparison"
  timed ctl import "$ROOT/export" --verify --json > "$ROOT/verify.out" || code=$?
  driver live reported
  [ "$code" = 0 ] || die "the import could not be verified"
}

step_moved() {
  grep -q '^AULORA_OPEN_REHEARSAL=1$' "$SITE/.env" || echo 'AULORA_OPEN_REHEARSAL=1' >> "$SITE/.env"
  start_next
  driver live moved
  say "the old addresses lead to the new server"
  # Not local, because the way back also runs when this step has failed.
  web="$(in_stack live docker compose ps -q web)"
  engine="$(in_stack live docker compose ps -q convex-backend)"
  [ -n "$web" ] && [ -n "$engine" ] || die "the old server does not run"
  trap take_back EXIT
  docker stop "$web" "$engine" > /dev/null
  # The port of the old site, and that of its API, which 1.x apps ask.
  cat > "$SITE/compose.override.yaml" <<'OVERRIDE'
services:
  proxy:
    ports: ["127.0.0.1:18080:8080", "127.0.0.1:13210:8080"]
OVERRIDE
  start_next
  driver live switched
  trap - EXIT
  take_back
}

# The old server gets its addresses again, for the steps that follow.
take_back() {
  say "and back, because this is a rehearsal"
  (cd "$SITE" && docker compose stop)
  rm -f "$SITE/compose.override.yaml"
  docker start "$engine" > /dev/null
  answers_with 200 http://localhost:13210/version
  docker start "$web" > /dev/null
  answers_with 200 http://localhost:18080/
}

step_restore() {
  checkout "$ROOT/restored" "$(bridge_ref)"
  local file="$ROOT/restored/infra/docker/.env"
  # The same secrets and keys, as an operator would restore them.
  cp "$ROOT/live/infra/docker/.env" "$file"
  configure "$file" "$RESTORED_PROJECT" 20000
  sed -i '/^OWNER_/d' "$file"
  # The images are the ones the live stack runs, so nothing is built again.
  in_stack restored docker compose up -d --no-build --wait --wait-timeout 180 convex-backend
  in_stack restored docker compose run -T --rm setup
  in_stack restored docker compose up -d --no-build --no-deps --wait --wait-timeout 120 web
  # shellcheck disable=SC2016 -- expanded inside the container.
  in_stack restored docker compose run -T --rm -v "$ROOT/export:/restore:ro" \
    --entrypoint bash setup -lc '
      set -euo pipefail
      cd /app/packages/convex
      export CONVEX_SELF_HOSTED_ADMIN_KEY="$(generate_key "$INSTANCE_NAME" "$INSTANCE_SECRET")"
      bunx convex import --replace-all --yes /restore/convex.zip'
  local output
  output="$(bridge restored status)"
  printf '%s\n' "$output"
  grep -q 'phase frozen' <<< "$output" || die "the restored server is not frozen"
  # Nothing can write yet, so a second export must hold the same rows.
  take_export restored "$ROOT/restored-export" "$RESTORED_PROJECT"
  driver restored same "$ROOT/export" "$ROOT/restored-export"
  bridge restored unfreeze
  driver restored check
}

step_unfreeze() {
  bridge live gate off
  bridge live unfreeze
  in_stack live docker compose up -d
  driver live reopened
  driver live check
  local output
  output="$(bridge live status)"
  printf '%s\n' "$output"
  grep -qE '[1-9][0-9]* scheduled jobs' <<< "$output" || die "the scheduled call lost its job"
}

# Logs of both stacks, for a failed run. Everything in them is synthetic.
step_logs() {
  local stack
  for stack in live restored; do
    [ -d "$ROOT/$stack" ] || continue
    in_stack "$stack" docker compose ps -a > "$REPORT/$stack-containers.txt" || true
    in_stack "$stack" docker compose logs --no-color --tail 2000 > "$REPORT/$stack.log" 2>&1 || true
  done
  if [ -f "$SITE/compose.yaml" ]; then
    (cd "$SITE" && docker compose --profile '*' ps -a) > "$REPORT/next-containers.txt" || true
    (cd "$SITE" && docker compose --profile '*' logs --no-color --tail 2000) \
      > "$REPORT/next.log" 2>&1 || true
  fi
  cp "$ROOT/load.json" "$REPORT/" 2>/dev/null || true
}

# Deletes the rehearsal's own containers, volumes and files, and nothing else.
step_clean() {
  local project
  for project in "$LIVE_PROJECT" "$RESTORED_PROJECT" "$NEXT_PROJECT"; do
    docker compose -p "$project" down --volumes --remove-orphans
  done
  rm -rf "$ROOT/live" "$ROOT/restored" "$ROOT/export" "$ROOT/restored-export" \
    "$ROOT/next" "$SITE" "$REPORT"
  rm -f "$ROOT/owner-password" "$ROOT/state.json" "$ROOT/session.json" "$ROOT/load.json" \
    "$ROOT/load.stop" "$ROOT/export.sha256" "$ROOT/restored-export.sha256" "$ROOT/auloractl" \
    "$ROOT/answers" "$ROOT/old.env" "$ROOT/verify.out" "$ROOT/next.tar.gz" "$ROOT/next-images.tar"
  if [ -d "$ROOT" ]; then rmdir "$ROOT"; fi
}

STEPS="start seed upgrade accounts prepare freeze frozen export verify build import moved restore unfreeze"
step="${1:-}"
case " $STEPS pack unpack logs clean all " in
  *" $step "*) ;;
  *) echo "usage: bridge-rehearsal.sh <$(tr ' ' '|' <<< "$STEPS")|pack|unpack|logs|clean|all>" >&2; exit 2 ;;
esac
if [ "$step" = all ]; then
  for each in $STEPS; do "${BASH_SOURCE[0]}" "$each"; done
else
  say "$step"
  "step_$step"
  say "$step passed after $SECONDS seconds"
fi
