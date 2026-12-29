#!/usr/bin/env bash
# The database and the storage are on another machine, here behind the address of this one. The
# network of the bundled ones leads nowhere else. Nothing stays behind, so that another test can
# follow on this machine.
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"
api=http://localhost:8080
site=$work/outside
there=$(hostname -I | cut -d' ' -f1)
word=synthetic

step 'a database and a storage somewhere else'
docker run -d --name outside-database -p "$there:55433:5432" -e POSTGRES_PASSWORD=$word \
  postgres:17.12@sha256:00bac32e99d4924150fa2a55aa5ae7ef0cea493b04f9484af55219ca20152a57
docker run -d --name outside-storage -p "$there:59000:9000" -e MINIO_ROOT_USER=outside -e MINIO_ROOT_PASSWORD=$word \
  sourcemation/minio@sha256:49161f4220ddb9326484ec86f167b61cacb16b7e7cb5293da2ebc0a4bfef6982 server /data
wait_for_container outside-database docker exec outside-database pg_isready -h 127.0.0.1 -U postgres
# As in the Compose file: it listens before it can store anything.
wait_for_container outside-storage curl -fsS --max-time 5 "http://$there:59000/minio/health/cluster"

step 'a clean installation that uses them'
answers > "$work/answers"
# address <role> <database>
address() { echo "postgres://$1:$word@$there:55433/$2"; }
cat >> "$work/answers" <<SETTINGS
AULORA_ADMIN_DATABASE_URL=$(address postgres postgres)
AULORA_MIGRATION_DATABASE_URL=$(address aulora_owner aulora)
DATABASE_URL=$(address aulora_server aulora)
AULORA_BACKUP_DATABASE_URL=$(address aulora_backup aulora)
S3_ENDPOINT_URL=http://$there:59000
S3_ACCESS_KEY=outside
S3_SECRET_KEY=$word
BACKUP_ENABLED=false
SETTINGS
clean_install
python3 -I "$here/owner.py" $api "$(setup_token)" > /dev/null
outside() { docker exec outside-database psql -U postgres -d aulora -v ON_ERROR_STOP=1 -qAt -c "$1"; }
[ "$(outside 'SELECT count(*) FROM accounts')" = 1 ] || fail 'the owner is somewhere else'
[ "$(DATABASE=postgres sql "SELECT count(*) FROM pg_database WHERE datname = 'aulora'")" = 0 ] ||
  fail 'the bundled database has one too'

step 'a backup of them, and its trial'
made=$(ctl backup | tail -n 1)
operator restore "$made" > "$work/report" || { cat "$work/report"; fail 'the trial'; }
aulora doctor > "$work/doctor" || { cat "$work/doctor"; fail 'the doctor finds something broken'; }

step 'nothing stays behind'
docker rm --force "$relay" outside-database outside-storage
compose --profile '*' down --volumes
