#!/usr/bin/env bash
# The root key over the years: two new local ones, then Vault, and an old one goes. Then Vault's
# storage isn't copied any more while only one backup may stay, the machine is lost, and another
# one gets everything back from the second store.
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"
api=http://localhost:8080

client() { python3 -I "$here/client.py" $api "$@"; }
session() { client sign-in "$(cat "$work/factor")" | tail -n 1; }
active() { sql "SELECT version || ' ' || provider FROM encryption_keys WHERE status = 'active'"; }
backup() { ctl backup | tail -n 1; }
here_are() { ctl backup list | grep -v 'off site' | tr '\n' ' '; }
retired() { sed -n "s/^AULORA_RETIRED_KEYS=//p" "$site/.env" | sed "s/^'//; s/'\$//"; }
trial() { operator restore "$1" > "$work/report" 2>&1; }

step 'a clean installation with a second store'
answers > "$work/answers"
cat >> "$work/answers" <<'SETTINGS'
BACKUP_S3_ENDPOINT_URL=http://elsewhere:9000
BACKUP_S3_ACCESS_KEY=elsewhere
BACKUP_S3_SECRET_KEY=elsewhere-secret
BACKUP_ENABLED=false
SETTINGS
clean_install
docker run -d --name aulora-test-store --network aulora_out --network-alias elsewhere \
  -e MINIO_ROOT_USER=elsewhere -e MINIO_ROOT_PASSWORD=elsewhere-secret \
  sourcemation/minio@sha256:49161f4220ddb9326484ec86f167b61cacb16b7e7cb5293da2ebc0a4bfef6982 server /data
# As in the Compose file: it listens before it can store anything.
wait_for_container aulora-test-store docker exec aulora-test-store bash -c "exec 3<>/dev/tcp/127.0.0.1/9000
  printf 'GET /minio/health/cluster HTTP/1.1\\r\\nHost: localhost\\r\\nConnection: close\\r\\n\\r\\n' >&3
  read -r _ code _ <&3 && ((code == 200))"
owner=$(python3 -I "$here/owner.py" $api "$(setup_token)" | tail -n 1)
# It is off already. But a command has a receipt, and that names the first key for a month.
client addon "$owner" transcription off
client enroll > "$work/factor"
first=$(backup)

step 'the way back from an update is for nothing else'
if operator restore "$first" --rewind > "$work/report" 2>&1; then fail 'it took the place of data that people use'; fi
grep -q 'no update is on trial' "$work/report" || { cat "$work/report"; fail 'it failed otherwise'; }

step 'a restore keeps a database that only the first key opens'
ctl restore "$first" --replace > "$work/output" 2>&1 || { cat "$work/output"; fail 'the restore'; }
ctl go-live
proxy_ready

step 'two new local keys, as the guide has it'
# By hand: the old key goes into the list, and a new one with the next number takes its place.
new_key() {
  NEW=$(openssl rand -base64 32) python3 -I - "$site/.env" "$1" <<'PY'
import json, os, re, sys

path, version = sys.argv[1:]
lines = open(path).read().splitlines()
values = dict(line.split("=", 1) for line in lines if re.match(r"\w+=", line))


def value(name, default=""):
    return values.get(name, "").strip("'\"") or default


retired = json.loads(value("AULORA_RETIRED_KEYS", "{}"))
retired[value("AULORA_ENCRYPTION_KEY_VERSION", "1")] = {"AULORA_ENCRYPTION_KEY": value("AULORA_ENCRYPTION_KEY")}
change = {
    "AULORA_RETIRED_KEYS": json.dumps(retired),
    "AULORA_ENCRYPTION_KEY": os.environ["NEW"],
    "AULORA_ENCRYPTION_KEY_VERSION": version,
}
kept = [line for line in lines if line.split("=", 1)[0] not in change]
kept += [f"{name}='{text}'" for name, text in change.items()]
open(path, "w").write("\n".join(kept) + "\n")
PY
  compose up -d
  server_ready
  aulora rotate-key
  compose restart server
  server_ready
  [ "$(active)" = "$1 local" ]
}
new_key 2
proxy_ready
token=$(session) || fail 'the second factor is unreadable with the second key'
client new-codes "$token"
new_key 3

step 'the key moves into Vault, and all three stay readable'
ctl vault setup
[ "$(active)" = '4 vault' ]
aulora doctor > "$work/doctor" || { cat "$work/doctor"; fail 'the doctor finds something broken'; }
for version in 1 2 3; do
  has "older version $version from local" < "$work/doctor" || { cat "$work/doctor"; fail "version $version is lost"; }
done
proxy_ready
client alive "$token"

