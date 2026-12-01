#!/usr/bin/env bash
# Rebuilds the DeepFilterNet WebAssembly module vendored in
# apps/web/src/assets/deepfilter/. Needs git and rustup (https://rustup.rs);
# rustup installs the toolchain pinned in rust-toolchain.toml by itself.
#
#   bash apps/web/scripts/deepfilter-wasm/build.sh
#
# The build is done in a temporary directory from the pinned upstream commit and
# the locked dependency versions in Cargo.lock, with host paths remapped, so the
# output is reproducible. Compare the printed SHA-256 with the one in
# apps/web/src/assets/deepfilter/README.md. It is not run during a normal build:
# the .wasm is committed, like the RNNoise one.
set -euo pipefail

UPSTREAM_URL="https://github.com/Rikorose/DeepFilterNet"
UPSTREAM_COMMIT="7b14b895fe7fc42cab72b4a4c1e49c982bd6404b"

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
dest="$here/../../src/assets/deepfilter"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

git clone --quiet "$UPSTREAM_URL" "$work/upstream"
git -C "$work/upstream" checkout --quiet --detach "$UPSTREAM_COMMIT"
test "$(git -C "$work/upstream" rev-parse HEAD)" = "$UPSTREAM_COMMIT"

mkdir -p "$work/crate"
cp -R "$here/Cargo.toml" "$here/Cargo.lock" "$here/rust-toolchain.toml" "$here/src" "$work/crate/"
mv "$work/upstream" "$work/crate/upstream"

cd "$work/crate"
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
RUSTFLAGS="--remap-path-prefix=$work/crate=/build --remap-path-prefix=$cargo_home=/cargo" \
  cargo build --release --locked --target wasm32-unknown-unknown

mkdir -p "$dest"
cp target/wasm32-unknown-unknown/release/aulora_deepfilter_wasm.wasm "$dest/deepfilter.wasm"
cp upstream/LICENSE-MIT "$dest/LICENSE-MIT"
cp upstream/LICENSE-APACHE "$dest/LICENSE-APACHE"
cargo metadata --locked --format-version 1 --filter-platform wasm32-unknown-unknown |
  node "$here/crate-licenses.mjs" > "$dest/CRATES.txt"

# The legal archive ships everything under the repository's licenses/.
licenses="$here/../../../../licenses"
cp "$dest/LICENSE-MIT" "$licenses/deepfilternet-LICENSE-MIT.txt"
cp "$dest/LICENSE-APACHE" "$licenses/deepfilternet-LICENSE-APACHE.txt"
cp "$dest/CRATES.txt" "$licenses/deepfilter-wasm-crates.txt"

echo "rustc:   $(rustc --version)"
echo "commit:  $UPSTREAM_COMMIT"
echo "output:  $dest/deepfilter.wasm"
if command -v sha256sum >/dev/null; then sha256sum "$dest/deepfilter.wasm"; else shasum -a 256 "$dest/deepfilter.wasm"; fi
wc -c < "$dest/deepfilter.wasm"
