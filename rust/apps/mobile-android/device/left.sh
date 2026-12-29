#!/system/bin/sh
# Runs on the device as root, for the checks of signing out: what the app has on the phone of
# each account, by the name of its store. That name says nothing about whose it is.
#
# Usage: left.sh names          one line for each account that has a store
#        left.sh of <name>      one line for each thing that is there
#        left.sh plant <name>   puts files of an account where the app would have them
#        left.sh take <name> <thing>
home=/data/user/0/dev.spwnd.aulora.preview/no_backup

# Android's key store has one key for each store. Its database is copied first, because Android
# has it open.
has_key() {
    old=/data/misc/keystore/user_0
    if [ -d "$old" ] && ls "$old" | grep -q "$1"; then return 0; fi
    copy=/data/local/tmp/aulora-keys
    rm -rf "$copy"
    mkdir "$copy"
    cp /data/misc/keystore/persistent.sqlite* "$copy/" 2>/dev/null
    sqlite3 "$copy/persistent.sqlite" "SELECT alias FROM keyentry" 2>/dev/null | grep -q "$1"
    found=$?
    rm -rf "$copy"
    return $found
}

folder() {
    case $1 in
        store) echo "$home/stores/$2" ;;
        copies) echo "$home/files/$2" ;;
        drive) echo "$home/files-drive/$2" ;;
    esac
}

case $1 in
    names)
        for store in "$home"/stores/*/store.db; do
            [ -s "$store" ] && basename "$(dirname "$store")"
        done
        ;;
    of)
        # The empty lock file stays on purpose.
        for thing in store copies drive; do
            [ -n "$(ls -A "$(folder $thing "$2")" 2>/dev/null | grep -vx lock)" ] && echo $thing
        done
        has_key "$2" && echo key
        ;;
    plant)
        for thing in ${3:-copies drive}; do
            at=$(folder "$thing" "$2")
            mkdir -p "$at"
            echo private >"$at/planted"
            chown -R "$(stat -c %u:%g "$home")" "$(dirname "$at")"
            restorecon -R "$(dirname "$at")"
        done
        ;;
    take) rm -f "$(folder "$3" "$2")/planted" ;;
esac
exit 0
