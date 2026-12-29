#!/usr/bin/env bash
# From the previous image to the next, in every way that it can go wrong.
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"
from=${FROM:?} to=${TO:?}
api=http://localhost:8080

version() { get "$api/v2/config" | python3 -I -c 'import json, sys; print(json.load(sys.stdin)["version"])'; }
name() { sql "SELECT name FROM workspace"; }
migrated() { sql "SELECT to_regclass('rehearsal') IS NOT NULL"; }
session() { python3 -I "$here/client.py" $api sign-in "$(cat "$work/factor")" | tail -n 1; }
client() { python3 -I "$here/client.py" $api "$@"; }

[ "$(version)" = "$from" ]
sql "UPDATE workspace SET name = 'before the update'"
token=$(session)

step 'a release with a changed byte is refused'
announce next
sed -i 's/A rehearsal/A rehearsaI/' "$work/release.json"
if ctl update --yes 2> "$work/errors"; then fail 'it took an altered release'; fi
grep -q "isn't signed" "$work/errors"

step 'a download that breaks off is tried again'
announce next
docker stop registry
ctl update --download > "$work/download.log" 2>&1 &
downloading=$!
wait_for 60 'the first failure' grep -q 'Trying again' "$work/download.log"
docker start registry
wait "$downloading" || { cat "$work/download.log"; fail 'one failure was enough to give up'; }

step 'a version that never gets well is undone, with its migration'
announce broken
if ctl update --yes 2> "$work/errors"; then fail 'a broken version was accepted'; fi
cat "$work/errors"
grep -q "$from runs again with all its data" "$work/errors"
proxy_ready
[ "$(version)" = "$from" ]
[ "$(migrated)" = f ] || fail 'the migration stayed'
[ "$(name)" = 'before the update' ]
client alive "$token" || fail 'the way back ended sessions'
# Nobody wrote into what the failed update left, so it holds nothing up.
[ "$(DATABASE=postgres sql "SELECT count(*) FILTER (WHERE datname LIKE 'aulora\\_failed\\_%') || ' ' ||
  count(*) FILTER (WHERE datname LIKE 'aulora\\_before\\_%') FROM pg_database")" = '1 0' ]

step 'a version whose proxy answers nobody is undone too'
announce blocked
if ctl update --yes 2> "$work/errors"; then fail 'a version that nobody can reach was accepted'; fi
grep -q "the proxy isn't ready" "$work/errors" || { cat "$work/errors"; fail 'it ended otherwise'; }
grep -q "$from runs again with all its data" "$work/errors"
proxy_ready
[ "$(version)" = "$from" ]
[ "$(migrated)" = f ] || fail 'the migration stayed'
client alive "$token" || fail 'the way back ended sessions'

step 'a version that fails on trial has sent nothing, and nobody got in'
# A real letter waits, and becomes due while the new version is on trial.
docker stop "$relay"
get -f -H 'content-type: application/json' -d '{"email":"owner@example.com"}' "$api/v2/auth/reset"
letter() { sql "SELECT $1 FROM jobs WHERE kind = 'mail.send'"; }
wait_for 30 'the letter' eval '[ "$(letter "count(*)")" = 1 ]'
postponed() {
  [ "$(sql "WITH later AS (UPDATE jobs SET attempts = 1, run_at = (extract(epoch FROM now()) * 1000)::bigint + 90000
    WHERE kind = 'mail.send' AND state = 'queued' RETURNING 1) SELECT count(*) FROM later")" = 1 ]
}
wait_for 30 'a letter that nobody is sending' postponed
docker start "$relay"
wait_for_container "$relay" mail_count
letters=$(mail_count)
due=$(letter run_at)
announce unwell
ctl update --yes > "$work/trial.log" 2>&1 &
updating=$!
on_trial() { [ "$(sql "SELECT trial_since IS NOT NULL FROM installation")" = t ]; }
wait_for 90 'the trial' on_trial
wait_for 90 'the server on trial' eval 'compose logs --no-color server | has "is on trial"'
# Without its container the proxy forgets that it should turn people away.
compose restart proxy
proxy_ready
overdue() { [ "$(sql 'SELECT (extract(epoch FROM now()) * 1000)::bigint')" -gt $((due + 10000)) ]; }
wait_for 120 'the time of the letter' overdue
on_trial || { cat "$work/trial.log"; fail 'the trial ended too early for this test'; }
[ "$(status $api/v2/config)" = 503 ] || fail 'somebody got in'
[ "$(letter "state || attempts")" = queued1 ] || fail 'a job ran on trial'
[ "$(mail_count)" = "$letters" ] || fail 'a letter was sent on trial'
if wait "$updating"; then fail 'the unwell version was accepted'; fi
grep -q "$from runs again with all its data" "$work/trial.log" || { cat "$work/trial.log"; fail 'it ended otherwise'; }
proxy_ready
[ "$(version)" = "$from" ]
[ "$(migrated)" = f ]
client alive "$token"
sent() { [ "$(mail_count)" = $((letters + 1)) ]; }
wait_for 60 'the letter from the old version' sent
if on_trial; then fail 'the old version is on trial'; fi

