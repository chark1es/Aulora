#!/usr/bin/env bash
# Pushes the images to the run's registry and signs seven releases of them:
# `previous`, which was written before the others, `first`, `next`, `broken`, whose server never answers, `unwell`, whose
# server is ready for a moment only, `blocked`, whose proxy never answers, and `later`, which is as broken as `broken` and
# comes after `next`. Only the build job runs this. The private key is made here and ends with this script.
set -Eeuo pipefail
# The command is printed as it is written, so without the key.
trap 'echo "FAILED at line $LINENO: $BASH_COMMAND" >&2' ERR
ctl=${AULORACTL:?} share=${SHARE:?} registry=${REGISTRY:?}

digest() {
  docker push -q "$registry/$1:$2" >/dev/null
  docker image inspect -f '{{join .RepoDigests "\n"}}' "$registry/$1:$2" |
    sed -n "\#^$registry/$1@sha256:#{p;q;}"
}
# release <name> <version> <tag of server> <tag of tools> [<tag of proxy>]
release() {
  local server tools proxy push speech
  server=$(digest aulora-server "$3")
  tools=$(digest aulora-tools "$4")
  proxy=$(digest aulora-proxy "${5:-$4}")
  # The two optional programs are the same in all of them.
  push=$(digest aulora-push both)
  speech=$(digest aulora-speech both)
  VERSION=$2 SERVER=$server TOOLS=$tools PROXY=$proxy PUSH=$push SPEECH=$speech python3 -I - > "$share/$1.json" <<'PY'
import json, os
print(json.dumps({
    "format": 1,
    "version": os.environ["VERSION"],
    "commit": "0" * 40,
    "publishedAt": "2026-12-28T00:00:00Z",
    "notes": "A rehearsal",
    "images": {name: os.environ[name.upper()] for name in ("server", "tools", "proxy", "push", "speech")},
}))
PY
  AULORA_RELEASE_PRIVATE_KEY=$private "$ctl" release sign "$share/$1.json"
}

keys=$("$ctl" release new-key)
private=$(sed -n 's/^AULORA_RELEASE_PRIVATE_KEY=//p' <<<"$keys")
# So that not even a mistake below could print it.
echo "::add-mask::$private"
sed -n 's/^AULORA_RELEASE_PUBLIC_KEY=//p' <<<"$keys" > "$share/public-key"

release previous "${PREVIOUS:?}" previous previous
release first "${FROM:?}" first first
release next "${TO:?}" next next
release broken "$TO" broken next
release unwell "$TO" unwell next
release blocked "$TO" next next blocked
release later "${TO%.*}.99" broken next

# Nobody can sign a release that names an image without its digest.
loose=$(mktemp)
sed 's/@sha256:[0-9a-f]*/:latest/' "$share/next.json" > "$loose"
if AULORA_RELEASE_PRIVATE_KEY=$private "$ctl" release sign "$loose"; then
  echo 'FAILED: it signed a release by tag' >&2
  exit 1
fi
if grep -rqF -- "$private" "$share" --include='*.json' --include='*.sig' --include=public-key; then
  echo 'FAILED: the private key is among the files that are handed on' >&2
  exit 1
fi
