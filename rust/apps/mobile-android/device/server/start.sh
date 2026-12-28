#!/usr/bin/env bash
# Puts the real server where the emulator that adb sees finds it, at
# https://localhost:38443, with a workspace for the device checks. Only for CI machines,
# which are thrown away: it makes this machine trust a certificate authority of its own.
# Usage: apps/mobile-android/device/server/start.sh <server binary> <output directory>
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
web=$(cd "$here/../../../../web/tests" && pwd)
server=$(realpath "$1")
mkdir -p "$2"
out=$(cd "$2" && pwd)
work=$(mktemp -d)
chmod +x "$server"

# Where the server keeps files, as in the tests of rust/files. Public test credentials for a
# container that lives for this job only.
image=sourcemation/minio@sha256:538065d2dd0ef360fe3f22f25d2384e6bae9075b6d2603cb5587193bd73e6276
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
# The stage gives the server settings of its own, and knows nothing of files.
cat >"$work/aulora" <<WITH_FILES
#!/bin/sh
export S3_ENDPOINT_URL=$s3 S3_ACCESS_KEY=fixture S3_SECRET_KEY=fixture-secret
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
node "$here/people.mjs"
# Notes, a board, and somebody who does something while the app is open.
ios=$(cd "$here/../../../mobile-ios/device" && pwd)
node "$ios/sections.mjs" "$out/ids.json"
nohup node "$ios/act.mjs" "$out/ids.json" --listen >"$out/act.txt" 2>&1 &

"$here/../ready.sh" "$out"
adb reverse tcp:38443 tcp:38443
adb reverse tcp:38444 tcp:38444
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
