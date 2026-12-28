#!/usr/bin/env bash
# Measures what the services need against their limits. It runs only when the workflow
# is started by hand, and its table is what the defaults in the Compose files have to
# be compared with. Nothing stays behind.
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"
api=http://localhost:8080

step 'an installation with the default limits'
answers > "$work/answers"
printf '%s\n' UPLOAD_MAX_BYTES=104857600 UPLOAD_RATE_LIMIT=1000 >> "$work/answers"
clean_install --calls
python3 -I "$here/owner.py" $api "$(setup_token)" > /dev/null
for service in postgres minio server proxy backup livekit; do
  [ "$(docker inspect -f '{{.HostConfig.Memory}}' "$(compose ps -q $service)")" != 0 ] ||
    fail "$service has no limit"
done

step 'a bad moment'
echo "the start" > "$work/moment"
python3 -I "$here/measure.py" "$work/table" "$work/moment" > "$work/watching" &
watcher=$!
wait_for 20 'the watcher' grep -q watching "$work/watching"
ctl backup > "$work/backup.log" 2>&1 &
saving=$!
python3 "$here/load.py" $api "$work/moment" || { aulora doctor || true; fail 'the server gave up'; }
wait "$saving" || { cat "$work/backup.log"; fail 'the backup gave up'; }
echo 'a backup by itself' > "$work/moment"
ctl backup
lost=0
kill "$watcher"
wait "$watcher" || lost=1
cat "$work/table"
# In a container of its own, which begins and ends while the others are watched.
grep -q '^| operator |' "$work/table" || fail 'nobody saw the backup'
{ echo '## Memory and processor against the limits'; cat "$work/table"; } >> "${GITHUB_STEP_SUMMARY:-/dev/null}"

step 'what the operator hears'
aulora doctor | tee "$work/doctor"
grep ' limits: ' "$work/doctor"
ctl check | tee "$work/check"
[ "$lost" = 0 ] || fail 'a service lost a process. Its limit is too low, or it needs too much'
grep -q '^ok *limits' "$work/check"

step 'a server that is short of memory says so'
echo AULORA_SERVER_MEMORY_LIMIT=200m >> "$site/.env"
ctl install --yes
proxy_ready
python3 "$here/load.py" $api > "$work/load" 2>&1 || true
# It says so itself, or it was started again, and then the machine says it.
{ aulora doctor || true; ctl check || true; } > "$work/check" 2>&1
grep -q 'AULORA_SERVER_MEMORY_LIMIT\|server ended and was started again' "$work/check" ||
  { cat "$work/check"; fail 'nobody noticed'; }

step 'nothing stays behind'
docker rm --force "$relay"
compose --profile '*' down --volumes
mv "$site" "$work/limits"
