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

step 'what is wrong is said before anything is downloaded'
refuses() {
  local says=$1
  shift
  if ctl install --yes --answers "$work/answers" "$@" 2> "$work/errors"; then fail "it accepted: $*"; fi
  grep -q -- "$says" "$work/errors" || { cat "$work/errors"; fail "it says something else about: $*"; }
  [ ! -e "$site/.env" ] || fail "it wrote settings in spite of: $*"
}
refuses 'AULORA_EMAIL_FROM: the sender must look like' --set AULORA_EMAIL_FROM=Aulora
refuses 'SMTP_HOST: that must be the name of a mail server' --set SMTP_HOST=https://smtp.example.com
refuses 'OWNER_EMAIL is missing' --set OWNER_EMAIL=
python3 -I -m http.server --bind 127.0.0.1 18099 > /dev/null 2>&1 &
other=$!
wait_for 20 'another program' get -o /dev/null http://127.0.0.1:18099/
refuses 'another program listens at 127.0.0.1:18099' --set AULORA_HTTP_BIND=127.0.0.1:18099
kill "$other"
docker volume create --label com.docker.compose.project=aulora aulora_left > /dev/null
refuses 'the data of an earlier installation called aulora' --set WORKSPACE_NAME=x
docker volume rm aulora_left > /dev/null
if (cd "$work" && "$ctl" check --dir nowhere) 2> "$work/errors"; then fail 'it checked nothing'; fi
grep -q "there is no installation in $work/nowhere" "$work/errors"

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

step 'a server that nobody gets to says so at its end'
printf '127.0.0.1 nowhere.example.com\n' | sudo tee -a /etc/hosts > /dev/null
cp "$site/.env" "$work/env.local"
ctl install --yes --no-start --set AULORA_SITE_URL=https://nowhere.example.com > /dev/null
# Only what the installer says about the address, and nothing starts with it.
if ctl check > "$work/output" 2>&1; then fail 'an address that leads nowhere is fine'; fi
grep -q 'BROKEN .*nowhere.example.com.*can.t be reached' "$work/output" || { cat "$work/output"; fail 'it hides that'; }
cp "$work/env.local" "$site/.env"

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
  v2/../transcription/ingest transcribe/admin/model transcribe/health transcribe/ws/ transcribe/ \
  %74ranscribe/admin/model transcribe//admin/model transcribe/ws/../admin/model transcribe/WS; do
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
# Each feature's addresses reach the server, whose answers are never the client's page.
# The test of settings.rs compares all of them, and this shows that nginx agrees.
for path in oauth/github oauth/google/calendar oauth/google/picker oauth/github/app \
  bots/v1/api/query bots/token api/webhooks/a/b api/mcp api/auth/callback/github \
  v2/connections/go v2/github/webhook v2/calendar/notify v2/files/content/x v2/guest/preview \
  .well-known/aulora-v2.json .well-known/aulora.json; do
  if get "http://localhost:8080/$path" | has 'src="/assets/app-boot\.'; then
    fail "/$path shows the client"
  fi
done
# The address of a webhook has a secret, which is in no log, also not if something is wrong.
hook=http://localhost:8080/api/webhooks/synthetic
get -o /dev/null -X POST -d '{}' "$hook/never-in-a-log"
head -c 300000 /dev/zero > "$work/large"
# The server may answer before it has read all of it.
get -o /dev/null -X POST --data-binary "@$work/large" "$hook/never-in-a-log/large" || true
compose stop server
[ "$(status -X POST -d '{}' "$hook/never-in-a-log")" = 503 ]
compose start server
server_ready
compose logs --no-color proxy > "$work/proxy.log"
[ "$(grep -c '"POST /api/webhooks/synthetic/\.\.\."' "$work/proxy.log")" = 3 ] ||
  { grep webhooks "$work/proxy.log"; fail 'the log lacks the requests'; }
if grep -q never-in-a-log "$work/proxy.log"; then fail 'the log has the secret of a webhook'; fi
# And these are the client's own.
for path in '' invite/code reset auth/return; do
  get "http://localhost:8080/$path" | has 'src="/assets/app-boot\.' || fail "/$path isn't the client"
