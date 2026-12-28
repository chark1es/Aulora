#!/bin/sh
# Writes the parts of nginx's configuration that depend on settings, then
# becomes nginx. /tmp is empty at every start of the container.
set -eu

fail() {
  echo "proxy: $1" >&2
  exit 1
}

mkdir -p /tmp/aulora

# A page that somebody has open goes on after an update and can still ask for files of its
# own version. The service worker has them, and a private window or a first visit has none.
# So the client of now is in /kept/0, and those of the three versions before in 1 to 3.
keep() {
  if [ -d /kept/0 ] && cmp -s /srv/aulora/index.html /kept/0/index.html &&
    cmp -s /srv/aulora/guest.html /kept/0/guest.html; then return 0; fi
  rm -rf -- /kept/new /kept/3 || return 1
  mkdir /kept/new || return 1
  cp -R /srv/aulora/index.html /srv/aulora/guest.html /srv/aulora/assets /kept/new/ || return 1
  for at in 2 1 0; do
    if [ -d "/kept/$at" ]; then mv "/kept/$at" "/kept/$((at + 1))" || return 1; fi
  done
  mv /kept/new /kept/0
}
if [ -w /kept ]; then
  keep || echo "proxy: the client of now couldn't be kept, so pages that are open now need a reload after the next update" >&2
fi

size=${AULORA_MAX_UPLOAD:-100m}
case $size in
  *[!0-9mMgG]* | [!0-9]*) fail "AULORA_MAX_UPLOAD must look like 100m or 2g" ;;
esac
echo "client_max_body_size $size;" > /tmp/aulora/size.inc

# As nginx compares names.
plain() {
  name=$(printf '%s' "$1" | tr '[:upper:]' '[:lower:]')
  printf '%s\n' "${name%.}"
}

# The name of the public address, without its port.
site=${AULORA_SITE_URL:-}
site=${site#*://}
site=${site%%[/?#]*}
case $site in
  \[*) site="${site%%]*}]" ;;
  *) site=${site%%:*} ;;
esac
site=$(plain "$site")
case $site in
  # Then it has no name of its own here, and still answers every one that isn't old.
  *[!]a-z0-9._:[-]*) site= ;;
esac

hosts=
case ${AULORA_LEGACY_HOSTS:-} in
  *[!A-Za-z0-9.\ -]*) fail "AULORA_LEGACY_HOSTS must be host names with spaces between them" ;;
esac
for host in ${AULORA_LEGACY_HOSTS:-}; do
  if [ "$(plain "$host")" = "$site" ]; then
    echo "proxy: $host in AULORA_LEGACY_HOSTS is this server's own address, so it is ignored there" >&2
  else
    hosts="$hosts $host"
  fi
done

case ${AULORA_TLS:-off} in
  on)
    for file in tls.crt tls.key; do
      [ -r "/certs/proxy/$file" ] ||
        fail "AULORA_TLS is on, and the certificate service left no $file for user $(id -u)"
    done
    echo 'add_header Strict-Transport-Security "max-age=31536000" always;' > /tmp/aulora/hsts.inc
    listen='listen 8443 ssl'
    front=https://127.0.0.1:8443/
    cp /etc/nginx/aulora/tls.conf /tmp/aulora/tls.conf
    ;;
  off)
    : > /tmp/aulora/hsts.inc
    listen='listen 8080'
    front=http://127.0.0.1:8080/
    ;;
  *) fail "AULORA_TLS must be on or off" ;;
esac

# Browsers speak to LiveKit themselves, and it can be at another address. A page may
# reach only what its policy names.
calls=
url=${LIVEKIT_URL:-}
if [ -n "$url" ]; then
  scheme=${url%%://*} host=${url#*://}
  host=${host%%/*}
  case $scheme:$host in
    *: | *:*[!]A-Za-z0-9.:[-]*) scheme= ;;
  esac
  case $scheme in
    ws | wss) calls=" $scheme://$host http${scheme#ws}://$host" ;;
    *) echo "proxy: LIVEKIT_URL isn't an address such as wss://live.example.com, so browsers can't join calls" >&2 ;;
  esac
fi
echo "map '' \$aulora_calls { default '$calls'; }" > /tmp/aulora/calls.conf

cat > /tmp/aulora/site.conf <<CONF
server {
  $listen default_server;
  ${site:+server_name $site;}
  include /etc/nginx/aulora/site.conf;
}
CONF

# Separate addresses that 1.x had for its API. They serve nothing else.
if [ -n "$hosts" ]; then
  cat > /tmp/aulora/legacy.conf <<CONF
server {
  $listen;
  server_name $hosts;
  include /etc/nginx/aulora/legacy-host.conf;
}
CONF
fi

# What the health check runs: it asks for the page, under the name that people use. Its
# certificate is for that name and not for this address. `site` has only letters, digits
# and a few signs, as was seen above, so a shell reads nothing into it.
echo "exec wget -q -T 4 -Y off --no-check-certificate -O /dev/null ${site:+--header 'Host: $site'} $front" \
  > /tmp/aulora/health

exec nginx -g 'daemon off;'
