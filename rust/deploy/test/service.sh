#!/usr/bin/env bash
# `auloractl service` with a real systemd user session. launchd needs a Mac on
# which somebody is logged in, so that part stays with the owner.
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"
trap logs ERR

step 'a systemd of this user'
sudo loginctl enable-linger "$(id -un)"
XDG_RUNTIME_DIR=/run/user/$(id -u)
export XDG_RUNTIME_DIR
user() { systemctl --user "$@"; }
for _ in {1..30}; do
  if user list-units > /dev/null 2>&1; then break; fi
  sleep 1
done
user list-units > /dev/null || fail 'this machine gives the user no systemd'

units() { find "$HOME/.config/systemd/user" -maxdepth 1 -name 'io.aulora.updater.*.service' 2>/dev/null; }
pid() { user show -p MainPID --value "$unit"; }
# The server notes when the watcher last asked.
heard() { sql "SELECT coalesce(seen_at, 0) FROM host_updates"; }
hears() {
  local before
  before=$(heard)
  for _ in {1..60}; do
    if [ "$(heard)" -gt "$before" ]; then return; fi
    sleep 1
  done
  return 1
}

step 'it is installed, enabled and heard'
ctl service install
[ "$(units | wc -l)" = 1 ]
unit=$(basename "$(units)")
[ "$(stat -c %a "$(units)")" = 600 ]
user is-enabled "$unit"
user is-active "$unit"
hears || { user status "$unit"; fail 'the watcher asks for nothing'; }

step 'a second time changes nothing'
ctl service install
[ "$(units | wc -l)" = 1 ]
hears

step 'it comes back after a crash'
first=$(pid)
kill -9 "$first"
for _ in {1..90}; do
  now=$(pid)
  if [ "$now" != 0 ] && [ "$now" != "$first" ]; then break; fi
  sleep 1
done
[ "$now" != 0 ] && [ "$now" != "$first" ] || fail 'it stayed down'
hears

step 'and goes away'
ctl service remove
[ -z "$(units)" ]
if user is-active "$unit"; then fail 'it still runs'; fi
ctl service remove | has "wasn't installed"
