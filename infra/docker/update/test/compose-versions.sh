#!/usr/bin/env bash
# shellcheck disable=SC2016 # Single quotes keep dollar signs as they are.
# Asks real versions of Docker Compose which image a service of the real Compose
# file uses, with service-image.sh and with the call the updater used from
# release 1.5.0 to 1.9.1. Reading a configuration needs no Docker daemon.
#
#   compose-versions.sh [<release tag>…]
#
# With tags, it also shows what the old call returns for their Compose files.
#
# Then it lets install.sh write .env files with difficult values, and checks that
# Compose hands `setup` exactly what was typed.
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

# Dollar signs, quotes, comments, spaces and backslashes all mean something in
# .env. The last one ends with a backslash, next to the closing quote.
TYPED=(
  "correct horse battery staple"
  'costs $5, $HOME and ${PATH} or $$'
  ' spaces "around" the #hash and it'"'"'s fine '
  'back\slash \n \" \$x \\ and one more\'
)
OWNER="Théo O'Neil"
TEAM='Theo "T" #1 $team'
number=0
for words in "${TYPED[@]}"; do
  number=$((number + 1))
  mkdir "$WORK/typed-$number"
  cp docker-compose.yml "$WORK/typed-$number/"
  AULORA_ENV_FILE="$WORK/typed-$number/.env" AULORA_ALLOW_ANY_BRANCH=1 AULORA_OWNER_NAME="$OWNER" \
    "$DOCKER_DIR/../../install.sh" --no-start --name "$TEAM" --instance typed \
    --email owner@example.test --password "$words" > "$WORK/log" 2>&1 ||
    { cat "$WORK/log" >&2; bad "install.sh refused the values"; }
done

# What `setup` gets for a key. `config` doubles every dollar sign that it prints.
received() {
  docker compose config --format json 2> "$WORK/log" |
    jq -j --arg key "$1" '.services.setup.environment[$key] | gsub("[$][$]"; "$")'
}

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
  for number in $(seq "${#TYPED[@]}"); do
    (
      cd "$WORK/typed-$number"
      # The added x keeps a value's spaces and line ends.
      [ "$(received OWNER_PASSWORD; echo x)" = "${TYPED[number - 1]}x" ] ||
        bad "Compose $version reads another password than the one typed (number $number)"
      [ "$(received OWNER_NAME; echo x)" = "${OWNER}x" ] || bad "the owner's name changed"
      [ "$(received OWNER_EMAIL)" = owner@example.test ] || bad "the owner's address changed"
      [ "$(received WORKSPACE_NAME; echo x)" = "${TEAM}x" ] || bad "the workspace's name changed"
    )
  done
  printf 'ok: setup gets all %s passwords and names as they were typed\n' "${#TYPED[@]}"
  if ./update/service-image.sh no-such-service > /dev/null 2>&1; then
    bad "service-image.sh accepted an unknown service"
  fi
done
printf '\nAll Compose versions give the right image.\n'
