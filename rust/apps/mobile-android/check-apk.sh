#!/usr/bin/env bash
# Checks that an APK from build.sh is a signed, shrunk release build in which Rust
# can still find everything it names. Every failure says which check it was.
# Usage: apps/mobile-android/check-apk.sh <apk> <its generated keep.pro>
set -euo pipefail

fail() {
    echo "check-apk: $*" >&2
    trap - ERR
    exit 1
}
trap 'fail "line $LINENO stopped: $BASH_COMMAND"' ERR

apk=$1 rules=$2
[[ -s $apk ]] || fail "there is no APK at $apk"
[[ -s $rules ]] || fail "there are no keep rules at $rules"
sdk=${ANDROID_HOME:-$HOME/Android/Sdk}
tools=$sdk/build-tools/37.0.0
[[ -d $tools ]] || tools=$sdk/build-tools/36.0.0
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

"$tools/apksigner" verify --verbose --print-certs "$apk" | tee "$work/signature"
# Every Android that the app runs on understands scheme v3, which came with API 28.
# apksigner then never looks at v1 and v2, and reports false for both.
grep -q '^Verified using v3 scheme .*: true$' "$work/signature" ||
    fail "the signature isn't valid under scheme v3"
grep -qx 'Number of signers: 1' "$work/signature" || fail "there isn't exactly one signer"
grep -q 'certificate DN: CN=Aulora spike test key$' "$work/signature" ||
    fail "it isn't signed with the test key"

"$tools/zipalign" -c -P 16 4 "$apk" ||
    fail "the native library isn't aligned to 16 KB pages"
"$tools/aapt2" dump badging "$apk" >"$work/badging"
grep -E "^(package|minSdkVersion|targetSdkVersion|native-code)" "$work/badging"
if grep -q application-debuggable "$work/badging"; then
    fail "it is debuggable"
fi

mkdir "$work/apk"
file=$(realpath "$apk")
(cd "$work/apk" && jar --extract --file "$file")
"$tools/dexdump" "$work"/apk/classes*.dex >"$work/dex"
sed -n "s/^  Class descriptor  : 'L\(.*\);'/\1/p" "$work/dex" | tr / . | sort >"$work/classes"
count=$(wc -l <"$work/classes")
[[ $count -gt 0 ]] || fail "dexdump listed no classes, so its output has another form now"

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
echo "$count classes left, $(stat -c %s "$apk") bytes"
# RecyclerView brings layouts that the app never uses.
if grep -qx 'androidx.recyclerview.widget.StaggeredGridLayoutManager' "$work/classes"; then
    fail "an unused layout is still there, so nothing was shrunk"
fi
