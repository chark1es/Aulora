#!/usr/bin/env bash
# The bundled Vault for real: the root key moves in, old data stays readable, a
# restart seals it, and the server can't start before somebody opens it. Runs on
# the installation that backup.sh leaves, whose owner has a second factor.
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"
trap logs ERR
api=http://localhost:8080

session() { python3 -I "$here/client.py" $api sign-in "$(cat "$work/factor")" | tail -n 1; }
sealed_with() { sql "SELECT split_part($1, '.', 2) FROM factors"; }
active() { sql "SELECT version || ' ' || provider FROM encryption_keys WHERE status = 'active'"; }
ready() {
  for _ in {1..90}; do
    if aulora health 2>/dev/null; then return; fi
    sleep 2
  done
  return 1
}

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
  if grep -qF "$(setting $secret)" "$work/vault.log"; then fail "it showed $secret"; fi
done
compose up -d
ready || fail 'the server did not start with both keys'
[ "$(active)" = '1 local' ] || fail 'the new key was used before it was asked for'
aulora rotate-key
compose restart server
ready
[ "$(active)" = '2 vault' ]
aulora doctor > "$work/doctor"
cat "$work/doctor"
has 'active version 2 from vault' < "$work/doctor"
has 'older version 1 from local' < "$work/doctor"

step 'old data opens with the old key, and new data gets the new one'
token=$(session) || fail 'the second factor from before is unreadable'
python3 -I "$here/client.py" $api new-codes "$token"
[ "$(sealed_with totp_secret)" = 1 ]
[ "$(sealed_with backup_codes)" = 2 ]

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

step 'a restart seals it, and the server waits'
compose restart vault
compose restart server
sleep 15
if aulora health 2>/dev/null; then fail 'the server started without its key'; fi
compose logs --no-color --tail=20 server | has "the active encryption key can't be used"
[ "$(status $api/v2/config)" = 503 ]

step 'a wrong key does not open it, the right one does'
unseal=$(python3 -I -c 'import json, sys; print(json.load(sys.stdin)["unsealKey"])' < "$site/vault-unseal.json")
# Where it belongs: somewhere else.
mv "$site/vault-unseal.json" "$work/elsewhere.json"
if ctl vault unseal; then fail 'it opened without a key'; fi
wrong=$(head -c 32 /dev/zero | base64)
if ctl vault unseal --ask <<<"$wrong"; then fail 'a wrong key opened it'; fi
ctl vault unseal --ask <<<"$unseal" > "$work/vault.log"
if grep -qF "$unseal" "$work/vault.log"; then fail 'it showed the key'; fi
ready || fail 'the server did not come back'
ctl vault unseal | has 'open already'
python3 -I "$here/client.py" $api alive "$token"
