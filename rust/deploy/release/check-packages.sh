#!/usr/bin/env bash
# Can an installed 1.x app replace itself with these desktop packages? Does by hand
# what its updater does, with a real 1.x release before it.
# docs/rust-redesign/desktop-packages.md says why each of these matters.
#
#   check-packages.sh signatures|macos|debian|appimage <old folder> <new folder> <version>
#
# With TEST_KEY=<public key> the packages are those of a test: signed with that key, and
# without Apple's identity and ticket. Everything else has to be as in a release.
set -euo pipefail
what=${1:?} old=$(cd "${2:?}" && pwd) new=$(cd "${3:?}" && pwd) version=${4:?}
root=$(cd "$(dirname "$0")/../../.." && pwd)
test_key=${TEST_KEY:+$(cd "$(dirname "$TEST_KEY")" && pwd)/${TEST_KEY##*/}}
work=$(mktemp -d)
trap 'rm -rf -- "${work:?}"' EXIT

fail() { printf '::error::%s\n' "$*" >&2; exit 1; }
only() { # the one file that a pattern names
  local found
  found=$(find "$1" -maxdepth 1 -name "$2")
  [ -f "$found" ] || fail "there isn't exactly one $2 in $1"
  printf '%s\n' "$found"
}

signatures() {
  if [ -n "$test_key" ]; then
    base64 -d "$test_key" > "$work/key"
  else
    # The key is the one that is built into every 1.x app.
    git -C "$root" show v1.9.1:apps/desktop/src-tauri/tauri.conf.json |
      jq -r .plugins.updater.pubkey | base64 -d > "$work/key"
  fi
  local count=0 file signed
  for file in "$new"/*.sig; do
    [ -f "$file" ] || fail 'there are no signatures'
    base64 -d "$file" > "$work/signature"
    minisign -Vm "${file%.sig}" -p "$work/key" -x "$work/signature" > "$work/said" ||
      fail "1.x refuses the signature of ${file##*/}"
    signed=$(sed -n '/^trusted comment:/p' "$work/signature" | tr '\t' '\n' | sed -n 's/^\(trusted comment: \)\{0,1\}version://p')
    [ -z "$signed" ] || [ "${signed#v}" = "$version" ] ||
      fail "${file##*/} was signed for $signed, so 1.x refuses it as $version"
    count=$((count + 1))
  done
  echo "$count signatures are good"
}

unpack_app() { # as the updater does: the first part of every path is cut off
  python3 -I - "$1" "$2" <<'PY'
import pathlib, sys, tarfile
source, target = sys.argv[1], pathlib.Path(sys.argv[2])
with tarfile.open(source) as tar:
    tops = {name.split("/")[0] for name in tar.getnames()}
    if len(tops) != 1 or not next(iter(tops)).endswith(".app"):
        sys.exit(f"::error::{source} has {sorted(tops)} at its top and not one app")
PY
  mkdir "$2"
  tar -xzf "$1" -C "$2" --strip-components 1
}

macos() {
  local arch side before after name
  field() { /usr/libexec/PlistBuddy -c "Print :$2" "$1/Contents/Info.plist"; }
  signer() { codesign -dv --verbose=4 "$1" 2>&1 | sed -n "s/^$2=//p"; }
  for arch in aarch64 x86_64; do
    for side in old new; do
      unpack_app "$(only "${!side}" "Aulora_*_darwin-$arch.app.tar.gz")" "$work/$side-$arch.app"
    done
    before=$work/old-$arch.app after=$work/new-$arch.app
    codesign --verify --deep --strict "$after" || fail "$arch: the signature of the app is broken"
    for name in Identifier TeamIdentifier; do
      if [ "$name" = TeamIdentifier ] && [ -n "$test_key" ]; then continue; fi
      [ -n "$(signer "$after" "$name")" ] || fail "$arch: the app has no $name"
      [ "$(signer "$after" "$name")" = "$(signer "$before" "$name")" ] ||
        fail "$arch: another $name than 1.x, so people lose their permissions"
    done
    [ -n "$test_key" ] || xcrun stapler validate "$after" || fail "$arch: the ticket of the notarization isn't inside"
    # A preview may leave out its ending here, because Apple knows only numbers.
    case $(field "$after" CFBundleShortVersionString) in
      "$version" | "${version%%-*}") ;;
      *) fail "$arch: it has another version" ;;
    esac
    name=$(field "$after" CFBundleExecutable)
    [ -x "$after/Contents/MacOS/$name" ] || fail "$arch: 1.x would start $name, which isn't there"
    file "$after/Contents/MacOS/$name" | grep "${arch/aarch64/arm64}" > /dev/null || fail "$arch: $name is for another processor"
    # What calls need under the hardened runtime.
    codesign -d --entitlements - --xml "$after" 2>/dev/null | grep com.apple.security.device.audio-input > /dev/null ||
      fail "$arch: it may not use the microphone"
    field "$after" CFBundleURLTypes | grep -w aulora > /dev/null || fail "$arch: aulora:// links don't open it"
    field "$after" NSMicrophoneUsageDescription > /dev/null || fail "$arch: calls would end the app"
    field "$after" NSCameraUsageDescription > /dev/null || fail "$arch: video would end the app"
    # Whoever has an older system loses the app, because nothing asks before.
    echo "$arch: macOS $(field "$before" LSMinimumSystemVersion) before, $(field "$after" LSMinimumSystemVersion) now"
  done
}

