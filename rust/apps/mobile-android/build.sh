#!/usr/bin/env bash
# Builds the app as it is released: optimized Rust, a few generated Java classes, and
# Gradle to package both with the libraries, shrink them and sign them.
#
# Usage: apps/mobile-android/build.sh [--device-tests] [--ship] [--calls] [<abi>...]
#   Without an ABI it builds for all of arm64-v8a, armeabi-v7a and x86_64.
#   Without --ship it is the preview: an app of its own beside the released one, signed with
#     a test key, and with the trial of M7.
#   --device-tests also builds the tests' APK, and lets the app load synthetic messages. Not with
#     --ship: then the app is what ships, and the tests are for its ID.
#   --ship builds what replaces 1.x: its name and ID, optimized as a whole, without the
#     trial. It isn't signed, because no key belongs where so much code of others runs. See
#     sign.sh.
#   --calls has voice calls in it, with what the system has to know for them. Only the owner may
#     say that such a package is handed out: AULORA_RELEASE_CALLS in rust-release-android.yml
#
# From outside, as in the release workflow:
#   BUILD_NUMBER, RELEASE_VERSION   the version code and name. --ship needs both
#   GOOGLE_VALUES                   a folder that google.py made: the Firebase project
#
# The results are in target/android-spike/release, device-tests or ship: aulora-spike.apk
# for a phone, aulora-spike.aab for the store, device-tests.apk, and in `symbols` what turns
# the addresses in a crash report into names.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")"
app=$PWD
cd ../..
rust=$PWD
fail() { echo "build.sh: $*" >&2; exit 1; }

tests= ships= calls=
abis=()
for argument in "$@"; do
    case $argument in
    --device-tests) tests=yes ;;
    --ship) ships=yes ;;
    --calls) calls=yes ;;
    arm64-v8a | armeabi-v7a | x86_64) abis+=("$argument") ;;
    *) fail "unknown argument $argument" ;;
    esac
done
[[ ${#abis[@]} -gt 0 ]] || abis=(arm64-v8a armeabi-v7a x86_64)

# shellcheck source-path=SCRIPTDIR
source "$app/ndk.sh"
sdk=${ANDROID_HOME:-$HOME/Android/Sdk}
export ANDROID_HOME=$sdk
for needed in "$sdk/platforms/android-37.0/android.jar" "$sdk/build-tools/37.0.0"; do
    [[ -e $needed ]] || fail "missing from the Android SDK: $needed"
done

target=${CARGO_TARGET_DIR:-$rust/target}
[[ $target = /* ]] || target=$rust/$target
export CARGO_TARGET_DIR=$target
root=$target/android-spike
out=$root/release
[[ -z $tests ]] || out=$root/device-tests
[[ -z $ships ]] || out=$root/ship
# What Gradle packages. Made anew, so that nothing of an earlier build gets in.
made=$out/made
rm -rf "$out"
mkdir -p "$made/assets/fonts" "$made/google" "$out/symbols"

# shellcheck source-path=SCRIPTDIR
source "$app/signer.sh"
test_key "$root/test.keystore"
if [[ $ships ]]; then
    for name in BUILD_NUMBER RELEASE_VERSION; do
        [[ -n ${!name:-} ]] || fail "what ships needs $name"
    done
    # What the app tells servers. The checks compare it with the package's.
    export AULORA_VERSION=$RELEASE_VERSION
    id=dev.spwnd.aulora name=Aulora manifests=${calls:+calls}
    # Slower to build, and smaller to download.
    export CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
else
    id=dev.spwnd.aulora.preview name="Aulora Preview" manifests=calls,trial
fi
# Which app the device tests look for.
export AULORA_TESTED_APP=$id
export BUILD_NUMBER=${BUILD_NUMBER:-1} RELEASE_VERSION=${RELEASE_VERSION:-preview}
[[ $BUILD_NUMBER =~ ^[1-9][0-9]*$ ]] || fail "BUILD_NUMBER has to be a whole number"
[[ -z ${GOOGLE_VALUES:-} ]] || cp -R "$GOOGLE_VALUES"/. "$made/google/"
# Which function and which line, for reading crash reports. It leaves the package again below.
export CARGO_PROFILE_RELEASE_DEBUG=line-tables-only

# compile <module> <file that Cargo makes> <Cargo's arguments>...
compile() {
    local module=$1 library=$2 abi triple
    shift 2
    for abi in "${abis[@]}"; do
        case $abi in
        arm64-v8a) triple=aarch64-linux-android ;;
        armeabi-v7a) triple=armv7-linux-androideabi ;;
        x86_64) triple=x86_64-linux-android ;;
        esac
        if [[ $calls ]]; then
            LK_CUSTOM_WEBRTC=$(webrtc "$abi")
            export LK_CUSTOM_WEBRTC
        fi
        # Devices with 16 KB memory pages need the library's segments aligned to them.
        cargo rustc --release --locked -p aulora-mobile-android --target "$triple" "$@" -- \
            -C link-arg=-Wl,-z,max-page-size=16384 -C link-arg=-Wl,--build-id=sha1
        mkdir -p "$made/$module/native/$abi"
        "$ndk/llvm-strip" --strip-all -o "$made/$module/native/$abi/${library##*/}" \
            "$target/$triple/release/$library"
        [[ $module != app ]] || {
            mkdir -p "$out/symbols/$abi"
            cp "$target/$triple/release/$library" "$out/symbols/$abi/"
        }
    done
}

# libwebrtc for each kind of processor, by its reviewed checksum, with its Java classes.
webrtc() {
    local name
    case $1 in
    arm64-v8a) name=android-arm64 ;;
    armeabi-v7a) name=android-arm ;;
    x86_64) name=android-x64 ;;
    esac
    python3 "$rust/crates/media/webrtc.py" "$name" "$root/webrtc"
}
if [[ $calls ]]; then
    export AULORA_READELF=$ndk/llvm-readelf
    mkdir -p "$made/app/libs"
    jar=$(webrtc "${abis[0]}")/libwebrtc.jar
    [[ -s $jar ]] || fail "there are no Java classes at $jar"
    cp "$jar" "$made/app/libs/"
