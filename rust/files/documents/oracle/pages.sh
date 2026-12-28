#!/usr/bin/env bash
# Prints each case before and after its edit with LibreOffice, and compares the
# pages with PDFium. Both run in locked-down containers: no network, a read-only
# root, an unprivileged user and bounded memory, CPU, processes and time.
#
#   pages.sh CASES [seconds]
set -euo pipefail

image=$(sed -n 's/^image=//p' "$(dirname "$(realpath "$0")")/run.sh")
cases=$(realpath "$1")
seconds=${2:-600}
here=$(dirname "$(realpath "$0")")
printed=$(mktemp -d)
name=aulora-pages-$$
trap 'docker rm -f "$name" >/dev/null 2>&1 || true' EXIT

chmod -R a+rX "$cases"
# The container's user owns nothing here and must be able to write.
chmod 777 "$printed"
docker run --rm --name "$name" \
  --network none --read-only --user 65534:65534 --cap-drop ALL \
  --security-opt no-new-privileges --memory 2g --memory-swap 2g --cpus 2 --pids-limit 256 \
  --tmpfs /tmp:size=512m,mode=1777 --env HOME=/tmp \
  --volume "$cases":/cases:ro --volume "$here":/oracle:ro --volume "$printed":/printed \
  --entrypoint timeout "$image" "$seconds" python3 -I /oracle/export.py /cases /printed
"$here/../../pdf/oracle/run.sh" "$printed" "$seconds" pages.py
