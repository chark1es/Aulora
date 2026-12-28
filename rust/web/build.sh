#!/usr/bin/env bash
# Builds one client and the guest page into dist/<name>. Run it from rust/web.
# usage: build.sh <package of the client> <name>
set -euo pipefail
package=$1
crate=${package//-/_}
out=dist/$2
target=wasm32-unknown-unknown
cargo build --locked --profile web --target $target -p "$package" -p aulora-web-guest
for each in "$crate" aulora_web_guest; do
  wasm-bindgen --target web --no-typescript --out-name app --out-dir "target/bindings/$each" \
    "target/$target/web/$each.wasm"
done
rm -rf "$out"
mkdir -p "$out"
cargo run --locked -q -p aulora-web-bundle -- "target/bindings/$crate" \
  target/bindings/aulora_web_guest "$out"
