#!/usr/bin/env bash
# The bundled proxy with a certificate, the addresses of 1.x, and LiveKit.
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"
trap logs ERR
export SITE_URL=https://team.example.com

step 'a certificate from an authority of this job'
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 2 \
  -subj '/CN=team.example.com' -addext 'subjectAltName=DNS:team.example.com,DNS:convex.example.com' \
  -keyout "$work/key.pem" -out "$work/chain.pem" 2>/dev/null
# This machine's own address, a private one, as in an office.
node=$(hostname -I | cut -d' ' -f1)
answers > "$work/answers"
printf '%s\n' "NODE_IP=$node" "TURN_URLS='turn:$node:3478?transport=udp'" >> "$work/answers"
cat >> "$work/answers" <<'SETTINGS'
AULORA_HTTP_BIND=127.0.0.1:8080
AULORA_HTTPS_BIND=127.0.0.1:8443
AULORA_LEGACY_HOSTS=convex.example.com
AULORA_LEGACY_ORIGIN=https://convex.example.com:8443
AULORA_OUTER_PROXIES=203.0.113.7
SETTINGS
clean_install --cert "$work/chain.pem" --key "$work/key.pem" --relay

ask() {
  curl -sS --max-time 20 --cacert "$work/chain.pem" --resolve team.example.com:8443:127.0.0.1 \
    --resolve convex.example.com:8443:127.0.0.1 "$@"
}
code() { ask -o /dev/null -w '%{http_code}' "$@"; }

step 'HTTPS, HTTP/2 and strict transport'
ask https://team.example.com:8443/v2/config | has '"apiVersion":2'
[ "$(ask -o /dev/null -w '%{http_version}' https://team.example.com:8443/)" = 2 ]
ask -D - -o /dev/null https://team.example.com:8443/ | has -i '^strict-transport-security: max-age=31536000'
[ "$(status http://localhost:8080/v2/config)" = 308 ]
if ask --tls-max 1.1 https://team.example.com:8443/ 2>/dev/null; then fail 'it speaks TLS 1.1'; fi

step 'the live socket over TLS'
# The server answers 401 itself, so the upgrade reached it.
[ "$(code --http1.1 -H 'Connection: Upgrade' -H 'Upgrade: websocket' -H 'Sec-WebSocket-Version: 13' \
  -H 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==' https://team.example.com:8443/v2/sync)" = 401 ]

step "the address that 1.x had for its API serves nothing else"
[ "$(code https://convex.example.com:8443/)" = 404 ]
[ "$(code https://convex.example.com:8443/v2/config)" = 404 ]

step 'a 1.x client learns that it must update, at every address that it may know'
json=(-H 'content-type: application/json' -X POST)
for host in convex team; do
  old=https://$host.example.com:8443
  ask "$old/.well-known/aulora.json" > "$work/discovery"
  grep -q '"apiVersion":1' "$work/discovery"
  grep -q '"convexUrl":"https://convex.example.com:8443"' "$work/discovery"
  grep -q '"siteUrl":"https://team.example.com"' "$work/discovery"
  ask "${json[@]}" -d '{"path":"server:publicConfig","format":"json","args":[{}]}' "$old/api/query" |
    has '"minClientVersion":"2.0.0"'
  [ "$(code "${json[@]}" -d '{"path":"messages:send","args":[{}]}' "$old/api/mutation")" = 560 ]
  # Desktop apps call from an address of their own, and must be able to read this.
  ask -D - -H 'Origin: tauri://localhost' "$old/api/auth/get-session" > "$work/session"
  grep -q ' 401' "$work/session"
  grep -qi '^access-control-allow-origin: tauri://localhost' "$work/session"
done
python3 -I "$here/legacy.py" convex.example.com 8443 "$work/chain.pem" 'Another name' > "$work/legacy" &
old=$!
for _ in {1..60}; do
  if grep -q refused "$work/legacy"; then break; fi
  sleep 1
done
sql "UPDATE workspace SET name = 'Another name'"
sql "SELECT pg_notify('aulora', '{\"stream\":\"workspace\"}')"
wait "$old" || fail 'the old client learned nothing'
grep -q renamed "$work/legacy"

step 'only the bundled proxy may say who a visitor is'
trusted=$(docker inspect -f '{{range .Config.Env}}{{println .}}{{end}}' "$(compose ps -q server)" |
  sed -n 's/^AULORA_TRUSTED_PROXIES=//p')
[ "$trusted" = '172.31.238.2 203.0.113.7' ]
own=$(docker inspect -f '{{(index .NetworkSettings.Networks "aulora_front").IPAddress}}' "$(compose ps -q proxy)")
[ "$own" = 172.31.238.2 ]

step 'LiveKit has our settings and our key'
[ "$(code https://team.example.com:8443/livekit/)" = 200 ]
aulora doctor | tee "$work/doctor"
grep -q 'LiveKit answers and knows the key' "$work/doctor"

step "the relay carries data to LiveKit's private address"
[ "$(setting TURN_EXTERNAL_IP)" = "$node" ]
grep -qF "carries data to LiveKit at $node:7882 and back" "$work/doctor"

step 'and to no other private address'
inside() { docker inspect -f '{{range .NetworkSettings.Networks}}{{println .IPAddress}}{{end}}' "$(compose ps -q "$1")"; }
mapfile -t others < <(for service in postgres minio server proxy livekit; do inside "$service"; done | grep .)
[ "${#others[@]}" -ge 5 ]
others+=(127.0.0.1 169.254.169.254 10.255.255.254 192.168.255.254)
python3 -I "$here/turn.py" "$node" "$(setting TURN_SECRET)" "$node" "${others[@]}" | tee "$work/peers"
grep -qxF "$node 200" "$work/peers"
[ "$(grep -c ' 403$' "$work/peers")" = "${#others[@]}" ] || fail 'the relay reaches more than LiveKit'

step 'a relay that only gives out addresses is called broken, and a range opens nothing'
for wrong in '' '10.0.0.0-10.255.255.255' '0.0.0.0-255.255.255.255'; do
  printf 'services: {coturn: {environment: {NODE_IP: "%s"}}}\n' "$wrong" > "$site/compose.override.yaml"
  compose up -d coturn
  sleep 3
  if aulora doctor > "$work/doctor"; then fail 'the doctor saw nothing wrong'; fi
  grep "^BROKEN" "$work/doctor"
  grep -qF "refuses to pass anything on to LiveKit at $node" "$work/doctor"
done
rm -f -- "${site:?}/compose.override.yaml"
compose up -d coturn
sleep 3
aulora doctor | has 'carries data to LiveKit'

step 'a renewed certificate, and a broken one'
cp "$work/key.pem" "$work/other.pem"
openssl ecparam -name prime256v1 -genkey -noout -out "$work/other.pem"
if ctl reload-certificate --cert "$work/chain.pem" --key "$work/other.pem"; then
  fail 'it took a key of another certificate'
fi
ask https://team.example.com:8443/v2/config | has '"apiVersion":2'
ctl reload-certificate --cert "$work/chain.pem" --key "$work/key.pem"
ask https://team.example.com:8443/v2/config | has '"apiVersion":2'

step 'while the server is away, clients hear so'
compose stop server
[ "$(code https://team.example.com:8443/v2/config)" = 503 ]
ask https://team.example.com:8443/v2/config | has '"code":"unavailable"'
ask -D - -o /dev/null https://team.example.com:8443/v2/config | has -i '^retry-after: 15'
