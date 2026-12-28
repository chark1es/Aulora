#!/usr/bin/env bash
# Shows where the client's bytes are, and what single changes to the build would
# save. It changes nothing that is released. Run it from rust/web, with wasm-opt
# and wasm-bindgen in the PATH.
set -euo pipefail
target=wasm32-unknown-unknown
out=target/weigh
mkdir -p "$out"

# build <name> <option of cargo>...: the client with its names
build() {
  local name=$1
  shift
  cargo build --locked --profile web --target $target -p aulora-web \
    --config 'profile.web.strip=false' "$@"
  wasm-bindgen --target web --no-typescript --out-name app --out-dir "$out/$name" \
    "target/$target/web/aulora_web.wasm"
}

# size <title> <file>: as it would be sent, without names
size() {
  wasm-opt "$2" -o "$out/sent.wasm" --strip-debug --strip-producers --strip-target-features
  node -e '
    const body = require("node:fs").readFileSync(process.argv[2]);
    const sent = require("node:zlib").brotliCompressSync(body).length;
    console.log(`| ${process.argv[1]} | ${body.length} | ${sent} |`);
  ' "$1" "$out/sent.wasm"
}

build z
build s --config 'profile.web.opt-level="s"'
for level in z s; do
  for passes in O2 Os Oz; do
    wasm-opt "-$passes" -g "$out/$level/app_bg.wasm" -o "$out/$level-$passes.wasm" &
  done
  wait
done
wasm-opt -Oz --converge -g "$out/z/app_bg.wasm" -o "$out/z-converge.wasm"

printf '### Ways to build the client\n\n| build | bytes | brotli |\n|---|---|---|\n'
size 'opt-level z, as now' "$out/z/app_bg.wasm"
size 'opt-level s' "$out/s/app_bg.wasm"
for level in z s; do
  for passes in O2 Os Oz; do
    size "opt-level $level, wasm-opt -$passes" "$out/$level-$passes.wasm"
  done
done
size 'opt-level z, wasm-opt -Oz until nothing changes' "$out/z-converge.wasm"

node tests/weigh.mjs 'As it is now' "$out/z/app_bg.wasm"
node tests/weigh.mjs 'After wasm-opt -Oz' "$out/z-Oz.wasm"
