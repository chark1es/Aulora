#!/system/bin/sh
# Runs on the device as root. Puts the server out of the phone's reach, or back. Without Wi-Fi
# and mobile data the phone still reaches it, because `adb reverse` goes over neither.
# Usage: reach.sh away|back
set -e
refuse="OUTPUT -p tcp --dport 38443 -j REJECT --reject-with tcp-reset"
# However often it was put there, such as by a run that was stopped.
while iptables -w -D $refuse 2>/dev/null; do :; done
if [ "$1" = away ]; then
    # First, before Android's own rules can let it through.
    iptables -w -I $refuse
fi
echo done
