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
# Leptos then has one type for all views instead of one for each.
flags="--cfg erase_components"
export CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS=$flags

# bind <crate> <file.wasm> [option]: writes what a page needs to run it
bind() {
  rm -rf "target/bindings/$1"
  wasm-bindgen --target web --no-typescript "${@:3}" \
    --out-name app --out-dir "target/bindings/$1" "$2"
}

if [[ ${3:-} == parts ]]; then
  # The names and relocations say what belongs to which part. The bundler
  # leaves them out.
  CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="$flags -C link-args=--emit-relocs" \
    cargo build --locked --profile web --target $target -p "$package" \
    --config 'profile.web.strip=false'
  rm -rf target/parts
  mkdir -p target/parts
  # It puts code that several parts share into files of their own, and joins those where it
  # expects that to save something, also with the first screen. Its own number for one more
  # request is 16 kB. Ours all come at once over one connection.
  wasm-split-cli --target web --out-name app --cost-model binary --request-cost 4096 \
    "target/$target/web/$crate.wasm" target/parts
  # The parts need the table of functions, which it would leave out.
  bind "$crate" target/parts/app.wasm --keep-lld-exports
  for file in target/parts/*; do
    [[ $file == */app.wasm ]] || cp "$file" "target/bindings/$crate/"
  done
else
  cargo build --locked --profile web --target $target -p "$package"
  bind "$crate" "target/$target/web/$crate.wasm"
fi
cargo build --locked --profile web --target $target -p aulora-web-guest
bind aulora_web_guest "target/$target/web/aulora_web_guest.wasm"
# Who made what is in both programs, for the page that says so.
TARGETS=$target python3 -B ../deploy/release/release.py licences aulora-web target/licences.json
rm -rf "$out"
mkdir -p "$out"
cargo run --locked -q -p aulora-web-bundle -- "target/bindings/$crate" \
  target/bindings/aulora_web_guest target/licences.json "$out"
