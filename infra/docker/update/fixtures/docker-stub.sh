#!/bin/bash
printf '%s\n' "$*" >> "$CALLS"
# Which image tag Compose would resolve for each call (unset means the release default).
printf '%s | %s\n' "$*" "${AULORA_IMAGE_TAG:-unset}" >> "$CALLS.tags"
if [[ "$*" == 'compose pull web '* && "$(grep -c '^compose pull web ' "$CALLS")" -le "$FAILED_PULLS" ]]; then
  exit "${PULL_STATUS:-1}"
fi
# The answer is the same with the backup profile.
command="$*"
case "${command//--profile backups /}" in
  'compose version --short')
    if [ "$NO_COMPOSE" = true ]; then echo "docker: 'compose' is not a docker command." >&2; exit 1; fi
    echo "${COMPOSE_VERSION:-2.24.6}" ;;
  # Like the real thing: the images of the service and of all it depends on.
  'compose config --images convex-backend') printf '%s\n' postgres:pinned engine:pinned mc:pinned ;;
  'compose config --format json') cat "$COMPOSE_CONFIG" ;;
  'image inspect --format {{.Id}} engine:pinned') echo sha256:target ;;
  'compose ps -a -q convex-backend') if [ "$MISSING_ENGINE" != true ]; then echo engine-container; fi ;;
  'compose ps -q backup') if [ "$BACKUPS" = true ]; then echo backup-container; fi ;;
  'compose --profile push-relay ps -q push-relay' | 'compose --profile turn ps -q coturn')
    if [ "$RELAYS" = true ]; then echo relay-container; fi ;;
  'compose logs '*)
    printf '%s\n' 'postgres-init-1 | Postgres at postgres:5432 did not answer' 'the setting synthetic-short' ;;
  'inspect --format {{.Image}} engine-container') echo "$RUNNING_IMAGE" ;;
esac
if [[ "$*" == 'compose run --rm setup' && "$FAIL_HEALTH" == setup ]]; then exit 1; fi
if [[ "$*" == *--wait* ]]; then
  if [[ "$FAIL_HEALTH" == engine || ( "$FAIL_HEALTH" == web && "$*" == *web ) ]]; then exit 1; fi
fi
