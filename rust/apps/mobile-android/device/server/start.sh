#!/usr/bin/env bash
# Puts the real server where the emulator that adb sees finds it, at
# https://localhost:38443, with a workspace for the device checks. Only for CI machines,
# which are thrown away: it makes this machine trust a certificate authority of its own.
# Usage: apps/mobile-android/device/server/start.sh <server binary> <output directory> [calls]
#   With `calls` it also starts LiveKit, and mira.mjs as the other person. That one needs the
#   packages of the web client, with Playwright's Chromium.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
web=$(cd "$here/../../../../web/tests" && pwd)
server=$(realpath "$1") calls=${3:-}
mkdir -p "$2"
out=$(cd "$2" && pwd)
work=$(mktemp -d)
chmod +x "$server"

# An outgoing connection of the machine can have any port from 32768 on, unless it is kept free.
if [[ ${CI:-} ]]; then
    sudo sysctl -qw net.ipv4.ip_local_reserved_ports=38200,38443,38444,38446,55432,55433,59000
fi

# Where the server keeps files, as in the tests of rust/files. Public test credentials for a
# container that lives for this job only.
image=sourcemation/minio@sha256:49161f4220ddb9326484ec86f167b61cacb16b7e7cb5293da2ebc0a4bfef6982
s3=http://127.0.0.1:59000
# Docker Hub answers with an error now and then.
for wait in 5 20 60 0; do docker pull -q "$image" && break; sleep "$wait"; done
docker run -d --name device-s3 -p 127.0.0.1:59000:9000 -e MINIO_ROOT_USER=fixture \
    -e MINIO_ROOT_PASSWORD=fixture-secret --tmpfs /data:mode=1777 "$image" server /data
for _ in {1..60}; do
    curl -fsS "$s3/minio/health/ready" && break
    sleep 1
done
: >"$work/empty"
curl -fsS --aws-sigv4 aws:amz:us-east-1:s3 --user fixture:fixture-secret -T "$work/empty" "$s3/aulora" ||
    { echo "start.sh: there is no storage for files. It said:" >&2; docker logs device-s3 >&2; exit 1; }
livekit=
if [[ $calls ]]; then
    image=livekit/livekit-server:v1.14.1@sha256:d5156d09b1053fd51a11d4cb568031185813044ea6a93a19363705fa270b1b3c
    for wait in 5 20 60 0; do docker pull -q "$image" && break; sleep "$wait"; done
    # libwebrtc leaves the loopback interface out, and the emulator is behind a NAT of its own.
    address=$(ip -4 route get 1.1.1.1 | sed -nE 's/.* src ([0-9.]+).*/\1/p')
    [[ $address ]] || { echo "start.sh: this machine has no address of its own" >&2; exit 1; }
    sed "s/ADDRESS/$address/" "$here/livekit.yaml" >"$work/livekit.yaml"
    docker run -d --name device-livekit --network host -v "$work/livekit.yaml:/livekit.yaml:ro" \
        "$image" --config /livekit.yaml --node-ip "$address"
    for _ in {1..30}; do
        curl -fsS http://127.0.0.1:7880/ >/dev/null && break
        sleep 1
    done
    curl -fsS http://127.0.0.1:7880/ >/dev/null ||
        { echo "start.sh: LiveKit doesn't start. It said:" >&2; docker logs device-livekit >&2; exit 1; }
    # mira.mjs puts TLS in front of it. The key is the public one in livekit.yaml.
    livekit="LIVEKIT_URL=wss://localhost:38444 LIVEKIT_API_URL=http://127.0.0.1:7880 \
        LIVEKIT_API_KEY=fixture LIVEKIT_API_SECRET=fixture-for-tests-only-0123456789"
