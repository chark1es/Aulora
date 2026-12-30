#!/usr/bin/env bash
# Backups, damage, a trial, and the real thing. The features that store files
# come later, so this test brings a table and files of its own.
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"
api=http://localhost:8080

trial() { operator restore "$1" > "$work/report"; }
in_backups() { compose run --rm -T --entrypoint sh backup -c "$1"; }
newest() { ctl backup list | grep -v 'off site' | tail -n 1; }
step 'a clean installation with an owner and a second factor'
answers > "$work/answers"
clean_install
python3 -I "$here/owner.py" $api "$(setup_token)" > /dev/null
python3 -I "$here/client.py" $api enroll > "$work/factor"

step 'two files that the database names, and one that it does not'
printf 'first file' > "$work/one"
printf 'second file' > "$work/two"
object -f -T "$work/one" "$(url files/one)"
object -f -T "$work/two" "$(url files/two)"
object -f -T "$work/two" "$(url files/unfinished)"
as_role aulora_owner -c "
  CREATE TABLE ci_files (key text, sha256 bytea, bytes bigint);
  CREATE VIEW stored_objects_ci AS SELECT * FROM ci_files;
  GRANT SELECT ON ci_files, stored_objects_ci TO aulora_backup;
  INSERT INTO ci_files VALUES
    ('files/one', '\\x$(sha256sum "$work/one" | cut -d' ' -f1)', 10),
    ('files/two', '\\x$(sha256sum "$work/two" | cut -d' ' -f1)', 11);"

step 'an owner asks for a backup, and the runner answers'
token=$(python3 -I "$here/client.py" $api sign-in "$(cat "$work/factor")" | tail -n 1)
python3 -I "$here/client.py" $api backup "$token"
name=$(newest)
in_backups "cat /backup/runs/$name/manifest.json" > "$work/manifest"
grep -q '"files/one"' "$work/manifest"
for secret in AULORA_ENCRYPTION_KEY POSTGRES_PASSWORD S3_SECRET_KEY; do
  if grep -qF -- "$(setting $secret)" "$work/manifest"; then fail "the manifest holds $secret"; fi
done
[ "$(sql "SELECT one_disk FROM backup_runs WHERE name = '$name'")" = t ]
aulora doctor > "$work/doctor" || true
has 'Every copy is on the disk' < "$work/doctor"
has 'All backups here take' < "$work/doctor"

step 'a trial restore passes and leaves nothing behind'
trial "$name" || { cat "$work/report"; fail 'a good backup failed'; }
grep -q '1 stored files belong to nothing' "$work/report"
[ "$(DATABASE=postgres sql "SELECT count(*) FROM pg_database WHERE datname LIKE 'aulora\\_%'")" = 0 ]
[ "$(sql "SELECT check_passed FROM backup_runs WHERE name = '$name'")" = t ]

step 'two trials of one backup at once are not in each other'"'"'s way'
operator restore "$name" > "$work/other" 2>&1 &
other=$!
trial "$name" || { cat "$work/report"; fail 'the one failed beside the other'; }
wait "$other" || { cat "$work/other"; fail 'the other failed beside the one'; }
[ "$(DATABASE=postgres sql "SELECT count(*) FROM pg_database WHERE datname LIKE 'aulora\\_%'")" = 0 ]

step 'without the right key it does not'
wrong=$(head -c 32 /dev/zero | base64)
if compose run --rm -T -e AULORA_ENCRYPTION_KEY="$wrong" operator restore "$name" > "$work/report" 2>&1; then
  fail 'a wrong key passed'
fi
grep -q "can't be read" "$work/report"

step 'damage is found'
digest=$(sha256sum "$work/one" | cut -d' ' -f1)
in_backups "printf 'First file' > /backup/objects/${digest:0:2}/$digest"
if trial "$name"; then fail 'an altered file passed'; fi
grep -q 'files/one is missing or altered' "$work/report"
if ctl restore "$name" --replace; then fail 'a damaged backup replaced the live data'; fi
proxy_ready
[ "$(status $api/health/ready)" = 200 ] || fail 'the server did not come back'

