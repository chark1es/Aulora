#!/usr/bin/env bash
# Someone answers the installer's questions, with a password that shells and
# files like to change, and then signs in with it. Nothing stays behind, so that
# another test can follow on this machine.
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"
api=http://localhost:8080
# A space before it, both quotes, a variable, a comment, a command and a
# backslash at the end. All of it is synthetic.
password=" it's \$HOME \"quoted\" #1 \$\$ \`id\` %d é \\"
name="Zoë \"Z\" O'Neil #1"
workspace="Team \$HOME & Söhne"

step 'the questions, answered by hand'
announce first
cat > "$work/answers" <<ANSWERS
SMTP_PORT=1025
AULORA_RELEASE_PUBLIC_KEY=$(cat "$share/public-key")
AULORA_UPDATE_MANIFEST_URL=file://$work/release.json
AULORA_COOLIFY_API_TOKEN=a\$b#c'd"e\\
ANSWERS
typed() {
  printf '%s\n' "$api" owner@example.com short "$password" 'not the same' "$password" "$password" \
    "$name" "$workspace" 'Aulora <aulora@example.com>' mail none
}
code=0
# What this shell has exported is no answer. Compose alone would prefer it.
typed | OWNER_PASSWORD=from-the-shell WORKSPACE_NAME=from-the-shell SMTP_HOST=from-the-shell \
  "$ctl" install --dir "$site" --answers "$work/answers" --set PUSH_RELAY_TOKEN="$password" \
  > "$work/output" 2> "$work/errors" || code=$?
if grep -qF -- "$password" "$work/output" "$work/errors"; then fail 'it showed the password'; fi
cat "$work/output" "$work/errors"
# There is no relay yet, and that is all that is missing.
[ "$code" = 3 ] || fail "expected exit code 3, got $code"
grep -q "aren't the same" "$work/output"
grep -q 'can sign in with that password' "$work/output"
proxy_ready

step 'the owner signs in with exactly this password'
CI_PASSWORD=$password python3 -I "$here/client.py" $api password > "$work/session"
python3 -I "$here/client.py" $api alive "$(cat "$work/session")" | has -x owner@example.com
# Without the space it is another one.
bare=${password# }
if CI_PASSWORD=$bare python3 -I "$here/client.py" $api password > /dev/null 2>&1; then
  fail 'a similar password works too'
fi
[ "$(sql 'SELECT name FROM workspace')" = "$workspace" ] || fail 'the workspace has another name'
[ "$(sql 'SELECT name FROM accounts')" = "$name" ] || fail 'the owner has another name'

step 'other secrets arrive unchanged, and the password is gone'
inside() { docker inspect -f '{{range .Config.Env}}{{println .}}{{end}}' "$(compose ps -q server)"; }
inside | has -xF -- "PUSH_RELAY_TOKEN=$password" || fail 'an option was changed on its way'
inside | has -xF -- "AULORA_COOLIFY_API_TOKEN=a\$b#c'd\"e\\" || fail 'an answer was changed on its way'
inside | has -xF SMTP_HOST=mail || fail 'the shell decided for the server'
if inside | has '^OWNER_PASSWORD=.'; then fail 'the server still has the password'; fi
if grep -q '^OWNER_PASSWORD=.' "$site/.env"; then fail '.env still has the password'; fi

step 'a second run keeps all of it, and says that another password changes nothing'
mail_start
mail_join
cp "$site/.env" "$work/before"
ctl install --yes
cmp "$site/.env" "$work/before"
ctl install --yes --set OWNER_PASSWORD='Another synthetic one 2' | tee "$work/output"
grep -q 'had an owner already' "$work/output"
proxy_ready
CI_PASSWORD=$password python3 -I "$here/client.py" $api password > /dev/null

step 'nothing stays behind'
docker rm --force "$relay"
compose --profile '*' down --volumes
mv "$site" "$work/owner"
