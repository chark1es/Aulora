#!/usr/bin/env bash
# check.sh: whether the server's image has the PDFium and the font that are pinned here, and a warning if
# that one is older than 60 days. Run it before a release.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
pins="$here/pdfium.sha256"
for name in pdfium-linux-x64.tgz pdfium-linux-arm64.tgz DroidSansFallback.ttf; do
  sum=$(awk -v name="$name" '$2 == name { print $1 }' "$pins")
  grep -q "sha256:$sum" "$here/../deploy/Dockerfile" ||
    { echo "deploy/Dockerfile has another $name" >&2; exit 1; }
done
built=$(sed -n 's/^# .*, built \([0-9-]*\)$/\1/p' "$pins")
[[ -n "$built" ]] || { echo "pdfium.sha256 doesn't say when it was built" >&2; exit 1; }
days=$((($(date +%s) - $(date -d "$built" +%s)) / 86400))
echo "PDFium was built $days days ago, on $built"
if ((days > 60)); then
  echo "::warning title=PDFium is $days days old::Look at its security fixes and update rust/pdf-pages before a release."
fi