step 'the next backup heals it, and takes over what only an earlier one still has'
ctl backup
trial "$(newest)" || fail 'the new backup is damaged too'
object -f -X DELETE "$(url files/two)"
if trial "$(newest)"; then :; else fail 'a backup depends on the live bucket'; fi
good=$(newest)
ctl backup
result() { sql "SELECT state || ' ' || lost_files FROM backup_runs WHERE name = '$(newest)'"; }
[ "$(newest)" != "$good" ]
[ "$(result)" = 'succeeded 1' ] || { result; fail 'the last copy of a file goes with its backup'; }
trial "$(newest)" || { cat "$work/report"; fail 'the file is not in the new backup'; }

step 'a file that was damaged before its first backup is taken once it is repaired'
printf 'third file' > "$work/three"
printf 'Third file' > "$work/spoiled"
object -f -T "$work/spoiled" "$(url files/three)"
sql "INSERT INTO ci_files VALUES ('files/three', '\\x$(sha256sum "$work/three" | cut -d' ' -f1)', 10)"
ctl backup
[ "$(result)" = 'incomplete 2' ] || { result; fail 'the damage is no news'; }
# The same name and the same length as before.
object -f -T "$work/three" "$(url files/three)"
ctl backup
[ "$(result)" = 'succeeded 1' ] || { result; fail 'the repaired file is still missing'; }
object -f -X DELETE "$(url files/three)"
trial "$(newest)" || { cat "$work/report"; fail 'the backup has the damaged file'; }
sql "DELETE FROM ci_files WHERE key = 'files/three'"

step 'a file that no backup has stops an update, once'
sql "INSERT INTO ci_files VALUES ('files/never', '\\xab', 1)"
if operator backup run --update 2> "$work/errors"; then fail 'an update would begin without a word'; fi
grep -q 'start the update again' "$work/errors" || { cat "$work/errors"; fail 'it failed otherwise'; }
[ "$(result)" = 'incomplete 2' ]
if trial "$(newest)"; then fail 'a missing file passed'; fi
grep -q 'no copy of the stored file files/never' "$work/report"
sleep 1
operator backup run --update || fail 'one lost file stops every update for good'

step 'an altered dump is never loaded, also not by force'
bad=$(newest)
in_backups "printf x >> /backup/runs/$bad/postgres.dump"
if trial "$bad"; then fail 'an altered dump passed'; fi
grep -q 'the database dump is missing or altered' "$work/report"
if ctl restore "$bad" --replace --force; then fail 'it said that it restored an altered dump'; fi
proxy_ready
sql "DELETE FROM ci_files WHERE key = 'files/never'"

step 'a restore by force never stores damaged bytes'
digest=$(sha256sum "$work/two" | cut -d' ' -f1)
in_backups "printf 'Second file' > /backup/objects/${digest:0:2}/$digest"
ctl restore "$good" --replace --force > "$work/output" 2>&1 || { cat "$work/output"; fail 'force is not enough'; }
proxy_ready
[ "$(object -o /dev/null -w '%{http_code}' "$(url files/two)")" = 404 ] || fail 'damaged bytes are in the storage'
in_backups "printf 'second file' > /backup/objects/${digest:0:2}/$digest"
ctl restore --undo --force
ctl restore --forget
proxy_ready

step 'the real restore'
sql "UPDATE workspace SET name = 'after the backup'"
sql "INSERT INTO jobs (id, kind, payload, run_at, created_at) VALUES ('since', 'mail.send', '{}', 9e15, 0)"
ctl restore "$good" --replace > "$work/output"
grep -q 'has their place back' "$work/output" || { cat "$work/output"; fail 'it hides what came back'; }
proxy_ready
[ "$(sql "SELECT name FROM workspace")" != 'after the backup' ]
[ "$(sql "SELECT count(*) FROM jobs WHERE id = 'since'")" = 0 ]
# Its own run ended when it was made, and not today.
[ "$(sql "SELECT to_char(to_timestamp(finished_at / 1000) AT TIME ZONE 'UTC', 'YYYYMMDD\"T\"HH24MISS\"Z\"')
  FROM backup_runs WHERE name = '$good'")" = "$good" ] || fail 'an old backup counts as new'