debian() {
  # In fresh systems, because the runner has packages that people lack.
  cp "$(only "$old" 'Aulora_*_amd64.deb')" "$work/old.deb"
  cp "$(only "$new" 'Aulora_*_amd64.deb')" "$work/new.deb"
  chmod 755 "$work"
  local system
  for system in ubuntu:22.04 ubuntu:24.04 debian:12; do
    echo "== $system"
    docker run --rm -v "$work:/packages:ro" -e VERSION="$version" "$system" sh -ec '
      export DEBIAN_FRONTEND=noninteractive
      apt-get update -qq
      apt-get install -y -qq --no-install-recommends /packages/old.deb > /dev/null
      # This is all that the updater does, and it fetches nothing.
      dpkg -i /packages/new.deb
      test "$(dpkg-query -W -f "\${Status}" aulora)" = "install ok installed"
      found=$(dpkg-query -W -f "\${Version}" aulora)
      test "$(echo "$found" | tr "~" "-")" = "$VERSION"
      test -x /usr/bin/aulora-desktop
      if ldd /usr/bin/aulora-desktop | grep "not found"; then exit 1; fi
      test "$(grep -rl "x-scheme-handler/aulora" /usr/share/applications | wc -l)" = 1
      case $VERSION in
        1.*) ;;
        *)
          # 1.x would open a window here.
          /usr/bin/aulora-desktop --build-info
          # 2.x plays sound and video with the packages of the system, and starts without them.
          dpkg-query -W -f "\${Recommends}" aulora | grep gstreamer1.0-libav >/dev/null
          if dpkg-query -W -f "\${Depends} \${Pre-Depends}" aulora | grep gstreamer; then exit 1; fi
          ;;
      esac
      # And on a computer that never had 1.x.
      apt-get purge -y -qq aulora > /dev/null
      apt-get install -y -qq --no-install-recommends /packages/new.deb > /dev/null
      if ldd /usr/bin/aulora-desktop | grep "not found"; then exit 1; fi
    ' || fail "$system: an installed 1.x package can't become this one"
  done
}

appimage() {
  local file
  file=$(only "$new" 'Aulora_*_amd64.AppImage')
  # Not packed, because the updater writes what it gets over the old file.
  [ "$(head -c 11 "$file" | tail -c 3 | od -An -tx1 | tr -d ' ')" = 414902 ] || fail 'that is no AppImage'
  cp "$file" "$work/new.AppImage"
  chmod +x "$work/new.AppImage"
  (cd "$work" && ./new.AppImage --appimage-extract > /dev/null)
  [ -x "$work/squashfs-root/AppRun" ] || fail 'it has no AppRun'
  grep -lq 'x-scheme-handler/aulora' "$work"/squashfs-root/*.desktop || fail "aulora:// links don't open it"
  case $version in
    1.*) ;; # It would open a window.
    *)
      # In the environment that 1.x hands down, whose image is gone.
      env LD_LIBRARY_PATH=/tmp/.mount_gone/usr/lib GTK_PATH=/tmp/.mount_gone/usr/lib/gtk-3.0 \
        APPIMAGE_EXTRACT_AND_RUN=1 "$work/new.AppImage" --build-info || fail 'it does not start'
      ;;
  esac
}

case $what in
  signatures | macos | debian | appimage) "$what" ;;
  *) fail "what is $what?" ;;
esac
echo "$what: 1.x can take $version"
