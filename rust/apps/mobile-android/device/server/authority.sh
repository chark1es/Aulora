#!/system/bin/sh
# Runs on the device as root. Installs the certificate authority of the checks for the
# person who uses the phone, as the system's settings do, or removes it.
# Usage: authority.sh install|remove
set -e
folder=/data/misc/user/0/cacerts-added
if [ "$1" = install ]; then
    mkdir -p "$folder"
    cp /data/local/tmp/authority/* "$folder/"
    chown -R system:system "$folder"
    chmod 755 "$folder"
    chmod 644 "$folder"/*
    restorecon -R "$folder"
else
    rm -rf "$folder"
fi
echo done
