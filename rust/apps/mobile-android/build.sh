#!/usr/bin/env bash
# Builds the app as it is released: optimized Rust, a few generated Java classes, and
# Gradle to package both with the libraries, shrink them and sign them.
#
# Usage: apps/mobile-android/build.sh [--device-tests] [<abi>...]
#   Without an ABI it builds for all of arm64-v8a, armeabi-v7a and x86_64.
#   --device-tests also builds the tests' APK, and lets the app load synthetic messages.
#
# From outside, as in the release workflow:
#   BUILD_NUMBER, RELEASE_VERSION   the version code and name
#   ANDROID_KEYSTORE_PATH, ANDROID_KEYSTORE_PASSWORD, ANDROID_KEY_ALIAS and
#   ANDROID_KEY_PASSWORD            the owner's key. Without it, a test key signs
#   ANDROID_CERT_SHA256             its fingerprint, for the checks. See signer.sh
#   AULORA_RELEASE_BUILD=true       refuses to build without all of them
#
# The results are in target/android-spike/release, or in device-tests: aulora-spike.apk
# for a phone, aulora-spike.aab for the store, and device-tests.apk.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")"
app=$PWD
cd ../..
rust=$PWD
fail() { echo "build.sh: $*" >&2; exit 1; }

tests=
abis=()
for argument in "$@"; do
    case $argument in
    --device-tests) tests=yes ;;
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
# What Gradle packages. Made anew, so that nothing of an earlier build gets in.
made=$out/made
rm -rf "$out"
mkdir -p "$made/assets/fonts"

owner=(ANDROID_KEYSTORE_PATH ANDROID_KEYSTORE_PASSWORD ANDROID_KEY_ALIAS ANDROID_KEY_PASSWORD)
missing=()
for name in "${owner[@]}"; do [[ -n ${!name:-} ]] || missing+=("$name"); done
if [[ ${AULORA_RELEASE_BUILD:-} = true ]]; then
    for name in BUILD_NUMBER RELEASE_VERSION ANDROID_CERT_SHA256; do [[ -n ${!name:-} ]] || missing+=("$name"); done
    [[ ${#missing[@]} -eq 0 ]] || fail "a release needs ${missing[*]}"
    [[ -z $tests ]] || fail "a release has no hook for the device tests"
elif [[ ${#missing[@]} -eq ${#owner[@]} ]]; then
    # A throwaway key, made here and reused so that reinstalling keeps working.
    export ANDROID_KEYSTORE_PATH=$root/test.keystore ANDROID_KEYSTORE_PASSWORD=android
    export ANDROID_KEY_ALIAS=test ANDROID_KEY_PASSWORD=android
    [[ -f $ANDROID_KEYSTORE_PATH ]] || keytool -genkeypair -keystore "$ANDROID_KEYSTORE_PATH" \
        -storepass android -alias test -keyalg RSA -keysize 2048 -validity 10000 \
        -dname "CN=Aulora spike test key" >/dev/null
elif [[ ${#missing[@]} -gt 0 ]]; then
    fail "a part of the owner's key is missing: ${missing[*]}"
fi
export BUILD_NUMBER=${BUILD_NUMBER:-1} RELEASE_VERSION=${RELEASE_VERSION:-preview}
[[ $BUILD_NUMBER =~ ^[1-9][0-9]*$ ]] || fail "BUILD_NUMBER has to be a whole number"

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
        # Devices with 16 KB memory pages need the library's segments aligned to them.
        cargo rustc --release --locked -p aulora-mobile-android --target "$triple" "$@" -- \
            -C link-arg=-Wl,-z,max-page-size=16384 -C strip=symbols
        mkdir -p "$made/$module/native/$abi"
        cp "$target/$triple/release/$library" "$made/$module/native/$abi/"
    done
}

# The one difference to the app that ships: a hook that fills a conversation.
compile app libaulora_mobile_android.so --lib ${tests:+--features archive}
cargo run --quiet --locked -p aulora-bridge-generator -- aulora_mobile_android "$made/app"
fonts=$rust/crates/ui-gpui/assets/fonts
cp "$fonts"/{dmsans-400.ttf,dmsans-600.ttf,spacegrotesk-600.ttf} \
    "$fonts"/{dmsans-OFL.txt,spacegrotesk-OFL.txt} "$made/assets/fonts/"

tasks=(:app:assembleRelease :app:bundleRelease)
options=(-Paulora.made="$made" -Paulora.minApi="$min_api"
    -Paulora.abis="$(IFS=,; echo "${abis[*]}")")
if [[ $tests ]]; then
    compile device-tests examples/libdevice_tests.so --example device_tests
    cargo run --quiet --locked -p aulora-bridge-generator -- device_tests "$made/device-tests"
    tasks=(:app:assembleRelease :device-tests:assembleRelease)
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

cp "$made/gradle/app/outputs/apk/release/app-release.apk" "$out/aulora-spike.apk"
if [[ $tests ]]; then
    cp "$made/gradle/device-tests/outputs/apk/release/device-tests-release.apk" \
        "$out/device-tests.apk"
else
    cp "$made/gradle/app/outputs/bundle/release/app-release.aab" "$out/aulora-spike.aab"
fi
ls -l "$out"/*.a[pa][kb]