object -f "$(url files/two)" | cmp - "$work/two" || fail 'the file did not come back'
[ "$(sql "SELECT state FROM factors")" = verified ]
refused aulora_server 'DELETE FROM factors'
if python3 -I "$here/client.py" $api alive "$token"; then fail 'an old session works again'; fi
[ "$(sql "SELECT count(*) FROM jobs WHERE state <> 'dead' AND key IS DISTINCT FROM 'periodic'")" = 0 ]
before=$(mail_count)
if aulora test-mail owner@example.com; then fail 'the restored server sent mail'; fi
[ "$(mail_count)" = "$before" ]
aulora doctor | has 'It sends nothing to the outside'
[ "$(DATABASE=postgres sql "SELECT count(*) FROM pg_database WHERE datname LIKE 'aulora\\_before\\_%'")" = 1 ]

step 'the way back from a restore, and from that'
kept() { DATABASE=postgres sql "SELECT count(*) FROM pg_database WHERE datname LIKE 'aulora\\_before\\_%'"; }
aulora doctor > "$work/doctor" || true
has 'files that people delete stay in the storage' < "$work/doctor"
ctl restore --undo
proxy_ready
[ "$(sql "SELECT name FROM workspace")" = 'after the backup' ] || fail 'the old data is gone'
[ "$(sql "SELECT count(*) FROM jobs WHERE id = 'since' AND state = 'queued'")" = 1 ]
[ "$(sql "SELECT held_since IS NULL FROM installation")" = t ] || fail 'the real server is held'
python3 -I "$here/client.py" $api alive "$token" || fail 'the way back ended sessions'
[ "$(kept)" = 1 ] || fail 'what was written since is gone'
ctl restore "$good" --replace
proxy_ready
[ "$(sql "SELECT name FROM workspace")" != 'after the backup' ]
[ "$(kept)" = 2 ]
ctl restore --forget
[ "$(kept)" = 0 ]
# Somebody's own, with a fitting name and the same owner.
own=aulora_before_20200101t000000z
DATABASE=postgres sql "CREATE DATABASE $own OWNER aulora_owner"
if ctl restore --undo > "$work/output" 2>&1; then fail 'it went back to a database that it never kept'; fi
grep -q "the database $own has a name like" "$work/output" || { cat "$work/output"; fail 'it does not name it'; }
ctl restore --forget
[ "$(kept)" = 1 ] || fail 'it removed a database that it never kept'
DATABASE=postgres sql "DROP DATABASE $own"
server_ready
proxy_ready
aulora doctor > "$work/doctor" || true
if has 'files that people delete stay in the storage' < "$work/doctor"; then fail 'it still warns'; fi

step 'the installer knows a restored copy, and says what comes next'
before=$(mail_count)
ctl install --yes | tee "$work/output"
grep -q 'because it was restored from the backup' "$work/output"
grep -q '^    auloractl go-live$' "$work/output"
grep -q '^    auloractl test-mail owner@example.com$' "$work/output"
[ "$(mail_count)" = "$before" ] || fail 'a held copy sent mail'
ctl go-live
ctl test-mail owner@example.com
[ "$(mail_count)" -gt "$before" ] || fail 'the real server sends nothing'
ctl install --yes | has 'The relay accepted the mail'

