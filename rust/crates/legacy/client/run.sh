#!/usr/bin/env bash
# Runs each pinned 1.x release's real client against the adapter, then compares
# its traffic with fixtures/. Needs Bun, Node, Chrome, jq and the full Git history.
# Usage: run.sh <directory for the new recordings>
set -euo pipefail

mkdir -p "$1"
captured=$(cd "$1" && pwd)
crate=$(cd "$(dirname "$0")/.." && pwd)
root=$(git -C "$crate" rev-parse --show-toplevel)
serve=$root/rust/target/debug/examples/serve
work=$(mktemp -d)
"$serve" 38200 Harbor >"$work/origin" </dev/null &
started=($!)
trap 'kill "${started[@]}"' EXIT
until [[ -s $work/origin ]]; do sleep 0.1; done
LEGACY_ORIGIN=$(<"$work/origin")
export LEGACY_ORIGIN

# The parser on this branch, which the 1.x bridge will ship.
cat >"$work/parse.ts" <<'TS'
const { fetchWellKnown } = await import(process.argv[2] as string);
console.log("Current parser accepts", await fetchWellKnown(process.argv[3]));
TS
bun "$work/parse.ts" "$root/packages/core/src/well-known.ts" "$LEGACY_ORIGIN"

failed=0
while read -r version commit; do
  tree=$work/$version
  git -C "$root" worktree add --quiet --detach "$tree" "$commit"
  (cd "$tree" && bun install --frozen-lockfile --ignore-scripts)
  cp "$crate/client/client.ts" "$tree/apps/web/legacy-client.ts"
  (
    cd "$tree/apps/web"
    bun legacy-client.ts "$serve" "$crate/fixtures/manifest.json" "$version" \
      "$captured/$version.json"
  )
  if [[ $version == 1.9.1 ]]; then
    cp "$crate/client/update-screen.spec.ts" "$tree/apps/web/e2e/"
    cd "$tree/apps/web"
    bunx vite build
    bunx vite preview --port 38201 &
    started+=($!)
    app=http://127.0.0.1:38201
    curl --silent --fail --retry 30 --retry-connrefused --retry-delay 1 --output /dev/null "$app"
    AULORA_E2E_BASE_URL=$app bunx playwright test e2e/update-screen.spec.ts \
      --output "$captured/browser"
    cd "$root"
  fi
  diff -u "$crate/fixtures/$version.json" "$captured/$version.json" || failed=1
done < <(jq -r '.[] | "\(.version) \(.commit)"' "$crate/fixtures/manifest.json")

if ((failed)); then
  echo "The recordings changed. Review them, then commit the uploaded files to fixtures/."
fi
exit "$failed"
