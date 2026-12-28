#!/system/bin/sh
# Runs on the device as root. Has the VM of every named process collect garbage. An
# object that an app shares with another process is only released once that one has
# collected its half, so this goes around three times.
for i in 1 2 3; do
    for name in "$@"; do
        for pid in $(pidof "$name"); do
            kill -10 "$pid"
        done
    done
    sleep 2
done
