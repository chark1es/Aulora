#!/usr/bin/env bash
# Installs the released 1.x with what people have in it, puts this app over it, and looks
# whether it starts. Everything in it is made up.
# Usage: apps/mobile-android/device/update.sh <1.x apk> <new apk> <output directory>
# RELEASE_VERSION is the new one's version. Both have to be signed with the same key, and the
# emulator has to allow root.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
old=$1 new=$2 out=$3
app=dev.spwnd.aulora
home=/data/data/$app
mkdir -p "$out"
fail() {
    echo "update.sh: $*" >&2
    adb exec-out screencap -p >"$out/failed.png" 2>/dev/null || true
    adb logcat -d >"$out/logcat.txt" 2>/dev/null || true
    exit 1
}
trap 'echo "update.sh: line $LINENO stopped: $BASH_COMMAND" >&2' ERR

# until_it <seconds> <what> <command>...
until_it() {
    local end=$((SECONDS + $1)) what=$2
    shift 2
    until "$@"; do
        ((SECONDS < end)) || fail "$what: not within the time"
        sleep 2
    done
}
# Nothing here may close a pipe early: whatever still writes to it would fail then, and with it
# the script, now and then.
fact() { adb shell dumpsys package "$app" | tr -d '\r' | grep -oE "$1=.*" | sed -n '1s/^[^=]*=//p'; }
starts() {
    adb shell cmd package query-activities --brief -a android.intent.action.MAIN \
        -c android.intent.category.LAUNCHER | tr -d ' \r' | grep "^$app[/.]" || true
}
start() {
    adb shell am start -W -a android.intent.action.MAIN -c android.intent.category.LAUNCHER \
        -n "$app/$app.MainActivity" | tee -a "$out/starts.txt"
}

"$here/ready.sh" "$out"
adb root
adb wait-for-device
adb shell settings put secure autofill_service null
adb shell input keyevent KEYCODE_WAKEUP
adb shell wm dismiss-keyguard

echo "== 1.x, as someone uses it"
adb install "$old"
start
has_store() { adb shell "[ -s $home/databases/RKStorage ]"; }
until_it 120 "1.x makes its store" has_store
sleep 10
adb shell am force-stop "$app"
owner=$(adb shell stat -c %u:%g "$home" | tr -d '\r')
rm -rf "$out/old" && mkdir "$out/old"
for part in RKStorage RKStorage-wal RKStorage-shm RKStorage-journal; do
    adb pull "$home/databases/$part" "$out/old/" >/dev/null 2>&1 || true
done
python3 - "$out/old" <<'PYTHON'
import json, pathlib, sqlite3, sys

folder = pathlib.Path(sys.argv[1])
address = "https://chat.example.com"
profile = dict(id="made-up", baseUrl=address, name="Example", iconSeed="example", version="1.9.1",
               apiVersion=1, convexUrl="https://data.example.com", siteUrl=address, addedAt=1,
               auth=dict(local=dict(enabled=True, signup=False), providers=[]))
values = {
    "aulora.profiles.v1": json.dumps([profile]),
    "aulora.activeProfile.v1": "made-up",
    "made-up.draft": "Something that nobody has sent",
    # More than a cursor of Android holds, which has ended apps before.
    "made-up.large": "x" * 3_000_000,
}
with sqlite3.connect(folder / "RKStorage") as store:
    store.executemany("insert or replace into catalystLocalStorage (key, value) values (?, ?)",
                      values.items())
store.execute("pragma wal_checkpoint(truncate)")
store.close()
# What the last 1.x leaves for 2.0: docs/rust-redesign/client-handoff.md.
handoff = folder / "migration/v1"
handoff.mkdir(parents=True)
(handoff / "profiles.json").write_text(json.dumps(dict(
    format="aulora-profile-handoff", version=1, activeAddress=address,
    profiles=[dict(address=address, name="Example")])))
item = dict(id="draft:general", state="draft", text="Something that nobody has sent", channelId=None,
            threadRootId=None, replyToId=None, createdAt=None, failureReason=None, attachments=[])
(handoff / "recovery.json").write_text(json.dumps(dict(
    format="aulora-recovery-snapshot", version=1,
    accounts=[dict(server=address, userId="made-up", items=[item])])))
PYTHON
adb shell "rm -f $home/databases/RKStorage*"
adb push "$out/old/RKStorage" "$home/databases/RKStorage"
adb push "$out/old/migration" "$home/files/"
adb shell "chown -R $owner $home/databases $home/files && restorecon -R $home"
start
sleep 15
[[ -n $(adb shell pidof "$app") ]] || fail "1.x itself doesn't start with this"
adb exec-out screencap -p >"$out/1-before.png"
adb shell am force-stop "$app"
before=$(starts) since=$(fact firstInstallTime)
adb shell "find $home -type f | sort" | tr -d '\r' >"$out/files-before.txt"

echo "== The update"
adb logcat -c
adb install -r "$new"
now=$(starts)
echo "$(fact versionName), version code $(fact versionCode), in launchers: $now"
[[ $(fact versionName) = "${RELEASE_VERSION:?}" ]] || fail "Android calls it another version"
[[ $(fact firstInstallTime) = "$since" ]] || fail "it was installed anew, and didn't replace 1.x"
[[ $now = "$app/.MainActivity" ]] || fail "launchers should show one entry, and show: ${now:-none}"
[[ $now = "$before" ]] || fail "the entry was $before, so the icon goes from home screens"

# Twice, because the first start may leave something that the second one trips over.
shows() {
    local page
    adb shell uiautomator dump /sdcard/window.xml >/dev/null 2>&1 || return 1
    page=$(adb shell cat /sdcard/window.xml) || return 1
    [[ $page = *"Server address"* || $page = *"Enter the address of your workspace"* ]]
}
for try in first second; do
    start
    until_it 60 "the $try start shows where to enter an address" shows
    adb exec-out screencap -p >"$out/2-$try.png"
    adb shell am force-stop "$app"
done
adb logcat -d >"$out/logcat.txt"
! grep -aE "AndroidRuntime: Process: $app|>>> $app|ANR in $app" "$out/logcat.txt" ||
    fail "it crashed on the way"
adb shell "find $home -type f | sort" | tr -d '\r' >"$out/files-after.txt"
rm -rf "$out/old"
echo "== 1.x's own files, which are still there:"
comm -12 "$out/files-before.txt" "$out/files-after.txt"
echo "ALL CHECKS OF THE UPDATE PASSED"
