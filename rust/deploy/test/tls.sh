#!/usr/bin/env bash
# The bundled proxy with a certificate, the addresses of 1.x, and LiveKit.
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"
export SITE_URL=https://team.example.com

step 'a certificate from an authority of this job'
curve=(-newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes)
openssl req -x509 "${curve[@]}" -days 2 -subj '/CN=The authority of this job' \
  -keyout "$work/authority.key" -out "$work/authority.pem" 2>/dev/null
# issue <name>: a new key with a certificate for both addresses
issue() {
  openssl req "${curve[@]}" -subj '/CN=team.example.com' \
    -keyout "$work/$1.key" -out "$work/$1.csr" 2>/dev/null
  printf 'subjectAltName=DNS:team.example.com,DNS:convex.example.com' > "$work/names"
  openssl x509 -req -in "$work/$1.csr" -CA "$work/authority.pem" -CAkey "$work/authority.key" \
    -CAcreateserial -days 2 -extfile "$work/names" -out "$work/$1.pem" 2>/dev/null
}
issue first
# This machine's own address, a private one, as in an office.
node=$(hostname -I | cut -d' ' -f1)
answers > "$work/answers"
printf '%s\n' "NODE_IP=$node" "TURN_URLS='turn:$node:3478?transport=udp,turns:team.example.com:5349?transport=tcp'" >> "$work/answers"
cat >> "$work/answers" <<'SETTINGS'
AULORA_HTTP_BIND=127.0.0.1:8080
AULORA_HTTPS_BIND=127.0.0.1:8443
AULORA_LEGACY_HOSTS=convex.example.com
AULORA_LEGACY_ORIGIN=https://convex.example.com:8443
AULORA_OUTER_PROXIES=203.0.113.7
SETTINGS
# Secrets that look like options. Everything below runs with them.
dashed='POSTGRES_PASSWORD AULORA_DB_OWNER_PASSWORD AULORA_DB_SERVER_PASSWORD AULORA_DB_BACKUP_PASSWORD
  S3_SECRET_KEY LIVEKIT_API_SECRET TURN_SECRET'
for name in $dashed; do echo "$name=--synthetic-0123456789abcdef-$name"; done >> "$work/answers"
# 1.x had a key pair for browser notifications, and without it nothing starts.
if ctl install --yes --no-start --answers "$work/answers" 2> "$work/errors"; then
  fail 'it ended the notifications of every browser'
fi
grep -q "Copy both from the old server's .env" "$work/errors"
"$ctl" push-keys > "$work/push-keys"
cat "$work/push-keys" >> "$work/answers"
# The name leads nowhere real, and no system knows this authority.
mkdir -p "$site"
cat > "$site/compose.override.yaml" <<OVERRIDE
services:
  server:
    extra_hosts: ["team.example.com:$node"]
    environment: {SSL_CERT_FILE: /authority.pem}
    volumes: ["$work/authority.pem:/authority.pem:ro"]
OVERRIDE
clean_install --cert "$work/first.pem" --key "$work/first.key" --relay

ask() {
  curl -sS --max-time 20 --cacert "$work/authority.pem" --resolve team.example.com:8443:127.0.0.1 \
    --resolve convex.example.com:8443:127.0.0.1 "$@"
}
code() { ask -o /dev/null -w '%{http_code}' "$@"; }

