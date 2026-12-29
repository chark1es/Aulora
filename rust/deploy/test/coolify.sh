#!/usr/bin/env bash
# compose.coolify.yaml with the real images, started as Coolify does it: without profiles,
# with passwords that it makes up, and with a proxy of its own in front. Coolify itself isn't
# here, so docs/rust-redesign/first-server-checks.md has what a person has to look at there.
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"
from=${FROM:?} to=${TO:?}
api=http://localhost:8080
# Coolify names the project and its folder after the application.
site=$work/coolify/aulora

# Coolify has other names for these.
setting() {
  local name=$1
  case $name in
    POSTGRES_PASSWORD) name=SERVICE_PASSWORD_64_POSTGRES ;;
    S3_SECRET_KEY) name=SERVICE_PASSWORD_64_STORAGE ;;
  esac
  sed -n "s/^$name=//p" "$site/.env" | tr -d "'\""
}
version() { get "$api/v2/config" | python3 -I -c 'import json, sys; print(json.load(sys.stdin)["version"])'; }
name() { sql "SELECT name FROM workspace"; }
client() { python3 -I "$here/client.py" $api "$@"; }
# release <name>: what a person copies from there, or the server sends to Coolify.
release() {
  announce "$1"
  AULORA_RELEASE_PUBLIC_KEY=$(cat "$share/public-key") "$ctl" release show \
    --url "file://$work/release.json" > "$work/named"
  [ "$(grep -c '^AULORA_\(VERSION\|[A-Z]*_IMAGE\)=' "$work/named")" = 6 ] || { cat "$work/named"; fail 'it names no release'; }
  sed -i '/^AULORA_VERSION=/d; /^AULORA_[A-Z]*_IMAGE=/d' "$site/.env"
  cat "$work/named" >> "$site/.env"
}

step 'the settings that the head of the file asks for'
mkdir -p "$site"
cp "$here/../compose.coolify.yaml" "$site/docker-compose.yaml"
{
  echo "AULORA_SITE_URL=$api"
  echo "AULORA_EMAIL_FROM='Aulora <aulora@example.com>'"
  printf 'SMTP_HOST=mail\nSMTP_PORT=1025\nSMTP_TLS=none\n'
  echo "AULORA_ENCRYPTION_KEY=$(openssl rand -base64 32)"
  "$ctl" push-keys
  for password in POSTGRES DBOWNER DBSERVER DBBACKUP STORAGE LIVEKIT TURN; do
    echo "SERVICE_PASSWORD_64_$password=$(openssl rand -hex 32)"
  done
} > "$site/.env"
release first
# Instead of Coolify's proxy, which reaches the service inside one of its networks.
printf 'services: {proxy: {ports: ["127.0.0.1:8080:8080"]}}\n' > "$site/docker-compose.override.yaml"

step 'one deployment starts everything'
mail_start
compose up -d
mail_join
server_ready
proxy_ready
[ "$(version)" = "$from" ]
for service in postgres minio server proxy backup livekit coturn; do
  [ -n "$(compose ps --status running -q "$service")" ] || fail "$service doesn't run"
done
for service in transcriber push-relay operator; do
  [ -z "$(compose ps -q "$service")" ] || fail "$service runs without being asked for"
done
compose logs --no-color livekit | has 'add this line to the variables in Coolify'

step 'the first owner and the test mail'
token=$(aulora setup-token | tail -n 1)
session=$(python3 -I "$here/owner.py" $api "$token")
[ "$(client alive "$session")" = owner@example.com ]
aulora test-mail owner@example.com
[ "$(mail_count)" -ge 1 ] || fail 'the test mail did not arrive'
aulora doctor > "$work/doctor" || true
if grep -q '^BROKEN' "$work/doctor"; then cat "$work/doctor"; fail 'the doctor finds something broken'; fi

step 'the same deployment once more loses nothing'
sql "UPDATE workspace SET name = 'before the update'"
compose down
compose up -d
server_ready
proxy_ready
client alive "$session" || fail 'the session is gone'
[ "$(name)" = 'before the update' ]

