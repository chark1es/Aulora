#!/usr/bin/env bash
# Builds the trial into dist/. Run it from rust/web.
set -euo pipefail
target=wasm32-unknown-unknown
cargo build --locked --profile web --target $target -p aulora-trial-leptos
mkdir -p dist/fonts
wasm-bindgen --target web --no-typescript --out-name app --out-dir dist \
  target/$target/web/aulora_trial_leptos.wasm
cp trial/page/* dist/
cargo run --locked -q -p aulora-web-theme > dist/style.css
cp ../crates/ui-gpui/assets/fonts/{dmsans-{400,500,600,700},spacegrotesk-600}.ttf dist/fonts/