step 'a file from after the backup outlives the cleanup, there and back'
later=$(printf '%032x' 7)
stray=a/$(printf '%052x' 7)
token=$(python3 -I "$here/client.py" $api sign-in "$(cat "$work/factor")" | tail -n 1)
ctl backup
earlier=$(newest)
python3 -I "$here/client.py" $api make-file "$token" "$later" > "$work/later"
key=$(sql "SELECT object_key FROM file_object_refs WHERE file_id = '$later'")
object -f -o /dev/null "$(url "$key")"
# An upload of which only the bucket knows.
object -f -T "$work/one" "$(url "$stray")"
there() { [ "$(object -o /dev/null -w '%{http_code}' "$(url "$1")")" = 200 ]; }
cleaners="kind IN ('files.keep', 'attachments.sweep') AND key = 'periodic'"
cleaned() {
  [ "$(sql "SELECT count(*) FROM jobs WHERE $cleaners AND state = 'queued'
    AND run_at > 0 AND error IS NULL")" = 2 ]
}
# As if a week had passed.
clean_up() {
  sql "UPDATE attachment_objects SET changed_at = 0 WHERE state = 'doomed'"
  sql "UPDATE jobs SET run_at = 0, state = 'queued', lease = NULL, lease_until = NULL WHERE $cleaners"
  wait_for 60 'the cleanup' cleaned
}
ctl restore "$earlier" --replace
proxy_ready
# As the real server, so that only the kept database holds the cleanup up.
ctl go-live
server_ready
[ "$(sql "SELECT count(*) FROM files WHERE id = '$later'")" = 0 ]
[ "$(sql "SELECT state FROM file_objects WHERE key = '$key'")" = void ]
[ "$(sql "SELECT state FROM attachment_objects WHERE key = '$stray'")" = doomed ]
bytes=$(object -f "$(url "$key")" | wc -c)
[ "$(sql "SELECT count(*) FROM storage_deleted WHERE bytes = $bytes")" -ge 1 ] || fail 'the quota misses it'
clean_up
there "$key" || fail 'the cleanup took what the way back needs'
there "$stray" || fail 'the cleanup did not wait'
ctl restore --undo
proxy_ready
python3 -I "$here/client.py" $api open-file "$token" "$later" | cmp - "$work/later" ||
  fail 'the file from after the backup is another one'
clean_up
there "$stray" || fail 'the cleanup did not wait after the way back'

step 'a restore writes nothing over a file that only the kept database knows'
object -f "$(url "$key")" > "$work/later.object"
ctl restore "$earlier" --replace
# It goes bad while the older data is live, and that has no digest of it.
printf 'damaged' > "$work/spoiled.object"
object -f -T "$work/spoiled.object" "$(url "$key")"
ctl backup
between=$(newest)
in_backups "cat /backup/runs/$between/manifest.json" > "$work/manifest"
grep -qF "\"$key\"" "$work/manifest" || fail 'the backup lacks what nobody knows'
object -f -T "$work/later.object" "$(url "$key")"
ctl restore --undo
ctl restore "$between" --replace > "$work/output" 2>&1 || { cat "$work/output"; fail 'the restore'; }
grep -q 'stay as they are' "$work/output" || { cat "$work/output"; fail 'it does not say what it left'; }
object -f "$(url "$key")" | cmp - "$work/later.object" || fail 'the restore put damaged bytes over the right ones'
ctl restore --undo
proxy_ready
python3 -I "$here/client.py" $api open-file "$token" "$later" | cmp - "$work/later" ||
  fail 'the way back leads to a damaged file'

step 'once nobody can go back, only what nobody knows is deleted'
ctl restore --forget
clean_up
if there "$stray"; then fail 'the unknown upload stays for good'; fi
python3 -I "$here/client.py" $api open-file "$token" "$later" | cmp - "$work/later"

