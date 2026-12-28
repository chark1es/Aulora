#!/usr/bin/env bash
# Compose starts this as root for one reason: to give the backup volume to the
# runner. Volumes from releases before the runner had a fixed id belong to root
# or to its old id. Everything after that runs as aulora without capabilities.
#
# Started as any other user (an older Compose file, or `run --user`), it changes
# nothing. backup.sh then reports a volume it cannot write to.
set -euo pipefail

[ "$(id -u)" = 0 ] || exec "$@"

# shellcheck source=../setup/drop-root.sh
. "$(dirname "${BASH_SOURCE[0]}")/../setup/drop-root.sh"

# Looks at the directory and its direct entries only, so a start stays quick
# however large the volume is. That is enough: the change works from the bottom
# up, so one that was cut short leaves a wrong owner here and is repeated.
#
# find doesn't follow links or enter other mounts, and `chown -h` changes a link,
# not its target.
take_over() {
  local directory="$1"
  [ "$directory" != / ] && mountpoint -q "$directory" || return 0
  [ -n "$(find "$directory" -maxdepth 1 ! -user aulora -print -quit)" ] || return 0
  printf '[backup] giving %s to the runner\n' "$directory"
  find "$directory" -xdev -depth ! -user aulora -execdir chown -h -- aulora:aulora '{}' +
}

# Not fatal: the runner itself records why a backup failed, for the owner to see.
take_over "${BACKUP_DIR:-/backup}" ||
  printf '[backup] WARNING: could not give the backup volume to the runner\n' >&2

# Docker set root's home, where the runner can't keep its tools' settings.
export HOME=/app
drop_root "$@"
