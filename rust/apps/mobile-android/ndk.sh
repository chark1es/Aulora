# shellcheck shell=bash
# Source this to compile for Android. It names the NDK's linker and C compiler for every
# kind of processor. The cryptography in `ring` has C and assembly parts, and LiveKit has C++.
#
# It sets `min_api` too, the oldest Android that the app runs on, and nothing else says
# that: Android 10. The README lists what an older one would need.
min_api=29
ndk=${ANDROID_HOME:-$HOME/Android/Sdk}/ndk/27.1.12297006/toolchains/llvm/prebuilt/linux-x86_64/bin
[[ -d $ndk ]] || { echo "missing from the Android SDK: $ndk" >&2; exit 1; }
for triple in aarch64-linux-android armv7-linux-androideabi x86_64-linux-android; do
    name=${triple//-/_}
    # The NDK has a name of its own for 32-bit ARM.
    clang=$ndk/${triple/#armv7-/armv7a-}$min_api-clang
    export "CARGO_TARGET_${name^^}_LINKER=$clang" "CC_$name=$clang" "CXX_$name=$clang++" "AR_$name=$ndk/llvm-ar"
done
unset triple name clang
# LiveKit looks for it by this name, and would take the newest one that it finds.
export ANDROID_NDK_HOME=${ndk%/toolchains/*}
