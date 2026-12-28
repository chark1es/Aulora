#!/usr/bin/env bash
# Checks that an APK from build.sh is a signed, shrunk release build in which Rust can
# still find everything it names, and that the libraries' own parts are in it. Every
# failure says which check it was.
# Usage: apps/mobile-android/check-apk.sh [--ships] [--calls] <apk> <its generated keep.pro> <abi>...
#   --ships    it replaces 1.x, so it needs what 1.x had and must not have the trial. It has
#              to be the version RELEASE_VERSION, also in what it tells servers
#   --calls    it has voice calls. One that ships without them must not ask for anything of theirs
set -euo pipefail

fail() {
    echo "check-apk: $*" >&2
    trap - ERR
    exit 1
}
trap 'fail "line $LINENO stopped: $BASH_COMMAND"' ERR

ships= calls=
while [[ ${1:-} = --* ]]; do
    case $1 in
    --ships) ships=yes ;;
    --calls) calls=yes ;;
    *) fail "unknown argument $1" ;;
    esac
    shift
done
apk=$1 rules=$2
shift 2
[[ $# -gt 0 ]] || fail "say which ABIs it is for"
[[ -s $apk ]] || fail "there is no APK at $apk"
[[ -s $rules ]] || fail "there are no keep rules at $rules"
# shellcheck source-path=SCRIPTDIR
source "$(dirname "${BASH_SOURCE[0]}")/signer.sh"
sdk=${ANDROID_HOME:-$HOME/Android/Sdk}
tools=$sdk/build-tools/37.0.0
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

"$tools/apksigner" verify --verbose --print-certs "$apk" | tee "$work/signature"
# Every Android that the app runs on understands scheme v3, which came with API 28.
# apksigner then never looks at v1 and v2, and reports false for both.
grep -q '^Verified using v3 scheme .*: true$' "$work/signature" ||
    fail "the signature isn't valid under scheme v3"
grep -qx 'Number of signers: 1' "$work/signature" || fail "there isn't exactly one signer"
# apksigner writes "V3.0 Signer:" before it, "V2 Signer:" or "Signer #1", by the scheme.
fingerprints=$(sed -nE 's/^(V[0-9.]+ Signer|Signer #1):? certificate SHA-256 digest: //p' \
    "$work/signature" | sort -u)
name_signer check-apk "$fingerprints" || fail "see above"

# Beside the signature, the Android plugin likes to put a list of the libraries that only
# Google can read.
python3 - "$apk" <<'PYTHON' || fail "see above"
import pathlib, struct, sys

apk = pathlib.Path(sys.argv[1]).read_bytes()
end = struct.unpack_from("<I", apk, apk.rindex(b"PK\5\6") + 16)[0]
if apk[end - 16:end] != b"APK Sig Block 42":
    sys.exit("check-apk: there is no signing block where it belongs")
at = end - struct.unpack_from("<Q", apk, end - 24)[0]
parts = set()
while at < end - 24:
    size, part = struct.unpack_from("<QI", apk, at)
    parts.add(part)
    at += 8 + size
if 0xF05368C0 not in parts:
    sys.exit("check-apk: the signing block lacks the signature, so it is read wrongly")
if 0x504B4453 in parts:
    sys.exit("check-apk: it has the list of libraries that only Google can read")
PYTHON

"$tools/zipalign" -c -P 16 4 "$apk" ||
    fail "the native library isn't aligned to 16 KB pages"
"$tools/aapt2" dump badging "$apk" >"$work/badging"
grep -E "^(package|minSdkVersion|targetSdkVersion|native-code)" "$work/badging"
if grep -q application-debuggable "$work/badging"; then
    fail "it is debuggable"
fi

# What the libraries' manifests bring, without a merge none of it would be there, and what
# lets the camera app write a photo.
"$tools/aapt2" dump xmltree --file AndroidManifest.xml "$apk" >"$work/manifest"
for part in androidx.core.content.FileProvider \
    com.google.firebase.iid.FirebaseInstanceIdReceiver \
    com.google.firebase.messaging.FirebaseMessagingService \
    com.google.firebase.components.ComponentDiscoveryService \
    com.google.firebase.provider.FirebaseInitProvider \
    com.google.android.c2dm.permission.RECEIVE; do
    grep -qF "\"$part\"" "$work/manifest" || fail "the manifest lacks $part"
done

if [[ $ships ]]; then
    read -r id code < <(sed -nE "s/^package: name='([^']*)' versionCode='([^']*)'.*/\1 \2/p" "$work/badging")
    [[ $id = dev.spwnd.aulora ]] || fail "it is $id, which doesn't replace 1.x"
    grep -qF " versionName='${RELEASE_VERSION:?}'" "$work/badging" ||
        fail "the store wouldn't call it $RELEASE_VERSION"
    # 1.x counts its runs from 1, and Android never goes back to a lower number.
    ((code >= 1000000)) || fail "its version code $code isn't above every one of 1.x"
    grep -qx "application-label:'Aulora'" "$work/badging" || fail "its name isn't Aulora"
    # Another name, and the icon goes from the home screens. Another one beside it, and there
    # are two.
    starts=$(sed -nE "s/^launchable-activity: name='([^']*)'.*/\1/p" "$work/badging")
    [[ $starts = dev.spwnd.aulora.MainActivity ]] || fail "launchers show ${starts:-nothing}"
    grep -qE "^application: .* icon='[^']+'" "$work/badging" || fail "it has no icon"
    grep -qF '="aulora"' "$work/manifest" || fail "it doesn't take links with aulora:"
    unwanted=(SpikeActivity)
    [[ $calls ]] || unwanted+=(VoiceService permission.CAMERA permission.RECORD_AUDIO permission.MODIFY_AUDIO_SETTINGS
        permission.FOREGROUND_SERVICE)
    for part in "${unwanted[@]}"; do
        ! grep -F "$part" "$work/manifest" || fail "the manifest still names $part"
    done
fi
if [[ $calls || -z $ships ]]; then
    grep -qF '"dev.spwnd.aulora.VoiceService"' "$work/manifest" || fail "calls have no service"
fi

mkdir "$work/apk"
file=$(realpath "$apk")
(cd "$work/apk" && jar --extract --file "$file")
python3 - "$work/apk/lib" <<'PYTHON' || fail "see above"
import pathlib, struct, sys

# A symbol table shows how the app is built, and is a good part of its size.
for library in pathlib.Path(sys.argv[1]).glob("*/libaulora_mobile_android.so"):
    data = library.read_bytes()
    wide = data[4] == 2
    start, = struct.unpack_from("<Q" if wide else "<I", data, 0x28 if wide else 0x20)
    size, count = struct.unpack_from("<HH", data, 0x3A if wide else 0x2E)
    kinds = {struct.unpack_from("<I", data, start + n * size + 4)[0] for n in range(count)}
    if 11 not in kinds:
        sys.exit(f"check-apk: {library} has no table for the linker, so it is read wrongly")
    if 2 in kinds:
        sys.exit(f"check-apk: {library} still has its symbols")
PYTHON
# Our library and one from an AndroidX archive, for the ABIs that were asked for only. A
# phone picks its folder by what is there, and would miss ours in any other.
for abi in "$@"; do
    for library in libaulora_mobile_android.so libdatastore_shared_counter.so; do
        [[ -s $work/apk/lib/$abi/$library ]] || fail "there is no $library for $abi"
    done
    # An app that says another version is told to update for ever.
    [[ -z $ships ]] || grep -qaF "$RELEASE_VERSION" "$work/apk/lib/$abi/libaulora_mobile_android.so" ||
        fail "for $abi it doesn't tell servers that it is $RELEASE_VERSION"
done
# libwebrtc's Java and C++ find each other by name, in both directions.
if [[ $calls ]]; then
    # shellcheck source-path=SCRIPTDIR
    source "$(dirname "${BASH_SOURCE[0]}")/ndk.sh"
    for abi in "$@"; do
        "$ndk/llvm-readelf" --wide --dyn-syms "$work/apk/lib/$abi/libaulora_mobile_android.so" |
            awk '$7 != "UND" { print $8 }' | sed 's/@.*//' >"$work/exports"
        for name in PeerConnectionFactory_nativeInitializeAndroidGlobals audio_WebRtcAudioRecord; do
            grep -q "^Java_livekit_org_webrtc_$name" "$work/exports" ||
                fail "for $abi, Java wouldn't find libwebrtc's $name"
        done
        echo "$abi exports $(grep -c '^Java_livekit_org_' "$work/exports") functions of libwebrtc"
    done
fi
has=$(cd "$work/apk/lib" && printf '%s\n' * | sort)
[[ $has = "$(printf '%s\n' "$@" | sort)" ]] || fail "it has libraries for ${has//$'\n'/, }"
"$tools/dexdump" "$work"/apk/classes*.dex >"$work/dex"
sed -n "s/^  Class descriptor  : 'L\(.*\);'/\1/p" "$work/dex" | tr / . | sort >"$work/classes"
count=$(wc -l <"$work/classes")
[[ $count -gt 0 ]] || fail "dexdump listed no classes, so its output has another form now"
if [[ $calls ]]; then
    for class in ContextUtils WebRtcClassLoader audio.WebRtcAudioRecord audio.WebRtcAudioTrack; do
        grep -qx "livekit.org.webrtc.$class" "$work/classes" || fail "libwebrtc's $class is gone"
    done
fi

# Every class, method, constructor and field that Rust looks up by name.
python3 - "$rules" "$work/dex" <<'PYTHON' || fail "Rust names something that isn't in the APK"
import pathlib, re, sys

rules, dex = map(pathlib.Path, sys.argv[1:])
short = dict(void="V", boolean="Z", byte="B", char="C", short="S", int="I", long="J",
             float="F", double="D")


def descriptor(java):
    arrays = java.count("[]")
    java = java.replace("[]", "")
    return "[" * arrays + short.get(java, f"L{java.replace('.', '/')};")


# What the APK has.
found, owner, name = set(), None, None
for line in dex.read_text(errors="replace").splitlines():
    if match := re.match(r"  Class descriptor  : 'L(.*);'", line):
        owner = match[1].replace("/", ".")
        found.add(owner)
    elif match := re.match(r"      name          : '(.*)'", line):
        name = match[1]
    elif match := re.match(r"      type          : '(.*)'", line):
        found.add((owner, name, match[1]))

# What the rules keep for Rust.
wanted, owner = set(), None
for line in rules.read_text().splitlines():
    if match := re.match(r"-keep class (\S+) \{", line):
        owner = match[1]
        wanted.add(owner)
    elif match := re.match(r"    (?:(\S+) )?([\w<>]+)\((.*)\);", line):
        takes = "".join(descriptor(part.strip()) for part in match[3].split(",") if part.strip())
        wanted.add((owner, match[2], f"({takes}){descriptor(match[1] or 'void')}"))
    elif match := re.match(r"    (\S+) (\w+);", line):
        wanted.add((owner, match[2], descriptor(match[1])))

# The callbacks that Rust gives to our own classes. Their types are Rust's there, so only
# the names are compared.
names = {(entry[0], entry[1]) for entry in found if isinstance(entry, tuple)}
callbacks = set()
for source in rules.parent.glob("*.rs"):
    for block in source.read_text().split("jni::bind_java_type!")[1:]:
        owner = re.search(r'pub \w+ => "([^"]+)"', block)[1]
        for native in re.findall(r'name = "(native\w+)"', block):
            callbacks.add((owner, native))

members = {entry for entry in wanted if isinstance(entry, tuple)}
if not members or not callbacks:
    sys.exit("check-apk: no members were found, so the generated files have another form now")
missing = sorted(map(str, (wanted - found) | (callbacks - names)))
if missing:
    sys.exit("check-apk: missing: " + ", ".join(missing))
print(f"Rust names {len(wanted) - len(members)} classes, {len(members)} members and "
      f"{len(callbacks)} callbacks, and all are there")
PYTHON
# Whatever a class names has to be there, or come with Android. The shrinker says nothing when
# a library is missing a part, and the app then ends where it would be used.
python3 - "$apk" "$sdk/platforms/android-37.0/android.jar" <<'PYTHON' || fail "a class that is used isn't there"
import struct, sys, zipfile


def types(dex):
    """The types that a dex file names, and those that it defines."""
    table = lambda at: struct.unpack_from("<II", dex, at)
    (_, strings), (count, kinds), (defined, classes) = table(0x38), table(0x40), table(0x60)
    word = lambda at: struct.unpack_from("<I", dex, at)[0]

    def text(index):
        at = word(strings + 4 * index)
        # First comes its length, seven bits in each byte.
        while dex[at] & 0x80:
            at += 1
        return dex[at + 1:dex.index(0, at + 1)].decode(errors="replace")

    names = [text(word(kinds + 4 * index)) for index in range(count)]
    return names, [names[word(classes + 32 * index)] for index in range(defined)]


app, android = map(zipfile.ZipFile, sys.argv[1:])
named, there = set(), {f"L{name[:-6]};" for name in android.namelist() if name.endswith(".class")}
for name in app.namelist():
    if name.startswith("classes") and name.endswith(".dex"):
        names, own = types(app.read(name))
        named |= {name.lstrip("[") for name in names if name.lstrip("[").startswith("L")}
        there |= set(own)
if len(named) < 100 or len(there) < 1000:
    sys.exit("check-apk: hardly any classes were found, so a file has another form now")
# Every Android has this one, and only its SDK leaves it out. The shrinker itself uses it
# for atomic updates, such as those of Kotlin's coroutines.
there.add("Lsun/misc/Unsafe;")
# The others are part of the format itself.
missing = sorted(n for n in named - there if not n.startswith("Ldalvik/annotation/"))
if missing:
    sys.exit("check-apk: named and missing: " + " ".join(missing))
PYTHON
echo "$count classes left, $(stat -c %s "$apk") bytes"
# Only its name in the manifest leads to this one. Firebase's own shrinker rules keep it.
grep -qx 'com.google.firebase.messaging.FirebaseMessagingRegistrar' "$work/classes" ||
    fail "the libraries' own shrinker rules weren't used"
# RecyclerView brings this for dragging rows. The app drags its cards by itself, also into
# another column, which this can't do.
if grep -qx 'androidx.recyclerview.widget.ItemTouchHelper' "$work/classes"; then
    fail "an unused class is still there, so nothing was shrunk"
fi
