#!/usr/bin/env bash
# Puts the real server on this Mac at https://localhost:38443, with a workspace for the
# checks. A simulator uses the Mac's own network, so it is there too. Only for CI machines,
# which are thrown away.
# Usage: apps/mobile-ios/device/server.sh <server binary> <output directory>
# Afterwards the output directory has ca.pem, the authority that no simulator knows yet, and
# ids.json, with which act.mjs does something there as one of its people. It also listens on
# this Mac, so that a check can have somebody else do something while the app is open.
set -euo pipefail

if [[ "$(uname -s)" != Darwin ]]; then
  echo "This is for a Mac. On Linux, take mobile-android/device/server/start.sh." >&2
  exit 1
fi

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
web=$(cd "$here/../../../web/tests" && pwd)
people=$(cd "$here/../../mobile-android/device/server" && pwd)/people.mjs
server=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
mkdir -p "$2"
out=$(cd "$2" && pwd)
# The path of a socket can only be short.
work=$(mktemp -d /tmp/aulora.XXXXXX)

# There is no Docker on these Macs. This Postgres has the version of the others, and asks
# nobody for a password, because it only listens to this machine and is thrown away with it.
HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_CLEANUP=1 brew install --quiet postgresql@17 openssl@3
postgres=$(brew --prefix postgresql@17)/bin
PATH=$(brew --prefix openssl@3)/bin:$PATH
export PG_PORT=55432 PSQL=$postgres/psql LC_ALL=en_US.UTF-8
"$postgres/initdb" -D "$work/data" -U postgres --auth=trust --encoding=UTF8 > "$out/postgres.txt"
"$postgres/pg_ctl" -D "$work/data" -l "$out/postgres.txt" -w \
  -o "-p $PG_PORT -c listen_addresses=127.0.0.1 -c unix_socket_directories=$work" start

"$web/certificate.sh" "$work"
# The stage gives the server settings of its own, and knows nothing of files. These are made up.
cat > "$work/aulora" <<WITH_FILES
#!/bin/sh
export S3_ENDPOINT_URL=http://127.0.0.1:59000 S3_ACCESS_KEY=fixture S3_SECRET_KEY=fixture-secret
exec "$server" "\$@"
WITH_FILES
chmod +x "$work/aulora"
nohup node "$here/bucket.mjs" > "$out/bucket.txt" 2>&1 &
# The stage serves the web client too, which nobody asks for here.
mkdir "$work/dist"
echo '{}' > "$work/dist/headers.json"
nohup node "$web/real/stage.mjs" "$work/dist" "$work/cert.pem" "$work/key.pem" "$work/aulora" \
  > "$out/server.txt" 2>&1 &
ready=
for _ in {1..90}; do
  ready=$(curl -s -o /dev/null -w '%{http_code}' --cacert "$work/ca.pem" \
    https://localhost:38443/health/ready) || true
  [[ $ready = 200 ]] && break
  sleep 1
done
[[ $ready = 200 ]] || { echo "server.sh: the server isn't ready. It said:" >&2; cat "$out/server.txt" >&2; exit 1; }
cp "$work/ca.pem" "$out/ca.pem"
export NODE_EXTRA_CA_CERTS=$out/ca.pem
node "$people" "$work/conversation.json"
node "$(dirname "$people")/files.mjs" "$work/conversation.json"
node "$(dirname "$people")/photo.mjs" "$work/photo.jpg"
node "$here/sections.mjs" "$out/ids.json" "$work/photo.jpg"
nohup node "$here/act.mjs" "$out/ids.json" --listen > "$out/act.txt" 2>&1 &
for _ in {1..20}; do
  grep -q listens "$out/act.txt" && exit 0
  sleep 0.5
done
echo "server.sh: act.mjs doesn't listen. It said:" >&2
cat "$out/act.txt" >&2
exit 1