fi

# The hook that fills a conversation. What ships never has it.
archive=
[[ -z $tests || $ships ]] || archive=archive
features=$(IFS=,; set -- ${archive:+archive} ${calls:+calls}; echo "$*")
compile app libaulora_mobile_android.so --lib --features "$features"
cargo run --quiet --locked -p aulora-bridge-generator -- aulora_mobile_android "$made/app"
fonts=$rust/crates/ui-gpui/assets/fonts
cp "$fonts"/{dmsans-400.ttf,dmsans-600.ttf,spacegrotesk-600.ttf} \
    "$fonts"/{dmsans-OFL.txt,spacegrotesk-OFL.txt} "$made/assets/fonts/"

tasks=(:app:assembleRelease :app:bundleRelease)
options=(-Paulora.made="$made" -Paulora.minApi="$min_api"
    -Paulora.abis="$(IFS=,; echo "${abis[*]}")" -Paulora.id="$id" -Paulora.name="$name"
    -Paulora.manifests="$manifests" -Paulora.ships="${ships:-no}" -Paulora.testKey="$root/test.keystore")
if [[ $tests ]]; then
    compile device-tests examples/libdevice_tests.so --example device_tests
    cargo run --quiet --locked -p aulora-bridge-generator -- device_tests "$made/device-tests"
    tasks=(:app:assembleRelease :device-tests:assembleRelease)
    [[ -z $ships ]] || tasks+=(:app:bundleRelease)
    options+=(-Paulora.deviceTests=yes)
fi

# Gradle itself, pinned by its checksum. CI restores this folder from a cache that drops
# files as it likes, so it is checked and unpacked again for every build.
read -r sum url <"$app/packaging/gradle.lock"
zip=$root/${url##*/}
matches() { [[ -f $1 ]] && sha256sum --check --status <<<"$sum  $1"; }
if ! matches "$zip"; then
    curl -fsSL --retry 3 -o "$zip.part" "$url"
    matches "$zip.part" || fail "wrong checksum: $url"
    mv "$zip.part" "$zip"
fi
rm -rf "$root/gradle"
mkdir "$root/gradle"
(cd "$root/gradle" && jar --extract --file "$zip")

# With this file, Gradle refuses every plugin and library whose checksum isn't in it. To
# change a version, delete the file, build, and review what the build then writes.
if [[ ! -f $app/packaging/gradle/verification-metadata.xml ]]; then
    echo "build.sh: writing down the checksums of what Gradle downloads, for review"
    options+=(--write-verification-metadata sha256)
fi
log=$made/gradle.txt
package() {
    bash "$root"/gradle/*/bin/gradle --project-dir "$app/packaging" --no-daemon --console plain \
        --project-cache-dir "$made/gradle/cache" "${options[@]}" "${tasks[@]}" 2>&1 | tee "$log"
}
# A repository can be busy, or turn away a machine that shares its address with many others.
# Only then is it worth another try.
for wait in 45 120 none; do
    package && break
    [[ $wait != none ]] && grep -qE 'Received status code (429|5[0-9][0-9]) from server' "$log" ||
        fail "Gradle couldn't make the packages"
    echo "build.sh: a repository is busy. Trying again in $wait seconds."
    sleep "$wait"
done

cp "$made/gradle/app/outputs/apk/release/app-release${ships:+-unsigned}.apk" "$out/aulora-spike.apk"
if [[ $tests ]]; then
    cp "$made/gradle/device-tests/outputs/apk/release/device-tests-release.apk" \
        "$out/device-tests.apk"
fi
if [[ -z $tests || $ships ]]; then
    cp "$made/gradle/app/outputs/bundle/release/app-release.aab" "$out/aulora-spike.aab"
fi
ls -l "$out"/*.a[pa][kb]
