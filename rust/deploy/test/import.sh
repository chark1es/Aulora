#!/usr/bin/env bash
# A synthetic 1.x server moves in. It is a rehearsal, because only the last 1.x
# release may become a real server. Nothing stays behind, so that another test
# can follow on this machine.
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"
api=http://localhost:8080
old=$work/export

step 'settings with the old secrets, and no start'
mkdir -p "$old"
cp "${EXPORT:?the export of the quick job}"/* "$old/"
# As `bridge export` leaves them: for their owner alone.
chmod 700 "$old"
chmod 600 "$old"/*
digest=$(cat "$old/digest")
announce first
mail_start
answers > "$work/answers"
cat "$old/answers" >> "$work/answers"
# Without the keys that browsers know, the installer goes no further.
if ctl install --yes --no-start --answers "$work/answers" 2> "$work/errors"; then
  fail 'it would end the notifications of every browser'
fi
grep -q 'Copy both from the old server' "$work/errors"

step 'a server that was set up without them learns them from the old .env'
answers > "$work/answers"
ctl install --yes --no-start --answers "$work/answers"
new=$(setting AULORA_ENCRYPTION_KEY)
{
  echo 'SITE_URL=http://localhost:8080/'
  # One name and two ports, as 1.x has it by default.
  echo 'CONVEX_CLOUD_ORIGIN=http://localhost:3210'
  cat "$old/answers"
  "$ctl" push-keys
  echo 'POSTGRES_PASSWORD=synthetic-of-the-old-server'
  echo 'SEND_RATE_LIMIT=98765'
} > "$work/old.env"
of_old() { sed -n "s/^$1=//p" "$work/old.env" | tr -d "'\""; }
cp "$site/.env" "$work/before"
ctl import --old-env "$work/old.env" < /dev/null | tee "$work/compared"
cmp "$site/.env" "$work/before" || fail 'it changed something without an answer'
grep -q 'missing here: .*BETTER_AUTH_SECRET' "$work/compared"
grep -q 'different here: .*AULORA_ENCRYPTION_KEY' "$work/compared"
grep -q 'API had a port of its own' "$work/compared"
grep -q 'SEND_RATE_LIMIT is 30 here' "$work/compared"
for name in AULORA_ENCRYPTION_KEY BETTER_AUTH_SECRET VAPID_PRIVATE_KEY SEND_RATE_LIMIT; do
  if grep -qF -- "$(of_old $name)" "$work/compared"; then fail "it showed $name"; fi
done
if grep -q POSTGRES_PASSWORD "$work/compared"; then fail 'the new database has its own password'; fi
# As people type it.
printf 'Y\n%.0s' {1..9} | ctl import --old-env "$work/old.env"
for name in AULORA_ENCRYPTION_KEY AULORA_ENCRYPTION_KEY_VERSION BETTER_AUTH_SECRET \
  VAPID_PUBLIC_KEY VAPID_PRIVATE_KEY SEND_RATE_LIMIT; do
  [ "$(setting $name)" = "$(of_old $name)" ] || fail "it didn't take over $name"
done
[ "$(setting AULORA_ENCRYPTION_KEY)" != "$new" ]
[ "$(setting AULORA_LEGACY_ORIGIN)" = http://localhost:3210 ]
[ -z "$(setting AULORA_LEGACY_HOSTS)" ] || fail 'the server would lose its own address'
printf 'services: {proxy: {ports: ["127.0.0.1:3210:8080"]}}\n' > "$site/compose.override.yaml"
move() { ctl import "$old" --digest "$digest" --rehearsal; }

step 'another digest is refused'
if ctl import "$old" --digest "$(printf '0%.0s' {1..64})" --rehearsal 2> "$work/errors"; then
  fail 'it took an export with the wrong digest'
fi

step 'an import that is killed halfway'
halfway() {
  [ "$(sql "SELECT count(*) FROM import_steps
    WHERE source = 'auditLog' AND position > 1000 AND NOT finished" 2> /dev/null)" = 1 ]
}
move > "$work/import.log" 2>&1 &
moving=$!
for _ in {1..600}; do
  if halfway; then break; fi
  sleep 0.1
done
docker kill "$(docker ps -q --filter label=com.docker.compose.service=operator)"
if wait "$moving"; then fail 'it was too fast to interrupt'; fi
halfway || { cat "$work/import.log"; fail 'it ended somewhere else'; }

# auloractl names the reason, and starts nothing.
refuses() {
  if ctl install --yes 2> "$work/errors"; then fail "a server started although: $1"; fi
  grep -q "$1" "$work/errors" || { cat "$work/errors"; fail 'it was refused for another reason'; }
  [ -z "$(compose ps --status running -q server)" ] || fail 'the server runs'
}

step 'nothing starts on it, also without auloractl'
refuses "isn't finished"
compose up -d server
mail_join
wait_for 60 'the refusal of the server itself' \
  eval 'compose logs --no-color server | has "the import from 1.x isn.t finished"'
if aulora health 2> /dev/null; then fail 'the server serves half an import'; fi
compose stop server

step 'the same command finishes it, and then it has to be verified'
move
refuses "isn't verified"
ctl import "$old" --verify
[ "$(sql "SELECT count(*) FROM audit_log")" -gt 100000 ]

step 'a rehearsal opens only on purpose'
refuses 'AULORA_OPEN_REHEARSAL'
echo AULORA_OPEN_REHEARSAL=1 >> "$site/.env"
# It sends nothing on purpose, so that is no failure, and it can never go live.
ctl install --yes > "$work/output" 2> "$work/errors" || { cat "$work/output" "$work/errors"; fail 'a rehearsal counts as a failure'; }
grep -q 'because it is a rehearsal of the move from 1.x' "$work/output"
grep -q 'down --volumes$' "$work/output"
if has 'go-live\|test-mail\|Sending a test mail' "$work/output"; then fail 'it gives advice that leads nowhere'; fi
proxy_ready
[ "$(status $api/health/ready)" = 200 ]
[ "$(sql 'SELECT name FROM workspace')" = Ridgeline ]

step 'one name with two ports: the server and its old addresses answer at both'
json=(-H 'content-type: application/json')
for at in http://localhost:8080 http://localhost:3210; do
  get "$at/" | has '<title>' || fail "$at has no page"
  get "$at/v2/config" | has '"apiVersion":2' || fail "$at has no server"
  [ "$(status "$at/health/ready")" = 200 ]
  # Programs that somebody set up for 1.x go on.
  get "${json[@]}" -d '{"content":"synthetic"}' "$at/api/webhooks/none/none" | has unknown_webhook
  [ "$(status "$at/api/auth/get-session")" = 401 ]
  get "$at/.well-known/aulora.json" | has '"convexUrl":"http://localhost:3210"'
  get "${json[@]}" -d '{"path":"server:publicConfig","format":"json","args":[{}]}' "$at/api/query" |
    has '"minClientVersion":"2.0.0"'
done
wait_for 60 'the health of the proxy' proxy_healthy

step 'a link that a guest got from the old server still leads to its meeting'
code=agu_$(printf '0123456789abcdef%.0s' 1 2 3 4)
follow() {
  get -H 'content-type: application/json' -d "{\"code\":\"$1\"}" $api/v2/guest/preview
}
# The page is the same for both, and this is what it asks. The export is older than
# this day, so the meeting and its link get their time back first. And a link works only
# while whoever made it may join calls, which nobody in this export may.
follow "$code" | has '"code":"not_found"'
sql "UPDATE workspace SET settings = settings || '{\"addons\": [\"guestCalls\", \"scheduledCalls\"]}'"
sql "UPDATE roles SET permissions = permissions | (1 << 23) WHERE id = 'everyone'"
sql "UPDATE guest_links SET expires_at = 9e15 WHERE meeting_id = 'sc1'"
sql "UPDATE meetings SET starts_at = (extract(epoch FROM now()) * 1000)::bigint + 3600000 WHERE id = 'sc1'"
follow "$code" > "$work/guest"
grep -q '"open":' "$work/guest" || { cat "$work/guest"; fail 'the old link is dead'; }
follow "agu_$(printf 'f%.0s' {1..64})" | has '"code":"not_found"'

step 'and reaches nobody'
sql "INSERT INTO jobs (id, kind, payload, run_at, created_at) VALUES ('due', 'core.prune', '{}', 0, 0)"
sleep 5
[ "$(sql "SELECT state || attempts FROM jobs WHERE id = 'due'")" = queued0 ] || fail 'a job ran'
if aulora test-mail owner@example.com; then fail 'it sent a letter'; fi
[ "$(mail_count)" = 0 ]
if aulora go-live 2> "$work/errors"; then fail 'a rehearsal went live'; fi
grep -q 'can never become the real server' "$work/errors"
aulora doctor > "$work/doctor" || true
has 'it is a rehearsal of the move from 1.x' < "$work/doctor"

step 'once it is open, nothing is imported any more, and it goes on'
if move 2> "$work/errors"; then fail 'it imported over what people may have written'; fi
server_ready

step "its own name among the old ones is refused, and wouldn't harm it either"
echo AULORA_LEGACY_HOSTS=localhost >> "$site/.env"
if ctl install --yes 2> "$work/errors"; then fail 'it took its own name for an old one'; fi
grep -q 'AULORA_LEGACY_HOSTS has the host name of AULORA_SITE_URL' "$work/errors"
compose up -d proxy
proxy_ready
compose logs --no-color proxy | has "this server's own address"
get "$api/v2/config" | has '"apiVersion":2'
wait_for 60 'the health of the proxy' proxy_healthy

step 'the health check sees a server that lost its address'
# The fault itself, which nothing above lets through any more.
compose exec -T proxy sh -c 'echo "server { listen 8080; server_name localhost; include /etc/nginx/aulora/legacy-host.conf; }" \
  > /tmp/aulora/a.conf && nginx -s reload'
lost() { [ "$(status "$api/")" = 404 ]; }
wait_for 20 'the fault' lost
if proxy_asks_itself 2> /dev/null; then fail 'the health check stays green'; fi

step 'nothing stays behind'
docker rm --force "$relay"
compose --profile '*' down --volumes
mv "$site" "$work/moved"
