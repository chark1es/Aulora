#!/usr/bin/env bash
# fetch.sh <system> <folder>: PDFium for linux-x64, mac-arm64, win-x64 and the like, and the
# fonts for letters that it lacks, in the versions that are pinned here. Nothing is
# used before its checksum is right.
set -euo pipefail
release="chromium/8230"
# Android 8.1.0_r7, whose fonts are under the Apache licence 2.0.
android="5fdb80059e6cb1ffb3590ac3415c9072c1a8b17c"
liberation="liberation-fonts-ttf-2.1.5"
here=$(cd "$(dirname "$0")" && pwd)

# get <name> <address>
get() {
  local expected sum
  expected=$(awk -v name="$1" '$2 == name { print $1 }' "$here/pdfium.sha256")
  [[ -n "$expected" ]] || { echo "no checksum for $1" >&2; exit 1; }
  # A server that answers "too many requests" wants more than a few seconds. The pauses double.
  curl -fsSL --retry 8 --retry-max-time 300 --retry-all-errors -o "$1" "$2"
  if command -v sha256sum > /dev/null; then sum=$(sha256sum < "$1"); else sum=$(shasum -a 256 < "$1"); fi
  [[ "${sum%% *}" == "$expected" ]] || { echo "$1 has another checksum" >&2; exit 1; }
}

mkdir -p "$2"
cd "$2"
get "pdfium-$1.tgz" \
  "https://github.com/bblanchon/pdfium-binaries/releases/download/${release/\//%2F}/pdfium-$1.tgz"
tar -xzf "pdfium-$1.tgz"
get DroidSansFallback.ttf \
  "https://raw.githubusercontent.com/aosp-mirror/platform_frameworks_base/$android/data/fonts/DroidSansFallback.ttf"
get "$liberation.tar.gz" \
  "https://github.com/liberationfonts/liberation-fonts/files/7261482/$liberation.tar.gz"
tar -xzf "$liberation.tar.gz" "$liberation/LiberationSans-Regular.ttf" "$liberation/LICENSE"
mv "$liberation/LiberationSans-Regular.ttf" LiberationSans-Regular.ttf
mv "$liberation/LICENSE" LiberationSans-LICENSE.txt
rmdir "$liberation"
