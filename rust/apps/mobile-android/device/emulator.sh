#!/usr/bin/env bash
# Starts an emulator on a runner of GitHub, and leaves it running.
# Usage: apps/mobile-android/device/emulator.sh <system image> <output directory>
#   CAMERAS=emulated gives it two that show a made-up picture. Otherwise it has none.
set -euo pipefail

image=$1 out=$2
echo 'KERNEL=="kvm", GROUP="kvm", MODE="0666", OPTIONS+="static_node=kvm"' |
    sudo tee /etc/udev/rules.d/99-kvm4all.rules
sudo udevadm control --reload-rules
sudo udevadm trigger --name-match=kvm
sudo udevadm settle
# Both tools would otherwise choose a place of their own.
export ANDROID_AVD_HOME=$RUNNER_TEMP/avd
mkdir -p "$ANDROID_AVD_HOME" "$out"
"$ANDROID_HOME/emulator/emulator" -accel-check
df -h "$ANDROID_AVD_HOME"
echo no | "$ANDROID_HOME/cmdline-tools/latest/bin/avdmanager" create avd \
    --name spike --package "$image" --device pixel_7
# Android 17 fills what it gets by default, and then has no room for the app. The
# file only grows to what is really used.
config=$ANDROID_AVD_HOME/spike.avd/config.ini
grep -i '^disk.dataPartition' "$config" || true
sed -i '/^disk.dataPartition.size/d' "$config"
echo 'disk.dataPartition.size=12G' >>"$config"
nohup "$ANDROID_HOME/emulator/emulator" -avd spike -no-window -no-snapshot -no-boot-anim \
    -gpu swiftshader -camera-back "${CAMERAS:-none}" -camera-front "${CAMERAS:-none}" \
    -memory 4096 -cores 4 -allow-host-audio >"$out/emulator.txt" 2>&1 &
# Until adb answers. ready.sh waits for Android itself.
timeout 300 "$ANDROID_HOME/platform-tools/adb" wait-for-device || {
    echo "adb found no emulator within five minutes. It said:"
    cat "$out/emulator.txt"
    exit 1
}
