#!/usr/bin/env bash
# Builds a debug APK of the Android spike with the SDK's own tools, no Gradle.
# Usage: apps/mobile-android/build.sh [arm64-v8a|x86_64]
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")"
app=$PWD
cd ../..
rust=$PWD

abi=${1:-arm64-v8a}
case $abi in
arm64-v8a) triple=aarch64-linux-android ;;
x86_64) triple=x86_64-linux-android ;;
*) echo "usage: $0 [arm64-v8a|x86_64]" >&2; exit 2 ;;
esac

# Android 13, the first version with OnBackInvokedDispatcher.
min_api=33
target_api=36
library=aulora_mobile_android

sdk=${ANDROID_HOME:-$HOME/Android/Sdk}
platform=$sdk/platforms/android-37.0/android.jar
ndk=$sdk/ndk/27.1.12297006/toolchains/llvm/prebuilt/linux-x86_64/bin
tools=$sdk/build-tools/37.0.0
[[ -d $tools ]] || tools=$sdk/build-tools/36.0.0
for needed in "$platform" "$ndk" "$tools"; do
    [[ -e $needed ]] || { echo "missing from the Android SDK: $needed" >&2; exit 1; }
done

target=${CARGO_TARGET_DIR:-$rust/target}
[[ $target = /* ]] || target=$rust/$target
export CARGO_TARGET_DIR=$target
out=$target/android-spike/$abi
rm -rf "$out"
mkdir -p "$out"/{classes,dex,assets/fonts,"stage/lib/$abi"}

# Devices with 16 KB memory pages need the library's segments aligned to them.
linker=CARGO_TARGET_$(tr a-z- A-Z_ <<<"$triple")_LINKER
export "$linker=$ndk/$triple$min_api-clang"
cargo rustc --locked --lib -p aulora-mobile-android --target "$triple" -- \
    -C link-arg=-Wl,-z,max-page-size=16384
cp "$target/$triple/debug/lib$library.so" "$out/stage/lib/$abi/"
cargo run --quiet --locked -p aulora-bridge-generator -- "$library" "$out"

mapfile -d '' -t sources < <(find "$out/java" -name '*.java' -print0)
javac --release 17 -Xlint:all -classpath "$platform" -d "$out/classes" "${sources[@]}"
jar --create --file "$out/classes.jar" -C "$out/classes" .
# R8 rather than D8, so that the generated keep rules are used.
java -cp "$tools/lib/d8.jar" com.android.tools.r8.R8 --debug --min-api "$min_api" \
    --lib "$platform" --pg-conf "$out/keep.pro" --output "$out/dex" "$out/classes.jar"
cp "$out/dex/classes.dex" "$out/stage/"

fonts=$rust/crates/ui-gpui/assets/fonts
cp "$fonts"/{dmsans-400.ttf,dmsans-600.ttf,spacegrotesk-600.ttf} \
    "$fonts"/{dmsans-OFL.txt,spacegrotesk-OFL.txt} "$out/assets/fonts/"
"$tools/aapt2" compile --dir "$app/res" -o "$out/res.zip"
"$tools/aapt2" link --debug-mode -I "$platform" --manifest "$app/AndroidManifest.xml" \
    --min-sdk-version "$min_api" --target-sdk-version "$target_api" \
    --version-code 1 --version-name spike -A "$out/assets" -o "$out/unsigned.apk" "$out/res.zip"
# Android maps the library straight from the APK, so it has to stay uncompressed.
jar --update --file "$out/unsigned.apk" --no-compress --no-manifest -C "$out/stage" .
"$tools/zipalign" -P 16 4 "$out/unsigned.apk" "$out/aligned.apk"

# A throwaway key, made here and reused so that reinstalling keeps working.
key=$target/android-spike/debug.keystore
[[ -f $key ]] || keytool -genkeypair -keystore "$key" -storepass android -alias debug \
    -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Aulora spike debug" >/dev/null
apk=$out/aulora-spike.apk
"$tools/apksigner" sign --ks "$key" --ks-pass pass:android --out "$apk" "$out/aligned.apk"
echo "$apk"
