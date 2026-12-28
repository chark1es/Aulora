#!/usr/bin/env bash
# `auloractl service` with a real systemd user session. launchd needs a Mac on
# which somebody is logged in, so that part stays with the owner.
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"

step 'a systemd of this user'
sudo loginctl enable-linger "$(id -un)"
XDG_RUNTIME_DIR=/run/user/$(id -u)
export XDG_RUNTIME_DIR
user() { systemctl --user "$@"; }
wait_for 30 'systemd' user list-units || fail 'this machine gives the user no systemd'

units() { find "$HOME/.config/systemd/user" -maxdepth 1 -name 'io.aulora.updater.*.service' 2>/dev/null; }
pid() { user show -p MainPID --value "$unit"; }
hears() { wait_for 60 'the watcher' heard_since "$(heard)"; }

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

step 'without lingering it says that it ends with its user'
# logind keeps this systemd for now, and only its note is gone. `loginctl` would stop all of it.
note=/var/lib/systemd/linger/$(id -un)
[ -e "$note" ]
if ctl service install | has WARNING; then fail 'it warns although all is well'; fi
sudo rm "$note"
ctl service install > "$work/output"
cat "$work/output"
grep -q "WARNING: .*sudo loginctl enable-linger $(id -un)" "$work/output"
ctl check > "$work/check" || true
grep -q '^warning  updates from the app: .*enable-linger' "$work/check" || { cat "$work/check"; fail 'the check says nothing'; }
sudo loginctl enable-linger "$(id -un)"
[ -e "$note" ]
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
