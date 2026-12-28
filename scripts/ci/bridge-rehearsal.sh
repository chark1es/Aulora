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
REPORT="$ROOT/report"

say() { printf '\n==> %s\n' "$*"; }
die() { printf 'FAILED: %s\n' "$*" >&2; exit 1; }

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
    REHEARSAL_SITE="http://localhost:$((3211 + offset))" \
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
}

# --- steps -------------------------------------------------------------------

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
  in_stack live docker compose up -d --no-build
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
  bridge live prepare
  bridge live status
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
  bridge live freeze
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
  take_export live "$ROOT/export" "$LIVE_PROJECT"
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
  cp "$ROOT/load.json" "$REPORT/" 2>/dev/null || true
}

# Deletes the rehearsal's own containers, volumes and files, and nothing else.
step_clean() {
  local project
  for project in "$LIVE_PROJECT" "$RESTORED_PROJECT"; do
    docker compose -p "$project" down --volumes --remove-orphans
  done
  rm -rf "$ROOT/live" "$ROOT/restored" "$ROOT/export" "$ROOT/restored-export" "$REPORT"
  rm -f "$ROOT/owner-password" "$ROOT/state.json" "$ROOT/session.json" "$ROOT/load.json" \
    "$ROOT/load.stop"
  if [ -d "$ROOT" ]; then rmdir "$ROOT"; fi
}

STEPS="start seed upgrade accounts prepare freeze frozen export verify restore unfreeze"
step="${1:-}"
case " $STEPS logs clean all " in
  *" $step "*) ;;
  *) echo "usage: bridge-rehearsal.sh <$(tr ' ' '|' <<< "$STEPS")|logs|clean|all>" >&2; exit 2 ;;
esac
if [ "$step" = all ]; then
  for each in $STEPS; do "${BASH_SOURCE[0]}" "$each"; done
else
  say "$step"
  "step_$step"
  say "$step passed"
fi
