#!/usr/bin/env bash
# Installs the desktop packages of a release on a system that never had Aulora, as a person
# does it, and looks whether the app starts and stays. Nothing goes out if this fails.
#
#   check-fresh.sh macos|debian|appimage <folder with the packages> <version>
#
# With UNSIGNED=yes they lack Apple's identity, so Gatekeeper isn't asked. With TEST_KEY=<public
# key> they are signed with that one.
set -euo pipefail
what=${1:?} new=$(cd "${2:?}" && pwd) version=${3:?}
work=$(mktemp -d)
trap 'rm -rf -- "${work:?}"' EXIT
# So long it has to stay.
steady=15

fail() { printf '::error::%s\n' "$*" >&2; exit 1; }

# The script that starts a program under an X server, waits for its window, and then for a while.
# It also runs inside the containers below. Its arguments: the program and the seconds.
starts() {
  cat <<'SCRIPT'
set -eu
export HOME=$(mktemp -d)
"$1" > "$HOME/log" 2>&1 &
app=$!
shown=
for _ in $(seq 60); do
  kill -0 $app 2>/dev/null || { cat "$HOME/log"; echo 'it ended by itself'; exit 1; }
  if xwininfo -root -tree | grep '"dev.spwnd.aulora"' > /dev/null; then shown=yes; break; fi
  sleep 1
done
[ -n "$shown" ] || { cat "$HOME/log"; echo 'it showed no window within a minute'; exit 1; }
sleep "$2"
kill -0 $app 2>/dev/null || { cat "$HOME/log"; echo 'it ended after a moment'; exit 1; }
kill $app
echo 'it started, and stayed'
SCRIPT
}

debian() {
  local key=
  cp "$new/Aulora_${version}_amd64.deb" "$work/aulora.deb"
  cp "$new/Aulora_${version}_amd64.deb.sig" "$work/aulora.deb.sig"
  # The second line of the file is the key itself.
  if [ -n "${TEST_KEY:-}" ]; then key=$(base64 -d "$TEST_KEY" | sed -n 2p); fi
  starts > "$work/starts.sh"
  chmod 755 "$work"
  local system
  for system in ubuntu:22.04 ubuntu:24.04 debian:12; do
    echo "== $system"
    # With what the package recommends, because apt installs that too.
    docker run --rm -v "$work:/packages:ro" -e STEADY="$steady" -e KEY="$key" "$system" sh -ec '
      export DEBIAN_FRONTEND=noninteractive
      apt-get update -qq
      apt-get install -y -qq /packages/aulora.deb xvfb xauth x11-utils dbus > /dev/null
      useradd --create-home person
      runuser -u person -- dbus-run-session -- xvfb-run -a -s "-screen 0 1440x900x24" \
        sh /packages/starts.sh /usr/bin/aulora-desktop "$STEADY"

      # An update goes through this helper, and the system asks for the password of an administrator
      # each time.
      helper=/usr/lib/aulora/install-update
      policy=/usr/share/polkit-1/actions/dev.spwnd.aulora.policy
      test "$(stat -c "%U:%G %a" $helper)" = "root:root 755"
      test "$(stat -c "%U:%G %a" $policy)" = "root:root 644"
      grep -F "policykit.exec.path\">$helper</annotate>" $policy
      test "$(grep -c "<allow_[a-z]*>auth_admin</allow_" $policy)" = 3
      # It takes only a package that is signed with the key beside it, which a test has to change.
      if [ -n "$KEY" ]; then echo "$KEY" > /usr/lib/aulora/update-key; fi
      digest=$(sha256sum < /packages/aulora.deb | cut -c1-64)
      signature=$(cat /packages/aulora.deb.sig)
      if $helper /packages/aulora.deb "$digest" "no signature"; then exit 1; fi
      if $helper /packages/aulora.deb "0$digest" "$signature"; then exit 1; fi
      $helper /packages/aulora.deb "$digest" "$signature"
      test "$(dpkg-query -W -f "\${Status}" aulora)" = "install ok installed"
      if ls -d /var/tmp/aulora.*; then exit 1; fi
    ' || fail "$system: the package can't be installed, or the app doesn't start"
  done
}

appimage() {
  cp "$new/Aulora_${version}_amd64.AppImage" "$work/Aulora.AppImage"
  chmod +x "$work/Aulora.AppImage"
  starts > "$work/starts.sh"
  # A machine without FUSE unpacks it by itself.
  APPIMAGE_EXTRACT_AND_RUN=1 dbus-run-session -- xvfb-run -a -s "-screen 0 1440x900x24" \
    sh "$work/starts.sh" "$work/Aulora.AppImage" "$steady" || fail "the AppImage doesn't start"
}

macos() {
  local arch image app process
  for arch in aarch64 x86_64; do
    image=$work/image-$arch app=$work/$arch/Aulora.app
    mkdir -p "$image" "$work/$arch"
    hdiutil attach -nobrowse -readonly -mountpoint "$image" "$new/Aulora_${version}_darwin-$arch.dmg" > /dev/null
    # As a person drags it into the folder of programs.
    ditto "$image/Aulora.app" "$app"
    hdiutil detach "$image" > /dev/null
    codesign --verify --deep --strict "$app" || fail "$arch: the signature of the app is broken"
    if [ "${UNSIGNED:-}" != yes ]; then
      # What a Mac asks for an app that came from the Internet.
      spctl --assess --type execute --verbose "$app" || fail "$arch: Gatekeeper refuses it"
    fi
  done
  # The machine has an Apple chip. The other one is only looked at.
  app=$work/aarch64/Aulora.app
  mkdir "$work/home"
  HOME=$work/home "$app/Contents/MacOS/aulora-desktop" > "$work/log" 2>&1 &
  process=$!
  sleep "$steady"
  kill -0 "$process" 2>/dev/null || { cat "$work/log"; fail 'the app ended by itself'; }
  kill "$process"
  echo 'it started, and stayed'
}

case $what in
  macos | debian | appimage) "$what" ;;
  *) fail "what is $what?" ;;
esac
echo "$what: $version installs and starts on a system without Aulora"