# What the parts below share. None of them needs another, so each is tried, whatever came of
# the others.
copies=$(docker volume inspect -f '{{.Mountpoint}}' aulora_certificates)
# The certificate that a client sees, of the relay or at another address.
offered() {
  openssl s_client -connect "${1:-$node:5349}" -servername team.example.com < /dev/null 2>/dev/null |
    openssl x509 -noout -fingerprint -sha256
}
# It answers at both of its addresses.
relay_answers() { offered && python3 -I "$here/turn.py" "$node" "$(setting TURN_SECRET)"; }
relay_ready() { wait_for 60 'the relay' relay_answers; }
livekit_answers() { [ "$(code https://team.example.com:8443/livekit/)" = 200 ]; }
relayed_over_tls() {
  well "team.example.com:5349 over TLS carries data to LiveKit at $node:7882 and back"
}
# The same of a file.
printed() { openssl x509 -noout -fingerprint -sha256 -in "$1"; }
inside() { docker inspect -f '{{range .NetworkSettings.Networks}}{{println .IPAddress}}{{end}}' "$(compose ps -q "$1")"; }
# relayed_call <seconds> [any]
relayed_call() {
  local media
  media=$(inside livekit | awk 'NF && !seen++')
  LIVEKIT_KEY=$(setting LIVEKIT_API_KEY) LIVEKIT_SECRET=$(setting LIVEKIT_API_SECRET) TURN_SECRET=$(setting TURN_SECRET) \
    "$work/venv/bin/python" -I "$here/call.py" "ws://$media:7880" "turn:$node:3478?transport=udp" "$@"
}
# The servers that LiveKit names to whoever joins.
named() {
  local media
  media=$(inside livekit | awk 'NF && !seen++')
  LIVEKIT_KEY=$(setting LIVEKIT_API_KEY) LIVEKIT_SECRET=$(setting LIVEKIT_API_SECRET) \
    python3 -I "$here/join.py" "$media" 7880
}
asked_nobody() {
  if compose logs --no-color livekit | has -i 'via STUN'; then fail 'LiveKit asked for its address'; fi
}
offers_calls() { ask https://team.example.com:8443/v2/config | has '"calls"'; }
no_calls() { ask https://team.example.com:8443/v2/config > "$work/config" && has '"apiVersion":2' "$work/config" && ! has '"calls"' "$work/config"; }
settle() {
  compose up -d
  server_ready
  proxy_ready
  relay_ready
  wait_for 60 LiveKit livekit_answers
}

step 'everything answers, and a client for calls is here'
python3 -m venv "$work/venv"
"$work/venv/bin/pip" install --quiet --disable-pip-version-check --require-hashes --only-binary :all: -r "$here/call.txt"
relay_ready
wait_for 60 LiveKit livekit_answers

https() {
  ask https://team.example.com:8443/v2/config | has '"apiVersion":2'
  [ "$(ask -o /dev/null -w '%{http_version}' https://team.example.com:8443/)" = 2 ]
  ask -D - -o /dev/null https://team.example.com:8443/ | has -i '^strict-transport-security: max-age=31536000'
  [ "$(status http://localhost:8080/v2/config)" = 308 ]
  if ask --tls-max 1.1 https://team.example.com:8443/ 2>/dev/null; then fail 'it speaks TLS 1.1'; fi
}
part 'HTTPS, HTTP/2 and strict transport' https

odd_secrets() {
  for name in $dashed; do
    [ "$(setting "$name")" = "--synthetic-0123456789abcdef-$name" ] || fail "$name didn't arrive"
  done
  sql 'SELECT 1'
}
part 'secrets may look like options' odd_secrets

health() {
  proxy_asks_itself
  wait_for 60 'the health of the proxy' proxy_healthy
}
part 'the health check goes through the same door' health

socket() {
  # The server answers 401 itself, so the upgrade reached it.
  [ "$(code --http1.1 -H 'Connection: Upgrade' -H 'Upgrade: websocket' -H 'Sec-WebSocket-Version: 13' \
    -H 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==' https://team.example.com:8443/v2/sync)" = 401 ]
}
part 'the live socket over TLS' socket

push_keys() {
  grep -qxF "VAPID_PUBLIC_KEY=$(setting VAPID_PUBLIC_KEY)" "$work/push-keys"
  grep -qxF "VAPID_PRIVATE_KEY=$(setting VAPID_PRIVATE_KEY)" "$work/push-keys"
}
part 'browsers go on with the key that they know' push_keys

old_address() {
  [ "$(code https://convex.example.com:8443/)" = 404 ]
  [ "$(code https://convex.example.com:8443/v2/config)" = 404 ]
}
part "the address that 1.x had for its API serves nothing else" old_address

old_client() {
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
  python3 -I "$here/legacy.py" convex.example.com 8443 "$work/authority.pem" 'Another name' > "$work/legacy" &
  old=$!
  wait_for 60 'the old client' grep -q refused "$work/legacy"
  sql "UPDATE workspace SET name = 'Another name'"
  sql "SELECT pg_notify('aulora', '{\"stream\":\"workspace\"}')"
  wait "$old" || fail 'the old client learned nothing'
  grep -q renamed "$work/legacy"
}
part 'a 1.x client learns that it must update, at every address that it may know' old_client

trusted_proxy() {
  trusted=$(docker inspect -f '{{range .Config.Env}}{{println .}}{{end}}' "$(compose ps -q server)" |
    sed -n 's/^AULORA_TRUSTED_PROXIES=//p')
  [ "$trusted" = '172.31.238.2 203.0.113.7' ]
  own=$(docker inspect -f '{{(index .NetworkSettings.Networks "aulora_front").IPAddress}}' "$(compose ps -q proxy)")
  [ "$own" = 172.31.238.2 ]
}
part 'only the bundled proxy may say who a visitor is' trusted_proxy

policy() {
  for path in / /call/guest; do
    ask -D - -o /dev/null "https://team.example.com:8443$path" |
      has -i "^content-security-policy: .*connect-src 'self' wss://team.example.com https://team.example.com;" ||
      fail "the policy of $path forbids calls"
  done
}
part 'browsers may reach LiveKit, on the page of guests too' policy

livekit_and_relay() {
  relay_ready
  wait_for 60 LiveKit livekit_answers
  well 'LiveKit answers and knows the key'
  cat "$work/doctor"
  # The doctor joined a call, and the server may not know the way for LiveKit's news.
  [ "$(docker inspect -f '{{.State.Running}} {{.RestartCount}}' "$(compose ps -q livekit)")" = 'true 0' ] ||
    fail 'LiveKit restarted'

  step "the relay carries data to LiveKit's private address"
  grep -qF "$node:3478 over UDP carries data to LiveKit at $node:7882 and back" "$work/doctor"
}
part 'LiveKit has our settings and our key' livekit_and_relay

strict_networks() {
  relayed_over_tls
  [ "$(offered)" = "$(printed "$work/first.pem")" ]
}
part 'the relay carries data over TLS too, for the strictest networks' strict_networks

private_key() {
  [ "$(stat -c %a "$site/tls/tls.key")" = 600 ]
  [ "$(stat -c %u "$site/tls/tls.key")" = "$(id -u)" ]
  sudo test -s "$copies/relay/tls.key" || fail 'the relay has no copy'
  # `nobody` has the number of the relay's user, and still can't get to its copy.
  for who in nobody daemon "$(id -un)"; do
    if sudo -u "$who" cat "$copies/relay/tls.key" "$copies/proxy/tls.key" > /dev/null 2>&1; then
      fail "$who can read a copy"
    fi
  done
  for who in nobody daemon; do
    if sudo -u "$who" cat "$site/tls/tls.key" > /dev/null 2>&1; then fail "$who can read the key"; fi
  done
  [ "$(sudo stat -c '%u %a' "$copies/relay/tls.key")" = '65534 400' ]
  [ "$(sudo stat -c '%u %a' "$copies/proxy/tls.key")" = '101 400' ]
  for service in proxy coturn; do
    user=$(docker inspect -f '{{.Config.User}}' "$(compose ps -q $service)")
    case $user in '' | 0 | 0:* | root*) fail "$service runs as root" ;; esac
  done
  # Neither can read what belongs to the other.
  if compose exec -T proxy cat /certs/relay/tls.key > /dev/null 2>&1; then fail 'the proxy reads it all'; fi
  if compose exec -T coturn cat /certs/proxy/tls.key > /dev/null 2>&1; then fail 'the relay reads it all'; fi
}
part 'nobody else on this machine can read the key' private_key

other_addresses() {
  mapfile -t others < <(for service in postgres minio server proxy livekit coturn; do inside "$service"; done | grep .)
  [ "${#others[@]}" -ge 6 ]
  others+=(127.0.0.1 169.254.169.254 10.255.255.254 192.168.255.254)
  python3 -I "$here/turn.py" "$node" "$(setting TURN_SECRET)" "$node" "${others[@]}" | tee "$work/peers"
  grep -qxF "$node 200" "$work/peers"
  [ "$(grep -c ' 403$' "$work/peers")" = "${#others[@]}" ] || fail 'the relay reaches more than LiveKit'
}
part 'the relay carries data to no other private address' other_addresses

two_people() {
  relayed_call 60 | tee "$work/call"
  grep -qxF 'the other hears the tone' "$work/call"
  grep -qxF 'the other sees the picture' "$work/call"
  [ "$(grep -c "^relayed to .*$node" "$work/call")" = 2 ] || fail "LiveKit wasn't at its private address"
  # Here they could also reach LiveKit without the relay. If they may, that has to be noticed.
  if relayed_call 60 any > "$work/call" 2>&1; then fail 'a call past the relay counts as relayed'; fi
  grep -q 'it could go past the relay: .*type 0 at ' "$work/call" || { cat "$work/call"; fail 'it failed otherwise'; }
}
part 'two people whose networks let only the relay through see and hear each other' two_people

second_network() {
  # As Coolify may add one. Docker forwards ports to the network whose name comes first.
  cp "$site/compose.override.yaml" "$work/override"
  printf '  livekit: {networks: {front: {}, another: {}}}\nnetworks: {another: {name: a-first}}\n' >> "$site/compose.override.yaml"
  compose up -d livekit
  [ "$(inside livekit | grep -c .)" = 2 ]
  for turn in 1 2 3; do
    compose restart livekit
    wait_for 60 LiveKit livekit_answers
    # 1ECA is 7882. With two sockets it is chance which one answers.
    [ "$(compose exec -T livekit cat /proc/net/udp | awk '$2 ~ /:1ECA$/ {print $2}' | sort -u | wc -l)" = 1 ] ||
      fail 'LiveKit listens in both networks'
    relayed_call 60 > "$work/call" 2>&1 || { cat "$work/call"; fail "start $turn: the call failed. The lines above say how"; }
  done
  cp "$work/override" "$site/compose.override.yaml"
  compose up -d livekit
  wait_for 60 LiveKit livekit_answers
  if compose logs --no-color coturn | has 'no available ports'; then fail 'the relay ran out of addresses'; fi
}
part 'a second network of LiveKit changes nothing, however often it starts' second_network

codecs() {
  well 'call codecs: cameras and shares may use VP8, VP9, AV1$'
  ctl install --yes --set LIVEKIT_VIDEO_CODECS=vp8,h264
  [ "$(setting LIVEKIT_VIDEO_CODECS)" = 'mime: video/vp8, mime: video/h264' ]
  wait_for 60 LiveKit livekit_answers
  well '^warning .*call codecs: .*H.264'
  if ctl install --yes --set LIVEKIT_VIDEO_CODECS=h264 2> "$work/errors"; then fail 'it took a list without VP8'; fi
  grep -q 'must begin with vp8' "$work/errors"
  ctl install --yes --set LIVEKIT_VIDEO_CODECS=
  wait_for 60 LiveKit livekit_answers
  well 'call codecs: cameras and shares may use VP8, VP9, AV1$'
}
part 'LiveKit allows what every app can show, and what an operator adds' codecs

nobody_outside() {
  # The app's own machine, where nobody answers. LiveKit has no way to name none.
  [ "$(named)" = stun:127.0.0.1:9 ] || { named; fail 'LiveKit sends apps to somebody else'; }
  compose logs --no-color livekit | has 'using explicit node IP'
  asked_nobody
  well "^ok .*call address: apps send sound and pictures to $node:7882$"
  # The relay's image has a command of its own that asks OpenDNS and others.
  if docker inspect -f '{{.Config.Cmd}}' "$(compose ps -q coturn)" | has 'detect-external-ip'; then
    fail 'the relay asks for its address'
  fi
  # Only an operator can name one, and then apps hear of it.
  ctl install --yes --set LIVEKIT_STUN_SERVERS=stun.example.com:3478
  wait_for 60 LiveKit livekit_answers
  [ "$(named)" = stun:stun.example.com:3478 ]
  well '^ok .*call address: .*ask stun.example.com:3478 .*as you chose$'
  ctl install --yes --set LIVEKIT_STUN_SERVERS=
  wait_for 60 LiveKit livekit_answers
}
part 'nobody outside is asked for an address, neither by LiveKit nor by apps' nobody_outside

without_address() {
  if ctl install --yes --set NODE_IP= 2> "$work/errors"; then fail 'it started calls without an address'; fi
  grep -q 'nobody knows the address that apps send' "$work/errors"
  grep -q -- '--set NODE_IP=<public IPv4 address>$' "$work/errors"
  grep -q -- '--set COMPOSE_PROFILES= --set LIVEKIT_API_URL=$' "$work/errors"
  [ "$(setting NODE_IP)" = "$node" ]
  offers_calls || fail 'it offers no calls with an address'
  # As on Coolify and with Compose by hand, where auloractl doesn't look first.
  (cd "$site" && NODE_IP='' docker compose up -d livekit server)
  server_ready
  wait_for 60 'a server without calls' no_calls
  livekit_says() { compose logs --no-color livekit | has 'NODE_IP=<public IPv4 address>$'; }
  wait_for 20 'the line to add' livekit_says
  # It waits, and still ends at once when it is told to.
  [ "$(docker inspect -f '{{.State.Running}} {{.RestartCount}}' "$(compose ps -q livekit)")" = 'true 0' ]
  # nginx can know the old container for some seconds more.
  no_livekit() { [ "$(code https://team.example.com:8443/livekit/)" = 503 ]; }
  wait_for 30 'an answer without LiveKit' no_livekit
  # No calls are no fault.
  well '^off .*calls: .*NODE_IP=<public IPv4 address>'
  SECONDS=0
  compose stop livekit
  [ "$SECONDS" -lt 8 ] || fail 'LiveKit had to be killed'
  compose up -d livekit server
  server_ready
  wait_for 60 LiveKit livekit_answers
  wait_for 60 'calls' offers_calls
}
part 'without an address there are no calls, and everybody hears why' without_address

wrong_address() {
  cp "$site/compose.override.yaml" "$work/override"
  printf '  livekit: {environment: {NODE_IP: "", STUN_SERVERS: none}}\n' >> "$site/compose.override.yaml"
  compose up -d livekit
  wait_for 60 LiveKit livekit_answers
  [ "$(named)" = stun:127.0.0.1:9 ]
  asked_nobody
  # At its start the server asks before it lets anyone in.
  compose restart server
  server_ready
  wait_for 30 'a server without calls' no_calls
  server_says() { compose logs --no-color --tail=50 server | has 'calls are off: .*only containers reach'; }
  wait_for 20 'the reason in the log' server_says
  broken '^BROKEN .*call address: .*only containers reach'
  cp "$work/override" "$site/compose.override.yaml"
  compose up -d livekit
  wait_for 60 LiveKit livekit_answers
  # And notices by itself that it is right again.
  wait_for 60 'calls' offers_calls
  well "^ok .*call address: apps send sound and pictures to $node:7882$"
}
part 'a LiveKit that sends apps to its container gets no calls' wrong_address

closed_relay() {
  cp "$site/compose.override.yaml" "$work/override"
  for wrong in '' '10.0.0.0-10.255.255.255' '0.0.0.0-255.255.255.255'; do
    cp "$work/override" "$site/compose.override.yaml"
    printf '  coturn: {environment: {NODE_IP: "%s"}}\n' "$wrong" >> "$site/compose.override.yaml"
    compose up -d coturn
    relay_ready
    broken "refuses to pass anything on to LiveKit at $node"
    grep '^BROKEN' "$work/doctor"
    # And so it is: the call above would have noticed.
    if [ -z "$wrong" ]; then
      if relayed_call 25 > "$work/call"; then fail 'a call came through a relay that is closed'; fi
      if grep -q '^the other' "$work/call"; then fail 'something came through a relay that is closed'; fi
    fi
  done
  cp "$work/override" "$site/compose.override.yaml"
  compose up -d coturn
  relay_ready
  relayed_over_tls
}
part 'a relay that only gives out addresses is called broken, and a range opens nothing' closed_relay

certificates() {
  issue second
  before=$(compose ps -q coturn)
  started=$(docker inspect -f '{{.State.StartedAt}}' "$before")
  # Only root can read the copies, so `sudo` has to open them and not this shell.
  same() {
    local found
    found=$(sudo sha256sum "$1") || fail "$1 can't be read"
    [ "${found%% *}" = "$(sha256sum < "$2" | cut -d' ' -f1)" ]
  }
  both_offer() {
    [ "$(offered)" = "$(printed "$1")" ] && [ "$(offered 127.0.0.1:8443)" = "$(printed "$1")" ]
  }
  # Once with a wrong certificate and once with a wrong key.
  for pair in 'second first' 'first second'; do
    read -r chain key <<<"$pair"
    if ctl reload-certificate --cert "$work/$chain.pem" --key "$work/$key.key"; then
      fail "it took the $chain certificate with the $key key"
    fi
    for folder in "$site/tls" "$copies/proxy" "$copies/relay"; do
      same "$folder/tls.crt" "$work/first.pem" || fail "the refused certificate stayed in $folder"
      same "$folder/tls.key" "$work/first.key" || fail "the refused key stayed in $folder"
    done
    both_offer "$work/first.pem" || fail 'the old certificate is no longer served'
  done
  # Also after both have read their files again.
  compose exec -T proxy nginx -s reload
  compose kill --signal SIGUSR2 coturn
  sleep 3
  both_offer "$work/first.pem" || fail 'the old certificate did not outlive a reload'
  ask https://team.example.com:8443/v2/config | has '"apiVersion":2'
  relayed_over_tls

  ctl reload-certificate --cert "$work/second.pem" --key "$work/second.key"
  wait_for 20 'the new certificate' both_offer "$work/second.pem" || fail 'one of them kept the old certificate'
  ask https://team.example.com:8443/v2/config | has '"apiVersion":2'
  relayed_over_tls
  [ "$(docker inspect -f '{{.State.StartedAt}}' "$(compose ps -q coturn)")" = "$started" ] ||
    fail 'the relay was restarted, which ends calls'
  [ "$(stat -c %a "$site/tls/tls.key")" = 600 ]

  step 'a renewed certificate through the installer reaches both too'
  issue third
  ctl install --yes --cert "$work/third.pem" --key "$work/third.key"
  wait_for 20 'the third certificate' both_offer "$work/third.pem"
  [ "$(docker inspect -f '{{.State.StartedAt}}' "$(compose ps -q coturn)")" = "$started" ] ||
    fail 'the relay was restarted, which ends calls'
}
part 'a renewed certificate, and a broken one' certificates

transcriber() {
  ctl transcriber on
  knock() { python3 -I "$here/voice.py" team.example.com 8443 "$work/authority.pem"; }
  wait_for 90 'the transcriber' knock
  knock
  listener=$(compose ps -q transcriber)
  facts=$(docker inspect -f '{{.HostConfig.Memory}} {{.HostConfig.ReadonlyRootfs}} {{.HostConfig.CapDrop}} {{.Config.User}}' "$listener")
  [ "$facts" = '2147483648 true [ALL] transcriber' ] || fail "it isn't locked down: $facts"
  [ -z "$(docker port "$listener")" ] || fail 'it is open to the outside'
  for path in health admin/model ws/ ''; do
    [ "$(code "https://team.example.com:8443/transcribe/$path")" = 404 ] || fail "/transcribe/$path is open"
  done
  knows_token() {
    docker inspect -f '{{range .Config.Env}}{{println .}}{{end}}' "$1" |
      has -xF "TRANSCRIBER_TOKEN=$(setting TRANSCRIBER_TOKEN)"
  }
  [ -n "$(setting TRANSCRIBER_TOKEN)" ]
  knows_token "$listener"
  knows_token "$(compose ps -q server)" || fail 'the server has another token'

  step 'the transcriber reports to the server, and the doctor knows how it is'
  addon() {
    sql "UPDATE workspace SET settings = settings || '{\"addons\": [$1]}'"
  }
  reported() { [ "$(sql 'SELECT seen_at IS NOT NULL AND NOT loaded FROM transcription')" = t ]; }
  speech() { aulora doctor > "$work/doctor" || true; grep ' transcripts: ' "$work/doctor"; }
  speech | has '^off '
  addon '"transcription"'
  # It says hello when it starts, and then every minute.
  wait_for 90 'the first hello' reported
  speech | has '^warning .*has no model yet'
  # With another secret it still answers, and nothing that it says counts.
  cp "$site/compose.override.yaml" "$work/override"
  printf '  transcriber: {environment: {TRANSCRIBER_TOKEN: another-synthetic-token}}\n' >> "$site/compose.override.yaml"
  compose up -d transcriber
  sql 'UPDATE transcription SET seen_at = NULL'
  wait_for 90 'the transcriber' knock
  sleep 5
  if reported; then fail 'it took a hello with another secret'; fi
  speech | has "^BROKEN .*its reports don't arrive"
  # From outside nobody can say hello, also with the right secret.
  [ "$(code -X POST -H "Authorization: Bearer $(setting TRANSCRIBER_TOKEN)" -d '{}' \
    https://team.example.com:8443/transcription/hello)" = 404 ]
  compose stop transcriber
  speech | has '^BROKEN .*nothing answers at TRANSCRIBER_URL'
  cp "$work/override" "$site/compose.override.yaml"
  ctl transcriber on
  wait_for 90 'a hello with the right secret' reported
  speech | has '^warning .*has no model yet'
  addon ''
  listener=$(compose ps -q transcriber)

  step 'and off again'
  ctl transcriber off
  [ -z "$(docker ps -aq --filter label=com.docker.compose.service=transcriber)" ] || fail 'it is still there'
  [ -z "$(setting TRANSCRIBER_TOKEN)" ]
  gone() { [ "$(code https://team.example.com:8443/transcribe/ws)" = 503 ]; }
  wait_for 30 'an answer without the transcriber' gone
  docker volume inspect aulora_transcriber > /dev/null || fail 'its model is gone'
  ask https://team.example.com:8443/v2/config | has '"apiVersion":2'
}
part 'a transcriber, once somebody turns it on' transcriber

push_relay() {
  about() { aulora doctor > "$work/doctor" || true; grep ' push relay: ' "$work/doctor"; }
  about | has '^off .*Phones get no notifications while they sleep'
  if ctl push-relay on 2> "$work/refused"; then fail 'it starts without a key'; fi
  has 'without a key' < "$work/refused"
  # A key as Apple gives them. It opens nothing.
  openssl ecparam -genkey -name prime256v1 -noout | openssl pkcs8 -topk8 -nocrypt > "$work/apple.p8"
  cp "$site/.env" "$work/env"
  key=$(awk '{ printf "%s\\n", $0 }' "$work/apple.p8")
  printf 'APNS_KEY_ID=synthetic\nAPNS_TEAM_ID=synthetic\nAPNS_KEY_P8="%s"\n' "$key" >> "$site/.env"
  ctl push-relay on
  answers() { about | has '^ok .*answers and takes the token'; }
  wait_for 30 'the push relay' answers
  relay=$(compose ps -q push-relay)
  facts=$(docker inspect -f '{{.HostConfig.Memory}} {{.HostConfig.ReadonlyRootfs}} {{.HostConfig.CapDrop}} {{.Config.User}}' "$relay")
  [ "$facts" = '268435456 true [ALL] node' ] || fail "it isn't locked down: $facts"
  [ -z "$(docker port "$relay")" ] || fail 'it is open to the outside'
  if docker inspect -f '{{range .Config.Env}}{{println .}}{{end}}' "$relay" | has UNIFIEDPUSH; then
    fail 'the relay must not serve UnifiedPush, the server does'
  fi
  if docker inspect -f '{{range .Config.Env}}{{println .}}{{end}}' "$(compose ps -q server)" | has APNS_; then
    fail 'the server has the key of Apple'
  fi
  compose stop push-relay
  about | has "^BROKEN .*can't be reached"

  step 'and off again'
  ctl push-relay off
  [ -z "$(docker ps -aq --filter label=com.docker.compose.service=push-relay)" ] || fail 'it is still there'
  [ -z "$(setting PUSH_RELAY_TOKEN)" ]
  [ -n "$(setting APNS_KEY_ID)" ] || fail 'the keys are gone'
  about | has '^off '
  cp "$work/env" "$site/.env"
}
part 'a push relay, once somebody has a key for it' push_relay

away() {
  compose stop server
  [ "$(code https://team.example.com:8443/v2/config)" = 503 ]
  ask https://team.example.com:8443/v2/config | has '"code":"unavailable"'
  ask -D - -o /dev/null https://team.example.com:8443/v2/config | has -i '^retry-after: 15'
}
part 'while the server is away, clients hear so' away
