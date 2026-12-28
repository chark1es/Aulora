#!/usr/bin/env bash
# Shows where the client's bytes are, and what single changes to the build would
# save. It changes nothing that is released. Run it from rust/web, with wasm-opt
# and wasm-bindgen in the PATH.
set -euo pipefail
target=wasm32-unknown-unknown
out=target/weigh
mkdir -p "$out"

# Views that could load later. Without them the rest shows what a first screen
# costs at least.
app=apps/web/src/lib.rs
cp "$app" "$out/lib.rs"
cp Cargo.lock "$out/Cargo.lock"
trap 'cp "$out/lib.rs" "$app"; cp "$out/Cargo.lock" Cargo.lock' EXIT

# build <name>: the client as its source now is, with its names
build() {
  cargo build --locked --profile web --target $target -p aulora-web \
    --config 'profile.web.strip=false'
  wasm-bindgen --target web --no-typescript --out-name app --out-dir "$out/$1" \
    "target/$target/web/aulora_web.wasm"
}

# size <title> <file>: as it would be sent, without names
size() {
  wasm-opt "$2" -o "$out/sent.wasm" --strip-debug --strip-producers --strip-target-features
  node -e '
    const body = require("node:fs").readFileSync(process.argv[2]);
    const sent = require("node:zlib").brotliCompressSync(body).length;
    console.log(`| ${process.argv[1]} | ${body.length} | ${sent} |`);
  ' "$1" "$out/sent.wasm"
}

# without <pattern>: leaves the views out whose lines match
without() {
  grep -q "$1" "$app"
  sed -i "/$1/d" "$app"
}

# each <name> <title>: the client, and what is left of it without some views
each() {
  build "$1"
  size "$2" "$out/$1/app_bg.wasm"
  without 'workspace::Admin'
  build "$1-admin"
  size "$2, without administration" "$out/$1-admin/app_bg.wasm"
  without 'Preferences\|Recovery\|Invitation\|::People'
  build "$1-views"
  size "$2, also without settings, recovery, invites and people" "$out/$1-views/app_bg.wasm"
  grep -q 'aulora_web_identity::sign_in' "$app"
  sed -i 's/aulora_web_identity::sign_in/|_| ().into_any()/' "$app"
  build "$1-first"
  size "$2, also without signing in" "$out/$1-first/app_bg.wasm"
  cp "$out/lib.rs" "$app"
}

# wasm-opt isn't among these. It made the file smaller, and what is sent larger:
# -Oz 17% less and 8% more, and -O2 and -Os are no better.
printf '### Ways to build the client\n\n| build | bytes | brotli |\n|---|---|---|\n'
build plain
size 'as now' "$out/plain/app_bg.wasm"
node tests/weigh.mjs 'As it is now' "$out/plain/app_bg.wasm" > "$out/plain.md"
# Leptos then uses one type for all views, and not one for each.
export RUSTFLAGS="${RUSTFLAGS:-} --cfg erase_components"
each erased 'erased views'
# The browser has these tables too. Without them, `url` refuses foreign letters
# in the name of a server, which only concerns addresses that someone types.
cargo update -q -p idna_adapter --precise 1.0.0
each ascii 'erased views, no tables for domain names'
node tests/weigh.mjs 'With erased views' "$out/erased/app_bg.wasm" > "$out/erased.md"
node tests/weigh.mjs 'The first screen, with erased views' "$out/erased-first/app_bg.wasm" > "$out/first.md"
cat "$out"/{plain,erased,first}.md
