#!/system/bin/sh
# Runs on the device as root. Has the VM of process $1 write its stack dump, and
# prints the line that counts its JNI global references.
newest() { ls -t /data/anr 2>/dev/null | head -n 1; }
before=$(newest)
kill -3 "$1"
for _ in 1 2 3 4 5 6 7 8 9 10; do
    sleep 1
    after=$(newest)
    if [ -n "$after" ] && [ "$after" != "$before" ]; then
        line=$(grep -a -m 1 'globals=' "/data/anr/$after")
        if [ -n "$line" ]; then
            echo "$line"
            exit 0
        fi
    fi
done
echo "no new stack dump in /data/anr"
