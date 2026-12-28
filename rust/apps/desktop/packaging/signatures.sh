#!/usr/bin/env bash
# Signs the packages that apps update themselves with, and refuses if a file is missing or
# one too many is there.
#
#   signatures.sh <version> <folder with the packages>
#
# The key comes in TAURI_SIGNING_PRIVATE_KEY and its password in
# TAURI_SIGNING_PRIVATE_KEY_PASSWORD. The tool is that of 1.x, at the version that bun.lock
# names, so `bun install` has to have run. Nothing may change a package after this.
set -euo pipefail
version=${1:?} folder=$(cd "${2:?}" && pwd)
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)
parts=$root/rust/deploy/release/parts.json
: "${TAURI_SIGNING_PRIVATE_KEY:?}"

named() { jq -r --arg version "$version" "$1 | gsub(\"[{]version[}]\"; \$version)" "$parts"; }

named '.desktop.updates[]' | while read -r file; do
  # The comparison at the end fails then. The others can be tried all the same.
  [ -f "$folder/$file" ] || { echo "::error::$file is missing"; continue; }
  # With the version in it, nobody can hand out an old package as a new one: 2.0 refuses
  # one without, and 1.x one that says another. It prints the signature, which is no secret.
  (cd "$root/apps/desktop" && bunx tauri signer sign --app-version "$version" "$folder/$file" < /dev/null)
done
sizes=$(cd "$folder" && find . -type f ! -name '*.sig' -printf '%s %P\n' | sort -k 2 |
  awk '{ printf "| %s | %.1f MB |\n", $2, $1 / 1000000 }')
printf '| Package | Size |\n| --- | --- |\n%s\n' "$sizes" | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
diff <(named '.desktop.files[]' | sort) <(find "$folder" -mindepth 1 -printf '%P\n' | sort) ||
  { echo '::error::these are not the files that parts.json names'; exit 1; }
