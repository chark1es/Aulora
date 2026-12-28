#!/usr/bin/env bash
# Asks real versions of Docker Compose which image a service of the real Compose
# file uses, with service-image.sh and with the call the updater used from
# release 1.5.0 to 1.9.1. Reading a configuration needs no Docker daemon.
#
#   compose-versions.sh [<release tag>…]
#
# With tags, it also shows what the old call returns for their Compose files.
#
# Checksums are those published with each release. Raise the last version now and
# then; the first is the oldest one deploy.sh accepts.
set -euo pipefail

VERSIONS=(
  "2.24.0 43fb39c0bc24ac796123935032eddcfb57a7acd9216badeb10714c986ea1e090"
  "2.38.2 486b3ffc0f806ca2efbc430cef89955386011662f0c76bad17c103d059cfa9cf"
  "5.8.1 cf2713394ca63900da5d00e0be12045634cea93a504e1ab2f2ae24eed7f2d359"
)

DOCKER_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

cp -r "$DOCKER_DIR" "$WORK/docker"
for tag in "$@"; do
  mkdir -p "$WORK/$tag"
  for file in docker-compose.yml .env.example; do
    git -C "$DOCKER_DIR" show "$tag:infra/docker/$file" > "$WORK/$tag/$file"
  done
  mv "$WORK/$tag/.env.example" "$WORK/$tag/.env"
done
cd "$WORK/docker"
cp .env.example .env
unset AULORA_IMAGE_TAG AULORA_IMAGE_REGISTRY

bad() { printf 'NOT OK: %s\n' "$*" >&2; exit 1; }

# What the file itself says, read without Compose.
engine="$(sed -n '/^  convex-backend:$/,/^    image:/ s/^    image: //p' docker-compose.yml)"
web="$(sed -n '/^  web:$/,/^    image:/ s/^    image: //p' docker-compose.yml |
  sed 's/\${[A-Z_]*:-\([^}]*\)}/\1/g')"
[[ "$engine" == *@sha256:* && "$web" == */aulora-web:* ]] || bad "read '$engine' and '$web'"

for entry in "${VERSIONS[@]}"; do
  read -r version checksum <<< "$entry"
  export DOCKER_CONFIG="$WORK/compose-$version"
  mkdir -p "$DOCKER_CONFIG/cli-plugins"
  curl -fsSL --retry 3 -o "$DOCKER_CONFIG/cli-plugins/docker-compose" \
    "https://github.com/docker/compose/releases/download/v$version/docker-compose-linux-x86_64"
  printf '%s  %s\n' "$checksum" "$DOCKER_CONFIG/cli-plugins/docker-compose" | sha256sum --check --quiet
  chmod +x "$DOCKER_CONFIG/cli-plugins/docker-compose"
  running="$(docker compose version --short)"
  [ "${running#v}" = "$version" ] || bad "Compose $running runs instead of $version"

  printf '\n== Compose %s\n' "$version"
  for expected in "convex-backend $engine" "web $web"; do
    read -r service image <<< "$expected"
    found="$(./update/service-image.sh "$service" 2> "$WORK/log")" ||
      { cat "$WORK/log" >&2; bad "service-image.sh failed for $service"; }
    [ "$found" = "$image" ] || bad "service-image.sh says $found instead of $image"
    printf 'ok: service-image.sh %s: %s\n' "$service" "$found"

    old="$(docker compose config --images "$service" 2> /dev/null)"
    lines="$(wc -l <<< "$old")"
    printf 'config --images %s: %s line(s)\n%s\n' "$service" "$lines" "$old"
    # If this fails, that version is not affected: correct the guide with it.
    [ "$lines" -gt 1 ] || bad "Compose $version lists only the image of $service"
  done
  for tag in "$@"; do
    lines="$(cd "$WORK/$tag" && docker compose config --images convex-backend 2> /dev/null | wc -l)"
    printf 'release %s: config --images convex-backend: %s line(s)\n' "$tag" "$lines"
    # Those releases' updaters stopped at more than one line.
    [ "$lines" -gt 1 ] || bad "$tag could have been installed with Compose $version"
  done
  if ./update/service-image.sh no-such-service > /dev/null 2>&1; then
    bad "service-image.sh accepted an unknown service"
  fi
done
printf '\nAll Compose versions give the right image.\n'
