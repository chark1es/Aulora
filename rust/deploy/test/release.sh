#!/usr/bin/env bash
# Announces a signed release of images in the job's own registry.
#   release.sh <version> <tag of server> <tag of tools and proxy>
. "$(dirname "$0")/lib.sh"
version=$1 server=$2 others=$3

digest() {
  docker push -q "$registry/$1:$2" >/dev/null
  docker image inspect -f '{{join .RepoDigests "\n"}}' "$registry/$1:$2" |
    grep -m1 "^$registry/$1@sha256:"
}
registry=${REGISTRY:?the registry of this run}
SERVER=$(digest aulora-server "$server") TOOLS=$(digest aulora-tools "$others") \
  PROXY=$(digest aulora-proxy "$others") VERSION=$version python3 -I - > "$work/release.json" <<'PY'
import json, os
print(json.dumps({
    "format": 1,
    "version": os.environ["VERSION"],
    "commit": "0" * 40,
    "publishedAt": "2026-12-28T00:00:00Z",
    "notes": "A rehearsal",
    "images": {name: os.environ[name.upper()] for name in ("server", "tools", "proxy")},
}))
PY
AULORA_RELEASE_PRIVATE_KEY=${PRIVATE_KEY:?} "$ctl" release sign "$work/release.json"
