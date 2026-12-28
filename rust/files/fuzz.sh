#!/usr/bin/env bash
# Runs every fuzz target of one engine for a while each, or only the one named.
#
#   fuzz.sh ENGINE SECONDS [TARGET]
set -euo pipefail

cd "$(dirname "$(realpath "$0")")/$1"
if [[ ! -d fuzz ]]; then
  echo "$1 has no fuzz targets yet"
  exit 0
fi
# The compiler `rust-toolchain.toml` pins can't build the sanitizers.
toolchain=${FUZZ_TOOLCHAIN:-nightly-2026-12-01}
targets=${3:-$(cargo "+$toolchain" fuzz list)}
for target in $targets; do
  seeds=()
  if [[ -d fuzz/seeds/$target ]]; then seeds=("fuzz/seeds/$target"); fi
  mkdir -p "fuzz/corpus/$target"
  # One input may take ten seconds and 2 GB, whatever it is.
  # A `cargo-fuzz` built for musl would build for it too, without a sanitizer.
  cargo "+$toolchain" fuzz run --target x86_64-unknown-linux-gnu "$target" "fuzz/corpus/$target" "${seeds[@]}" -- \
    "-max_total_time=$2" -timeout=10 -rss_limit_mb=2048 -max_len=65536 -print_final_stats=1
done
