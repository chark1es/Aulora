#!/usr/bin/env bash
# Checkpoint C with real Google accounts. Without anything after it, it says what it needs.
# It starts a database and a storage of its own in Docker, and removes both at the end.
set -euo pipefail
cd "$(dirname "$0")/../.."

export AULORA_FILES_DATABASE_URL=postgres://postgres:fixture@127.0.0.1:55433/postgres
export AULORA_FILES_S3_ENDPOINT=http://127.0.0.1:59000
export AULORA_FILES_S3_KEY_ID=fixture AULORA_FILES_S3_SECRET=fixture-secret

run() { cargo run --release --locked -p aulora-google-drive --example live -- "$@"; }
if [[ $# -eq 0 ]]; then
  run || true
  exit 2
fi
for name in files-pg files-s3; do
  if docker container inspect "$name" >/dev/null 2>&1; then
    echo "There is a container called $name already. Remove it first, if nobody needs it." >&2
    exit 1
  fi
done
trap 'docker rm -f files-pg files-s3 >/dev/null 2>&1 || true' EXIT
./ci-services.sh >/dev/null
run "$@"
