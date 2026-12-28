#!/usr/bin/env bash
#
# Redeploy the Aulora stack from the current checkout.
#
# Why this exists: `docker compose run setup` reuses whatever `aulora-setup`
# image already exists, so a code change can silently deploy an old API. This
# script always refreshes the images that embed repository source (`web`,
# `setup`, `smtp-gateway`, `bot-runner` and `transcriber`), deploys the backend
# first, and only then recreates the web container. It is idempotent and safe
# to run after every update. The bot runner is recreated after `setup` so it
# picks up a newly generated BOT_RUNNER_TOKEN from `.env`.
#
# Where the images come from:
#   - HEAD is exactly the tag v<AULORA_VERSION> (a release checkout), or
#     --pull-images: pull ghcr.io/chark1es/aulora-*:<AULORA_VERSION>. If the
#     pull fails three times, warn and build locally instead.
#   - Anything else (a development checkout, or --build): build from source and
#     tag the images `local` (AULORA_IMAGE_TAG=local), so a checkout of `main`
#     never silently runs an older published release.
#
# Usage:
#   ./deploy.sh                     # pull (release checkout) or build, then redeploy
#   ./deploy.sh --build             # always build from source
#   ./deploy.sh --pull-images       # always pull the published images
#   ./deploy.sh --pull              # also refresh pinned upstream images
#   ./deploy.sh --profile backups   # also start the backup runner (a running one is always updated)
#   ./deploy.sh --rollback          # restore the web image pinned by the last deploy
#
set -euo pipefail

self="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/$(basename "${BASH_SOURCE[0]}")"
cd "$(dirname "$self")"
# shellcheck source=helpers.sh
. ./helpers.sh
# Without this, Bash would go on after Ctrl+C whenever Compose ends by itself.
trap 'exit 130' INT

compose=(docker compose)
pull=0
rollback=0
image_source=auto
with_backups=0
while [ $# -gt 0 ]; do
  case "$1" in
    --rollback)
      rollback=1
      ;;
    --pull)
      pull=1
      ;;
    --build)
      image_source=build
      ;;
    --pull-images)
      image_source=pull
      ;;
    --profile)
      shift
      [ $# -gt 0 ] || { echo "deploy.sh: --profile needs a name" >&2; exit 2; }
      compose+=(--profile "$1")
      [ "$1" != backups ] || with_backups=1
      ;;
    --profile=*)
      compose+=(--profile "${1#*=}")
      [ "${1#*=}" != backups ] || with_backups=1
      ;;
    -h | --help)
      sed -n '2,29p' "$self" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "deploy.sh: unknown option: $1" >&2
      exit 2
      ;;
  esac
  shift
done

if [ "${rollback}" = 1 ]; then
  command -v bun >/dev/null 2>&1 || {
    echo "deploy.sh: rollback needs bun (the host updater already requires it)" >&2
    exit 2
  }
  exec bun update/rollback.mjs rollback
fi

# Rollback only restores a pinned image; the checks below need Compose 2.24+
# (`up --wait`).
# A missing plugin (or docker itself) fails the probe; say so instead of letting
# `set -e` end the script on a raw docker error.
compose_version="$(docker compose version --short 2>/dev/null || true)"
if [ -z "$compose_version" ]; then
  echo "deploy.sh: Docker Compose >= 2.24 is required (the 'docker compose' plugin was not found). Install or upgrade the Compose plugin." >&2
  exit 2
fi
if ! [[ "$compose_version" =~ ^v?([0-9]+)\.([0-9]+) ]] ||
  (( BASH_REMATCH[1] < 2 || (BASH_REMATCH[1] == 2 && BASH_REMATCH[2] < 24) )); then
  echo "deploy.sh: Docker Compose >= 2.24 is required (found $compose_version). Upgrade the Compose plugin." >&2
  exit 2
fi

if [ "${pull}" = 1 ]; then
  echo "==> Pulling pinned upstream images"
  try_download "${compose[@]}" pull --ignore-buildable
fi

version="$(sed -n 's/^export const AULORA_VERSION = "\([^"]*\)";.*/\1/p' ../../packages/convex/convex/lib/env.ts)"
services=(web setup smtp-gateway bot-runner transcriber)
# The backup runner is optional. Update it where it runs (also when it keeps
# restarting), but don't start one that the operator stopped.
if [ -n "$("${compose[@]}" --profile backups ps -q backup)" ]; then
  with_backups=1
fi
if [ "${with_backups}" = 1 ]; then
  services+=(backup)
fi

# Decide the image source before anything else so every later Compose call
# (including the rollback pin) resolves the same image names.
at_release_tag() {
  [ -n "$version" ] || return 1
  command -v git >/dev/null 2>&1 || return 1
  git -C ../.. describe --tags --exact-match --match "v${version}" HEAD >/dev/null 2>&1
}
use_registry=0
case "$image_source" in
  pull) use_registry=1 ;;
  build) use_registry=0 ;;
  *) if at_release_tag; then use_registry=1; fi ;;
esac
if [ "${use_registry}" = 0 ]; then
  export AULORA_IMAGE_TAG=local
fi