step 'a way back to a lost file is refused, and names it, until it is forced'
ctl restore "$earlier" --replace
object -f -X DELETE "$(url "$key")"
object -f -X DELETE "$(url files/two)"
# As long as before, so only its digest tells.
printf 'First file' > "$work/changed"
object -f -T "$work/changed" "$(url files/one)"
if ctl restore --undo > "$work/output" 2>&1; then fail 'it went back to a file without content'; fi
cat "$work/output"
grep -q "a version of the file $later, the current one among them" "$work/output"
grep -q 'the stored file files/two is missing' "$work/output"
grep -q 'the stored file files/one is altered' "$work/output" || fail 'it takes other bytes of the same length'
object -f -T "$work/one" "$(url files/one)"
proxy_ready
[ "$(sql "SELECT count(*) FROM files WHERE id = '$later'")" = 0 ] || fail 'something was changed'
ctl restore --undo --force
proxy_ready
python3 -I "$here/client.py" $api query-file "$token" "$later" | has '"lost": true'
[ "$(sql "SELECT writes_open FROM file_gate")" = t ] || fail 'files stay closed'
ctl restore --forget

step 'no later backup misses what somebody gave up'
ctl backup
given_up=$(newest)
[ "$(result)" = 'succeeded 0' ] || { result; fail 'one lost file makes every backup incomplete for good'; }
trial "$given_up" || { cat "$work/report"; fail 'a check still misses it'; }

step 'and one that turns up again counts again'
forgotten() { sql "SELECT count(*) FROM objects_given_up"; }
[ "$(forgotten)" = 1 ]
object -f -T "$work/two" "$(url files/two)"
ctl backup
[ "$(result)" = 'succeeded 0' ]
[ "$(forgotten)" = 0 ] || fail 'nobody noticed that it is there'
sleep 1
object -f -X DELETE "$(url files/two)"
ctl backup
[ "$(result)" = 'succeeded 1' ] || { result; fail 'nobody hears that it is gone once more'; }
object -f -T "$work/two" "$(url files/two)"
sleep 1
ctl backup
[ "$(result)" = 'succeeded 0' ]

step 'a file that was given up and repaired since survives a restore'
# Its only copies are damaged, from before the first backup on.
object -f -T "$work/spoiled" "$(url files/four)"
sql "INSERT INTO ci_files VALUES ('files/four', '\\x$(sha256sum "$work/three" | cut -d' ' -f1)', 10)"
ctl backup
[ "$(result)" = 'incomplete 1' ] || { result; fail 'the damage is no news'; }
ctl restore "$(newest)" --replace --force > "$work/output" 2>&1 || { cat "$work/output"; fail 'force is not enough'; }
ctl go-live
ctl restore --forget
ctl backup
between=$(newest)
[ "$(result)" = 'succeeded 0' ] || { result; fail 'it still misses what was given up'; }
in_backups "cat /backup/runs/$between/manifest.json" > "$work/manifest"
if grep -q '"files/four"' "$work/manifest"; then fail 'it takes the damaged bytes for a copy'; fi
# Somebody finds the right one, and restores for another reason before the next backup.
object -f -T "$work/three" "$(url files/four)"
ctl restore "$between" --replace > "$work/output" 2>&1 || { cat "$work/output"; fail 'the restore'; }
object -f "$(url files/four)" | cmp - "$work/three" || fail 'the restore put damaged bytes over the right ones'
ctl go-live
ctl restore --forget
object -f -X DELETE "$(url files/four)"
sql "DELETE FROM ci_files WHERE key = 'files/four'"
ctl backup
before=$(newest)
[ "$(result)" = 'succeeded 0' ]

step 'a second copy somewhere else'
docker run -d --name aulora-test-store --network aulora_out --network-alias elsewhere \
  -e MINIO_ROOT_USER=elsewhere -e MINIO_ROOT_PASSWORD=elsewhere-secret \
  sourcemation/minio@sha256:49161f4220ddb9326484ec86f167b61cacb16b7e7cb5293da2ebc0a4bfef6982 server /data
# As in the Compose file: it listens before it can store anything.
wait_for_container aulora-test-store docker exec aulora-test-store bash -c "exec 3<>/dev/tcp/127.0.0.1/9000
  printf 'GET /minio/health/cluster HTTP/1.1\\r\\nHost: localhost\\r\\nConnection: close\\r\\n\\r\\n' >&3
  read -r _ code _ <&3 && ((code == 200))"
