#!/bin/bash
# Takes pg_dump and pg_restore out of the image of Postgres, with the libraries that
# the server's image lacks, for the image `tools`. It describes their packages as
# distroless does, so that scanners and release/sources.py find them. Runs only while
# the image is built: /server has the packages of the server's image, and /out is what
# is added to it.
set -euo pipefail

declare -A files

# keep <package> <file> <where it goes>
keep() {
  install -D -m "$(stat -c %a "$2")" "$2" "/out$3"
  files[$1]+="${3#/} "
}

for program in pg_dump pg_restore; do
  path=/usr/lib/postgresql/$PG_MAJOR/bin/$program
  keep "postgresql-client-$PG_MAJOR" "$path" "/usr/bin/$program"
  ldd "$path" > /tmp/needed
  awk '$2 == "=>" { print $3 }' /tmp/needed > /tmp/libraries
  while read -r library; do
    file=$(realpath "$library")
    found=$(dpkg-query --search "$file")
    package=${found%%:*}
    # The server's image has its own, and the same file can't be there twice.
    if [ -e "/server/$package" ] || [ -e "/out$file" ]; then continue; fi
    keep "$package" "$file" "$file"
    if [ "${library##*/}" != "${file##*/}" ]; then
      ln -s "${file##*/}" "/out${file%/*}/${library##*/}"
    fi
  done < /tmp/libraries
done

mkdir -p /out/var/lib/dpkg/status.d
for package in "${!files[@]}"; do
  about=/out/var/lib/dpkg/status.d/$package
  dpkg-query --status "$package" > /tmp/status
  sed '/^Status: /d' /tmp/status > "$about"
  # Each is a name without spaces.
  # shellcheck disable=SC2086
  (cd /out && md5sum ${files[$package]}) > "$about.md5sums"
  install -D -m 644 "/usr/share/doc/$package/copyright" "/out/usr/share/doc/$package/copyright"
done
ls /out/var/lib/dpkg/status.d

# Backups have always belonged to this number. A new volume takes it from here.
install -d -o 999 -g 999 -m 0700 /out/backup
