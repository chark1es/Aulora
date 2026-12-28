#!/usr/bin/env bash
# Makes a certificate for localhost in the given folder, and the authority that it is from.
# Nobody trusts that yet.
# usage: certificate.sh <folder>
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
