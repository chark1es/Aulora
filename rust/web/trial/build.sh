#!/usr/bin/env bash
# Builds one renderer into dist/<renderer>. Run it from rust/web.
set -euo pipefail
renderer=$1
out=dist/$renderer
cargo build --locked --profile web --target wasm32-unknown-unknown -p "aulora-trial-$renderer"
mkdir -p "$out"
wasm-bindgen --target web --no-typescript --out-name app --out-dir "$out" \
  "target/wasm32-unknown-unknown/web/aulora_trial_$renderer.wasm"
cp trial/page/* "$out/"
if [[ $renderer == leptos ]]; then
  cargo run --locked -q -p aulora-web-theme > "$out/style.css"
  mkdir -p "$out/fonts"
  cp ../crates/ui-gpui/assets/fonts/{dmsans-{400,500,600,700},spacegrotesk-600}.ttf "$out/fonts/"
else
  # GPUI draws everything on its canvas and carries its fonts in the module.
  : > "$out/style.css"
fi
