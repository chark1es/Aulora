#!/usr/bin/env bash
# The web client of the image in a real browser, through the proxy and with TLS, and an
# update while a page is open. rust-web.yml tests the client itself; this tests that people
# get it from a server that was installed.
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"
export SITE_URL=https://team.example.com
playwright=${PLAYWRIGHT:?the pinned Playwright}
: "${WEB:?the bundles of the quick job}"

step 'a certificate that this machine and its browser trust'
# A service worker needs one, and ignoring the mistake isn't enough.
curve=(-newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes)
openssl req -x509 "${curve[@]}" -days 2 -subj '/CN=The authority of this job' \
  -keyout "$work/authority.key" -out "$work/authority.pem" 2>/dev/null
openssl req "${curve[@]}" -subj '/CN=team.example.com' -keyout "$work/site.key" -out "$work/site.csr" 2>/dev/null
printf '%s\n' subjectAltName=DNS:team.example.com basicConstraints=CA:FALSE extendedKeyUsage=serverAuth > "$work/names"
openssl x509 -req -in "$work/site.csr" -CA "$work/authority.pem" -CAkey "$work/authority.key" \
  -CAcreateserial -days 2 -extfile "$work/names" -out "$work/site.pem" 2>/dev/null
mkdir -p "$HOME/.pki/nssdb"
if [ ! -e "$HOME/.pki/nssdb/cert9.db" ]; then certutil -d "sql:$HOME/.pki/nssdb" -N --empty-password; fi
certutil -d "sql:$HOME/.pki/nssdb" -A -t C,, -n "the authority of this job" -i "$work/authority.pem"
echo '127.0.0.1 team.example.com' | sudo tee -a /etc/hosts > /dev/null

step 'a server with its own address'
node=$(hostname -I | cut -d' ' -f1)
answers > "$work/answers"
printf '%s\n' AULORA_HTTP_BIND=127.0.0.1:8080 AULORA_HTTPS_BIND=0.0.0.0:443 >> "$work/answers"
mkdir -p "$site"
cat > "$site/compose.override.yaml" <<OVERRIDE
services:
  server:
    extra_hosts: ["team.example.com:$node"]
    environment: {SSL_CERT_FILE: /authority.pem}
    volumes: ["$work/authority.pem:/authority.pem:ro"]
OVERRIDE
clean_install --cert "$work/site.pem" --key "$work/site.key"
token=$(setup_token)
[ -n "$token" ]
ask() { get --cacert "$work/authority.pem" "$@"; }

browse() {
  SETUP_TOKEN=$token SITE_DIR=$site CTL=$ctl RESULTS=$work/browser NODE_EXTRA_CA_CERTS=$work/authority.pem \
    "$playwright" test --config "$here/browser/playwright.config.mjs" "$@"
}

step 'somebody sets the server up, signs in, and a guest opens a link'
browse client.spec

step 'an update while a page is open'
announce next
browse update.spec
# So the page of before really got its files from what was kept.
[ "$(ask $SITE_URL/v2/config | python3 -I -c 'import json, sys; print(json.load(sys.stdin)["version"])')" = "$TO" ]
ask $SITE_URL/ | cmp - "$WEB/next/index.html" || fail 'the client is still the one of before'
compose exec -T proxy ls /srv/aulora/assets > "$work/assets"
if grep '^part-' "$work/assets"; then fail 'the new client has parts too, so this proves nothing'; fi
