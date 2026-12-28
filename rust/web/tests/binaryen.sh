#!/usr/bin/env bash
# Puts the pinned wasm-opt into the PATH of the next steps. For CI only.
set -euo pipefail
version=version_134.a
digest=1d36402f83ccef82f7d53ed5cc4a1f55b73b4e9e141e469397cdcdc33d46f6dd
archive=$RUNNER_TEMP/binaryen.tar.gz
curl -fsSL --retry 3 -o "$archive" \
  "https://github.com/WebAssembly/binaryen/releases/download/$version/binaryen-$version-x86_64-linux.tar.gz"
echo "$digest  $archive" | sha256sum -c -
mkdir -p "$RUNNER_TEMP/binaryen"
tar -xzf "$archive" -C "$RUNNER_TEMP/binaryen" --strip-components=1
echo "$RUNNER_TEMP/binaryen/bin" >> "$GITHUB_PATH"
