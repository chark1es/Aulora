#!/usr/bin/env bash
# The bundled proxy with a certificate, the addresses of 1.x, and LiveKit.
. "$(dirname "$0")/lib.sh"
trap logs ERR
export SITE_URL=https://team.example.com

step 'a certificate from an authority of this job'
cd "$work"
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 2 \
  -subj '/CN=team.example.com' -addext 'subjectAltName=DNS:team.example.com,DNS:convex.example.com' \
  -keyout key.pem -out chain.pem 2>/dev/null
cd - > /dev/null
mail_start
answers > "$work/answers"
cat >> "$work/answers" <<'SETTINGS'
AULORA_HTTP_BIND=127.0.0.1:8080
AULORA_HTTPS_BIND=127.0.0.1:8443
AULORA_LEGACY_HOSTS=convex.example.com
AULORA_OUTER_PROXIES=203.0.113.7
LIVEKIT_FIND_ADDRESS=false
NODE_IP=127.0.0.1
SETTINGS
# The first start makes the network that the relay joins.
ctl install --yes --no-start --answers "$work/answers" --cert "$work/chain.pem" --key "$work/key.pem" --calls
compose up -d server
mail_join
ctl install --yes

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
# Whatever the server says there, the proxy itself doesn't.
for path in /api/query /api/1.48.0/sync /.well-known/aulora.json; do
  for host in convex team; do
    ask -D "$work/headers" -o /dev/null "https://$host.example.com:8443$path"
    compose logs --no-color proxy | has "\"GET $path\"" || fail "$path didn't reach the proxy"
    if [ "$(code "https://$host.example.com:8443$path")" = 503 ]; then fail "$path has no server"; fi
  done
done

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
