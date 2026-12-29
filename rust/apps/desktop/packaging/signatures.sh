#!/usr/bin/env bash
# Signs the packages that apps update themselves with, and refuses if a file is missing or
# one too many is there.
#
#   signatures.sh <version> <folder with the packages>
#   signatures.sh tool    only says where the tool is
#
# The key comes in TAURI_SIGNING_PRIVATE_KEY and its password in
# TAURI_SIGNING_PRIVATE_KEY_PASSWORD. The tool is that of 1.x, at the version that bun.lock
# names, so `bun install` has to have run. Nothing may change a package after this.
set -euo pipefail
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)
# Not with `bunx`: that fetches a package of this name from the network if none is installed.
tool=
for folder in "$root/apps/desktop" "$root"; do
  if [ -z "$tool" ] && [ -x "$folder/node_modules/.bin/tauri" ]; then tool=$folder/node_modules/.bin/tauri; fi
done
[ -n "$tool" ] || { echo '::error::the tool that signs is not installed' >&2; exit 1; }
if [ "${1:?}" = tool ]; then printf '%s\n' "$tool"; exit; fi
version=$1 folder=$(cd "${2:?}" && pwd)
parts=$root/rust/deploy/release/parts.json
: "${TAURI_SIGNING_PRIVATE_KEY:?}"

named() { jq -r --arg version "$version" "$1 | gsub(\"[{]version[}]\"; \$version)" "$parts"; }

named '.desktop.updates[]' | while read -r file; do
  # The comparison at the end fails then. The others can be tried all the same.
  [ -f "$folder/$file" ] || { echo "::error::$file is missing"; continue; }
  # With the version in it, nobody can hand out an old package as a new one: 2.0 refuses
  # one without, and 1.x one that says another. It prints the signature, which is no secret.
  "$tool" signer sign --app-version "$version" "$folder/$file" < /dev/null
  # It signs the name of the file too, and that says for which system, processor and form a
  # package is. An app takes only its own, so without this no app could update itself.
  signed=$(base64 -d "$folder/$file.sig" | sed -n 's/^trusted comment: //p' | tr '\t' '\n')
  for wanted in "file:$file" "version:$version"; do
    grep -Fxq "$wanted" <<< "$signed" || { echo "::error::the signature of $file doesn't say $wanted"; exit 1; }
  done
done
sizes=$(cd "$folder" && find . -type f ! -name '*.sig' -printf '%s %P\n' | sort -k 2 |
  awk '{ printf "| %s | %.1f MB |\n", $2, $1 / 1000000 }')
printf '| Package | Size |\n| --- | --- |\n%s\n' "$sizes" | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
diff <(named '.desktop.files[]' | sort) <(find "$folder" -mindepth 1 -printf '%P\n' | sort) ||
  { echo '::error::these are not the files that parts.json names'; exit 1; }
