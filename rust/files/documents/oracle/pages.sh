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
copied=$(mktemp -d)
name=aulora-pages-$$
trap 'docker rm -f "$name" >/dev/null 2>&1 || true; rm -rf "$printed" "$copied"' EXIT

chmod -R a+rX "$cases"
# The container's user owns nothing here and must be able to write. The folders
# are ours, so that what it leaves in them can be taken away again.
chmod 755 "$printed"
for case in "$cases"/*/; do
  mkdir -m 777 "$printed/$(basename "$case")"
done
docker run --rm --name "$name" \
  --network none --read-only --user 65534:65534 --cap-drop ALL \
  --security-opt no-new-privileges --memory 2g --memory-swap 2g --cpus 2 --pids-limit 256 \
  --tmpfs /tmp:size=512m,mode=1777 --env HOME=/tmp \
  --volume "$cases":/cases:ro --volume "$here":/oracle:ro --volume "$printed":/printed \
  --entrypoint timeout "$image" "$seconds" python3 -I /oracle/export.py /cases /printed
# The files are that user's, and the next script sets the rights of its own.
cp -r "$printed/." "$copied"
"$here/../../pdf/oracle/run.sh" "$copied" "$seconds" pages.py
