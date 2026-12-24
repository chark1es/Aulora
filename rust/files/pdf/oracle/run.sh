#!/usr/bin/env bash
# Reads the cases under a directory with PDFium and qpdf in a locked-down
# container: no network, a read-only root, an unprivileged user and bounded
# memory, CPU, processes and time. The cases are mounted read-only.
#
#   run.sh CASES [seconds] [script, for the self-test]
set -euo pipefail

cases=$(realpath "$1")
seconds=${2:-600}
script=${3:-oracle.py}
here=$(dirname "$(realpath "$0")")
image=aulora-pdf-oracle:$(cat "$here/Dockerfile" "$here/unpack.py" | sha256sum | cut -c1-16)
name=aulora-pdf-oracle-$$
trap 'docker rm -f "$name" >/dev/null 2>&1 || true' EXIT

docker image inspect "$image" >/dev/null 2>&1 || docker build --quiet --tag "$image" "$here" >&2
chmod -R a+rX "$cases"
docker run --rm --name "$name" \
  --network none --read-only --user 65534:65534 --cap-drop ALL \
  --security-opt no-new-privileges --memory 4g --memory-swap 4g --cpus 4 --pids-limit 256 \
  --tmpfs /tmp:size=256m,mode=1777 --env HOME=/tmp \
  --volume "$cases":/cases:ro --volume "$here":/oracle:ro \
  --entrypoint timeout "$image" "$seconds" python3 -I "/oracle/$script" /cases
