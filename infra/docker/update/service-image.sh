#!/usr/bin/env bash
# Prints the image of one Compose service, as Compose resolves it here and now:
#
#   service-image.sh <service>
#
# Don't use `docker compose config --images <service>` for this. It also lists
# the images of every service that one depends on, in no particular order.
#
# deploy.sh has to work without Bun, Node.js or jq, so awk reads the JSON. It
# follows strings and nesting, not the layout, which differs between versions.
set -euo pipefail

service="${1:?name a Compose service}"

docker compose config --format json | LC_ALL=C awk -v service="$service" '
  { json = json $0 "\n" }

  # Moves "at" past the string that starts there and returns what is in it.
  function read_string(   start) {
    start = ++at
    while (at <= length(json) && substr(json, at, 1) != "\"")
      at += substr(json, at, 1) == "\\" ? 2 : 1
    return substr(json, start, at - start)
  }

  END {
    for (at = 1; at <= length(json); at++) {
      char = substr(json, at, 1)
      if (char == "{" || char == "[") {
        depth++
        key[depth] = ""
      } else if (char == "}" || char == "]") {
        depth--
      } else if (char == "\"") {
        text = read_string()
        if (match(substr(json, at + 1, 80), /^[ \t\r\n]*:/)) {
          key[depth] = text
          at += RLENGTH
        } else if (depth == 3 && key[1] == "services" && key[2] == service && key[3] == "image") {
          print text
          found++
        }
      }
    }
    exit found == 1 ? 0 : 1
  }
' || {
  printf 'service-image.sh: the Compose configuration names no image for %s\n' "$service" >&2
  exit 1
}
