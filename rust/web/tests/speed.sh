#!/usr/bin/env bash
# Compares the released build with erased views in Chromium, on this machine and
# in turns. It changes nothing that is released. Run it from rust/web, with
# wasm-bindgen in the PATH and Playwright in node_modules.
set -euo pipefail
cargo build --locked -p aulora-web-fake
RUSTFLAGS="${RUSTFLAGS:-} --cfg erase_components" ./build.sh aulora-web-demo erased > /dev/null
./build.sh aulora-web-demo plain > /dev/null
cd tests
./trust.sh ../results
export NODE_EXTRA_CA_CERTS="$PWD/../results/ca.pem"
for round in 1 2 3; do
  for client in plain erased; do
    CLIENT=$client SPEC=speed ROUND=$round \
      ../node_modules/.bin/playwright test --project chromium-desktop > ../results/speed.log ||
      { cat ../results/speed.log; exit 1; }
  done
done
printf '\n### Speed, on a processor that is four times slower\n\n| build | round | measure | value |\n|---|---|---|---|\n'
sort -t'|' -k4,4 -k2,2r -k3,3 ../results/speed.md
