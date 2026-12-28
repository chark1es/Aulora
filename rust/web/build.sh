#!/usr/bin/env bash
# Builds one client and the guest page into dist/<name>. Run it from rust/web.
# usage: build.sh <package of the client> <name> [parts]
# With "parts", what the client marks in `parts.rs` becomes files of its own,
# which are loaded later. That needs wasm-split-cli in the PATH.
set -euo pipefail
package=$1
crate=${package//-/_}
out=dist/$2
target=wasm32-unknown-unknown

# bind <crate> <file.wasm>: writes what a page needs to run it
bind() {
  rm -rf "target/bindings/$1"
  wasm-bindgen --target web --no-typescript --out-name app --out-dir "target/bindings/$1" "$2"
}

if [[ ${3:-} == parts ]]; then
  # The names and relocations say what belongs to which part. The bundler
  # leaves them out.
  CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="-C link-args=--emit-relocs" \
    cargo build --locked --profile web --target $target -p "$package" \
    --config 'profile.web.strip=false'
  rm -rf target/parts
  mkdir -p target/parts
  wasm-split-cli --target web --out-name app "target/$target/web/$crate.wasm" target/parts
  bind "$crate" target/parts/app.wasm
  rm target/parts/app.wasm
  cp target/parts/*.wasm target/parts/__wasm_split.js "target/bindings/$crate/"
else
  cargo build --locked --profile web --target $target -p "$package"
  bind "$crate" "target/$target/web/$crate.wasm"
fi
cargo build --locked --profile web --target $target -p aulora-web-guest
bind aulora_web_guest "target/$target/web/aulora_web_guest.wasm"
rm -rf "$out"
mkdir -p "$out"
cargo run --locked -q -p aulora-web-bundle -- "target/bindings/$crate" \
  target/bindings/aulora_web_guest "$out"
