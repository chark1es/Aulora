# shellcheck shell=bash
# Source this to compile for Android. It names the NDK's linker and C compiler for both
# kinds of phone and for the emulator. The cryptography in `ring` has C and assembly parts.
#
# It sets `min_api` too: Android 13, the first version with OnBackInvokedDispatcher.
min_api=33
ndk=${ANDROID_HOME:-$HOME/Android/Sdk}/ndk/27.1.12297006/toolchains/llvm/prebuilt/linux-x86_64/bin
[[ -d $ndk ]] || { echo "missing from the Android SDK: $ndk" >&2; exit 1; }
for triple in aarch64-linux-android x86_64-linux-android; do
    name=${triple//-/_}
    export "CARGO_TARGET_${name^^}_LINKER=$ndk/$triple$min_api-clang"
    export "CC_$name=$ndk/$triple$min_api-clang"
    export "AR_$name=$ndk/llvm-ar"
done
unset triple name
