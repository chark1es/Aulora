#!/usr/bin/env bash
# Run only inside unshare -Urm. Supply a staged xkbcomp at Xvfb's fixed path.
set -euo pipefail
if [[ ! -x /usr/bin/xkbcomp ]]; then
    mkdir "$1/bin" "$1/work"
    mount -t overlay overlay -o "lowerdir=/usr/bin,upperdir=$1/bin,workdir=$1/work" /usr/bin
    ln -s "$(command -v xkbcomp)" /usr/bin/xkbcomp
fi
mkdir "$1/sockets"
chmod 1777 "$1/sockets"
mount --bind "$1/sockets" /tmp/.X11-unix
exec Xvfb "$2" -screen 0 1440x1800x24 -nolisten tcp -auth "$XAUTHORITY"
