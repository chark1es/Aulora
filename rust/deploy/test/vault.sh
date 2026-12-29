#!/usr/bin/env bash
# The bundled Vault for real: the root key moves in, old data stays readable, a
# restart seals it, and the server waits until somebody opens it. Runs on
# the installation that backup.sh leaves, whose owner has a second factor.
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"
api=http://localhost:8080

session() { python3 -I "$here/client.py" $api sign-in "$(cat "$work/factor")" | tail -n 1; }
sealed_with() { sql "SELECT split_part($1, '.', 2) FROM factors"; }
active() { sql "SELECT version || ' ' || provider FROM encryption_keys WHERE status = 'active'"; }

[ "$(active)" = '1 local' ]
[ "$(sealed_with totp_secret)" = 1 ]
ctl backup
old=$(ctl backup list | grep -v 'off site' | tail -n 1)

step 'the root key moves into Vault'
ctl vault setup > "$work/vault.log"
cat "$work/vault.log"
[ "$(stat -c %a "$site/vault-unseal.json")" = 600 ]
for secret in VAULT_TOKEN AULORA_KEK_WRAPPED AULORA_ENCRYPTION_KEY; do
  [ -n "$(setting $secret)" ] || fail "$secret is missing"
  if grep -qF -- "$(setting $secret)" "$work/vault.log"; then fail "it showed $secret"; fi
done
server_ready || fail 'it did not start with both keys'
[ "$(active)" = '2 vault' ]
aulora doctor > "$work/doctor"
cat "$work/doctor"
has 'active version 2 from vault' < "$work/doctor"
has 'older version 1 from local' < "$work/doctor"

step 'old data opens, new data gets the new key, and then the old data does too'
proxy_ready
token=$(session) || fail 'the second factor from before is unreadable'
python3 -I "$here/client.py" $api new-codes "$token"
[ "$(sealed_with backup_codes)" = 2 ]
moved() { [ "$(sealed_with totp_secret)" = 2 ]; }
wait_for 150 'the old secret under the new key' moved
python3 -I "$here/client.py" $api alive "$token"
# Receipts keep the old key in use for a month, so nobody can take it away now.
ctl key status | has 'version 1: still needed'
if ctl key remove 1 --yes; then fail 'it removed a key that is in use'; fi
setting AULORA_RETIRED_KEYS | has local

step "the server's token can only decrypt"
as_server() {
  compose exec -T -e VAULT_TOKEN="$(setting VAULT_TOKEN)" vault vault "$@" > "$work/vault.out" 2>&1
}
as_server write transit/decrypt/aulora-kek ciphertext="$(setting AULORA_KEK_WRAPPED)" ||
  fail 'the token cannot decrypt'
for request in 'write transit/encrypt/aulora-kek plaintext=eA==' 'read transit/keys/aulora-kek' \
  'write -f transit/keys/aulora-kek/rotate' 'token create' 'secrets list'; do
  # Each is several words on purpose.
  # shellcheck disable=SC2086
  if as_server $request; then fail "the server's token may: $request"; fi
  has 'permission denied' < "$work/vault.out" || fail "$request failed for another reason: $(cat "$work/vault.out")"
done

step 'backups under either key can be restored'
operator restore "$old" > "$work/report" || { cat "$work/report"; fail 'the old backup'; }
ctl backup
new=$(ctl backup list | grep -v 'off site' | tail -n 1)
operator restore "$new" > "$work/report" || { cat "$work/report"; fail 'the new backup'; }

step 'every backup has the storage of Vault, closed as it is'
in_backups() { compose run --rm -T --entrypoint sh backup -c "$1"; }
[ "$(operator backup vault)" = "$new" ]
in_backups "cat /backup/runs/$new/vault.tar" > "$work/vault.tar"
tar -tf "$work/vault.tar" | has 'core/_seal-config'
for secret in unsealKey rootToken; do
  value=$(python3 -I -c 'import json, sys; print(json.load(sys.stdin)[sys.argv[1]])' $secret < "$site/vault-unseal.json")
  if grep -qaF -- "$value" "$work/vault.tar"; then fail "the backup holds the $secret"; fi
done
if operator backup vault "$old" 2> "$work/errors"; then fail 'the old backup has it too'; fi
grep -q "doesn't have Vault's storage" "$work/errors"
ctl check > "$work/check" || true
grep -qx 'ok       vault in backups' "$work/check" || { cat "$work/check"; fail 'it warns although all is well'; }
# Without the copies a backup goes on, and says what is missing.
compose stop vault-copy
ctl backup
if operator backup vault 2> "$work/errors"; then fail 'nobody sees that it is missing'; fi
grep -q "doesn't have Vault's storage" "$work/errors"
ctl check > "$work/check" || true
grep -q '^warning  vault in backups: if this machine is lost' "$work/check" || { cat "$work/check"; fail 'nobody warns'; }
sql "SELECT message FROM backup_runs ORDER BY requested_at DESC LIMIT 1" | has "Vault's storage isn't in this backup"
# Owners hear of that one, and of no other.
[ "$(sql "SELECT string_agg(without_vault::text, ',' ORDER BY requested_at DESC) FROM (SELECT * FROM backup_runs ORDER BY requested_at DESC LIMIT 2) AS runs")" = true,false ]
compose start vault-copy