step 'soon only receipts and the like need the first one'
look_again() {
  sql 'UPDATE encryption_keys SET checked_at = NULL'
  sql "UPDATE jobs SET run_at = 0 WHERE kind = 'keys.reseal' AND state = 'queued'"
}
only_marks() {
  look_again
  sleep 5
  [ "$(sql "SELECT jsonb_array_length(used_by) > 0 AND NOT EXISTS (
      SELECT FROM jsonb_array_elements(used_by) AS place WHERE NOT (place->>'ends')::boolean)
    FROM encryption_keys WHERE version = '1'")" = t ]
}
wait_for 180 'everything that is sealed under the new key' only_marks ||
  { aulora keys; fail 'something is still sealed with an old key'; }
receipts=$(backup)

step 'a month later nothing here needs the old ones'
# What only names a key has ended by then, and the server looks again.
month_later() {
  sql 'DELETE FROM receipts'
  sql 'DELETE FROM email_proofs'
  look_again
}
unused() {
  month_later
  sleep 5
  [ "$(sql "SELECT count(*) FROM encryption_keys WHERE status = 'retired' AND unused_since IS NULL")" = 0 ]
}
wait_for 180 'everything under the new key' unused || { aulora keys; fail 'something needs an old key'; }

# From between the last use of the old keys and their removal.
between=$(backup)

step 'settings that lost the key are noticed while the server still has it'
cp "$site/.env" "$work/whole.env"
sed -i '/^AULORA_RETIRED_KEYS=/d' "$site/.env"
if ctl key remove 1 --yes 2> "$work/errors"; then fail 'it took another key for the first'; fi
grep -q "doesn't open what that version sealed" "$work/errors" || { cat "$work/errors"; fail 'it failed otherwise'; }
[ ! -e "$site/old-key-1.json" ] || fail 'it saved a key that opens nothing'
cp "$work/whole.env" "$site/.env"
aulora keys | has 'version 1' || fail 'the server forgot the key'

step 'the first key goes, and only that'
# Somebody left a file with this name, and it has another key in it.
echo '{"1":{"AULORA_ENCRYPTION_KEY":"another"}}' > "$site/old-key-1.json"
if ctl key remove 1 --yes 2> "$work/errors"; then fail 'it trusts a file that it never looked at'; fi
grep -q 'is there already' "$work/errors" || { cat "$work/errors"; fail 'it failed otherwise'; }
mv "$site/old-key-1.json" "$work/another.json"
ctl key remove 1 --yes > "$work/output"
server_ready
grep -q '^  aulora_before_' "$work/output" ||
  { cat "$work/output"; fail 'nobody hears that the way back from the restore needs it'; }
python3 -I - "$site/old-key-1.json" <<'PY'
import json, sys

saved = json.load(open(sys.argv[1]))
names = {version: sorted(entry) for version, entry in saved.items()}
assert names == {"1": ["AULORA_EKM_PROVIDER", "AULORA_ENCRYPTION_KEY"]}, names
PY
retired | has '"2"' || fail 'another key went with it'
if retired | has '"1"'; then fail 'it is still in the settings'; fi

step 'without that key nothing goes back to the database from before the restore'
if ctl restore --undo > "$work/output" 2>&1; then fail 'it went back to data that nobody can read'; fi
grep -q "key version 1 can't be read" "$work/output" || { cat "$work/output"; fail 'it failed otherwise'; }
proxy_ready
# No server would start with either of them.
for back in --undo "$first --replace"; do
  # shellcheck disable=SC2086 # Two words.
  if ctl restore $back --force > "$work/output" 2>&1; then fail "force put it in place: $back"; fi
  grep -q "force doesn't help" "$work/output" || { cat "$work/output"; fail 'it failed otherwise'; }
  proxy_ready
done
[ "$(active)" = '4 vault' ]

step 'a backup from now needs no key that is gone'
good=$(backup)
trial "$good" || { cat "$work/report"; fail 'it asks for the removed key'; }
trial "$between" || { cat "$work/report"; fail 'nobody said that this one needs the key'; }
grep -q 'nothing in it needs key version 1' "$work/report"
ctl restore "$good" --replace > "$work/output" 2>&1 || { cat "$work/output"; fail 'the restore needs force'; }
ctl go-live
ctl restore --forget
proxy_ready