done

# Links of guests, as 2.0 and 1.x write them. A browser keeps the code to itself.
for path in call/guest call/guest/ 'call/guest?from=mail'; do
  get -D "$work/headers" "http://localhost:8080/$path" > "$work/page"
  grep -q '<title>Join a call' "$work/page" || fail "/$path isn't the page for guests"
  grep -q 'src="/assets/guest-boot\.' "$work/page" || fail "/$path starts no program"
  if grep -q '/assets/app' "$work/page"; then fail "/$path shows the client"; fi
  for header in 'cache-control: no-store' 'referrer-policy: no-referrer' 'content-type: text/html' \
    "content-security-policy: default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self';"; do
    [ "$(grep -ci "^$header" "$work/headers")" = 1 ] || { cat "$work/headers"; fail "/$path lacks $header"; }
  done
  if grep -i '^content-security-policy' "$work/headers" | has "unsafe-inline\|http"; then
    fail 'the policy for guests is loose'
  fi
done
[ "$(status http://localhost:8080/guest.html)" = 404 ] || fail 'the page for guests has an address with other headers'
# Without a session the server itself says 401, so the upgrade reached it.
upgrade=(-H 'Connection: Upgrade' -H 'Upgrade: websocket' -H 'Sec-WebSocket-Version: 13' -H 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==')
[ "$(status --http1.1 "${upgrade[@]}" http://localhost:8080/v2/sync)" = 401 ]

step 'the first owner, and a WebSocket through the proxy'
python3 -I "$here/owner.py" http://localhost:8080 "$token" > "$work/session"
python3 -I "$here/live.py" localhost 8080 "$(cat "$work/session")"
get http://localhost:8080/v2/setup | has '"complete":true'

step 'only the page that registers a GitHub App may send a form to GitHub'
policies() { get -D - -o /dev/null "$1" | tr -d '\r' | grep -i '^content-security-policy:'; }
started=$(get -X POST -H "Authorization: Bearer $(cat "$work/session")" -H 'content-type: application/json' \
  -d '{"organization":null,"returnTo":"web","tx":"0123456789abcdefghijkl"}' \
  http://localhost:8080/v2/connections/github-app/start)
page=$(python3 -I -c 'import json, sys; print(json.load(sys.stdin)["url"])' <<<"$started")
get -D "$work/page.headers" -o "$work/page" "$page"
grep -q '<form method="post" action="https://github.com/settings/apps/new' "$work/page"
# A browser applies every policy that it gets, so each has to allow it.
tr -d '\r' < "$work/page.headers" | grep -i '^content-security-policy:' > "$work/policies"
[ -s "$work/policies" ]
if grep -vq "form-action https://github.com;" "$work/policies"; then fail 'a policy stops the form'; fi
# Its style is allowed by its digest, and nothing else inside the page is.
style=$(python3 -I -c 'import base64, hashlib, re, sys
found = re.search("<style>(.*?)</style>", open(sys.argv[1]).read(), re.S)[1]
print(base64.b64encode(hashlib.sha256(found.encode()).digest()).decode())' "$work/page")
if grep -vqF "style-src 'sha256-$style';" "$work/policies"; then fail 'the page has lost its style'; fi
if grep -q unsafe-inline "$work/policies"; then fail 'the page allows any style'; fi
for header in 'referrer-policy: strict-origin' 'x-frame-options: DENY'; do
  [ "$(tr -d '\r' < "$work/page.headers" | grep -cix "$header")" = 1 ] || fail "the page needs $header, once"
done
rm -f -- "$work/page" "$work/page.headers"
for path in '' v2/config v2/connections/github-app/start v2/connections/github-app/go/ v2/connections/go oauth/github; do
  policies "http://localhost:8080/$path" > "$work/policies"
  grep -q "form-action 'none'" "$work/policies" || fail "/$path has no policy for forms"
  if grep -q 'github' "$work/policies"; then fail "/$path may send forms to GitHub"; fi
done

step 'the web client in the image is whole, packed, and gets the headers that it asks for'
docker cp "$(compose ps -q proxy):/srv" "$work/image"
python3 -I "$here/web.py" http://localhost:8080 "$work/image/aulora"
docker cp "$(compose ps -q proxy):/licenses/web-client.txt" "$work/web-client.txt"
for name in 'DM Sans' 'Space Grotesk' leptos; do
  grep -q "^$name" "$work/web-client.txt" || fail "the licences of the client lack $name"
done

step 'the images say what they contain, and where its source is'
for service in proxy server; do
  docker cp "$(compose ps -q "$service"):/licenses/system" "$work/$service-system"
  grep "^What aulora-$service contains" "$work/$service-system/packages.txt" > /dev/null || fail "$service has no list"
  [ -s "$work/$service-system/source-offer.txt" ] || fail "$service has no offer of the source"
  [ -s "$work/$service-system/common/GPL-2" ] || fail "$service has no text of the GPL"
  # The places that begin with / are in the image itself, and the build has looked there. What
  # is in the public domain has no place, but words without a / instead.
  sed -n 's|^  text:    \([a-z][a-z]*/[^ ]*\)$|\1|p' "$work/$service-system/packages.txt" | sort -u > "$work/texts"
  while read -r text; do
    [ -s "$work/$service-system/$text" ] || fail "$service lacks the licence $text"
  done < "$work/texts"
done
grep '^  text:    alpine/' "$work/proxy-system/packages.txt" > /dev/null || fail 'no text of a package of Alpine was looked for'
grep '^busybox ' "$work/proxy-system/packages.txt" > /dev/null || fail 'BusyBox is not on the list'
grep '^libc6 ' "$work/server-system/packages.txt" > /dev/null || fail "Debian's C library is not on the list"

step 'after an update an old tab still gets its files'
# Two versions, by the real bundler and with next to nothing in them.
client() {
  printf 'services: {proxy: {volumes: ["%s:/srv/aulora:ro"]}}\n' "$WEB/$1" > "$site/compose.override.yaml"
  compose up -d proxy
  wait_for 60 "the $1 client" eval 'get http://localhost:8080/ | cmp -s - "$WEB/'"$1"'/index.html"'
}
: "${WEB:?the bundles of the quick job}"
client first
python3 -I "$here/web.py" http://localhost:8080 "$WEB/first"
client next
python3 -I "$here/web.py" http://localhost:8080 "$WEB/next" "$WEB/first" "$work/image/aulora"
rm -f -- "$site/compose.override.yaml"
compose up -d proxy
proxy_ready
# The way back is an update like any other.
python3 -I "$here/web.py" http://localhost:8080 "$work/image/aulora" "$WEB/next" "$WEB/first"

step 'uploads over the limit stop at the proxy'
truncate -s 105000000 "$work/large"
[ "$(status -X POST --data-binary @"$work/large" http://localhost:8080/v2/command || true)" = 413 ]
rm -f -- "$work/large"

step 'a second run keeps every setting'
cp "$site/.env" "$work/before"
ctl install --yes
cmp "$site/.env" "$work/before"
# The answers that made it leave these to the installer, and by now they are there.
# An empty line for the last one would leave a restore without an administrator of Postgres.
for name in AULORA_ENCRYPTION_KEY POSTGRES_PASSWORD S3_SECRET_KEY AULORA_ADMIN_DATABASE_URL; do
  echo "$name=" >> "$work/answers"
done
ctl install --yes --answers "$work/answers"
cmp "$site/.env" "$work/before" || fail 'an empty answer replaced a key'
if ctl install --yes --set AULORA_ENCRYPTION_KEY="$(openssl rand -base64 32)" 2> "$work/errors"; then
  fail 'it put another root key over the one of the data'
fi
grep -q 'another AULORA_ENCRYPTION_KEY than' "$work/errors" || { cat "$work/errors"; fail 'it failed otherwise'; }
cmp "$site/.env" "$work/before"

step 'a repair never reaches another installation'
if ctl install --yes --set COMPOSE_PROJECT_NAME=another 2> "$work/errors"; then fail 'it became another one'; fi
grep -q 'the answers call this installation another' "$work/errors" || { cat "$work/errors"; fail 'it failed otherwise'; }
cmp "$site/.env" "$work/before"
# The settings of one in another folder, under the name of the one that runs here.
mkdir "$work/twin"
sed 's/^POSTGRES_PASSWORD=.*/POSTGRES_PASSWORD=another/' "$work/before" > "$work/twin/.env"
if "$ctl" install --yes --dir "$work/twin" 2> "$work/errors"; then fail 'it took the containers of another one'; fi
grep -q 'belong to the installation in' "$work/errors" || { cat "$work/errors"; fail 'it failed otherwise'; }
[ "$(sql 'SELECT 1')" = 1 ] || fail 'the password of the other one is in place'

step 'changed settings reach exactly what needs them'
named() { sed -n 's/^warning *changed settings: .*: \(.*\)\. Run.*/\1/p' "$work/check"; }
looks() { ctl check > "$work/check" || { cat "$work/check"; fail 'something is broken'; }; }
looks
[ -z "$(named)" ] || fail "they are called old in a fresh installation: $(named)"
before=$(compose ps -q proxy postgres minio | sort)
echo SEND_RATE_LIMIT=25 >> "$site/.env"
looks
[ "$(named)" = server ] || fail "expected the server: $(named)"
# It keeps what it was made with.
compose restart server
server_ready
looks
[ "$(named)" = server ]
ctl install --yes
looks
[ -z "$(named)" ]
[ "$(compose ps -q proxy postgres minio | sort)" = "$before" ] || fail 'others were started again'

step 'and so do new passwords, also those that a service reads only once'
for name in POSTGRES_PASSWORD AULORA_DB_OWNER_PASSWORD AULORA_DB_SERVER_PASSWORD \
  AULORA_DB_BACKUP_PASSWORD S3_SECRET_KEY; do
  sed -i "s/^$name=.*/$name=$(openssl rand -hex 32)/" "$site/.env"
done
ctl install --yes
proxy_ready
ctl backup

step 'a model on this machine writes summaries once the operator lists it'
python3 -I "$here/model.py" 18080 synthetic-key > "$work/model" &
model=$!
wait_for 10 'the model' grep -q listening "$work/model"
session=$(cat "$work/session")
address=http://host.docker.internal:18080/v1
try_model() { python3 -I "$here/client.py" http://localhost:8080 try-summaries "$session" "$address" synthetic-key; }
python3 -I "$here/client.py" http://localhost:8080 addon "$session" transcription on
if try_model 2> "$work/errors"; then fail 'an address inside was allowed to everybody'; fi
grep -q SUMMARY_ALLOWED_HOSTS "$work/errors" || { cat "$work/errors"; fail 'it was refused for another reason'; }
echo SUMMARY_ALLOWED_HOSTS=host.docker.internal:18080 >> "$site/.env"
ctl install --yes
proxy_ready
try_model
grep -qx asked "$work/model" || fail 'the model was never asked'
# The import from 1.x runs as the operator, and says whether the entry is missing.
compose --profile operator config --format json |
  python3 -I -c 'import json, sys; print(json.load(sys.stdin)["services"]["operator"]["environment"]["SUMMARY_ALLOWED_HOSTS"])' |
  has -x host.docker.internal:18080
aulora doctor > "$work/doctor" || { cat "$work/doctor"; fail 'the addon broke something'; }
grep 'transcripts: .*auloractl transcriber on' "$work/doctor"
python3 -I "$here/client.py" http://localhost:8080 addon "$session" transcription off
aulora doctor | has '^off *transcripts: '
kill "$model"

step 'images that somebody brought here are used, and nobody looks for them elsewhere'
cp "$site/.env" "$work/env.released"
for image in server tools proxy; do
  docker tag "$(setting "AULORA_${image^^}_IMAGE")" "aulora-$image:brought"
done
ctl install --yes --local-images brought
[ "$(setting AULORA_SERVER_IMAGE)" = aulora-server:brought ]
ctl install --yes
proxy_ready
[ "$(status http://localhost:8080/health/ready)" = 200 ]
cp "$work/env.released" "$site/.env"
settle

step 'the doctor'
aulora doctor || fail 'something is broken in a fresh installation'
aulora jobs
ctl check | tee "$work/check"
grep -q '^ok *public address' "$work/check"
