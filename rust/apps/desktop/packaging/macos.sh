#!/usr/bin/env bash
# Makes the packages for macOS out of a program that is built already.
# docs/rust-redesign/desktop-packages.md says what a 1.x app expects of them.
#
#   macos.sh bundle <version> <program> <folder with icons> <new Aulora.app>
#   macos.sh sign <Aulora.app> [identity]     without one, only for this computer
#   macos.sh notarize <Aulora.app>            with APPLE_API_KEY, _KEY_PATH and _ISSUER
#   macos.sh pack <version> <aarch64|x86_64> <Aulora.app> <folder for the packages> [identity]
#
# In this order: a signature covers every byte, and the ticket of the notarization has to be
# inside before anything is packed.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf -- "${work:?}"' EXIT

fail() { printf '::error::%s\n' "$*" >&2; exit 1; }

bundle() {
  local version=${1:?} program=${2:?} icons=${3:?} app=${4:?} minimum
  [ ! -e "$app" ] || fail "$app is there already"
  # What the program was linked for, so that the two can't differ.
  minimum=$(vtool -show-build "$program" | awk '($1 == "minos" || $1 == "version") && !found++ { print $2 }')
  [ -n "$minimum" ] || fail 'the program names no oldest macOS'
  mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
  install -m755 "$program" "$app/Contents/MacOS/aulora-desktop"
  install -m644 "$icons/icon.icns" "$app/Contents/Resources/icon.icns"
  python3 -I "$here/legal.py" macos "$app/Contents/Resources/legal"
  printf 'APPL????' > "$app/Contents/PkgInfo"
  # Apple knows only numbers, so a preview loses its ending here.
  sed -e "s/@VERSION@/${version%%-*}/" -e "s/@MINIMUM@/$minimum/" "$here/Info.plist" > "$app/Contents/Info.plist"
  plutil -lint "$app/Contents/Info.plist"
  echo "for macOS $minimum and later"
}

sign() {
  local app=${1:?} identity=${2:--} options=()
  # A time from Apple keeps the signature good when the certificate has ended.
  if [ "$identity" != - ]; then options=(--timestamp); fi
  codesign --force --options runtime ${options[@]+"${options[@]}"} \
    --entitlements "$here/Entitlements.plist" --sign "$identity" "$app"
  codesign --verify --deep --strict --verbose=2 "$app"
}

notarize() {
  local app=${1:?} answer id
  : "${APPLE_API_KEY:?}" "${APPLE_API_KEY_PATH:?}" "${APPLE_API_ISSUER:?}"
  local as=(--key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY" --issuer "$APPLE_API_ISSUER")
  ditto -c -k --keepParent "$app" "$work/app.zip"
  answer=$(xcrun notarytool submit "$work/app.zip" "${as[@]}" --wait --timeout 45m --output-format json)
  id=$(jq -r .id <<< "$answer")
  if [ "$(jq -r .status <<< "$answer")" != Accepted ]; then
    xcrun notarytool log "$id" "${as[@]}" || true
    fail "Apple didn't accept the app"
  fi
  # The ticket can take a moment to arrive.
  for wait in 5 15 30 0; do
    if xcrun stapler staple "$app"; then return; fi
    sleep "$wait"
  done
  fail 'the ticket could not be put into the app'
}

pack() {
  local version=${1:?} arch=${2:?} app=${3:?} out=${4:?} identity=${5:-} name
  name=Aulora_${version}_darwin-$arch
  mkdir -p "$out" "$work/image"
  # Not with `tar`, which can add files of its own beside the app. 1.x cuts off the first part
  # of every path, and would write those into the app.
  python3 -I - "$app" "$out/$name.app.tar.gz" <<'PY'
import gzip, os, sys, tarfile
app, target = sys.argv[1:]

def plain(entry):
    entry.uid = entry.gid = 0
    entry.uname = entry.gname = ""
    return entry

with open(target, "wb") as raw, gzip.GzipFile("", "wb", 9, raw, 0) as packed:
    with tarfile.open(fileobj=packed, mode="w", format=tarfile.GNU_FORMAT) as tar:
        tar.add(app, "Aulora.app", filter=plain)
PY
  ditto "$app" "$work/image/Aulora.app"
  ln -s /Applications "$work/image/Applications"
  # Now and then the system still holds the image that it has just written.
  for wait in 5 15 30 0; do
    if hdiutil create -volname Aulora -srcfolder "$work/image" -fs HFS+ -format UDZO -ov "$out/$name.dmg"; then
      break
    fi
    sleep "$wait"
  done
  [ -f "$out/$name.dmg" ] || fail 'there is no .dmg'
  if [ -n "$identity" ]; then codesign --force --timestamp --sign "$identity" "$out/$name.dmg"; fi
  ls -l "$out"
}

what=${1:?}
shift
case $what in
  bundle | sign | notarize | pack) "$what" "$@" ;;
  *) fail "what is $what?" ;;
esac
