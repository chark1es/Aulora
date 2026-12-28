#!/usr/bin/env bash
# Builds the release APK of the Android spike with the SDK's own tools, no Gradle:
# optimized Rust, Java shrunk by R8 with the generated keep rules, and a test key.
# Usage: apps/mobile-android/build.sh [arm64-v8a|x86_64] [--device-tests]
# The last line printed is the path of the APK, or of the device tests' APK.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")"
app=$PWD
cd ../..
rust=$PWD

abi=${1:-arm64-v8a}
case $abi in
arm64-v8a) triple=aarch64-linux-android ;;
x86_64) triple=x86_64-linux-android ;;
*) echo "usage: $0 [arm64-v8a|x86_64] [--device-tests]" >&2; exit 2 ;;
esac

# Android 13, the first version with OnBackInvokedDispatcher.
min_api=33
target_api=36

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
root=$target/android-spike

# Devices with 16 KB memory pages need the library's segments aligned to them.
linker=CARGO_TARGET_$(tr a-z- A-Z_ <<<"$triple")_LINKER
export "$linker=$ndk/$triple$min_api-clang"
compile() {
    cargo rustc --release --locked -p aulora-mobile-android --target "$triple" "$@" -- \
        -C link-arg=-Wl,-z,max-page-size=16384 -C strip=symbols
}

# AndroidX is a set of plain archives, each pinned by its checksum. CI restores this
# folder from a cache that drops files as it likes. So only the archives that the lock
# names are used, each is checked, and they are unpacked again for every build.
androidx=$root/androidx
unpacked=$root/androidx-unpacked
rm -rf "$unpacked" "$unpacked.part"
mkdir -p "$androidx" "$unpacked.part"
matches() { [[ -f $2 ]] && sha256sum --check --status <<<"$1  $2"; }
libraries=()
archives=()
while read -r sum url; do
    name=${url##*/}
    file=$androidx/$name
    if ! matches "$sum" "$file"; then
        curl -fsSL --retry 3 -o "$file.part" "$url"
        matches "$sum" "$file.part" || { echo "wrong checksum: $url" >&2; exit 1; }
        mv "$file.part" "$file"
    fi
    if [[ $name != *.aar ]]; then
        libraries+=("$file")
        continue
    fi
    folder=$unpacked.part/${name%.aar}
    mkdir "$folder"
    (cd "$folder" && jar --extract --file "$file")
    for needed in AndroidManifest.xml classes.jar; do
        [[ -s $folder/$needed ]] || { echo "$name has no $needed" >&2; exit 1; }
    done
    archives+=("$unpacked/${name%.aar}")
done <"$app/androidx.lock"
mv "$unpacked.part" "$unpacked"

# A throwaway key, made here and reused so that reinstalling keeps working.
key=$root/test.keystore
[[ -f $key ]] || keytool -genkeypair -keystore "$key" -storepass android -alias test \
    -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Aulora spike test key" >/dev/null

# package <name> <native library> <manifest> <resources> <assets> <target API> [with-androidx]
package() {
    local out=$root/$abi/$1 library=$2 manifest=$3 resources=$4 assets=$5 api=$6
    local jars=() overlays=() packages=() sources=() archive joined classpath
    rm -rf "$out"
    mkdir -p "$out"/{classes,dex,generated,r,"stage/lib/$abi"}
    cp "$root/$abi/lib$library.so" "$out/stage/lib/$abi/"
    cargo run --quiet --locked -p aulora-bridge-generator -- "$library" "$out/generated"

    if [[ ${7:-} = with-androidx ]]; then
        jars=("${libraries[@]}")
        for archive in "${archives[@]}"; do
            jars+=("$archive/classes.jar")
            packages+=("$(sed -n 's/.*package="\([^"]*\)".*/\1/p' "$archive/AndroidManifest.xml")")
            [[ -d $archive/res ]] || continue
            "$tools/aapt2" compile --dir "$archive/res" -o "$out/${archive##*/}.zip"
            overlays+=(-R "$out/${archive##*/}.zip")
        done
        joined=$(IFS=:; echo "${packages[*]}")
        packages=(--extra-packages "$joined" --auto-add-overlay)
    fi

    "$tools/aapt2" compile --dir "$resources" -o "$out/resources.zip"
    "$tools/aapt2" link -I "$platform" --manifest "$manifest" --java "$out/r" \
        --min-sdk-version "$min_api" --target-sdk-version "$api" \
        --version-code 1 --version-name spike -A "$assets" -o "$out/unsigned.apk" \
        "${packages[@]}" "${overlays[@]}" "$out/resources.zip"

    mapfile -d '' -t sources < <(find "$out/generated" "$out/r" -name '*.java' -print0)
    classpath=$(IFS=:; echo "${platform}${jars[*]:+:${jars[*]}}")
    # AndroidX refers to annotations that aren't here, which is not ours to fix.
    javac --release 17 -Xlint:all,-classfile,-this-escape -classpath "$classpath" \
        -d "$out/classes" "${sources[@]}"
    jar --create --file "$out/classes.jar" -C "$out/classes" .
    java -cp "$tools/lib/d8.jar" com.android.tools.r8.R8 --release --min-api "$min_api" \
        --lib "$platform" --pg-conf "$out/generated/keep.pro" --pg-map-output "$out/mapping.txt" \
        --output "$out/dex" "$out/classes.jar" "${jars[@]}"
    cp "$out"/dex/classes*.dex "$out/stage/"

    # Android maps the library straight from the APK, so it has to stay uncompressed.
    jar --update --file "$out/unsigned.apk" --no-compress --no-manifest -C "$out/stage" .
    "$tools/zipalign" -P 16 4 "$out/unsigned.apk" "$out/aligned.apk"
    "$tools/apksigner" sign --ks "$key" --ks-pass pass:android \
        --out "$root/$abi/$1.apk" "$out/aligned.apk"
    echo "$root/$abi/$1.apk"
}

mkdir -p "$root/$abi" "$root/assets/fonts" "$root/no-assets"
fonts=$rust/crates/ui-gpui/assets/fonts
cp "$fonts"/{dmsans-400.ttf,dmsans-600.ttf,spacegrotesk-600.ttf} \
    "$fonts"/{dmsans-OFL.txt,spacegrotesk-OFL.txt} "$root/assets/fonts/"

compile --lib
cp "$target/$triple/release/libaulora_mobile_android.so" "$root/$abi/"
package aulora-spike aulora_mobile_android "$app/AndroidManifest.xml" "$app/res" \
    "$root/assets" "$target_api" with-androidx

if [[ ${2:-} = --device-tests ]]; then
    compile --example device_tests
    cp "$target/$triple/release/examples/libdevice_tests.so" "$root/$abi/"
    # Newer targets may only take the audio while they are in the foreground, and
    # these tests take it from the app while the app is there.
    package device-tests device_tests "$app/device/AndroidManifest.xml" "$app/device/res" \
        "$root/no-assets" 34
fi
