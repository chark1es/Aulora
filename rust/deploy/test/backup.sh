#!/usr/bin/env bash
# Backups, damage, a trial, and the real thing. The features that store files
# come later, so this test brings a table and files of its own.
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"
api=http://localhost:8080

address() {
  docker inspect -f '{{(index .NetworkSettings.Networks "aulora_data").IPAddress}}' "$(compose ps -q minio)"
}
object() {
  curl -sS --aws-sigv4 'aws:amz:us-east-1:s3' --user "aulora:$(setting S3_SECRET_KEY)" "$@"
}
url() { echo "http://$(address):9000/aulora/$1"; }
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
  if grep -qF "$(setting $secret)" "$work/manifest"; then fail "the manifest holds $secret"; fi
done
[ "$(sql "SELECT one_disk FROM backup_runs WHERE name = '$name'")" = t ]
aulora doctor | has 'every copy is on the disk'

step 'a trial restore passes and leaves nothing behind'
trial "$name" || { cat "$work/report"; fail 'a good backup failed'; }
grep -q '1 stored files belong to nothing' "$work/report"
[ "$(DATABASE=postgres sql "SELECT count(*) FROM pg_database WHERE datname LIKE 'aulora\\_%'")" = 0 ]
[ "$(sql "SELECT check_passed FROM backup_runs WHERE name = '$name'")" = t ]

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

step 'the next backup heals it, unless the original is gone too'
ctl backup
trial "$(newest)" || fail 'the new backup is damaged too'
object -f -X DELETE "$(url files/two)"
if trial "$(newest)"; then :; else fail 'a backup depends on the live bucket'; fi
good=$(newest)
ctl backup
[ "$(sql "SELECT state FROM backup_runs WHERE name = '$(newest)'")" = incomplete ]
if trial "$(newest)"; then fail 'a missing file passed'; fi
grep -q 'no copy of the stored file files/two' "$work/report"

step 'an altered dump is never loaded'
bad=$(newest)
in_backups "printf x >> /backup/runs/$bad/postgres.dump"
if trial "$bad"; then fail 'an altered dump passed'; fi
grep -q 'the database dump is missing or altered' "$work/report"

step 'the real restore'
sql "UPDATE workspace SET name = 'after the backup'"
sql "INSERT INTO jobs (id, kind, payload, run_at, created_at) VALUES ('since', 'mail.send', '{}', 9e15, 0)"
ctl restore "$good" --replace
proxy_ready
[ "$(sql "SELECT name FROM workspace")" != 'after the backup' ]
[ "$(sql "SELECT count(*) FROM jobs WHERE id = 'since'")" = 0 ]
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
if ctl restore --undo; then fail 'it went back to nothing'; fi
server_ready
proxy_ready
aulora doctor > "$work/doctor" || true
if has 'files that people delete stay in the storage' < "$work/doctor"; then fail 'it still warns'; fi
ctl go-live
aulora test-mail owner@example.com

step 'a second copy somewhere else'
docker run -d --name aulora-test-store --network aulora_out --network-alias elsewhere \
  -e MINIO_ROOT_USER=elsewhere -e MINIO_ROOT_PASSWORD=elsewhere-secret \
  sourcemation/minio@sha256:538065d2dd0ef360fe3f22f25d2384e6bae9075b6d2603cb5587193bd73e6276 server /data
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
[ "$(ctl backup list | grep -vc 'off site')" -le 2 ] || fail 'old backups stay'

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
