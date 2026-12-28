# shellcheck shell=bash
# A started container is not a ready one: Docker accepts connections to an open
# port before the service behind it does.

# wait_for <seconds> <what> <command>...: until the command succeeds.
wait_for() {
  local limit=$1 what=$2 deadline=$((SECONDS + $1))
  shift 2
  until "$@" > /dev/null 2>&1; do
    if ((SECONDS >= deadline)); then
      echo "FAILED: $what isn't ready after $limit seconds" >&2
      return 1
    fi
    sleep 1
  done
}

# wait_for_container <name> <command>...: the same, and shows its log if not.
wait_for_container() {
  local name=$1
  shift
  if wait_for 60 "$name" "$@"; then return; fi
  docker ps -a --filter "name=$name" >&2
  docker logs --tail 100 "$name" >&2
  return 1
}