step 'a backup from the app, and the next version'
client backup "$session"
backup=$(operator backup list | tail -n 1)
operator restore "$backup" > "$work/report" || { cat "$work/report"; fail 'its backup is not whole'; }
# As the server asks for it before an update. Retention leaves it alone, also if it keeps one.
echo BACKUP_RETENTION=1 >> "$site/.env"
compose up -d backup
is_made() { [ "$(sql "SELECT state FROM backup_runs WHERE id = '$1'")" = succeeded ]; }
# before_update <id>: prints the name of the backup.
before_update() {
  sleep 1
  sql "INSERT INTO backup_runs (id, trigger, state, requested_at)
    VALUES ('$1', 'update', 'requested', (extract(epoch FROM now()) * 1000)::bigint)"
  wait_for 120 'the backup of the update' is_made "$1"
  sql "SELECT name FROM backup_runs WHERE id = '$1'"
}
# The server says so when it is the new version.
proved() { sql "UPDATE backup_runs SET accepted_at = requested_at WHERE id = '$1'"; }
# kept <name>...: after two more backups exactly these are left, and the newest.
kept() {
  local name
  for _ in 1 2; do
    sleep 1
    client backup "$session"
  done
  operator backup list > "$work/listed"
  for name in "$@"; do
    grep -qx "$name" "$work/listed" || { cat "$work/listed"; fail "the way back $name is gone"; }
  done
  [ "$(wc -l < "$work/listed")" = $(($# + 1)) ] || { cat "$work/listed"; fail 'retention kept others'; }
}
earlier=$(before_update earlier)
proved earlier
# The next update may still fail, and then the one before is the only way back.
backup=$(before_update ci)
kept "$earlier" "$backup"
release next
compose up -d
server_ready
proxy_ready
[ "$(version)" = "$to" ]
[ "$(sql "SELECT to_regclass('rehearsal') IS NOT NULL")" = t ] || fail 'the migration did not run'
[ "$(name)" = 'before the update' ]
client alive "$session" || fail 'the update ended sessions'
[ "$(sql 'SELECT trial_since IS NULL FROM installation')" = t ] || fail 'nobody there could end a trial'
proved ci
# The service looks every five seconds.
sleep 8
kept "$backup"

step 'the guide finds the folder without knowing it'
project=$(docker ps -a --filter label=com.docker.compose.service=server \
  --format '{{.Label "com.docker.compose.project"}}')
[ "$project" = aulora ]
# In the guide it looks through the whole machine.
found=$(find "$work" -path "*/$project/docker-compose.yaml")
[ "$found" = "$site/docker-compose.yaml" ] || fail "it finds $found"

step 'the old version refuses the new database, and does no harm'
sql "UPDATE workspace SET name = 'written since'"
compose stop server backup
release first
if compose up -d > "$work/output" 2>&1; then cat "$work/output"; fail 'it started on a newer database'; fi
compose logs --no-color setup | has 'newer' || { compose logs --no-color setup; fail 'it does not say why'; }
[ "$(name)" = 'written since' ]
release next
compose up -d
server_ready

step 'the way back, as the guide has it'
older=$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1]))["images"]["tools"])' "$share/first.json")
[ "$older" != "$(setting AULORA_TOOLS_IMAGE)" ]
compose stop server backup
AULORA_TOOLS_IMAGE=$older operator restore "$backup" --replace
release first
compose up -d
server_ready
proxy_ready
[ "$(version)" = "$from" ]
[ "$(name)" = 'before the update' ]
if client alive "$session"; then fail 'an old session works again'; fi
before=$(mail_count)
if aulora test-mail owner@example.com; then fail 'the restored server sent mail'; fi
[ "$(mail_count)" = "$before" ]
aulora go-live
compose restart server
server_ready
aulora test-mail owner@example.com
operator restore forget

step 'nothing stays behind'
docker rm --force "$relay"
compose --profile '*' down --volumes
