#!/usr/bin/env bash
# From the version before to this one, as an operator does it: with the program, the
# Compose file and the images of that version, and with data that people made there.
# update.sh tests everything that can go wrong. This tests that two versions which
# were really written at different times fit together. Nothing stays behind.
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"
old=$share/auloractl-previous
new=$share/auloractl
from=${PREVIOUS:?} to=${FROM:?}
api=http://localhost:8080
echo "The version before is $(cat "$share/previous-source")"
version() { get "$api/v2/config" | python3 -I -c 'import json, sys; print(json.load(sys.stdin)["version"])'; }
client() { python3 -I "$here/client.py" $api "$@"; }
# How the bucket has the file. The first bytes name the form, which a later version can change.
form() {
  local key
  key=$(sql "SELECT object_key FROM file_object_refs WHERE file_id = '$file'")
  object -f -r 0-3 "$(url "$key")"
}
# As the program compares it: a migration can also be added below the newest.
schema() { sql "SELECT max(version) || ':' || count(*) FROM _sqlx_migrations"; }
# named_by <release>: whether the settings name exactly its version and images. An image can
# be the same in two versions, byte for byte, and then its digest stays.
named_by() {
  local image name
  python3 -I -c 'import json, sys
release = json.load(open(sys.argv[1]))
print("AULORA_VERSION", release["version"])
for name, image in release["images"].items():
    print(f"AULORA_{name.upper()}_IMAGE", image)' "$share/$1.json" > "$work/named"
  [ "$(wc -l < "$work/named")" = 6 ]
  while read -r name image; do
    [ "$(setting "$name")" = "$image" ] || fail "$name is $(setting "$name") and not $image"
  done < "$work/named"
}

step 'the version before, with its own program'
ctl=$old
announce previous
answers > "$work/answers"
mail_start
ctl install --yes --no-start --answers "$work/answers"
compose up -d server
mail_join
ctl install --yes | tee "$work/output"
proxy_ready
[ "$(version)" = "$from" ]
named_by previous
cp "$site/.env" "$work/env.before"
# What a page that is open now can still ask for. The service worker names every file. A
# version from before the web client has none.
get "$api/sw.js" > "$work/worker"
grep -o '/assets/[A-Za-z0-9._-]*' "$work/worker" > "$work/files.before" || [ $? = 1 ]
echo "$(wc -l < "$work/files.before") files of the web client"

step 'people use it'
python3 -I "$here/owner.py" $api "$(setup_token)" > /dev/null
client enroll > "$work/factor"
token=$(client sign-in "$(cat "$work/factor")" | tail -n 1)
file=$(printf '%032x' 21)
client make-file "$token" "$file" > "$work/content"
echo "The file is sealed as $(form)"
sql "UPDATE workspace SET name = 'Since the old version'"
before=$(schema)
ctl backup
backup=$(ctl backup list | tail -n 1)

step "its own program brings this version"
announce first
ctl update --yes
proxy_ready
[ "$(version)" = "$to" ]
named_by first
after=$(schema)
echo "migrations: $before to $after"
[ "${after%:*}" -ge "${before%:*}" ]

everything_is_there() {
  [ "$(sql 'SELECT name FROM workspace')" = 'Since the old version' ]
  client alive "$token" | has -x owner@example.com || fail 'the update ended sessions'
  client new-codes "$token" || fail 'the second factor is unreadable'
  client open-file "$token" "$file" | cmp - "$work/content" || fail 'a file is another one now'
  echo "The file is still sealed as $(form)"
}
part 'people find everything as it was' everything_is_there

old_pages_go_on() {
  local path
  while read -r path; do
    [ "$(status "$api$path")" = 200 ] || fail "a page that is still open can't get $path"
  done < "$work/files.before"
}
part 'a page from before the update still gets its files' old_pages_go_on

only_the_version() {
  grep -v '^#' "$work/env.before" | sort > "$work/settings.before"
  grep -v '^#' "$site/.env" | sort > "$work/settings.after"
  # 1 says that they differ, which they have to. 2 is a fault.
  diff "$work/settings.before" "$work/settings.after" > "$work/settings.changed" || [ $? = 1 ]
  sed -n 's/^[<>] \([A-Z0-9_]*\)=.*/\1/p' "$work/settings.changed" | sort -u > "$work/changed"
  grep -qx AULORA_VERSION "$work/changed"
  # Which images they are was seen above, also of one that stayed the same.
  if grep -vx 'AULORA_VERSION\|AULORA_\(PROXY\|PUSH\|SERVER\|SPEECH\|TOOLS\)_IMAGE' "$work/changed"; then
    fail 'the update changed another setting'
  fi
}
part 'only the version changed among the settings' only_the_version

part 'nothing is broken after the update' well '^ok '

step 'the new program goes on with what the old one left'
ctl=$new
ctl check
ctl install --yes
proxy_ready
[ "$(version)" = "$to" ]
named_by first

old_backup() {
  operator restore "$backup" > "$work/report" || { cat "$work/report"; fail 'this version cannot read it'; }
}
part 'a backup of the version before can be restored' old_backup

step 'and there is a way back'
if [ "$after" != "$before" ]; then
  if ctl rollback 2> "$work/errors"; then fail 'it threw data away without being told to'; fi
  ctl rollback --restore-backup
else
  # The database kept its shape, so nothing that people wrote is lost.
  ctl rollback
fi
proxy_ready
[ "$(version)" = "$from" ]
named_by previous
[ "$(schema)" = "$before" ]
[ "$(sql 'SELECT name FROM workspace')" = 'Since the old version' ]

step 'this version once more, and then the backup of the one before for real'
ctl update --yes
proxy_ready
[ "$(version)" = "$to" ]
sql "UPDATE workspace SET name = 'After the backup'"
ctl restore "$backup" --replace
proxy_ready
ctl go-live
server_ready
[ "$(sql 'SELECT name FROM workspace')" = 'Since the old version' ]
# Nobody is signed in after a restore.
token=$(client sign-in "$(cat "$work/factor")" | tail -n 1)
echo "The restored file is sealed as $(form)"
client open-file "$token" "$file" | cmp - "$work/content" || fail 'a file of the backup is another one'

step 'nothing stays behind'
docker rm --force "$relay"
compose --profile '*' down --volumes
mv "$site" "$work/upgraded"
