#!/usr/bin/env bash
# Reads the cases under a directory with LibreOffice in a locked-down container:
# no network, a read-only root, an unprivileged user and bounded memory, CPU,
# processes and time. The cases are mounted read-only.
#
#   run.sh CASES [seconds]
set -euo pipefail

image=gotenberg/gotenberg@sha256:ce2fc1d0a43de0ecc6bbaa2d1ec7b3df06384408dd74f5826c33eedfa4dec7ab
cases=$(realpath "$1")
seconds=${2:-600}
here=$(dirname "$(realpath "$0")")
name=aulora-oracle-$$
trap 'docker rm -f "$name" >/dev/null 2>&1 || true' EXIT

chmod -R a+rX "$cases"
docker run --rm --name "$name" \
  --network none --read-only --user 65534:65534 --cap-drop ALL \
  --security-opt no-new-privileges --memory 2g --memory-swap 2g --cpus 2 --pids-limit 256 \
  --tmpfs /tmp:size=512m,mode=1777 --env HOME=/tmp \
  --volume "$cases":/cases:ro --volume "$here":/oracle:ro \
  --entrypoint timeout "$image" "$seconds" python3 -I /oracle/office.py /cases