cat >> "$site/.env" <<'SETTINGS'
BACKUP_S3_ENDPOINT_URL=http://elsewhere:9000
BACKUP_S3_ACCESS_KEY=elsewhere
BACKUP_S3_SECRET_KEY=elsewhere-secret
BACKUP_RETENTION=2
SETTINGS
compose up -d
server_ready
ctl backup
name=$(newest)
[ "$(sql "SELECT one_disk FROM backup_runs WHERE name = '$name'")" = f ]
ctl backup list | has "$name (off site)"
# In the bucket with the files, every backup would contain all the ones before. Without auloractl
# only this looks before anything starts.
if compose run --rm -T -e BACKUP_S3_ENDPOINT_URL=http://minio:9000 -e BACKUP_BUCKET=aulora setup > "$work/same" 2>&1; then
  fail 'setup lets the backups go into the bucket with the files'
fi
grep -q 'a bucket that is for backups only' "$work/same" || { cat "$work/same"; fail 'it failed otherwise'; }
# only <name>...: exactly these are on this machine.
only() {
  ctl backup list | grep -v 'off site' | sort > "$work/here"
  printf '%s\n' "$@" | sort > "$work/wanted"
  cmp -s "$work/here" "$work/wanted" && return
  echo 'These are here:' && ctl backup list
  echo 'and these should be:' && cat "$work/wanted"
  fail 'retention kept others'
}
# The two from before an update lost a file, and stay as long as one could go back to them.
mapfile -t pinned < <(in_backups 'cd /backup/runs && ls -d */pinned' | cut -d/ -f1)
[ "${#pinned[@]}" = 2 ] || { printf '%s\n' "${pinned[@]}"; fail 'nothing keeps the backup of an update'; }
only "${pinned[@]}" "$before" "$name"
operator backup pin
sleep 1
ctl backup
# Of the whole ones two stay, and none of those that lost a file.
only "$name" "$(newest)"
name=$(newest)

step 'damage in the second copy is repaired'
# in_store <key or query> <curl options>...
in_store() {
  local at secret what=$1
  shift
  secret=$(setting BACKUP_S3_SECRET_KEY)
  at=$(docker inspect -f '{{(index .NetworkSettings.Networks "aulora_out").IPAddress}}' aulora-test-store)
  curl -sS -f --aws-sigv4 'aws:amz:us-east-1:s3' --user "elsewhere:$secret" \
    "$@" "http://$at:9000/aulora-backups$what"
}
# Everything of this server is in its own place.
in_store '?list-type=2' > "$work/store"
place=$(grep -o 'servers/localhost-[0-9a-f]\{16\}' "$work/store" | sort -u)
[[ $place =~ ^servers/localhost-[0-9a-f]{16}$ ]] || { cat "$work/store"; fail 'it has no place of its own'; }
if grep -q '<Key>\(runs\|objects\)/' "$work/store"; then fail 'it writes where all servers are together'; fi
elsewhere() { in_store "/$place/objects/${digest:0:2}/$digest" "$@"; }
digest=$(sha256sum "$work/one" | cut -d' ' -f1)
elsewhere | cmp - "$work/one"
printf 'half' > "$work/half"
elsewhere -T "$work/half"
sleep 1
ctl backup
name=$(newest)
elsewhere | cmp - "$work/one" || fail 'the damage stays'

step "a copy leaves the real server's store alone"
sql "UPDATE installation SET held_since = 1, held_reason = 'it is a test'"
sleep 1
ctl backup
copy=$(newest)
[ "$copy" != "$name" ]
if ctl backup list | has "$copy (off site)"; then fail 'the copy wrote off site'; fi
ctl backup list | has "$name (off site)"
sql "UPDATE installation SET held_since = NULL, held_reason = NULL"

step 'a machine that lost its own backups'
compose stop backup
in_backups 'rm -rf /backup/runs /backup/objects'
[ -z "$(newest)" ]
ctl backup fetch "$name"
trial "$name" || { cat "$work/report"; fail 'the copy from elsewhere is damaged'; }
compose up -d
server_ready