step 'an update that loses its power halfway is finished'
announce next
# In a session of its own, so that its children die with it.
setsid "$ctl" update --yes --dir "$site" > "$work/update.log" 2>&1 &
running=$!
for _ in {1..600}; do
  if grep -q '"stage": "switched"' "$site/state/update.json" 2>/dev/null; then break; fi
  sleep 0.2
done
kill -9 -- "-$running"
wait "$running" 2>/dev/null || true
grep -q '"stage": "switched"' "$site/state/update.json" || fail 'it was too fast to interrupt'
if ctl update --yes 2> "$work/errors"; then fail 'it started another update on top'; fi
ctl resume
proxy_ready
[ "$(version)" = "$to" ]
[ "$(migrated)" = t ]
[ "$(name)" = 'before the update' ]
client alive "$token"
[ "$(status $api/health/ready)" = 200 ] || fail 'the proxy still turns visitors away'
if on_trial; then fail 'an accepted version is still on trial'; fi

step 'a second update that fails keeps the way back of the first, also with one backup to keep'
echo BACKUP_RETENTION=1 >> "$site/.env"
compose up -d backup
announce later
if ctl update --yes 2> "$work/errors"; then fail 'a broken version was accepted'; fi
grep -q "$to runs again with all its data" "$work/errors" || { cat "$work/errors"; fail 'it ended otherwise'; }
announce next
proxy_ready
[ "$(version)" = "$to" ]
ctl backup
ctl backup
# The newest, and the one from before the first update.
[ "$(ctl backup list | wc -l)" = 2 ] || { ctl backup list; fail 'retention kept others'; }

step 'going back says what it costs'
sql "UPDATE workspace SET name = 'written since'"
if ctl rollback 2> "$work/errors"; then fail 'it threw data away without being told to'; fi
grep -q 'is lost' "$work/errors"
[ "$(version)" = "$to" ]

step 'and then does it, also if the power fails halfway'
setsid "$ctl" rollback --restore-backup --dir "$site" > "$work/rollback.log" 2>&1 &
running=$!
wait_for 120 'the restore' grep -q 'Restoring the backup' "$work/rollback.log" || cat "$work/rollback.log"
kill -9 -- "-$running"
wait "$running" 2>/dev/null || true
grep -q '"work": "rollback"' "$site/state/update.json" || fail 'it was too fast to interrupt'
if ctl update --yes 2> "$work/errors"; then fail 'it started an update on top'; fi
grep -q 'a rollback was interrupted' "$work/errors"
if ctl check > "$work/output" 2>&1; then fail 'the check finds nothing wrong'; fi
grep -q 'a rollback was interrupted' "$work/output"
ctl resume
proxy_ready
[ "$(version)" = "$from" ]
[ "$(migrated)" = f ]
[ "$(name)" = 'before the update' ]
[ "$(sql "SELECT held_since IS NOT NULL FROM installation")" = t ]
if client alive "$token"; then fail 'a session came back from the backup'; fi
before=$(mail_count)
if aulora test-mail owner@example.com; then fail 'a restored server sent mail'; fi
[ "$(mail_count)" = "$before" ]
ctl go-live
aulora test-mail owner@example.com
[ "$(mail_count)" = $((before + 1)) ]

step 'an owner updates from the app'
token=$(session)
before=$(heard)
"$ctl" watch --dir "$site" > "$work/watch.log" 2>&1 &
watcher=$!
wait_for 60 'the watcher' heard_since "$before" || { cat "$work/watch.log"; fail 'it asks for nothing'; }
client update "$token" "$to" || { cat "$work/watch.log"; fail 'the owner could not update'; }
kill "$watcher"
[ "$(version)" = "$to" ]
[ "$(sql "SELECT count(*) FROM audit_log WHERE action = 'instance.update.request'")" -ge 3 ]
