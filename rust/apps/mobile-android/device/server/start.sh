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

sudo apt-get update -qq
"$web/real/postgres.sh"
"$web/trust.sh" "$work"
# The stage serves the web client too, which nobody asks for here.
mkdir "$work/dist"
echo '{}' >"$work/dist/headers.json"
nohup node "$web/real/stage.mjs" "$work/dist" "$work/cert.pem" "$work/key.pem" "$server" \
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

# Until Android itself is there, and not only adb.
timeout 600 adb shell 'until [ "$(getprop sys.boot_completed)" = 1 ]; do sleep 1; done'
adb reverse tcp:38443 tcp:38443
# Named as Android names the authorities that a person installs.
name=$(openssl x509 -in "$work/ca.pem" -noout -subject_hash_old).0
openssl x509 -in "$work/ca.pem" -outform DER -out "$work/$name"
adb shell 'rm -rf /data/local/tmp/authority && mkdir /data/local/tmp/authority'
adb push "$work/$name" /data/local/tmp/authority/
adb push "$here/authority.sh" /data/local/tmp/authority.sh