fi
# By these a push server knows who sends. They are made here and for this run only.
vapid=$(node -e '
    const pair = require("node:crypto").createECDH("prime256v1");
    pair.generateKeys();
    const [open, own] = [pair.getPublicKey("base64url"), pair.getPrivateKey()];
    const whole = Buffer.concat([Buffer.alloc(32 - own.length), own]).toString("base64url");
    console.log(`VAPID_PUBLIC_KEY=${open} VAPID_PRIVATE_KEY=${whole}`);')
# The stage gives the server settings of its own, and knows nothing of files or calls.
cat >"$work/aulora" <<WITH_FILES
#!/bin/sh
export S3_ENDPOINT_URL=$s3 S3_ACCESS_KEY=fixture S3_SECRET_KEY=fixture-secret $livekit $vapid
# push.mjs, as somebody lists the push server that they have at home.
export UNIFIEDPUSH_ALLOWED_HOSTS=127.0.0.1:38446
exec "$server" "\$@"
WITH_FILES
chmod +x "$work/aulora"

sudo apt-get update -qq
"$web/real/postgres.sh"
"$web/trust.sh" "$work"
# The stage serves the web client too, which nobody asks for here.
mkdir "$work/dist"
echo '{}' >"$work/dist/headers.json"
nohup node "$web/real/stage.mjs" "$work/dist" "$work/cert.pem" "$work/key.pem" "$work/aulora" \
    >"$out/server.txt" 2>&1 &
export NODE_EXTRA_CA_CERTS=$work/ca.pem
for _ in {1..90}; do
    ready=$(curl -s -o /dev/null -w '%{http_code}' --cacert "$work/ca.pem" \
        https://localhost:38443/health/ready) || true
    [[ $ready = 200 ]] && break
    sleep 1
done
[[ $ready = 200 ]] || { echo "start.sh: the server isn't ready. It said:" >&2; cat "$out/server.txt" >&2; exit 1; }
node "$here/people.mjs" "$work/conversation.json"
node "$here/files.mjs" "$work/conversation.json"
if [[ $calls ]]; then
    # She has a screen that she can share. Playwright's packages for Chromium bring xvfb.
    nohup xvfb-run -a -s "-screen 0 1280x720x24" node "$here/mira.mjs" "$work" >"$out/mira.txt" 2>&1 &
    for _ in {1..60}; do
        grep -q "Mira is there" "$out/mira.txt" && break
        sleep 1
    done
    grep -q "Mira is there" "$out/mira.txt" ||
        { echo "start.sh: Mira isn't there. She said:" >&2; cat "$out/mira.txt" >&2; exit 1; }
else
    # Notes, a board, and somebody who does something while the app is open. It listens where
    # mira.mjs has LiveKit, so there is only one of them.
    ios=$(cd "$here/../../../mobile-ios/device" && pwd)
    node "$ios/sections.mjs" "$out/ids.json"
    nohup node "$ios/act.mjs" "$out/ids.json" --listen >"$out/act.txt" 2>&1 &
    nohup node "$here/push.mjs" >"$out/push.txt" 2>&1 &
fi

"$here/../ready.sh" "$out"
# In the phone, too, a connection of its own can have one of these ports just now.
reach() {
    for wait in 2 5 10 20 30 0; do
        adb reverse "tcp:$1" "tcp:$1" && return
        sleep "$wait"
    done
    echo "start.sh: the phone doesn't give port $1 free" >&2
    return 1
}
reach 38443
reach 38444
reach 38446
if [[ $calls ]]; then reach 38445; fi
# Named as Android names the authorities that a person installs.
name=$(openssl x509 -in "$work/ca.pem" -noout -subject_hash_old).0
openssl x509 -in "$work/ca.pem" -outform DER -out "$work/$name"
adb shell 'rm -rf /data/local/tmp/authority && mkdir /data/local/tmp/authority'
adb push "$work/$name" /data/local/tmp/authority/
adb push "$here/authority.sh" /data/local/tmp/authority.sh
adb push "$here/reach.sh" /data/local/tmp/reach.sh

# A photo that says where it was taken. Android's own app for files lists it once the system
# has looked at it, and the ways to ask for that differ between versions.
node "$here/photo.mjs" "$work/aulora-photo.jpg"
photo=/sdcard/Pictures/aulora-photo.jpg
adb shell mkdir -p /sdcard/Pictures
adb push "$work/aulora-photo.jpg" "$photo"
adb shell content call --method scan_file --uri content://media --arg "$photo" || true
adb shell am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d "file://$photo" || true
for _ in {1..30}; do
    known=$(adb shell content query --uri content://media/external/images/media \
        --projection _display_name) || known=
    [[ $known = *aulora-photo.jpg* ]] && break
    sleep 1
done
[[ $known = *aulora-photo.jpg* ]] ||
    { echo "start.sh: Android doesn't know the photo. It knows: $known" >&2; exit 1; }
