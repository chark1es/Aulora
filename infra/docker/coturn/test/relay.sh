#!/usr/bin/env bash
# Lets two relayed callers talk through the coturn service of the Compose file,
# with coturn's own test client. First with the settings of release 1.9.1, which
# refuse that, so this is known to notice the fault.
#
#   relay.sh
#
# Needs Docker with Compose and the relay's ports. No call is made and nothing
# leaves this machine: the external address is one reserved for documentation.
# Its two Compose files and logs stay in a new temporary directory.
set -euo pipefail

SOURCE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
export COMPOSE_PROJECT_NAME="aulora-relay-$$"
export TURN_SECRET=synthetic-relay-secret TURN_EXTERNAL_IP=203.0.113.10
WORK="$(mktemp -d)"
FILE=new.yml

compose() {
  docker compose --project-directory "$SOURCE" -f "$WORK/$FILE" --profile turn "$@" 2> "$WORK/log"
}
bad() {
  printf 'NOT OK: %s\n--- client\n' "$*" >&2
  tail -n 30 "$WORK/client" >&2 || true
  compose logs --no-color --tail=30 coturn >&2 || true
  exit 1
}
trap 'compose down --volumes > /dev/null || true' EXIT

cp "$SOURCE/docker-compose.yml" "$WORK/new.yml"
grep -v -- '--allowed-peer-ip=' "$WORK/new.yml" > "$WORK/1.9.1.yml"

address() { docker inspect --format '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$1"; }

# Starts the relay of one Compose file.
start() {
  FILE="$1"
  compose up -d --force-recreate --no-deps coturn > /dev/null || { cat "$WORK/log" >&2; exit 1; }
  relay="$(compose ps -q coturn)"
}

# Runs coturn's client next to the relay until the relay answers it.
client() {
  for _ in $(seq 10); do
    if docker run --rm --network "container:$relay" --entrypoint timeout \
      coturn/coturn:4.18.0-r0 30 turnutils_uclient -c -n 20 \
      -u caller -W "$TURN_SECRET" "$@" "$(address "$relay")" > "$WORK/client" 2>&1; then
      return 0
    fi
    ! grep -q 'error 403' "$WORK/client" || return 1
    sleep 2
  done
  return 1
}

printf '== two relayed callers, settings of 1.9.1\n'
start 1.9.1.yml
if client -y; then
  bad "1.9.1 carried the call; this test no longer shows the fault"
fi
grep 'error 403' "$WORK/client" || bad "it failed for another reason"
compose logs --no-color coturn > "$WORK/relay"
grep -m 1 'denied in the range' "$WORK/relay" || bad "the relay names no denied range"
printf 'ok: refused, as in 1.9.1\n'

printf '== two relayed callers, this Compose file\n'
start new.yml
client -y || bad "the relay does not carry the call"
counts="$(sed -n 's/.*tot_send_msgs=\([0-9]*\), tot_recv_msgs=\([0-9]*\).*/\1 \2/p' "$WORK/client" | tail -n 1)"
printf 'sent and received: %s\n' "$counts"
read -r sent received <<< "$counts"
[ "${sent:-0}" -gt 0 ] && [ "$sent" = "$received" ] || bad "messages were lost"

printf '== other private addresses stay refused\n'
gateway="$(docker inspect --format '{{range .NetworkSettings.Networks}}{{.Gateway}}{{end}}' "$relay")"
for peer in "$gateway" 10.0.0.1 192.168.1.1 169.254.169.254; do
  if client -e "$peer"; then bad "the relay reaches $peer"; fi
  grep -q 'error 403' "$WORK/client" || bad "$peer was not refused, but failed otherwise"
  printf 'ok: %s\n' "$peer"
done
printf '\nThe relay checks passed.\n'
