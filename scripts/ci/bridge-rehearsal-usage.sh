#!/usr/bin/env bash
# How much memory and disk a step of the rehearsal needs at most.
#
#   bridge-rehearsal-usage.sh watch <file>   writes samples until it is stopped
#   bridge-rehearsal-usage.sh peaks <file>   says what the highest of them were
#
# A sample takes about two seconds, so a shorter peak can be missed. The memory of
# the machine is what programs can't get any more. Files that Linux only keeps
# around are not in it, neither for the machine nor for a container.
set -euo pipefail

watch() {
  local file="$1"
  : > "$file"
  while true; do
    awk '/^MemTotal/ { all = $2 } /^MemAvailable/ { free = $2 }
      END { printf "memory\t%d\n", (all - free) / 1024 }' /proc/meminfo >> "$file"
    printf 'disk\t%s\n' "$(df --output=used --block-size=1M / | tail -n 1 | tr -d ' ')" >> "$file"
    # The one-off containers of Compose end in random letters.
    docker stats --no-stream --format '{{.Name}} {{.MemUsage}}' 2> /dev/null |
      sed -E 's/-run-[0-9a-f]+ / /' |
      awk '{ size = $2 + 0
          if ($2 ~ /GiB$/) size *= 1024
          else if ($2 ~ /KiB$/) size /= 1024
          else if ($2 !~ /MiB$/) size = 0
          printf "%s\t%d\n", $1, size }' >> "$file" || true
    sleep 1
  done
}

peaks() {
  awk -F '\t' '
    !($1 in first) { first[$1] = $2; most[$1] = $2 }
    $2 > most[$1] { most[$1] = $2 }
    END {
      printf "    memory of the machine: at most %d MiB, %d at the start\n", most["memory"], first["memory"]
      printf "    disk of the machine: at most %d MiB, %d at the start\n", most["disk"], first["disk"]
      for (name in most) if (name != "memory" && name != "disk")
        printf "    container %s: at most %d MiB\n", name, most[name] | "sort"
    }' "$1"
}

case "${1:-}" in
  watch | peaks) "$1" "${2:?names no file}" ;;
  *) echo "usage: bridge-rehearsal-usage.sh <watch|peaks> <file>" >&2; exit 2 ;;
esac
