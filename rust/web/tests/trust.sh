#!/usr/bin/env bash
# Makes a certificate for localhost in the given folder, from an authority that
# this machine's browsers then trust. A service worker needs a certificate that
# the browser trusts, not one that a test ignores. Only for CI machines, which
# are thrown away.
# usage: trust.sh <folder>
set -euo pipefail
mkdir -p "$1"
cd "$1"
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 2 \
  -subj "/CN=Aulora browser tests" -keyout ca-key.pem -out ca.pem
openssl req -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
  -subj /CN=localhost -keyout key.pem -out request.pem
printf '%s\n' subjectAltName=DNS:localhost basicConstraints=CA:FALSE \
  extendedKeyUsage=serverAuth > extensions.txt
openssl x509 -req -days 2 -in request.pem -CA ca.pem -CAkey ca-key.pem \
  -CAcreateserial -extfile extensions.txt -out cert.pem
sudo cp ca.pem /usr/local/share/ca-certificates/aulora-browser-tests.crt
sudo update-ca-certificates
sudo apt-get install -y libnss3-tools
mkdir -p "$HOME/.pki/nssdb"
certutil -d "sql:$HOME/.pki/nssdb" -N --empty-password
certutil -d "sql:$HOME/.pki/nssdb" -A -t C,, -n aulora-browser-tests -i ca.pem
