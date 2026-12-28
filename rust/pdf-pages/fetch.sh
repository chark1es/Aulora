#!/usr/bin/env bash
# fetch.sh <system> <folder>: PDFium for linux-x64, mac-arm64, win-x64 and the like, in
# the version that is pinned here. Nothing is unpacked before its checksum is right.
set -euo pipefail
release="chromium/8230"
here=$(cd "$(dirname "$0")" && pwd)
name="pdfium-$1.tgz"
expected=$(awk -v name="$name" '$2 == name { print $1 }' "$here/pdfium.sha256")
[[ -n "$expected" ]] || { echo "no checksum for $name" >&2; exit 1; }
mkdir -p "$2"
cd "$2"
curl -fsSL --retry 5 --retry-all-errors -o "$name" \
  "https://github.com/bblanchon/pdfium-binaries/releases/download/${release/\//%2F}/$name"
if command -v sha256sum > /dev/null; then sum=$(sha256sum < "$name"); else sum=$(shasum -a 256 < "$name"); fi
[[ "${sum%% *}" == "$expected" ]] || { echo "$name has another checksum" >&2; exit 1; }
tar -xzf "$name"
