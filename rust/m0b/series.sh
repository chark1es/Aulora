#!/usr/bin/env bash
# Registered M0b series operator. Run from rust/ on a clean checkout.
#
# The plan is fixed before the first trial:
# - The build is the clean HEAD at the start. Nothing is committed until
#   the series ends.
# - Senders alternate from Mira until each direction has three attempts.
# - A direction without a clean capture continues, still alternating, to
#   at most six attempts. A direction with one stops.
# - Every attempt counts, including a setup failure before any gate sample.
# - Before each start, wait up to 30 minutes for the one-minute load to
#   fall to 6.5, then start. The quiet-host gate alone decides admission.
# - Each trial gets a fresh PostgreSQL 17.11 container (slow-statement
#   10 ms, checkpoint and lock-wait logging) on a Docker-assigned port and
#   a fresh database. Container setup is retried up to three times.
#
# The log goes to target/m0b/<build>/operator.log. Commit it unchanged as
# evidence/m0b/xvfb/<build prefix>/operator.log with the series. Each end
# line records the exit status, the last phase run.py announced, the
# failure it reported and the attempt's capture digest (`attempts.py`, over
# its CSV traces and report, or `none`), so provenance can match every
# attempt both ways and bind each archived attempt to the one that ran.
#
# M0B_PYTHON selects the interpreter, M0B_DEPS a staged prefix holding
# Xvfb and xkbcomp under usr/bin, and M0B_CONTAINER the container prefix.
set -u
cd "$(dirname "$0")/.."
PY=${M0B_PYTHON:-python3}
if [[ -n "${M0B_DEPS:-}" ]]; then
  export PATH="$M0B_DEPS/usr/bin:$PATH" LD_LIBRARY_PATH="$M0B_DEPS/usr/lib/x86_64-linux-gnu"
fi
PREFIX=${M0B_CONTAINER:-m0b-series}
BUILD=$(git rev-parse HEAD)
SERIES="target/m0b/$BUILD"
LOG="$SERIES/operator.log"
for tool in Xvfb xkbcomp; do
  if ! command -v "$tool" >/dev/null; then echo "preflight: $tool not on PATH" >&2; exit 1; fi
  if ldd "$(command -v "$tool")" | grep -q "not found"; then echo "preflight: $tool libraries missing" >&2; exit 1; fi
done
if [[ -n "$(git status --porcelain --untracked-files=all)" ]]; then echo "preflight: dirty worktree" >&2; exit 1; fi
if [[ -e "$SERIES" ]]; then echo "preflight: attempts already exist for $BUILD" >&2; exit 1; fi
mkdir -p "$SERIES"
log() { echo "$(date -u +%FT%TZ) $*" >> "$LOG"; echo "$*"; }
load() { cut -d' ' -f1 /proc/loadavg; }
clean() {  # 0 when the direction already has a clean capture
  "$PY" -B -c "import sys; sys.path.insert(0, 'm0b'); from attempts import selection; from pathlib import Path
p = Path('$SERIES/$1'); sys.exit(0 if p.exists() and selection(p)['retained'] else 1)"
}
count() { find "$SERIES/$1" -mindepth 1 -maxdepth 1 -name '[0-9]*' 2>/dev/null | wc -l; }
last() {  # the last value run.py announced for a key, or none
  local value
  value=$(sed -n "s/^M0B $1 \([A-Za-z]*\)$/\1/p" "$2" | tail -1)
  echo "${value:-none}"
}
where() {  # a tool's path, relative inside the checkout so no home path is logged
  local path
  path=$(realpath "$(command -v "$1")")
  case "$path" in "$PWD"/*) echo "${path#"$PWD"/}" ;; *) echo "$path" ;; esac
}
log "plan fixed; build $BUILD; load $(load); Xvfb $(where Xvfb); xkbcomp $(where xkbcomp)"
for round in 1 2 3 4 5 6; do
  for sender in mira theo; do
    n=$(count $sender)
    if (( n >= 6 )); then continue; fi
    if (( n >= 3 )) && clean $sender; then continue; fi
    waited=0
    while awk -v l="$(load)" 'BEGIN{exit !(l > 6.5)}' && (( waited < 1800 )); do sleep 30; waited=$((waited + 30)); done
    name="$PREFIX-$sender-$((n + 1))"
    ok=0
    for try in 1 2 3; do
      docker rm -f "$name" >/dev/null 2>&1
      if docker run -d --name "$name" -e POSTGRES_PASSWORD=fixture -p 127.0.0.1::5432 postgres:17.11 \
           -c log_min_duration_statement=10 -c log_checkpoints=on -c log_lock_waits=on >/dev/null; then
        for _ in $(seq 1 60); do docker exec "$name" pg_isready -U postgres -q 2>/dev/null && break; sleep 1; done
        sleep 2
        if docker exec "$name" createdb -U postgres aulora_m0b 2>/dev/null; then ok=1; break; fi
      fi
      log "container setup failed for $name (try $try)"
    done
    if (( ok == 0 )); then log "giving up on $name"; exit 1; fi
    port=$(docker port "$name" 5432/tcp | head -1 | sed 's/.*://')
    out="$SERIES/$sender-$((n + 1)).out"
    log "start $sender trial $((n + 1)) after ${waited}s wait, load $(load), container $name port $port"
    DATABASE_URL="postgres://postgres:fixture@127.0.0.1:$port/aulora_m0b" M0B_PG_CONTAINER="$name" \
      "$PY" -B m0b/run.py --diagnostic --sender $sender --quiet-host > "$out" 2>&1
    status=$?
    digest=$("$PY" -B m0b/attempts.py "$SERIES/$sender/$((n + 1))" 2>>"$out") || digest=unreadable
    log "end $sender trial $((n + 1)) exit $status, phase $(last phase "$out"), failure $(last failure "$out"), digest $digest, load $(load)"
    docker rm -f "$name" >/dev/null 2>&1
  done
done
log "series finished: mira $(count mira), theo $(count theo)"
