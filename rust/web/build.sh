#!/usr/bin/env bash
# Builds a client and the guest page into dist/. Run it from rust/web.
# usage: build.sh <package of the client>
set -euo pipefail
package=$1
crate=${package//-/_}
target=wasm32-unknown-unknown
cargo build --locked --profile web --target $target -p "$package" -p aulora-web-guest
for each in "$crate" aulora_web_guest; do
  wasm-bindgen --target web --no-typescript --out-name app --out-dir "target/bindings/$each" \
    "target/$target/web/$each.wasm"
done
rm -rf dist
mkdir -p dist
cargo run --locked -q -p aulora-web-bundle -- "target/bindings/$crate" \
  target/bindings/aulora_web_guest dist
