#!/usr/bin/env bash
# Starts the app over what 1.x leaves on a phone, on an iPhone and an iPad. 1.x itself is only
# published for real phones, so its files are written here. Everything in them is made up.
# Usage: apps/mobile-ios/device/leftovers.sh <iOS version> <output folder>
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
version=$1
mkdir -p "$2"
out=$(cd "$2" && pwd)
app=$("$here/../simulator.sh" --package | tail -n 1)
id=$(plutil -extract CFBundleIdentifier raw -o - "$app/Info.plist")
runtime=com.apple.CoreSimulator.SimRuntime.iOS-${version//./-}
bad=0

for kind in "iPhone 16" "iPad (A16)"; do
  name=${kind//[^A-Za-z0-9]/}
  device=$(xcrun simctl create "Leftovers $name" "$kind" "$runtime")
  xcrun simctl bootstatus "$device" -b
  xcrun simctl install "$device" "$app"
  data=$(xcrun simctl get_app_container "$device" "$id" data)
  python3 - "$data" "$id" <<'PYTHON'
import json, pathlib, plistlib, sys

data, app = pathlib.Path(sys.argv[1]), sys.argv[2]
address = "https://chat.example.com"
profile = dict(id="made-up", baseUrl=address, name="Example")


def put(path, text):
    path = data / path
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(text if isinstance(text, bytes) else text.encode())


# Where React Native's AsyncStorage keeps the profiles, sessions and drafts of 1.x.
store = f"Library/Application Support/{app}/RCTAsyncLocalStorage_V1"
put(f"{store}/manifest.json", json.dumps({
    "aulora.profiles.v1": json.dumps([profile]), "aulora.activeProfile.v1": "made-up",
    "made-up.draft": None}))
put(f"{store}/0123456789abcdef0123456789abcdef", "Something that nobody has sent" * 100)
put(f"Library/Preferences/{app}.plist", plistlib.dumps({"made-up": True}))
put("Library/Caches/made-up/picture", b"\0" * 1000)
# What the last 1.x leaves for 2.0: docs/rust-redesign/client-handoff.md.
put("Documents/migration/v1/profiles.json", json.dumps(dict(
    format="aulora-profile-handoff", version=1, activeAddress=address,
    profiles=[dict(address=address, name="Example")])))
put("Documents/migration/v1/recovery.json", "{ half a fi")
PYTHON
  # Twice, because the first start may leave something that the second one trips over.
  for try in 1 2; do
    pid=$(xcrun simctl launch --stdout="$out/$name-$try.out" --stderr="$out/$name-$try.err" "$device" "$id")
    sleep 10
    xcrun simctl io "$device" screenshot "$out/$name-$try.png"
    # The simulator's programs are the Mac's own.
    if kill -0 "${pid##* }"; then
      echo "$kind: start $try works"
      xcrun simctl terminate "$device" "$id"
    else
      echo "::error::$kind: the app ended by itself at start $try"
      cat "$out/$name-$try".{out,err}
      bad=1
    fi
  done
  # Whoever goes back to 1.x, or exports it later, still needs them.
  [[ -s "$data/Documents/migration/v1/profiles.json" ]] || { echo "::error::$kind: 1.x's files are gone"; bad=1; }
  xcrun simctl shutdown "$device"
done
find ~/Library/Logs/DiagnosticReports -name 'aulora-mobile-ios*' -mmin -15 -exec cp {} "$out" \; 2>/dev/null || true
exit "$bad"
