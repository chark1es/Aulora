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