# Keep the build that is currently serving web traffic so `--rollback` can
# restore it. Best effort: a first install has no image, and a missing bun must
# not block a plain deployment.
echo "==> Pinning the current web image for rollback"
if command -v bun >/dev/null 2>&1; then
  bun update/rollback.mjs pin || echo "warning: could not pin the previous web image" >&2
else
  echo "warning: bun not found; web rollback marker was not updated" >&2
fi

if [ "${use_registry}" = 1 ]; then
  echo "==> Pulling Aulora images for release ${version}"
  if ! try_download "${compose[@]}" pull "${services[@]}"; then
    echo "warning: could not pull the published images in three attempts; see Docker's message above." >&2
    echo "warning: building them from source now instead. This takes much longer and needs more memory." >&2
    echo "         Nothing has changed yet. To wait for the download, press Ctrl+C and run this again later." >&2
    use_registry=0
    export AULORA_IMAGE_TAG=local
  fi
fi
if [ "${use_registry}" = 0 ]; then
  echo "==> Rebuilding local images (${services[*]})"
  "${compose[@]}" build "${services[@]}"
fi

# Compare immutable engine image IDs before setup; matching engines are kept.
echo "==> Checking the Convex engine image"
engine_image="$(./update/service-image.sh convex-backend)"
if ! engine_target="$(docker image inspect --format '{{.Id}}' "$engine_image")"; then
  try_download "${compose[@]}" pull convex-backend
  engine_target="$(docker image inspect --format '{{.Id}}' "$engine_image")"
fi
# Compose only names the step that failed. `setup` below prints its own log.
engine_failed() {
  echo "deploy.sh: the Convex engine did not start. The end of its log and of the steps before it, without secrets:" >&2
  "${compose[@]}" logs --no-color --tail=60 postgres-init minio-init convex-backend 2>&1 | mask_secrets ./.env >&2 || true
  exit 1
}
engine_container="$("${compose[@]}" ps -a -q convex-backend)"
engine_running=""
if [ -n "$engine_container" ]; then
  engine_running="$(docker inspect --format '{{.Image}}' "$engine_container")"
fi
if [ -z "$engine_container" ]; then
  # A fresh deployment also needs Postgres/object-storage dependencies started.
  # `--wait` already gates on the engine healthcheck, so no second wait is needed.
  "${compose[@]}" up -d --no-build --wait --wait-timeout 120 convex-backend || engine_failed
else
  if [ "$engine_running" != "$engine_target" ]; then
    "${compose[@]}" up -d --no-deps --no-build --force-recreate convex-backend
  fi
  "${compose[@]}" up -d --no-deps --no-build --no-recreate --wait --wait-timeout 120 convex-backend || engine_failed
fi

# Backend first. The release's schema and functions must accept both the old
# and new frontend, so an old web bundle keeps working during this window and
# a failed setup leaves the previously serving frontend in place.
echo "==> Deploying Convex functions and refreshing the well-known document"
if [ "${with_backups}" = 1 ]; then
  # A starting runner saves its token in Convex, which then refuses to deploy.
  # The one of releases 1.1.0 to 1.9.1 starts again and again. If anything fails
  # before the new runner is up, the old one has to come back.
  trap '"${compose[@]}" --profile backups start backup || true' EXIT
  "${compose[@]}" --profile backups stop backup
fi
"${compose[@]}" run --rm setup

echo "==> Recreating the web container after the backend is current"
"${compose[@]}" up -d --no-deps --force-recreate web

"${compose[@]}" up -d --no-deps --force-recreate smtp-gateway

# `setup` may have just generated BOT_RUNNER_TOKEN. Recreate the runner so it
# reads the current `.env` value; without a token it idles instead of exiting.
echo "==> Starting the bot runner"
"${compose[@]}" up -d --no-deps --force-recreate bot-runner

# Start the service with the token setup persisted; no model downloads at startup.
echo "==> Starting the transcriber"
"${compose[@]}" up -d --no-deps --force-recreate transcriber

if [ "${with_backups}" = 1 ]; then
  echo "==> Updating the backup runner"
  "${compose[@]}" --profile backups up -d --no-deps --force-recreate backup
  trap - EXIT
fi

# Two more optional services, only where they run. Compose recreates them if this
# release changed their image or settings, and otherwise leaves them alone.
if [ -n "$("${compose[@]}" --profile push-relay ps -q push-relay)" ]; then
  echo "==> Updating the push relay"
  if [ "${use_registry}" = 0 ]; then
    "${compose[@]}" --profile push-relay build push-relay
  fi
  "${compose[@]}" --profile push-relay up -d --no-deps push-relay
fi
if [ -n "$("${compose[@]}" --profile turn ps -q coturn)" ]; then
  echo "==> Updating the call relay"
  "${compose[@]}" --profile turn up -d --no-deps coturn
fi

# Never advertise a completed deployment until both healthchecks pass.
"${compose[@]}" up -d --no-deps --no-build --no-recreate --wait --wait-timeout 120 convex-backend web

[ -n "$version" ] && printf '%s\n' "$version" > .deployed-version

echo "==> Done. Open http://localhost:${WEB_PORT:-8080}"
