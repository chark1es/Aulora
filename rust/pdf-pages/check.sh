#!/usr/bin/env bash
# check.sh: whether the server's image has the PDFium, the fonts and the licences that are pinned here, and a
# warning if PDFium is older than 60 days. Run it before a release.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
pins="$here/pdfium.sha256"
for name in pdfium-linux-x64.tgz pdfium-linux-arm64.tgz liberation-fonts-ttf-2.1.5.tar.gz; do
  sum=$(awk -v name="$name" '$2 == name { print $1 }' "$pins")
  grep -q "sha256:$sum" "$here/../deploy/Dockerfile" ||
    { echo "deploy/Dockerfile has another $name" >&2; exit 1; }
done
font=$(awk '$2 == "DroidSansFallback.ttf" { print $1 }' "$pins")
[[ -n "$font" && "$(sha256sum < "$here/DroidSansFallback.ttf")" == "$font "* ]] ||
  { echo "DroidSansFallback.ttf isn't the pinned one" >&2; exit 1; }
grep -q "^COPY pdf-pages/DroidSansFallback.ttf " "$here/../deploy/Dockerfile" ||
  { echo "deploy/Dockerfile leaves out DroidSansFallback.ttf" >&2; exit 1; }
# The archives don't have these.
for name in OpenJPEG-LICENSE.txt libcxx-LICENSE.txt libcxxabi-LICENSE.txt; do
  sum=$(awk -v name="$name" '$2 == name { print $1 }' "$pins")
  [[ -n "$sum" && "$(sha256sum < "$here/$name")" == "$sum "* ]] ||
    { echo "$name isn't the pinned one" >&2; exit 1; }
  grep -q "^COPY .*pdf-pages/$name .*/pdfium-licenses/$" "$here/../deploy/Dockerfile" ||
    { echo "deploy/Dockerfile leaves out $name" >&2; exit 1; }
done
grep -q " /liberation/LICENSE /out/licenses/LiberationSans-LICENSE.txt" "$here/../deploy/Dockerfile" ||
  { echo "deploy/Dockerfile leaves out the licence of Liberation Sans" >&2; exit 1; }
grep -q "cp /pdfium-licenses/\* /out/licenses/pdfium/" "$here/../deploy/Dockerfile" ||
  { echo "deploy/Dockerfile doesn't put the licences into the image" >&2; exit 1; }
built=$(sed -n 's/^# .*, built \([0-9-]*\)$/\1/p' "$pins")
[[ -n "$built" ]] || { echo "pdfium.sha256 doesn't say when it was built" >&2; exit 1; }
days=$((($(date +%s) - $(date -d "$built" +%s)) / 86400))
echo "PDFium was built $days days ago, on $built"
if ((days > 60)); then
  echo "::warning title=PDFium is $days days old::Look at its security fixes and update rust/pdf-pages before a release."
fi
