#!/usr/bin/env bash
# Build, package and open the app in an iOS Simulator. No signing identity needed.
#   ./simulator.sh            use the booted simulator, or boot an iPhone
#   ./simulator.sh <device>   use a simulator by name or UDID
#   ./simulator.sh --package  only build the .app and print its path
# With AULORA_DEMO=1 it is the offline demo, which installs beside the app.
set -euo pipefail

if [[ "$(uname -s)/$(uname -m)" != Darwin/arm64 ]]; then
  echo "This needs an Apple silicon Mac with Xcode." >&2
  exit 1
fi

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
# rustup picks the pinned toolchain from rust/.
cd "$here/../.."
triple=aarch64-apple-ios-sim
name=aulora-mobile-ios
what=(--bin "$name")
program=$name
folder=Aulora.app
bundle_id=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$here/ios/Info.plist")
IPHONEOS_DEPLOYMENT_TARGET=$(/usr/libexec/PlistBuddy -c 'Print :MinimumOSVersion' "$here/ios/Info.plist")
export IPHONEOS_DEPLOYMENT_TARGET
if [[ "${AULORA_DEMO:-}" == 1 ]]; then
  what=(--example demo)
  program=examples/demo
  folder=Demo.app
  bundle_id=$bundle_id.demo
fi
CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$PWD/target}
export CARGO_TARGET_DIR

rustup target add "$triple"
cargo build --locked -p "$name" "${what[@]}" --target "$triple"

out=$CARGO_TARGET_DIR/$triple/debug
app=$out/$folder
mkdir -p "$app"
cp "$out/$program" "$app/$name"
cp "$here/ios/Info.plist" "$app/Info.plist"
plutil -replace CFBundleIdentifier -string "$bundle_id" "$app/Info.plist"
plutil -lint -s "$app/Info.plist"
# Ad hoc: no certificate, profile or team.
codesign --force --sign - "$app"
echo "$app"
[[ "${1:-}" == --package ]] && exit 0

device=${1:-booted}
if [[ "$device" == booted && "$(xcrun simctl list devices booted)" != *"(Booted)"* ]]; then
  phones=$(xcrun simctl list devices available |
    sed -nE 's/^ +iPhone.*\(([0-9A-F-]{36})\).*/\1/p')
  device=${phones%%$'\n'*}
  if [[ -z "$device" ]]; then
    echo "No iPhone simulator found. Add one in Xcode, then try again." >&2
    exit 1
  fi
fi
# Boots if needed, and waits until the simulator is ready.
[[ "$device" == booted ]] || xcrun simctl bootstatus "$device" -b
open -a Simulator
xcrun simctl install "$device" "$app"
xcrun simctl launch --terminate-running-process "$device" "$bundle_id"
