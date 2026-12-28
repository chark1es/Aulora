#!/usr/bin/env bash
# Makes a certificate for localhost in the given folder, from an authority that
# this machine's browsers then trust. A service worker needs a certificate that
# the browser trusts, not one that a test ignores. Only for CI machines, which
# are thrown away.
# usage: trust.sh <folder>
set -euo pipefail
"$(dirname "${BASH_SOURCE[0]}")/certificate.sh" "$1"
cd "$1"
sudo cp ca.pem /usr/local/share/ca-certificates/aulora-browser-tests.crt
sudo update-ca-certificates
sudo apt-get install -y libnss3-tools
mkdir -p "$HOME/.pki/nssdb"
certutil -d "sql:$HOME/.pki/nssdb" -N --empty-password
certutil -d "sql:$HOME/.pki/nssdb" -A -t C,, -n aulora-browser-tests -i ca.pem
