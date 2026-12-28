#!/usr/bin/env bash
# Builds the app for iPhones and iPads as it is released, without signing it. No key belongs
# where so much code of others runs: sign.py does that afterwards.
#
# Usage: apps/mobile-ios/package.sh <output folder>
#   writes Aulora.app with the process for pushes in it, and a dSYM for each, which turns the addresses in a crash report into names
#
# From outside: BUILD_NUMBER, and RELEASE_VERSION such as 2.0.0 or 2.0.0-rc.1
set -euo pipefail

if [[ "$(uname -s)/$(uname -m)" != Darwin/arm64 ]]; then
  echo "This needs an Apple silicon Mac with Xcode." >&2
  exit 1
fi

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
mkdir -p "$1"
out=$(cd "$1" && pwd)
[[ "${BUILD_NUMBER:-}" =~ ^[1-9][0-9]*$ ]] || { echo "BUILD_NUMBER has to be a whole number" >&2; exit 1; }
# What the app tells servers. check.py compares it with the package's.
export AULORA_VERSION=${RELEASE_VERSION:?}
# Apple takes only digits. The build number tells previews of one version apart.
version=${RELEASE_VERSION%%-*}
cd "$here/../.."
triple=aarch64-apple-ios
name=aulora-mobile-ios
app=$out/Aulora.app
IPHONEOS_DEPLOYMENT_TARGET=$(/usr/libexec/PlistBuddy -c 'Print :MinimumOSVersion' "$here/ios/Info.plist")
export IPHONEOS_DEPLOYMENT_TARGET
CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$PWD/target}
export CARGO_TARGET_DIR

rustup target add "$triple"
# Slower to build, and smaller to download. Which function and which line goes to the dSYM.
export CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
export CARGO_PROFILE_RELEASE_DEBUG=line-tables-only CARGO_PROFILE_RELEASE_SPLIT_DEBUGINFO=packed
# SQLite asks what kind of drive a store is on. Apple wants a reason for each such question, and
# has none that is true here. disk.rs has the answer, so the system isn't asked.
export LIBSQLITE3_FLAGS="-DSQLITE_ENABLE_LOCKING_STYLE=0 -Dfstatfs=aulora_fstatfs"
cargo build --release --locked -p "$name" --bin "$name" --bin aulora-push --target "$triple"
built=$CARGO_TARGET_DIR/$triple/release

rm -rf "$app" "$out"/*.dSYM
mkdir -p "$app/Legal"
cp "$built/$name" "$app/$name"
# Cargo leaves a link there.
cp -RL "$built/$name.dSYM" "$app.dSYM"
# Everything but the names that the system looks up.
xcrun strip -u -r "$app/$name"
fonts=crates/ui-gpui/assets/fonts
cp "$fonts"/{dmsans-400.ttf,dmsans-600.ttf,spacegrotesk-600.ttf} \
  "$fonts"/{dmsans-OFL.txt,spacegrotesk-OFL.txt} "$app/"
# Aulora's own. The app shows everybody else's.
cp ../LICENSE ../NOTICE "$app/Legal/"
cp "$here/ios/PrivacyInfo.xcprivacy" "$app/"

icons=$(mktemp -d)
xcrun actool "$here/ios/Assets.xcassets" --compile "$app" --platform iphoneos \
  --minimum-deployment-target "$IPHONEOS_DEPLOYMENT_TARGET" --app-icon AppIcon \
  --target-device iphone --target-device ipad --output-format human-readable-text \
  --output-partial-info-plist "$icons/partial.plist"
python3 -B "$here/ios/info.py" "$here/ios/Info.plist" "$icons/partial.plist" \
  "$app/Info.plist" "$version" "$BUILD_NUMBER"
rm -r "$icons"
push=$app/PlugIns/AuloraPush.appex
mkdir -p "$push"
cp "$built/aulora-push" "$push/"
cp -RL "$built/aulora-push.dSYM" "$out/AuloraPush.appex.dSYM"
xcrun strip -u -r "$push/aulora-push"
cp "$here/ios/PrivacyInfo.xcprivacy" "$push/"
python3 -B "$here/ios/info.py" "$here/ios/Push.plist" "$app/Info.plist" "$push/Info.plist"
plutil -lint -s "$app/Info.plist" "$app/PrivacyInfo.xcprivacy" "$push/Info.plist"
echo "$app"
