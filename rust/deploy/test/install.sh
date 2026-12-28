#!/usr/bin/env bash
# A clean installation: refusals first, then the real thing, then its edges.
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"

step 'a dry run changes nothing'
announce first
answers > "$work/answers"
ctl install --yes --dry-run --answers "$work/answers" | tee "$work/plan"
[ ! -e "$site/.env" ] || fail 'the dry run wrote settings'
if grep -q "$(printf 'POSTGRES_PASSWORD=[0-9a-f]')" "$work/plan"; then fail 'it showed a secret'; fi

step 'an incomplete answer is refused in plain words'
if ctl install --yes --set WORKSPACE_NAME=x 2> "$work/errors"; then fail 'it accepted nothing'; fi
grep -q 'AULORA_SITE_URL is missing' "$work/errors"
grep -q 'SMTP_HOST is missing' "$work/errors"

step 'a job that fails before the start is quoted'
# Compose alone would say that `setup` "didn't complete successfully".
if ctl install --yes --answers "$work/answers" --set AULORA_MIGRATION_DATABASE_URL=nonsense \
  2> "$work/errors"; then
  fail 'it started without a database'
fi
cat "$work/errors"
grep -q "AULORA_MIGRATION_DATABASE_URL isn't a valid Postgres address" "$work/errors"
sed -i '/^AULORA_MIGRATION_DATABASE_URL=/d' "$site/.env"

step 'without mail the setup is not complete'
code=0
ctl install --yes --answers "$work/answers" --set SMTP_HOST=nowhere.invalid \
  > "$work/output" 2> "$work/errors" || code=$?
cat "$work/output" "$work/errors"
token=$(setup_token)
[ -n "$token" ] || fail 'no setup token'
[ "$code" = 3 ] || fail "expected exit code 3, got $code"
grep -q "couldn't be reached" "$work/errors"
proxy_ready
get http://localhost:8080/v2/setup | has '"complete":false'

step 'with mail it is'
mail_start
mail_join
ctl install --yes --answers "$work/answers"
[ "$(mail_count)" = 1 ] || fail 'the test mail did not arrive'
proxy_ready

step 'secrets are private, and the containers are locked down'
[ "$(stat -c %a "$site/.env")" = 600 ] || fail 'others can read .env'
for service in server proxy backup; do
  container=$(compose ps -q "$service")
  facts=$(docker inspect -f '{{.HostConfig.ReadonlyRootfs}} {{.HostConfig.CapDrop}} {{.Config.User}}' "$container")
  echo "$service: $facts"
  grep -q '^true \[ALL\] ' <<<"$facts" || fail "$service isn't locked down"
  case ${facts##* } in '' | 0 | 0:0 | root) fail "$service runs as root" ;; esac
done
for service in server backup proxy; do
  container=$(compose ps -q "$service")
  if docker inspect -f '{{json .Config.Env}}' "$container" |
    has "$(setting AULORA_DB_OWNER_PASSWORD)\|$(setting POSTGRES_PASSWORD)"; then
    fail "$service knows the owner of the tables"
  fi
done
for service in postgres minio server; do
  [ -z "$(docker port "$(compose ps -q $service)")" ] || fail "$service is open to the outside"
done

step 'the proxy'
[ "$(status http://localhost:8080/health/ready)" = 200 ]
get http://localhost:8080/v2/config | has '"apiVersion":2'
# Only LiveKit may tell about calls, and it doesn't come through here. nginx
# itself has to refuse, however the path is spelt.
# The same goes for what the transcriber heard.
for path in v2/calls/livekit v2/calls/%6civekit v2//calls/livekit v2/x/../calls/livekit \
  transcription/ingest transcription/model transcription/hello %74ranscription/ingest \
  v2/../transcription/ingest transcribe/admin/model; do
  get --path-as-is -X POST -d '{}' "http://localhost:8080/$path" | has '<center>nginx</center>' ||
    fail "the proxy passes on /$path"
done
# Its one address for clients is there, and nobody answers behind it yet.
[ "$(status http://localhost:8080/transcribe/ws)" = 503 ]
headers=$(get -D - -o /dev/null http://localhost:8080/)
for header in content-security-policy x-content-type-options x-frame-options referrer-policy permissions-policy; do
  grep -qi "^$header:" <<<"$headers" || fail "no $header"
done
if grep -qi '^server: nginx/' <<<"$headers"; then fail 'it tells its version'; fi
# Without a session the server itself says 401, so the upgrade reached it.
upgrade=(-H 'Connection: Upgrade' -H 'Upgrade: websocket' -H 'Sec-WebSocket-Version: 13' -H 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==')
[ "$(status --http1.1 "${upgrade[@]}" http://localhost:8080/v2/sync)" = 401 ]

step 'the first owner, and a WebSocket through the proxy'
python3 -I "$here/owner.py" http://localhost:8080 "$token" > "$work/session"
python3 -I "$here/live.py" localhost 8080 "$(cat "$work/session")"
get http://localhost:8080/v2/setup | has '"complete":true'

step 'uploads over the limit stop at the proxy'
truncate -s 105000000 "$work/large"
[ "$(status -X POST --data-binary @"$work/large" http://localhost:8080/v2/command || true)" = 413 ]
rm -f -- "$work/large"

step 'a second run keeps every setting'
cp "$site/.env" "$work/before"
ctl install --yes
cmp "$site/.env" "$work/before"

step 'the doctor'
aulora doctor || fail 'something is broken in a fresh installation'
aulora jobs
ctl check | tee "$work/check"
grep -q '^ok *public address' "$work/check"
