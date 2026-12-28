#!/usr/bin/env bash
# The guard of second factors on the real database, with a real factor.
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"

step 'an owner turns on a second factor'
python3 -I "$here/client.py" http://localhost:8080 enroll > "$work/factor"
[ "$(sql "SELECT state FROM factors")" = verified ]

step 'who has which rights'
rights() {
  sql "SELECT string_agg(privilege_type, ',' ORDER BY privilege_type)
       FROM information_schema.role_table_grants
       WHERE grantee = 'aulora_server' AND table_name = '$1'"
}
[ "$(rights factors)" = 'DELETE,INSERT,SELECT,UPDATE' ]
[ "$(rights factor_removals)" = 'INSERT,SELECT' ]
[ "$(rights factor_verifications)" = 'INSERT,SELECT' ]
[ "$(rights encryption_keys)" = 'INSERT,SELECT,UPDATE' ]
[ "$(rights reseal_cursors)" = 'INSERT,SELECT,UPDATE' ]
[ "$(rights _sqlx_migrations)" = 'SELECT' ]
everywhere=$(sql "SELECT string_agg(DISTINCT privilege_type, ',') FROM information_schema.role_table_grants
  WHERE grantee = 'aulora_server' AND privilege_type NOT IN ('SELECT', 'INSERT', 'UPDATE', 'DELETE')")
[ -z "$everywhere" ] || fail "the server also has $everywhere"
[ "$(sql "SELECT count(*) FROM pg_class c JOIN pg_roles r ON r.oid = c.relowner
  WHERE r.rolname IN ('aulora_server', 'aulora_backup')")" = 0 ]
[ "$(sql "SELECT count(*) FROM pg_auth_members m JOIN pg_roles r ON r.oid = m.member
  WHERE r.rolname = 'aulora_server'")" = 0 ]
[ "$(sql "SELECT count(*) FROM pg_roles WHERE rolname LIKE 'aulora%'
  AND (rolsuper OR rolcreatedb OR rolcreaterole OR rolreplication OR rolbypassrls)")" = 0 ]

step 'the server can neither delete nor weaken the factor'
for statement in \
  "DELETE FROM factors" \
  "UPDATE factors SET state = 'pending'" \
  "UPDATE factors SET state = 'recovery_required', totp_secret = NULL" \
  "UPDATE factors SET account = 'someone-else'" \
  "TRUNCATE factors" \
  "DELETE FROM users WHERE id = (SELECT account FROM factors) AND set_config('session_replication_role', 'replica', false) <> ''" \
  "ALTER TABLE factors DISABLE TRIGGER guard_factor" \
  "DROP TRIGGER guard_factor ON factors" \
  "DROP TABLE factors" \
  "DROP FUNCTION guard_factor() CASCADE" \
  "ALTER FUNCTION guard_factor() SECURITY INVOKER" \
  "UPDATE factor_removals SET used_at = NULL" \
  "DELETE FROM factor_removals" \
  "GRANT aulora_owner TO aulora_server" \
  "SET ROLE aulora_owner" \
  "SET ROLE postgres" \
  "SET session_replication_role = replica" \
  "CREATE TABLE mine (id int)" \
  "CREATE FUNCTION public.now() RETURNS timestamptz LANGUAGE sql AS 'SELECT NULL::timestamptz'"; do
  refused aulora_server "$statement"
done
[ "$(sql "SELECT state FROM factors")" = verified ] || fail 'the factor is gone'

step 'nor give itself more rights'
# Every right of everyone on every table and column.
all_rights() {
  sql "SELECT c.relname::text, '', a.grantor::regrole::text, a.grantee::regrole::text, a.privilege_type, a.is_grantable
         FROM pg_class c, aclexplode(coalesce(c.relacl, acldefault('r', c.relowner))) a
        WHERE c.relnamespace = 'public'::regnamespace AND c.relkind IN ('r', 'p', 'v')
       UNION ALL
       SELECT c.relname::text, t.attname::text, a.grantor::regrole::text, a.grantee::regrole::text, a.privilege_type, a.is_grantable
         FROM pg_class c JOIN pg_attribute t ON t.attrelid = c.oid, aclexplode(t.attacl) a
        WHERE c.relnamespace = 'public'::regnamespace
       ORDER BY 1, 2, 3, 4, 5, 6"
}
all_rights > "$work/rights"
grep -qxF 'factor_removals||aulora_owner|aulora_server|INSERT|f' "$work/rights"
# Whoever has some right on a table gets a warning (01007) instead of an error,
# so what counts is that nothing changes.
for statement in \
  "GRANT ALL ON factor_removals TO aulora_server" \
  "GRANT DELETE ON factor_removals TO aulora_server WITH GRANT OPTION" \
  "GRANT UPDATE (used_at) ON factor_removals TO aulora_server" \
  "GRANT TRIGGER, TRUNCATE ON factors TO aulora_server" \
  "GRANT ALL ON ALL TABLES IN SCHEMA public TO aulora_server"; do
  as_role aulora_server -c "$statement" > "$work/grant" 2>&1 || true
  grep -q '01007\|42501' "$work/grant" || fail "$statement: $(cat "$work/grant")"
  all_rights | diff "$work/rights" - || fail "aulora_server changed rights with: $statement"
done
for right in UPDATE DELETE TRUNCATE TRIGGER; do
  [ "$(sql "SELECT has_table_privilege('aulora_server', 'factor_removals', '$right')")" = f ] ||
    fail "aulora_server has $right"
done
refused aulora_server 'DELETE FROM factor_removals'
refused aulora_server 'UPDATE factor_removals SET used_at = NULL'
refused aulora_server 'TRUNCATE factors'

step 'the backup role only reads'
for statement in "DELETE FROM factors" "UPDATE users SET disabled_at = 1" \
  "UPDATE installation SET held_since = NULL, held_reason = NULL" "SET ROLE aulora_owner"; do
  refused aulora_backup "$statement"
done

step 'a server that owns the tables refuses to start'
if compose run --rm -T --no-deps \
  -e DATABASE_URL="postgres://aulora_owner:$(setting AULORA_DB_OWNER_PASSWORD)@postgres:5432/aulora" \
  server doctor > "$work/refusal" 2>&1; then
  fail 'it started'
fi
grep -q 'owns the tables' "$work/refusal"

step 'another start changes no rights'
compose up -d --force-recreate setup
compose wait setup || [ "$(docker inspect -f '{{.State.ExitCode}}' "$(compose ps -aq setup)")" = 0 ]
[ "$(rights factor_removals)" = 'INSERT,SELECT' ]
