#!/bin/sh
# Installs an update of Aulora. The app starts it through `pkexec` when somebody has agreed to an
# update, and dev.spwnd.aulora.policy says what the system asks for then: the password of an
# administrator, each time.
#
#   install-update <package> <its SHA-256> <its signature>
#
# Any program can start it like that and show the same question. So it takes nothing but a package
# that we have signed, and never an older one. The package lies in a folder of the person, where
# another program could change it while the system waits. So it looks only at a copy of its own.
#
# An app that is older than this file can call it, so what it is given has to stay.
set -eu
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH
[ "$#" = 3 ] || { echo 'install-update <package> <its SHA-256> <its signature>' >&2; exit 2; }

# The app knows these words.
refuse() { echo "this isn't the update that was checked" >&2; exit 1; }

# Only for the administrator, and on the disk, where there is room for it.
safe=$(mktemp -d /var/tmp/aulora.XXXXXXXXXX)
trap 'rm -rf -- "$safe"' EXIT
cp -- "$1" "$safe/update.deb"
[ "$(sha256sum < "$safe/update.deb" | cut -c1-64)" = "$2" ] || refuse
/usr/bin/aulora-desktop --check-package "$safe/update.deb" "$3" "$(cat /usr/lib/aulora/update-key)" || refuse

new=$(dpkg-deb -f "$safe/update.deb" Version)
here=$(dpkg-query -W -f '${Version}' aulora)
dpkg --compare-versions "$new" ge "$here" || { echo "$new is older than $here, which is installed" >&2; exit 1; }
dpkg -i "$safe/update.deb"
