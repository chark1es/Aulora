#!/usr/bin/env bash
# Shows where the client's bytes are: in the first screen, in each part that is
# loaded later, and with one type for all views (`erase_components`). It
# changes nothing that is released. Run it from rust/web, with wasm-split-cli in
# the PATH.
#
# Not used, because each made the download larger: opt-level s by 6 to 7 %, and
# wasm-opt by 8 to 9 %, although its files are smaller before compression.
set -euo pipefail
target=wasm32-unknown-unknown
out=target/weigh
mkdir -p "$out"

# build <name> <title> [flag for rustc]...
build() {
  local name=$1 title=$2
  shift 2
  rm -rf "${out:?}/$name"
  mkdir -p "$out/$name"
  CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="-C link-args=--emit-relocs $*" \
    cargo build --locked --profile web --target $target -p aulora-web \
    --config 'profile.web.strip=false'
  wasm-split-cli --target web --out-name app "target/$target/web/aulora_web.wasm" "$out/$name"
  node tests/weigh.mjs --size "$title, in one piece" "target/$target/web/aulora_web.wasm"
  for file in "$out/$name"/*.wasm; do
    node tests/weigh.mjs --size "$title, $(basename "$file" .wasm)" "$file"
  done
}

printf '### The client and its parts\n\n| build | bytes | brotli |\n|---|---|---|\n'
build plain 'as Leptos does it'
build erased 'erased views' --cfg erase_components
node tests/weigh.mjs 'The first screen' "$out/plain/app.wasm"
node tests/weigh.mjs 'The first screen, with erased views' "$out/erased/app.wasm"