step 'one that was replaced, as by an update, is opened again'
closed() { compose exec -T vault vault status > /dev/null 2>&1 && return 1 || [ $? = 2 ]; }
compose up -d --force-recreate vault
wait_for 30 'the new Vault' closed
ctl check > "$work/check" || true
grep -q '^warning *vault: it is closed' "$work/check" || { cat "$work/check"; fail 'nobody says so'; }
ctl install --yes
if closed; then fail 'it stayed closed'; fi

step 'a restart seals it, and the server waits'
compose restart vault
compose restart server
since() { docker inspect -f '{{.State.StartedAt}}' "$(compose ps -q server)"; }
started=$(since)
says_why() { get $api/health/ready | has 'Vault is sealed'; }
wait_for 60 'the reason in /health/ready' says_why
# Long enough for several more tries.
sleep 20
[ "$(since)" = "$started" ] || fail 'the server ended instead of waiting'
if aulora health 2>/dev/null; then fail 'the server is ready without its key'; fi
[ "$(status $api/health/live)" = 200 ]
[ "$(status $api/health/ready)" = 503 ]
[ "$(status $api/v2/config)" = 503 ]
get $api/v2/config | has '"code":"unavailable"'
[ "$(compose logs --no-color --since "$started" server | grep -c 'Vault is sealed')" = 1 ] ||
  fail 'it says so at every try'

step 'the check knows that the address is right, and what the server waits for'
if ctl check > "$work/check"; then fail 'the check saw nothing wrong'; fi
cat "$work/check"
grep -q "public address: it leads here, and the server isn't ready: .*Vault is sealed" "$work/check"

step 'meanwhile the doctor says what is wrong, and backups go on'
if aulora doctor > "$work/doctor"; then fail 'the doctor saw nothing wrong'; fi
has "active version 2 from vault can't be used: Vault is sealed" < "$work/doctor"
ctl backup

step 'a wrong key does not open it, the right one does'
unseal=$(python3 -I -c 'import json, sys; print(json.load(sys.stdin)["unsealKey"])' < "$site/vault-unseal.json")
# Where it belongs: somewhere else.
mv "$site/vault-unseal.json" "$work/elsewhere.json"
if ctl vault unseal; then fail 'it opened without a key'; fi
wrong=$(head -c 32 /dev/zero | base64)
if ctl vault unseal --ask <<<"$wrong"; then fail 'a wrong key opened it'; fi
ctl vault unseal --ask <<<"$unseal" > "$work/vault.log"
if grep -qF -- "$unseal" "$work/vault.log"; then fail 'it showed the key'; fi
server_ready || fail 'the server did not come back'
[ "$(since)" = "$started" ] || fail 'the server had to be restarted'
ctl vault unseal | has 'open already'
python3 -I "$here/client.py" $api alive "$token"

step 'a new machine, with nothing but .env, the key of Vault and the backups'
ctl backup
last=$(operator backup vault)
sql "UPDATE workspace SET name = 'lost with the machine'"
in_backups "cd /backup && tar -c runs objects" > "$work/backups.tar"
# These two aren't of this installation, and would keep its networks. backup.sh left the store.
docker network disconnect aulora_out aulora-test-store
docker network disconnect aulora_front "$relay"
compose --profile '*' down --volumes
[ -z "$(docker volume ls -q --filter label=com.docker.compose.project=aulora)" ]
status=0
ctl install --yes > "$work/output" 2>&1 || status=$?
[ "$status" = 3 ] || { cat "$work/output"; fail "it ended with $status"; }
grep -q 'the one on this machine is empty' "$work/output" || { cat "$work/output"; fail 'it does not say why'; }
docker network connect --alias elsewhere aulora_out aulora-test-store
# Here they come from the old disk. backup.sh fetches one from the second store.
compose run --rm -T --entrypoint sh backup -c 'cd /backup && tar -x' < "$work/backups.tar"
if ctl restore "$last" --replace > "$work/output" 2>&1; then fail 'it opened Vault without its key'; fi
grep -q 'it is closed. Put vault-unseal.json' "$work/output" || { cat "$work/output"; fail 'it does not say what to do'; }
mv "$work/elsewhere.json" "$site/vault-unseal.json"
ctl vault unseal
ctl restore "$last" --replace > "$work/output" 2>&1 || { cat "$work/output"; fail 'the restore'; }
server_ready
proxy_ready
[ "$(sql 'SELECT name FROM workspace')" != 'lost with the machine' ]
[ "$(active)" = '2 vault' ]
# What the lost key had sealed can be read, or nobody could sign in.
ctl go-live
server_ready
token=$(session) || fail 'the second factor is unreadable'
python3 -I "$here/client.py" $api alive "$token"
# Without mail the doctor would call the server broken.
mail_join
well 'active version 2 from vault'
