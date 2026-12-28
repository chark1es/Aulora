#!/bin/sh
# Gives the proxy and the call relay a copy of the certificate each, which only
# their own accounts can read. The original keeps its owner and its rights, and
# the copies are in a volume that only root of this machine can enter. It runs
# before each start and at each renewal, without a network.
set -eu
umask 077

[ "${AULORA_TLS:-off}" = on ] || exit 0

for file in tls.crt tls.key; do
  if ! [ -s "/from/$file" ]; then
    echo "certificate: AULORA_TLS is on, and AULORA_TLS_DIR has no $file" >&2
    exit 1
  fi
done

# give <folder> <user and group>
give() {
  mkdir -p "/certs/$1"
  chmod 711 "/certs/$1"
  for file in tls.crt tls.key; do
    new=/certs/$1/$file.new
    rm -f -- "${new:?}"
    cp "/from/$file" "$new"
    chmod 400 "$new"
    chown "$2" "$new"
    mv -f "$new" "/certs/$1/$file"
  done
}
# The users of nginx and of coturn in their images.
give proxy 101:101
give relay 65534:65534
