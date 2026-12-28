# shellcheck shell=bash
# Shared by the tests of the real stack. Every value here is synthetic and
# lives in containers of one CI job.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=${WORK:?the folder of this run}
share=${SHARE:?what the build job handed on}
ctl=$share/auloractl
site=$work/site
relay=aulora-test-mail

# shellcheck source=wait.sh
. "$here/wait.sh"

current='the beginning'
step() {
  current=$*
  printf '\n=== %s\n' "$*"
}

# Says where and why a script stops, also inside a function. The command is
# printed as it is written, so no secret is in it. The workflow shows the logs.
stopped() {
  local status=$1 command=$2 depth
  # What fails in a subshell fails out here too, if it matters. A part is one itself.
  if ((BASH_SUBSHELL > level)); then return; fi
  printf 'FAILED in "%s", exit code %s: %s\n' "$current" "$status" "$command" >&2
  for ((depth = 1; depth < ${#FUNCNAME[@]}; depth++)); do
    printf '  at %s line %s\n' "$(basename "${BASH_SOURCE[depth]}")" "${BASH_LINENO[depth - 1]}" >&2
  done
}
set -o errtrace
level=0
trap 'stopped "$?" "$BASH_COMMAND"' ERR

# What failed in a part. The script goes to its end and then says 9, so that the
# workflow can go on with the next script. Anything else ends it at once.
failed=()
finish() {
  local status=$1
  trap - EXIT
  if ((${#failed[@]})); then
    printf 'FAILED in "%s"\n' "${failed[@]}" >&2
    if [ "$status" = 0 ]; then status=9; fi
  fi
  exit "$status"
}
trap 'finish "$?"' EXIT

# part <title> <function>: a step that no other one needs. If it fails, this notes it,
# shows the logs, and brings back the settings from before it. The function runs in a
# shell of its own, so it can't leave variables behind.
part() {
  local status title=$1 override=$site/compose.override.yaml
  shift
  step "$title"
  cp "$site/.env" "$work/part.env"
  if [ -e "$override" ]; then cp "$override" "$work/part.override"; else : > "$work/part.override"; fi
  # Neither `if` nor `||` may stand around it: then `set -e` wouldn't count inside.
  trap - ERR
  set +e
  (
    level=$BASH_SUBSHELL
    trap 'stopped "$?" "$BASH_COMMAND"' ERR
    set -e
    "$@"
  )
  status=$?
  set -e
  trap 'stopped "$?" "$BASH_COMMAND"' ERR
  if [ "$status" = 0 ]; then return; fi
  failed+=("$title")
  echo "::group::The logs after \"$title\" failed"
  compose --profile '*' ps -a || true
  compose --profile '*' logs --no-color --tail=60 || true
  echo '::endgroup::'
  cp "$work/part.env" "$site/.env"
  if [ -s "$work/part.override" ]; then
    cp "$work/part.override" "$override"
  elif [ -e "$override" ]; then
    mv "$override" "$work/left.override"
  fi
  settle
}
# Until everything runs with those settings again. A script may ask for more.
settle() {
  compose up -d
  server_ready
  proxy_ready
}

fail() {
  printf 'FAILED: %s\n' "$*" >&2
  exit 1
}
ctl() { "$ctl" "$@" --dir "$site"; }
compose() { (cd "$site" && docker compose "$@"); }
aulora() { compose exec -T server /aulora "$@"; }
operator() { compose run --rm -T operator "$@"; }
setting() { sed -n "s/^$1=//p" "$site/.env" | tr -d "'\""; }

# psql as one of the three roles, inside the database's network.
as_role() {
  local role=$1 password
  shift
  case $role in
    postgres) password=$(setting POSTGRES_PASSWORD) ;;
    aulora_owner) password=$(setting AULORA_DB_OWNER_PASSWORD) ;;
    aulora_server) password=$(setting AULORA_DB_SERVER_PASSWORD) ;;
    aulora_backup) password=$(setting AULORA_DB_BACKUP_PASSWORD) ;;
  esac
  compose exec -T -e PGPASSWORD="$password" postgres \
    psql -h 127.0.0.1 -U "$role" -d "${DATABASE:-aulora}" -v ON_ERROR_STOP=1 -v VERBOSITY=verbose -qAt "$@"
}
sql() { as_role postgres -c "$1"; }

# A statement that Postgres must refuse for want of rights, and nothing else.
refused() {
  local role=$1 statement=$2 output
  if output=$(as_role "$role" -c "$statement" 2>&1); then
    fail "$role was allowed to: $statement"
  fi
  grep -q '42501' <<<"$output" || fail "$role: $statement failed for another reason: $output"
}

# Like `grep -q`, and reads to the end, so that nothing before it in the pipe
# fails because it left early.
has() { grep "$@" > /dev/null; }
get() { curl -sS --max-time 20 "$@"; }
status() { get -o /dev/null -w '%{http_code}' "$@"; }

# The bucket itself, past the server: `object <curl options> "$(url <key>)"`.
address() {
  docker inspect -f '{{(index .NetworkSettings.Networks "aulora_data").IPAddress}}' "$(compose ps -q minio)"
}
object() {
  curl -sS --aws-sigv4 'aws:amz:us-east-1:s3' --user "aulora:$(setting S3_SECRET_KEY)" "$@"
}
url() { echo "http://$(address):9000/aulora/$1"; }

# Puts one of the signed releases where the installation looks for news.
announce() {
  cp "$share/$1.json" "$work/release.json"
  cp "$share/$1.json.sig" "$work/release.json.sig"
}

# A relay that keeps what it gets. The server reaches it by name, because it
# joins the network that the server is in.
mail_start() {
  docker run -d --name "$relay" \
    axllent/mailpit:v1.27.0@sha256:fb84cfb1c3a33007cfdee8ba5a77b8c6c894de5b1a368372ddc5c965cf5c0b6d
  wait_for_container "$relay" docker exec "$relay" nc -z 127.0.0.1 1025
  wait_for_container "$relay" mail_count
}
mail_join() { docker network connect --alias mail aulora_front "$relay" 2>/dev/null || true; }
mail_count() {
  docker exec "$relay" wget -qO- http://127.0.0.1:8025/api/v1/messages |
    python3 -I -c 'import json, sys; print(json.load(sys.stdin)["total"])'
}

# The proxy starts last, and nothing waits for it. Any answer will do.
proxy_ready() { wait_for 60 'the proxy' get -o /dev/null http://localhost:8080/; }
# What Docker thinks, and what its health check asks.
proxy_healthy() {
  [ "$(docker inspect -f '{{.State.Health.Status}}' "$(compose ps -q proxy)")" = healthy ]
}
proxy_asks_itself() { compose exec -T proxy curl -fsS -m 4 -o /dev/null -K /tmp/aulora/health; }
server_ready() { wait_for 180 'the server' aulora health; }

# well <pattern>: the doctor finds nothing broken and says this. broken <pattern>: it finds
# something broken and says this. What was started a moment ago may still need one, so both
# ask again for a while. The answer is in $work/doctor.
doctor_says() {
  local status=0
  aulora doctor > "$work/doctor" 2>&1 || status=1
  [ "$status" = "$1" ] && grep -q -- "$2" "$work/doctor"
}
well() { wait_for 40 "a doctor who says: $1" doctor_says 0 "$1" || { cat "$work/doctor"; return 1; }; }
broken() { wait_for 40 "a doctor who says: $1" doctor_says 1 "$1" || { cat "$work/doctor"; return 1; }; }

# The server notes when the watcher last asked.
heard() { sql "SELECT coalesce(max(seen_at), 0) FROM host_updates"; }
heard_since() { [ "$(heard)" -gt "$1" ]; }

answers() {
  cat <<ANSWERS
AULORA_SITE_URL=${SITE_URL:-http://localhost:8080}
WORKSPACE_NAME='Test team'
OWNER_EMAIL=owner@example.com
AULORA_EMAIL_FROM='Aulora <aulora@example.com>'
SMTP_HOST=mail
SMTP_PORT=1025
SMTP_TLS=none
AULORA_RELEASE_PUBLIC_KEY=$(cat "$share/public-key")
AULORA_UPDATE_MANIFEST_URL=file://$work/release.json
ANSWERS
}

# Answers in $work/answers become a running installation, more options for the
# installer follow. The relay can only join once the first start made the network.
# shellcheck disable=SC2120
clean_install() {
  announce first
  mail_start
  ctl install --yes --no-start --answers "$work/answers" "$@"
  compose up -d server
  mail_join
  ctl install --yes | tee "$work/output"
  proxy_ready
}
setup_token() { sed -n 's/^    \([^ ]\{20,\}\)$/\1/p' "$work/output"; }