step 'an empty server on a new machine leaves the real backups alone'
off_site() { ctl backup list | sed -n 's/ (off site)$//p'; }
real=$(off_site)
sql "UPDATE workspace SET name = 'lost with the machine'"
docker network disconnect aulora_out aulora-test-store
docker network disconnect aulora_front "$relay"
compose --profile '*' down --volumes
sed -i 's/^BACKUP_RETENTION=.*/BACKUP_RETENTION=1/' "$site/.env"
# The backups too, because only they need the network that the store is in.
compose up -d server backup
mail_join
docker network connect --alias elsewhere aulora_out aulora-test-store
ctl install --yes > "$work/output"
proxy_ready
ctl backup
sleep 1
ctl backup
[ "$(sql "SELECT message FROM backup_runs ORDER BY requested_at DESC LIMIT 1")" = \
  'This server has no owner yet, so its backups stay here.' ]
[ "$(sql "SELECT count(*) FROM backup_runs WHERE trigger = 'scheduled'")" = 0 ]
[ "$(off_site)" = "$real" ] || { off_site; fail 'the real backups were touched'; }

step 'and gets everything back from there'
ctl backup fetch "$name"
ctl restore "$name" --replace
proxy_ready
[ "$(sql "SELECT count(*) FROM factors WHERE state = 'verified'")" = 1 ] || fail 'the owner is gone'
ctl backup
[ "$(off_site)" = "$real" ] || fail 'a held copy touched the real backups'
ctl go-live
server_ready
ctl backup
# Now it is the real server again, and keeps one.
[ "$(off_site)" = "$(newest)" ] || { off_site; fail 'retention does nothing off site'; }
last=$(newest)
compose stop backup
in_backups 'rm -rf /backup/runs /backup/objects'
ctl backup fetch "$last"
trial "$last" || { cat "$work/report"; fail 'retention took files that the last backup needs'; }
sed -i 's/^BACKUP_RETENTION=.*/BACKUP_RETENTION=7/' "$site/.env"
compose up -d
server_ready

step 'a disk that gets full in the middle of a dump'
aulora doctor > "$work/doctor" || true
has 'All backups here take' < "$work/doctor" || { cat "$work/doctor"; fail 'nobody says what they take'; }
cp "$site/.env" "$work/env.large"
mkdir "$work/small"
sudo mount -t tmpfs -o size=130m,uid=999,gid=999,mode=700 tmpfs "$work/small"
echo "BACKUP_PATH=$work/small" >> "$site/.env"
compose up -d backup
# Digests of random numbers, because pg_dump compresses.
as_role aulora_owner -c "CREATE TABLE ci_large AS
  SELECT sha256(random()::text::bytea) AS noise FROM generate_series(1, 5000000);
  GRANT SELECT ON ci_large TO aulora_backup;"
if ctl backup 2> "$work/errors"; then fail 'the dump fits, so this tests nothing'; fi
cat "$work/errors"
grep -q 'the disk with the backups is full' "$work/errors" || fail 'it hides the reason'
[ "$(sql "SELECT state FROM backup_runs ORDER BY requested_at DESC LIMIT 1")" = failed ]
left() { sudo find "$work/small" -type f | wc -l; }
[ "$(left)" = 0 ] || { sudo find "$work/small"; fail 'half a backup still fills the disk'; }
server_ready
# There is room again, so the next one succeeds without anybody's help.
as_role aulora_owner -c 'DROP TABLE ci_large'
ctl backup
trial "$(newest)" || { cat "$work/report"; fail 'the backup after it is damaged'; }
# So little that a backup isn't even begun.
sudo dd if=/dev/zero of="$work/small/other" bs=1M count=60 status=none
if ctl backup 2> "$work/errors"; then fail 'it began without enough room'; fi
grep -q "isn't enough room" "$work/errors" || { cat "$work/errors"; fail 'it failed otherwise'; }
cp "$work/env.large" "$site/.env"
compose up -d
server_ready
sudo umount "$work/small"
