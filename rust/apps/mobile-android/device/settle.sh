#!/system/bin/sh
# Runs on the device as root. Has every VM collect garbage. An object that an app
# shares with another process is only released once that one has collected its half,
# and only that process knows it has one, so this names nobody. It goes around three
# times, because one release can lead to the next.
for i in 1 2 3; do
    # Only a VM has this thread. The signal would end any other process.
    for file in $(grep -lsx "Signal Catcher" /proc/[0-9]*/task/*/comm); do
        pid=${file#/proc/}
        pid=${pid%%/*}
        # Android freezes apps in the background, which then can't collect anything.
        group=$(sed -n 's/^0:://p' "/proc/$pid/cgroup")
        echo 0 >"/sys/fs/cgroup$group/cgroup.freeze"
        kill -10 "$pid"
    done
    sleep 3
done 2>/dev/null
