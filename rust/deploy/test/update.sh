#!/usr/bin/env bash
# From the previous image to the next, in every way that it can go wrong.
. "$(dirname "$0")/lib.sh"
trap logs ERR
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
bash "$here/release.sh" "$to" next next
cp "$work/release.json" "$work/good.json"
sed -i 's/A rehearsal/A rehearsaI/' "$work/release.json"
if ctl update --yes 2> "$work/errors"; then fail 'it took an altered release'; fi
grep -q "isn't signed" "$work/errors"
cp "$work/good.json" "$work/release.json"

step 'nobody can sign a release without digests'
sed "s/@sha256:[0-9a-f]*/:latest/" "$work/good.json" > "$work/loose.json"
if AULORA_RELEASE_PRIVATE_KEY=$PRIVATE_KEY "$ctl" release sign "$work/loose.json"; then
  fail 'it signed a release by tag'
fi

step 'a version that never gets well is undone, with its migration'
bash "$here/release.sh" "$to" broken next
if ctl update --yes 2> "$work/errors"; then fail 'a broken version was accepted'; fi
cat "$work/errors"
grep -q "$from runs again with all its data" "$work/errors"
[ "$(version)" = "$from" ]
[ "$(migrated)" = f ] || fail 'the migration stayed'
[ "$(name)" = 'before the update' ]
client alive "$token" || fail 'the way back ended sessions'

step 'an update that loses its power halfway is finished'
bash "$here/release.sh" "$to" next next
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
[ "$(version)" = "$to" ]
[ "$(migrated)" = t ]
[ "$(name)" = 'before the update' ]
client alive "$token"
[ "$(status $api/health/ready)" = 200 ] || fail 'the proxy still turns visitors away'

step 'going back says what it costs'
sql "UPDATE workspace SET name = 'written since'"
if ctl rollback 2> "$work/errors"; then fail 'it threw data away without being told to'; fi
grep -q 'is lost' "$work/errors"
[ "$(version)" = "$to" ]

step 'and then does it'
ctl rollback --restore-backup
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
"$ctl" watch --dir "$site" > "$work/watch.log" 2>&1 &
watcher=$!
sleep 8
client update "$token" "$to" || { cat "$work/watch.log"; fail 'the owner could not update'; }
kill "$watcher"
[ "$(version)" = "$to" ]
[ "$(sql "SELECT count(*) FROM audit_log WHERE action = 'instance.update.request'")" -ge 3 ]
