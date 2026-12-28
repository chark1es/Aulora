#!/bin/sh
# Fetches auloractl for this machine, checks it and starts the installer.
#
#   sh install.sh [options of auloractl install]
#
# A release puts its version and the digests of its programs into this file, so
# whoever trusts the script can trust what it fetches. AULORACTL=/path/to/it uses
# a program that is already here.
set -eu

version='@VERSION@'
digests='@DIGESTS@'

fail() {
  echo "install: $1" >&2
  exit 1
}

if [ -n "${AULORACTL:-}" ]; then
  exec "$AULORACTL" install "$@"
fi

case $(uname -s)-$(uname -m) in
  Linux-x86_64 | Linux-amd64) name=auloractl-linux-x86_64 ;;
  Linux-aarch64 | Linux-arm64) name=auloractl-linux-aarch64 ;;
  Darwin-arm64) name=auloractl-macos-aarch64 ;;
  Darwin-x86_64) name=auloractl-macos-x86_64 ;;
  *) fail "there is no auloractl for $(uname -s) on $(uname -m)" ;;
esac

want=$(printf '%s\n' "$digests" | sed -n "s/^\([0-9a-f]\{64\}\)  $name\$/\1/p")
[ -n "$want" ] || fail "this copy names no version. Take install.sh from a release, or set AULORACTL"

folder=${AULORA_BIN:-$HOME/.local/bin}
# A name that begins with a dash would be an option of the commands below.
case $folder in -*) folder=./$folder ;; esac
mkdir -p "$folder"
new=$(mktemp "$folder/auloractl.XXXXXX")
trap 'rm -f -- "${new:?}"' EXIT

url="https://github.com/chark1es/Aulora/releases/download/aulora-$version/$name"
if command -v curl >/dev/null 2>&1; then
  curl --proto '=https' -fsSL --retry 3 --retry-connrefused "$url" -o "$new" || fail "$url can't be downloaded"
elif command -v wget >/dev/null 2>&1; then
  wget -q "$url" -O "$new" || fail "$url can't be downloaded"
else
  fail 'curl or wget is needed'
fi

if command -v sha256sum >/dev/null 2>&1; then
  got=$(sha256sum "$new")
else
  got=$(shasum -a 256 "$new")
fi
[ "${got%% *}" = "$want" ] || fail "the download isn't the released program. Nothing was installed"

chmod 755 "$new"
mv "$new" "$folder/auloractl"
trap - EXIT
folder=$(cd "$folder" && pwd)
echo "Installed $folder/auloractl"
code=0
"$folder/auloractl" install "$@" || code=$?
# At the end, where somebody reads it.
case ":$PATH:" in
  *":$folder:"*) ;;
  *)
    echo
    echo "This terminal doesn't find auloractl yet, because $folder isn't in its PATH. For now:"
    echo "    export PATH=\"$folder:\$PATH\""
    echo "Put the same line into ~/.profile, and it is found after the next sign-in."
    ;;
esac
exit "$code"
