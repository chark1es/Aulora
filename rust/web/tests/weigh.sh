#!/usr/bin/env bash
# Shows where the client's bytes are: in the first screen, and in each part that
# is loaded later. It changes nothing that is released. Run it from rust/web,
# after "./build.sh aulora-web web parts", which leaves the files with names.
#
# Not used, because each made the download larger: opt-level s by 6 to 7 %, and
# wasm-opt by 8 to 9 %, although its files are smaller before compression.
set -euo pipefail

printf '### The client and its parts\n\n| file | bytes | brotli |\n|---|---|---|\n'
for file in target/bindings/aulora_web/*.wasm; do
  node tests/weigh.mjs --size "$(basename "$file" .wasm)" "$file"
done
# Here wasm-bindgen has written the names as a person does.
node tests/weigh.mjs 'The first screen' target/bindings/aulora_web/app_bg.wasm
for part in target/parts/split_*.wasm; do
  node tests/weigh.mjs "The part $(basename "$part" .wasm)" "$part"
done
# What several parts load, which nothing else says the contents of.
for shared in target/parts/chunk_*.wasm; do
  node tests/weigh.mjs "The shared file $(basename "$shared" .wasm)" "$shared"
done
node tests/weigh.mjs 'The guest page' target/bindings/aulora_web_guest/app_bg.wasm
for part in target/guest-parts/split_*.wasm; do
  node tests/weigh.mjs "The guest page's $(basename "$part" .wasm)" "$part"
done