step 'those from before need that key, and the saved file has it'
# As the guide says it: every other version stays, and none is replaced by another key.
both=$(retired | python3 -I -c 'import json, sys
here, saved = json.load(sys.stdin), json.load(open(sys.argv[1]))
assert all(here.get(version, entry) == entry for version, entry in saved.items()), "another key has this version"
print(json.dumps({**here, **saved}))' "$site/old-key-1.json")
for version in 1 2 3; do has "\"$version\"" <<<"$both" || fail "version $version went away"; done
# In the second one only the receipts of commands do.
for old in "$first" "$receipts"; do
  if trial "$old"; then fail "nobody says that $old needs the first key"; fi
  grep -q "key version 1 can't be read" "$work/report" || { cat "$work/report"; fail 'it failed otherwise'; }
  compose run --rm -T -e AULORA_RETIRED_KEYS="$both" operator restore "$old" > "$work/report" 2>&1 ||
    { cat "$work/report"; fail 'the saved key does not open it'; }
done

step 'a copy of Vault that went bad is made anew before a backup takes it'
echo BACKUP_RETENTION=1 >> "$site/.env"
compose up -d backup
# Vault itself is well, and has nothing new. Only one backup may stay, and it has to open.
for damage in 'printf broken > /copy/vault.tar' ': > /copy/vault.tar'; do
  compose exec -T vault-copy sh -c "$damage"
  good=$(backup)
  operator backup vault "$good" | base64 -d > "$work/vault.tar" || fail 'it has no copy of Vault'
  tar -tf "$work/vault.tar" | has 'core/_seal-config' || fail 'the only backup has a copy that opens nothing'
  [ "$(here_are)" = "$good " ] || { ctl backup list; fail 'retention kept others'; }
done

step 'without the copies of Vault, the last backup that has one stays'
compose stop vault-copy
# It waits a minute and a half for a copy.
closed=$(backup)
[ "$(here_are)" = "$good $closed " ] || { ctl backup list; fail 'the only backup that opens elsewhere is gone'; }
ctl backup list | has -Fx "$good (off site)" || { ctl backup list; fail 'it is gone from the second store'; }
[ "$(operator backup vault "$good" | wc -c)" -gt 1000 ]
if trial "$closed"; then fail 'one without the storage of Vault passes for whole'; fi
grep -q "Vault isn't in it" "$work/report"

step 'a list of services without Vault costs no backup either'
without_vault() { sed -i 's/^COMPOSE_PROFILES=.*/COMPOSE_PROFILES=/' "$site/.env"; }
without_vault
closed=$(backup)
[ "$(here_are)" = "$good $closed " ] || { ctl backup list; fail 'the only backup that opens elsewhere is gone'; }
ctl backup list | has -Fx "$good (off site)" || { ctl backup list; fail 'it is gone from the second store'; }
if trial "$closed"; then fail 'nobody says that the storage of Vault is missing'; fi
grep -q "Vault isn't in it" "$work/report"

step 'the answers from before Vault leave it where it is'
ctl install --yes --answers "$work/answers" --set COMPOSE_PROFILES= > "$work/output" 2>&1 ||
  { cat "$work/output"; fail 'the repair'; }
setting COMPOSE_PROFILES | has -Fx vault || fail 'nothing starts Vault any more'
good=$(backup)
[ "$(here_are)" = "$good " ] || { ctl backup list; fail 'a whole backup came, and others stay'; }
[ "$(operator backup vault "$good" | wc -c)" -gt 1000 ]
# The machine is lost with such a list, and the next one still knows where the key is.
without_vault

step 'the machine is lost'
sql "UPDATE workspace SET name = 'lost with the machine'"
# These two aren't of this installation, and would keep its networks.
docker network disconnect aulora_out aulora-test-store
docker network disconnect aulora_front "$relay"
compose --profile '*' down --volumes
[ -z "$(docker volume ls -q --filter label=com.docker.compose.project=aulora)" ]
# .env and vault-unseal.json are what somebody had copied. The first old key isn't needed.
mv "$site/old-key-1.json" "$work/old-key-1.json"
code=0
ctl install --yes > "$work/output" 2>&1 || code=$?
[ "$code" = 3 ] || { cat "$work/output"; fail "it ended with $code"; }
setting COMPOSE_PROFILES | has -Fx vault
docker network connect --alias elsewhere aulora_out aulora-test-store
[ -z "$(here_are)" ] || fail 'the new machine has backups of its own'
ctl backup fetch "$good"
ctl restore "$good" --replace > "$work/output" 2>&1 || { cat "$work/output"; fail 'the restore'; }
server_ready
proxy_ready
[ "$(sql 'SELECT name FROM workspace')" != 'lost with the machine' ]
[ "$(active)" = '4 vault' ]
ctl go-live
server_ready
token=$(session) || fail 'the second factor is unreadable'
client alive "$token"
mail_join
well 'active version 4 from vault'
