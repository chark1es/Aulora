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

step 'whoever has a service that ends with them reads what to do'
# Another name, and not this user without lingering: once its note is gone, logind ends the systemd
# that this script needs, and that refuses every restart then.
[ -e "/var/lib/systemd/linger/$(id -un)" ]
if ctl service install | has WARNING; then fail 'it warns although all is well'; fi
mkdir "$work/other"
printf '#!/bin/sh\necho mira\n' > "$work/other/id"
chmod +x "$work/other/id"
as_mira() { PATH=$work/other:$PATH ctl "$@"; }
advises() { grep -q 'WARNING: .*sudo loginctl enable-linger mira' "$work/output" || { cat "$work/output"; fail "$1"; }; }
as_mira service install > "$work/output"
advises 'it says nothing'
as_mira check > "$work/check" || true
grep -q '^warning  updates from the app: .*enable-linger mira' "$work/check" || { cat "$work/check"; fail 'the check says nothing'; }
hears
# A systemd that is ending refuses. Then the advice is what helps.
printf '#!/bin/sh\nexit 1\n' > "$work/other/systemctl"
chmod +x "$work/other/systemctl"
if as_mira service install > "$work/output" 2>&1; then fail 'nobody hears that systemd refused'; fi
advises 'it hides the advice behind the error'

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
