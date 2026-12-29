#!/usr/bin/env bash
# Builds one client and the guest page into dist/<name>. Run it from rust/web.
# usage: build.sh <package of the client> <name> [parts]
# With "parts", what the client marks in `parts.rs` becomes files of its own,
# which are loaded later. The guest page always has such a file, so it needs
# wasm-split-cli in the PATH.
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

# cut <package> <directory> [option]: the same with files that are loaded later
cut() {
  local crate=${1//-/_}
  # The names and relocations say what belongs to which part. The bundler
  # leaves them out.
  CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="$flags -C link-args=--emit-relocs" \
    cargo build --locked --profile web --target $target -p "$1" \
    --config 'profile.web.strip=false'
  rm -rf "$2"
  mkdir -p "$2"
  wasm-split-cli --target web --out-name app "${@:3}" "target/$target/web/$crate.wasm" "$2"
  # The parts need the table of functions, which it would leave out.
  bind "$crate" "$2/app.wasm" --keep-lld-exports
  for file in "$2"/*; do
    [[ $file == */app.wasm ]] || cp "$file" "target/bindings/$crate/"
  done
}

if [[ ${3:-} == parts ]]; then
  # It puts code that several parts share into files of their own, and joins those where it
  # expects that to save something, also with the first screen. Its own number for one more
  # request is 16 kB. Ours all come at once over one connection. With 4 kB, what 41 parts share
  # went into the first screen as soon as boards needed some of it too, and made it 5 kB larger.
  cut "$package" target/parts --cost-model binary --request-cost 2048
else
  cargo build --locked --profile web --target $target -p "$package"
  bind "$crate" "target/$target/web/$crate.wasm"
fi
# The noise network for microphones. It runs beside the page, where nothing of the
# client is, so it is a program of its own.
cargo build --locked --profile web --target $target -p aulora-web-quiet
mkdir -p "target/bindings/$crate/beside"
cp "target/$target/web/aulora_web_quiet.wasm" "target/bindings/$crate/beside/quiet.wasm"
# What finds a person has to be fast. Every browser that has calls has SIMD.
CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="-C target-feature=+simd128" \
  cargo build --locked --profile fast --target $target -p aulora-web-cover
cp "target/$target/fast/aulora_web_cover.wasm" "target/bindings/$crate/beside/cover.wasm"
# Always, because it has only one form.
cut aulora-web-guest target/guest-parts
# Who made what is in both programs, for the page that says so.
TARGETS=$target python3 -B ../deploy/release/release.py licences aulora-web target/licences.json
rm -rf "$out"
mkdir -p "$out"
cargo run --locked -q -p aulora-web-bundle -- "target/bindings/$crate" \
  target/bindings/aulora_web_guest target/licences.json "$out"
